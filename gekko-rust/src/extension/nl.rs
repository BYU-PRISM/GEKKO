//! The NL converter: the model as an `.nl` file for an AMPL-interface
//! solver. It has the place of Python's Pyomo converter
//! (`gk_solver_extension_pyomo.py`), which writes an `.nl` file through
//! the Pyomo library and runs a solver on it.
//!
//! The file is written from the expression trees of the model:
//!
//! * A constant, a `Param`, and an `Fv` or `Mv` that the solver may not
//!   change are numbers in the file.
//! * A `Var`, `Sv` or `Cv`, and an `Fv` or `Mv` with `status` 1, is a
//!   variable of the file, with its bounds and its value as the first
//!   guess. A name that starts with `int_` makes an integer variable.
//! * An intermediate is a variable with an equation, as in Python. Its
//!   first guess is the value of its expression at the first guesses.
//! * The objectives are added to one objective to minimize: the terms to
//!   maximize are subtracted, as APMonitor does.
//! * The objects `sum`, `abs`, `sign`, `max`, `min` and `pwl` are written
//!   as equations.
//! * `m.fix`, `m.free` and a connection of two variables are kept: a
//!   fixed variable gets equal bounds, a freed parameter is a variable,
//!   and two connected variables get an equation.
//!
//! The solver is run as `<solver> <name> -AMPL option=value ...` in the
//! model's folder and its `.sol` file is read: see [`read_sol`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Op, Piece, RelOp, Sym, SymKind};
use crate::model::Gekko;
use crate::num::{float_repr, Num};

use super::{
    base_can_convert, convert_model, extension_solver, handle_status, option_pairs, run_program, solve_result_name,
    tail, Constraint, Converter, ItemData, Objective, PrebuiltObject, StatusClass,
};

const TIME_SET: &str = "Differential equations are not supported by the NL solver extension, so the model could not be converted. Make sure `m.time` is not defined when using the NL solver extension.";
const DIFFERENTIAL: &str =
    "Differential equations are not supported by the NL solver extension, so the model could not be converted.";

fn refuse(text: impl Into<String>) -> GekkoError {
    GekkoError::Unsupported(text.into())
}

/// A function of one argument, with its number in the `.nl` format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fun {
    Abs,
    Tanh,
    Tan,
    Sqrt,
    Sinh,
    Sin,
    Log10,
    Log,
    Exp,
    Cosh,
    Cos,
    Atanh,
    Atan,
    Asinh,
    Asin,
    Acosh,
    Acos,
}

impl Fun {
    fn code(self) -> u8 {
        match self {
            Fun::Abs => 15,
            Fun::Tanh => 37,
            Fun::Tan => 38,
            Fun::Sqrt => 39,
            Fun::Sinh => 40,
            Fun::Sin => 41,
            Fun::Log10 => 42,
            Fun::Log => 43,
            Fun::Exp => 44,
            Fun::Cosh => 45,
            Fun::Cos => 46,
            Fun::Atanh => 47,
            Fun::Atan => 49,
            Fun::Asinh => 50,
            Fun::Asin => 51,
            Fun::Acosh => 52,
            Fun::Acos => 53,
        }
    }

    fn eval(self, x: f64) -> f64 {
        match self {
            Fun::Abs => x.abs(),
            Fun::Tanh => x.tanh(),
            Fun::Tan => x.tan(),
            Fun::Sqrt => x.sqrt(),
            Fun::Sinh => x.sinh(),
            Fun::Sin => x.sin(),
            Fun::Log10 => x.log10(),
            Fun::Log => x.ln(),
            Fun::Exp => x.exp(),
            Fun::Cosh => x.cosh(),
            Fun::Cos => x.cos(),
            Fun::Atanh => x.atanh(),
            Fun::Atan => x.atan(),
            Fun::Asinh => x.asinh(),
            Fun::Asin => x.asin(),
            Fun::Acosh => x.acosh(),
            Fun::Acos => x.acos(),
        }
    }

    /// The function for a name of the model file.
    fn of_call(name: &str) -> Option<Fun> {
        Some(match name {
            "abs" => Fun::Abs,
            "tanh" => Fun::Tanh,
            "tan" => Fun::Tan,
            "sqrt" => Fun::Sqrt,
            "sinh" => Fun::Sinh,
            "sin" => Fun::Sin,
            "log10" => Fun::Log10,
            "log" => Fun::Log,
            "exp" => Fun::Exp,
            "cosh" => Fun::Cosh,
            "cos" => Fun::Cos,
            "atan" => Fun::Atan,
            "asin" => Fun::Asin,
            "acos" => Fun::Acos,
            _ => return None,
        })
    }
}

/// An operator of two operands, with its number in the `.nl` format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bin {
    Sub,
    Mul,
    Div,
    Pow,
}

impl Bin {
    fn code(self) -> u8 {
        match self {
            Bin::Sub => 1,
            Bin::Mul => 2,
            Bin::Div => 3,
            Bin::Pow => 5,
        }
    }

    fn eval(self, a: f64, b: f64) -> f64 {
        match self {
            Bin::Sub => a - b,
            Bin::Mul => a * b,
            Bin::Div => a / b,
            Bin::Pow => a.powf(b),
        }
    }
}

/// A comparison, with its number in the `.nl` format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmp {
    Le,
    Ge,
}

impl Cmp {
    fn code(self) -> u8 {
        match self {
            Cmp::Le => 23,
            Cmp::Ge => 28,
        }
    }

    fn eval(self, a: f64, b: f64) -> bool {
        match self {
            Cmp::Le => a <= b,
            Cmp::Ge => a >= b,
        }
    }
}

/// An expression of the `.nl` file. Variables are named by their column:
/// the position among the variables in the order of the model.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Num(f64),
    Var(usize),
    Neg(Box<Node>),
    /// Two terms are written with the operator 0, more with 54.
    Sum(Vec<Node>),
    Bin(Bin, Box<Node>, Box<Node>),
    Fun(Fun, Box<Node>),
    /// The largest (`true`) or smallest of a list: operators 12 and 11.
    Extreme(bool, Vec<Node>),
    /// `if a cmp b then x else y`: operator 35.
    If(Cmp, Box<Node>, Box<Node>, Box<Node>, Box<Node>),
}

impl Node {
    fn bin(op: Bin, a: Node, b: Node) -> Node {
        if let (Node::Num(x), Node::Num(y)) = (&a, &b) {
            let value = op.eval(*x, *y);
            if value.is_finite() {
                return Node::Num(value);
            }
        }
        Node::Bin(op, Box::new(a), Box::new(b))
    }

    fn fun(f: Fun, a: Node) -> Node {
        if let Node::Num(x) = &a {
            let value = f.eval(*x);
            if value.is_finite() {
                return Node::Num(value);
            }
        }
        Node::Fun(f, Box::new(a))
    }

    fn negative(self) -> Node {
        match self {
            Node::Num(x) => Node::Num(-x),
            Node::Neg(inner) => *inner,
            other => Node::Neg(Box::new(other)),
        }
    }

    fn signed(self, negative: bool) -> Node {
        if negative {
            self.negative()
        } else {
            self
        }
    }

    /// The sum of terms, each with a sign. Numbers are added up.
    fn sum(terms: Vec<(bool, Node)>) -> Node {
        let mut constant = 0.0;
        let mut rest: Vec<(bool, Node)> = Vec::new();
        for (negative, term) in terms {
            match term {
                Node::Num(x) => constant += if negative { -x } else { x },
                Node::Neg(inner) => rest.push((!negative, *inner)),
                other => rest.push((negative, other)),
            }
        }
        if constant != 0.0 {
            rest.push((constant < 0.0, Node::Num(constant.abs())));
        }
        match rest.len() {
            0 => Node::Num(0.0),
            1 => {
                let (negative, term) = rest.pop().expect("one term");
                term.signed(negative)
            }
            2 => {
                let (second_negative, second) = rest.pop().expect("two terms");
                let (first_negative, first) = rest.pop().expect("two terms");
                if second_negative && !first_negative {
                    Node::Bin(Bin::Sub, Box::new(first), Box::new(second))
                } else {
                    Node::Sum(vec![first.signed(first_negative), second.signed(second_negative)])
                }
            }
            _ => Node::Sum(rest.into_iter().map(|(negative, term)| term.signed(negative)).collect()),
        }
    }

    /// True for a sum of numbers and of variables times numbers.
    fn is_affine(&self) -> bool {
        match self {
            Node::Num(_) | Node::Var(_) => true,
            Node::Neg(a) => a.is_affine(),
            Node::Sum(terms) => terms.iter().all(Node::is_affine),
            Node::Bin(Bin::Sub, a, b) => a.is_affine() && b.is_affine(),
            Node::Bin(Bin::Mul, a, b) => {
                (matches!(**a, Node::Num(_)) && b.is_affine()) || (matches!(**b, Node::Num(_)) && a.is_affine())
            }
            Node::Bin(Bin::Div, a, b) => matches!(**b, Node::Num(x) if x != 0.0) && a.is_affine(),
            _ => false,
        }
    }

    /// Add `factor` times an affine expression to a constant and to the
    /// coefficients of the variables.
    fn add_affine(&self, factor: f64, constant: &mut f64, linear: &mut BTreeMap<usize, f64>) {
        match self {
            Node::Num(x) => *constant += factor * x,
            Node::Var(column) => *linear.entry(*column).or_insert(0.0) += factor,
            Node::Neg(a) => a.add_affine(-factor, constant, linear),
            Node::Sum(terms) => {
                for term in terms {
                    term.add_affine(factor, constant, linear);
                }
            }
            Node::Bin(Bin::Sub, a, b) => {
                a.add_affine(factor, constant, linear);
                b.add_affine(-factor, constant, linear);
            }
            Node::Bin(Bin::Mul, a, b) => match (&**a, &**b) {
                (Node::Num(x), other) | (other, Node::Num(x)) => other.add_affine(factor * x, constant, linear),
                _ => {}
            },
            Node::Bin(Bin::Div, a, b) => {
                if let Node::Num(x) = &**b {
                    a.add_affine(factor / x, constant, linear);
                }
            }
            _ => {}
        }
    }

    fn variables(&self, out: &mut BTreeSet<usize>) {
        match self {
            Node::Num(_) => {}
            Node::Var(column) => {
                out.insert(*column);
            }
            Node::Neg(a) | Node::Fun(_, a) => a.variables(out),
            Node::Sum(terms) | Node::Extreme(_, terms) => terms.iter().for_each(|term| term.variables(out)),
            Node::Bin(_, a, b) => {
                a.variables(out);
                b.variables(out);
            }
            Node::If(_, a, b, then, otherwise) => {
                for part in [a, b, then, otherwise] {
                    part.variables(out);
                }
            }
        }
    }

    /// The value for the values `x` of the columns.
    fn eval(&self, x: &[f64]) -> f64 {
        match self {
            Node::Num(value) => *value,
            Node::Var(column) => x[*column],
            Node::Neg(a) => -a.eval(x),
            Node::Sum(terms) => terms.iter().map(|term| term.eval(x)).sum(),
            Node::Bin(op, a, b) => op.eval(a.eval(x), b.eval(x)),
            Node::Fun(f, a) => f.eval(a.eval(x)),
            Node::Extreme(largest, terms) => {
                let values = terms.iter().map(|term| term.eval(x));
                if *largest {
                    values.fold(f64::NEG_INFINITY, f64::max)
                } else {
                    values.fold(f64::INFINITY, f64::min)
                }
            }
            Node::If(cmp, a, b, then, otherwise) => {
                if cmp.eval(a.eval(x), b.eval(x)) {
                    then.eval(x)
                } else {
                    otherwise.eval(x)
                }
            }
        }
    }

    /// Append the lines of the expression. `place` gives the number of
    /// each column in the file.
    fn write(&self, place: &[usize], out: &mut String) {
        match self {
            Node::Num(value) => out.push_str(&format!("n{}\n", number(*value))),
            Node::Var(column) => out.push_str(&format!("v{}\n", place[*column])),
            Node::Neg(a) => {
                out.push_str("o16\n");
                a.write(place, out);
            }
            Node::Sum(terms) => {
                if terms.len() == 2 {
                    out.push_str("o0\n");
                } else {
                    out.push_str(&format!("o54\n{}\n", terms.len()));
                }
                for term in terms {
                    term.write(place, out);
                }
            }
            Node::Bin(op, a, b) => {
                out.push_str(&format!("o{}\n", op.code()));
                a.write(place, out);
                b.write(place, out);
            }
            Node::Fun(f, a) => {
                out.push_str(&format!("o{}\n", f.code()));
                a.write(place, out);
            }
            Node::Extreme(largest, terms) => {
                out.push_str(&format!("o{}\n{}\n", if *largest { 12 } else { 11 }, terms.len()));
                for term in terms {
                    term.write(place, out);
                }
            }
            Node::If(cmp, a, b, then, otherwise) => {
                out.push_str(&format!("o35\no{}\n", cmp.code()));
                for part in [a, b, then, otherwise] {
                    part.write(place, out);
                }
            }
        }
    }
}

/// A number of the `.nl` file: without a decimal point when it is whole.
fn number(value: f64) -> String {
    if value == value.trunc() && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        float_repr(value)
    }
}

/// An expression as a constant, a linear part and nonlinear terms.
#[derive(Clone, Debug, Default, PartialEq)]
struct Form {
    constant: f64,
    linear: BTreeMap<usize, f64>,
    /// Terms with their sign: `true` for a term that is subtracted.
    nonlinear: Vec<(bool, Node)>,
}

impl Form {
    fn add(&mut self, negative: bool, node: Node) {
        if node.is_affine() {
            node.add_affine(if negative { -1.0 } else { 1.0 }, &mut self.constant, &mut self.linear);
        } else {
            match node {
                Node::Neg(inner) => self.nonlinear.push((!negative, *inner)),
                other => self.nonlinear.push((negative, other)),
            }
        }
    }

    fn negate(&mut self) {
        self.constant = -self.constant;
        for coefficient in self.linear.values_mut() {
            *coefficient = -*coefficient;
        }
        for (negative, _) in &mut self.nonlinear {
            *negative = !*negative;
        }
    }

    fn nonlinear_variables(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        for (_, node) in &self.nonlinear {
            node.variables(&mut out);
        }
        out
    }

    /// Every variable with its linear coefficient: 0 for a variable that
    /// is in the nonlinear terms only.
    fn entries(&self) -> BTreeMap<usize, f64> {
        let mut out: BTreeMap<usize, f64> = self.nonlinear_variables().into_iter().map(|c| (c, 0.0)).collect();
        for (column, coefficient) in &self.linear {
            if *coefficient != 0.0 || out.contains_key(column) {
                out.insert(*column, *coefficient);
            }
        }
        out
    }

    /// The nonlinear terms as one expression, with the constant when asked.
    fn node(&self, with_constant: bool) -> Node {
        let mut terms = self.nonlinear.clone();
        if with_constant {
            terms.push((false, Node::Num(self.constant)));
        }
        Node::sum(terms)
    }

    fn eval(&self, x: &[f64]) -> f64 {
        let linear: f64 = self.linear.iter().map(|(column, coefficient)| coefficient * x[*column]).sum();
        let nonlinear: f64 =
            self.nonlinear.iter().map(|(negative, node)| if *negative { -node.eval(x) } else { node.eval(x) }).sum();
        self.constant + linear + nonlinear
    }
}

#[derive(Clone, Debug)]
struct Column {
    name: String,
    lower: f64,
    upper: f64,
    integer: bool,
    start: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Equal,
    AtMost,
    AtLeast,
}

/// A constraint: `form` compared with zero.
#[derive(Clone, Debug)]
struct Row {
    name: String,
    form: Form,
    kind: RowKind,
}

/// A name of the model for the converter: a column or a number.
#[derive(Clone, Copy, Debug)]
enum Item {
    Column(usize),
    Number(f64),
}

/// What the connections ask for one name.
#[derive(Clone, Copy, Debug, Default)]
struct Pin {
    value: Option<f64>,
    fixed: bool,
    free: bool,
}

/// The order of the variables and constraints in the file, and the
/// counts of its header.
#[derive(Clone, Debug, Default)]
struct Layout {
    /// Column of each variable of the file.
    order: Vec<usize>,
    /// Number in the file of each column.
    place: Vec<usize>,
    /// Row of each constraint of the file.
    rows: Vec<usize>,
    nonlinear_rows: usize,
    nlvc: usize,
    nlvo: usize,
    nlvb: usize,
    nbv: usize,
    niv: usize,
    nlvbi: usize,
    nlvci: usize,
    nlvoi: usize,
}

/// Lower or upper bound as a number: none, or one of 1e20 or more, is
/// no bound.
fn bound(value: Option<Num>, upper: bool) -> f64 {
    let none = if upper { f64::INFINITY } else { f64::NEG_INFINITY };
    match value.map(Num::as_f64) {
        Some(v) if v.is_finite() && ((upper && v < 1e20) || (!upper && v > -1e20)) => v,
        _ => none,
    }
}

/// The terms of a sum, each with its sign, in the order written. The
/// tree of a long sum is deep, so it is walked without recursion.
fn signed_terms<'a>(parts: &[(bool, &'a Expr)]) -> Vec<(bool, &'a Expr)> {
    let mut out = Vec::new();
    let mut stack: Vec<(bool, &Expr)> = parts.iter().rev().copied().collect();
    while let Some((negative, expr)) = stack.pop() {
        let (a, b) = expr.args();
        match (expr.op(), a, b) {
            (Op::Add, Some(a), Some(b)) => {
                stack.push((negative, b));
                stack.push((negative, a));
            }
            (Op::Sub, Some(a), Some(b)) => {
                stack.push((!negative, b));
                stack.push((negative, a));
            }
            (Op::Neg, Some(a), _) => stack.push((!negative, a)),
            _ => out.push((negative, expr)),
        }
    }
    out
}

/// The contents of a `.sol` file, which an AMPL-interface solver writes.
#[derive(Clone, Debug, PartialEq)]
pub struct SolFile {
    /// The solver's message.
    pub message: String,
    /// Dual values of the constraints, in the order of the `.nl` file.
    pub dual: Vec<f64>,
    /// Values of the variables, in the order of the `.nl` file.
    pub primal: Vec<f64>,
    /// Number of the objective that was used, from 0.
    pub objective: i64,
    /// The solver's result (`solve_result_num` in AMPL): 0 to 99 solved,
    /// 100 to 199 solved with a doubt, 200 to 299 infeasible, 300 to 399
    /// unbounded, 400 to 499 a limit was reached, 500 to 599 failure.
    /// 0 when the file has no result line.
    pub solve_result_num: i64,
}

/// Read the text of a `.sol` file.
///
/// The file holds the solver's message, a line `Options` with the options
/// of the `.nl` file, four counts (constraints, dual values, variables,
/// values of the variables), the values, and a line
/// `objno <objective> <result>`.
pub fn read_sol(text: &str) -> Result<SolFile> {
    let bad = |what: &str| GekkoError::Parse(format!("The .sol file could not be read: {what}"));
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let options = lines.iter().position(|line| *line == "Options").ok_or_else(|| bad("no Options line found"))?;
    let message = lines[..options].join("\n").trim().to_string();
    let mut rest = lines[options + 1..].iter();
    let mut next = |what: &str| rest.next().copied().ok_or_else(|| bad(&format!("the file ends before {what}")));
    let integer = |line: &str, what: &str| {
        line.parse::<i64>().map_err(|_| bad(&format!("expected {what}, found `{line}`")))
    };
    let real = |line: &str, what: &str| {
        line.parse::<f64>().map_err(|_| bad(&format!("expected {what}, found `{line}`")))
    };
    let mut count = integer(next("the number of options")?, "the number of options")?;
    // with more than four options a tolerance follows the counts
    let tolerance = count > 4;
    if tolerance {
        count -= 2;
    }
    if count < 0 {
        return Err(bad("the number of options is negative"));
    }
    let count = count as usize;
    let mut header = Vec::with_capacity(count + 4);
    for _ in 0..count + 4 {
        header.push(integer(next("the counts")?, "a count")?);
    }
    if tolerance {
        next("the tolerance")?;
    }
    let dual_count = header[count + 1].max(0) as usize;
    let primal_count = header[count + 3].max(0) as usize;
    let mut dual = Vec::with_capacity(dual_count);
    for _ in 0..dual_count {
        dual.push(real(next("the dual values")?, "a dual value")?);
    }
    let mut primal = Vec::with_capacity(primal_count);
    for _ in 0..primal_count {
        primal.push(real(next("the values of the variables")?, "the value of a variable")?);
    }
    let mut objective = 0;
    let mut solve_result_num = 0;
    if let Some(line) = rest.find(|line| !line.is_empty()) {
        if !line.starts_with("objno") {
            return Err(bad(&format!("expected 'objno', found '{line}'")));
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() != 3 {
            return Err(bad(&format!("expected two numbers in objno line, but found '{line}'")));
        }
        objective = integer(words[1], "the number of the objective")?;
        solve_result_num = integer(words[2], "the result number")?;
    }
    Ok(SolFile { message, dual, primal, objective, solve_result_num })
}

/// Converter of a model to an `.nl` file, and runner of a solver on it.
#[derive(Clone, Debug, Default)]
pub struct NlConverter {
    pins: HashMap<String, Pin>,
    links: Vec<(String, String)>,
    columns: Vec<Column>,
    items: HashMap<String, Item>,
    parameters: Vec<Item>,
    variables: Vec<usize>,
    intermediates: Vec<usize>,
    rows: Vec<Row>,
    objective: Form,
    has_objective: bool,
    equations_num: usize,
    layout: Layout,
    solver: String,
    solver_options: Vec<String>,
    solution: HashMap<String, f64>,
    objective_value: f64,
}

impl NlConverter {
    /// A converter that holds no model.
    pub fn new() -> NlConverter {
        NlConverter::default()
    }

    /// Names of the variables in the order of the `.nl` file.
    pub fn variable_names(&self) -> Vec<&str> {
        self.layout.order.iter().map(|column| self.columns[*column].name.as_str()).collect()
    }

    /// Names of the constraints in the order of the `.nl` file:
    /// `constraint<n>` with the numbers of the AMPL converter, and
    /// `connection<n>` for two variables that are connected.
    pub fn constraint_names(&self) -> Vec<&str> {
        self.layout.rows.iter().map(|row| self.rows[*row].name.as_str()).collect()
    }

    fn symbol(&self, m: &Gekko, sym: Sym) -> Result<Node> {
        let index = sym.index as usize;
        let item = match sym.kind {
            SymKind::Const => Some(Item::Number(m.constants[index].value.as_f64())),
            SymKind::Param => self.parameters.get(index).copied(),
            SymKind::Var => self.variables.get(index).map(|column| Item::Column(*column)),
            SymKind::Inter => self.intermediates.get(index).map(|column| Item::Column(*column)),
        };
        match item {
            Some(Item::Column(column)) => Ok(Node::Var(column)),
            Some(Item::Number(value)) => Ok(Node::Num(value)),
            None => Err(refuse(format!("{} is not declared in the model that is converted.", m.name_of(sym)))),
        }
    }

    /// The expression of a tree. Constants and parameters are numbers.
    fn lower(&self, m: &Gekko, expr: &Expr) -> Result<Node> {
        let (a, b) = expr.args();
        let both = |op: Bin| -> Result<Node> {
            match (a, b) {
                (Some(a), Some(b)) => Ok(Node::bin(op, self.lower(m, a)?, self.lower(m, b)?)),
                _ => Err(refuse("An operator of the model has no operands.")),
            }
        };
        let argument = || -> Result<Node> {
            match a {
                Some(a) => self.lower(m, a),
                None => Err(refuse("A function of the model has no argument.")),
            }
        };
        match expr.op() {
            Op::Num(n) => Ok(Node::Num(n.as_f64())),
            Op::Sym(sym) => self.symbol(m, *sym),
            Op::Dt(_) => Err(GekkoError::Model(DIFFERENTIAL.to_string())),
            Op::Text(text) => Err(refuse(format!(
                "Text in an expression cannot be converted to an .nl file: `{text}`. Write it with the model's variables."
            ))),
            Op::Add | Op::Sub | Op::Neg => {
                let mut terms = Vec::new();
                for (negative, term) in signed_terms(&[(false, expr)]) {
                    terms.push((negative, self.lower(m, term)?));
                }
                Ok(Node::sum(terms))
            }
            Op::Mul => both(Bin::Mul),
            Op::Div => both(Bin::Div),
            Op::Pow => both(Bin::Pow),
            Op::Call("sigmd") => {
                // 1/(1+exp(-x))
                let exp = Node::fun(Fun::Exp, argument()?.negative());
                Ok(Node::bin(Bin::Div, Node::Num(1.0), Node::sum(vec![(false, Node::Num(1.0)), (false, exp)])))
            }
            Op::Call(name) => match Fun::of_call(name) {
                Some(f) => Ok(Node::fun(f, argument()?)),
                None => Err(refuse(format!(
                    "The function {name} cannot be written to an .nl file: the format has no operator for it."
                ))),
            },
            Op::Template(pieces) => {
                // the inverse hyperbolic functions, which the model file
                // writes with log and sqrt, have operators of their own
                let first = pieces.iter().find_map(|piece| match piece {
                    Piece::Lit(text) => Some(*text),
                    Piece::Arg => None,
                });
                let last = pieces.iter().rev().find_map(|piece| match piece {
                    Piece::Lit(text) => Some(*text),
                    Piece::Arg => None,
                });
                let f = match (first, last) {
                    (Some("log("), Some(")^2+1))")) => Fun::Asinh,
                    (Some("log("), Some(")^2-1))")) => Fun::Acosh,
                    (Some("(0.5*log((1+"), Some(")))")) => Fun::Atanh,
                    _ => return Err(refuse("A function of the model cannot be written to an .nl file.")),
                };
                Ok(Node::fun(f, argument()?))
            }
        }
    }

    /// The sum of trees, each with a sign, split in a linear part and
    /// nonlinear terms.
    fn form(&self, m: &Gekko, parts: &[(bool, &Expr)]) -> Result<Form> {
        let mut form = Form::default();
        for (negative, term) in signed_terms(parts) {
            form.add(negative, self.lower(m, term)?);
        }
        Ok(form)
    }

    fn named(&self, object: &PrebuiltObject, name: &str) -> Result<Node> {
        match self.items.get(name) {
            Some(Item::Column(column)) => Ok(Node::Var(*column)),
            Some(Item::Number(value)) => Ok(Node::Num(*value)),
            None => Err(refuse(format!(
                "The {} object {} is connected to `{name}`, which is not a parameter or variable of the model.",
                object.kind, object.name
            ))),
        }
    }

    fn push_row(&mut self, form: Form, kind: RowKind) {
        self.equations_num += 1;
        self.rows.push(Row { name: format!("constraint{}", self.equations_num), form, kind });
    }

    fn column_values(&self) -> Vec<f64> {
        self.columns.iter().map(|column| column.start).collect()
    }

    /// Read the connections that are not those of an object.
    fn read_connections(&mut self, m: &Gekko) -> Result<()> {
        self.pins.clear();
        self.links.clear();
        for connection in &m.connections {
            if connection.contains(" = ") {
                continue; // a variable of an object
            }
            let Some((first, second)) = connection.split_once('=') else {
                return Err(refuse(format!("The connection `{connection}` cannot be converted to an .nl file.")));
            };
            if first.starts_with("p(") || second.starts_with("p(") {
                // a declaration with a free first value: nothing in a steady state
                if first.starts_with("p(1).n(1).") && second == "calculated" {
                    continue;
                }
                return Err(refuse(format!(
                    "The connection `{connection}` is at a position of the time horizon and cannot be converted to an .nl file."
                )));
            }
            let pin = self.pins.entry(first.to_string()).or_default();
            if second == "fixed" {
                pin.fixed = true;
                pin.free = false;
            } else if second == "calculated" {
                pin.free = true;
                pin.fixed = false;
            } else if let Ok(value) = second.parse::<f64>() {
                pin.value = Some(value);
            } else {
                self.links.push((first.to_string(), second.to_string()));
            }
        }
        Ok(())
    }

    /// One number for a declaration, or an error for an array.
    fn single(data: &ItemData) -> Result<f64> {
        match data.values.as_slice() {
            [] => Ok(0.0),
            [value] => Ok(*value),
            values => Err(refuse(format!(
                "{} has {} values. Only a model with one value for each parameter and variable can be converted.",
                data.name,
                values.len()
            ))),
        }
    }

    fn add_column(&mut self, data: &ItemData, start: f64, fixed: bool) -> usize {
        let start = if start.is_finite() { start } else { 0.0 };
        let (lower, upper) = if fixed { (start, start) } else { (bound(data.lower, false), bound(data.upper, true)) };
        self.columns.push(Column { name: data.name.clone(), lower, upper, integer: data.integer, start });
        let column = self.columns.len() - 1;
        self.items.insert(data.name.clone(), Item::Column(column));
        column
    }

    /// Two connected variables are equal.
    fn add_links(&mut self) -> Result<()> {
        let links = std::mem::take(&mut self.links);
        for (number, (first, second)) in links.iter().enumerate() {
            let mut form = Form::default();
            for (negative, name) in [(false, first), (true, second)] {
                let node = match self.items.get(name.as_str()) {
                    Some(Item::Column(column)) => Node::Var(*column),
                    Some(Item::Number(value)) => Node::Num(*value),
                    None => {
                        return Err(refuse(format!(
                            "The connection `{first}={second}` names `{name}`, which is not a parameter or variable of the model."
                        )));
                    }
                };
                form.add(negative, node);
            }
            self.rows.push(Row { name: format!("connection{}", number + 1), form, kind: RowKind::Equal });
        }
        self.links = links;
        Ok(())
    }

    /// Put the variables and constraints in the order of the format and
    /// count what its header states.
    fn finish(&mut self) {
        let count = self.columns.len();
        let mut in_constraints = vec![false; count];
        let mut in_objective = vec![false; count];
        for row in &self.rows {
            for column in row.form.nonlinear_variables() {
                in_constraints[column] = true;
            }
        }
        for column in self.objective.nonlinear_variables() {
            in_objective[column] = true;
        }
        // nonlinear in both, in constraints only, in the objective only
        // (each: continuous, then integer); then linear: continuous,
        // binary, other integer
        let group = |column: usize| -> usize {
            let c = &self.columns[column];
            let integer = usize::from(c.integer);
            match (in_constraints[column], in_objective[column]) {
                (true, true) => integer,
                (true, false) => 2 + integer,
                (false, true) => 4 + integer,
                (false, false) if !c.integer => 6,
                (false, false) if c.lower == 0.0 && c.upper == 1.0 => 7,
                (false, false) => 8,
            }
        };
        let groups: Vec<usize> = (0..count).map(group).collect();
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|column| groups[*column]);
        let mut place = vec![0; count];
        for (position, column) in order.iter().enumerate() {
            place[*column] = position;
        }
        let of = |wanted: &[usize]| groups.iter().filter(|g| wanted.contains(g)).count();
        let nlvb = of(&[0, 1]);
        let nlvc = nlvb + of(&[2, 3]);
        let objective_only = of(&[4, 5]);
        let nlvo = if objective_only > 0 { nlvc + objective_only } else { nlvb };
        let mut rows: Vec<usize> = (0..self.rows.len()).collect();
        rows.sort_by_key(|row| self.rows[*row].form.nonlinear.is_empty());
        let nonlinear_rows = self.rows.iter().filter(|row| !row.form.nonlinear.is_empty()).count();
        self.layout = Layout {
            order,
            place,
            rows,
            nonlinear_rows,
            nlvc,
            nlvo,
            nlvb,
            nbv: of(&[7]),
            niv: of(&[8]),
            nlvbi: of(&[1]),
            nlvci: of(&[3]),
            nlvoi: of(&[5]),
        };
    }

    /// The text of the `.nl` file. `name` is written as a comment in the
    /// first line.
    pub fn nl_text(&self, name: &str) -> String {
        let l = &self.layout;
        let place = &l.place;
        let n_var = self.columns.len();
        let n_con = self.rows.len();
        let n_obj = usize::from(self.has_objective);
        let equations = self.rows.iter().filter(|row| row.kind == RowKind::Equal).count();
        // the variables of each constraint with their linear coefficients,
        // by their number in the file
        let jacobian: Vec<Vec<(usize, f64)>> = l
            .rows
            .iter()
            .map(|row| {
                let mut entries: Vec<(usize, f64)> =
                    self.rows[*row].form.entries().into_iter().map(|(column, c)| (place[column], c)).collect();
                entries.sort_by_key(|(position, _)| *position);
                entries
            })
            .collect();
        let mut gradient: Vec<(usize, f64)> = if self.has_objective {
            self.objective.entries().into_iter().map(|(column, c)| (place[column], c)).collect()
        } else {
            Vec::new()
        };
        gradient.sort_by_key(|(position, _)| *position);
        let nonzeros: usize = jacobian.iter().map(Vec::len).sum();
        let nonlinear_objective = usize::from(self.has_objective && !self.objective.nonlinear.is_empty());

        let mut out = String::new();
        out.push_str(&format!("g3 1 1 0\t# problem {name}\n"));
        out.push_str(&format!(
            " {n_var} {n_con} {n_obj} 0 {equations}\t# vars, constraints, objectives, ranges, eqns\n"
        ));
        out.push_str(&format!(" {} {nonlinear_objective}\t# nonlinear constraints, objectives\n", l.nonlinear_rows));
        out.push_str(" 0 0\t# network constraints: nonlinear, linear\n");
        out.push_str(&format!(
            " {} {} {}\t# nonlinear vars in constraints, objectives, both\n",
            l.nlvc, l.nlvo, l.nlvb
        ));
        out.push_str(" 0 0 0 1\t# linear network variables; functions; arith, flags\n");
        out.push_str(&format!(
            " {} {} {} {} {}\t# discrete variables: binary, integer, nonlinear (b,c,o)\n",
            l.nbv, l.niv, l.nlvbi, l.nlvci, l.nlvoi
        ));
        out.push_str(&format!(" {nonzeros} {}\t# nonzeros in Jacobian, gradients\n", gradient.len()));
        out.push_str(" 0 0\t# max name lengths: constraints, variables\n");
        out.push_str(" 0 0 0 0 0\t# common exprs: b,c,o,c1,o1\n");
        // the nonlinear part of each constraint
        for (position, row) in l.rows.iter().enumerate() {
            out.push_str(&format!("C{position}\n"));
            self.rows[*row].form.node(false).write(place, &mut out);
        }
        // the nonlinear part of the objective, with its constant
        if self.has_objective {
            out.push_str("O0 0\n");
            self.objective.node(true).write(place, &mut out);
        }
        // first guesses
        out.push_str(&format!("x{n_var}\n"));
        for (position, column) in l.order.iter().enumerate() {
            out.push_str(&format!("{position} {}\n", number(self.columns[*column].start)));
        }
        // bounds of the constraints: the constant is moved to the right
        if n_con > 0 {
            out.push_str("r\n");
            for row in &l.rows {
                let row = &self.rows[*row];
                let right = number(0.0 - row.form.constant);
                match row.kind {
                    RowKind::Equal => out.push_str(&format!("4 {right}\n")),
                    RowKind::AtMost => out.push_str(&format!("1 {right}\n")),
                    RowKind::AtLeast => out.push_str(&format!("2 {right}\n")),
                }
            }
        }
        // bounds of the variables
        out.push_str("b\n");
        for column in &l.order {
            let c = &self.columns[*column];
            match (c.lower.is_finite(), c.upper.is_finite()) {
                (true, true) if c.lower == c.upper => out.push_str(&format!("4 {}\n", number(c.lower))),
                (true, true) => out.push_str(&format!("0 {} {}\n", number(c.lower), number(c.upper))),
                (false, true) => out.push_str(&format!("1 {}\n", number(c.upper))),
                (true, false) => out.push_str(&format!("2 {}\n", number(c.lower))),
                (false, false) => out.push_str("3\n"),
            }
        }
        // number of Jacobian entries up to each variable but the last
        if n_var > 0 {
            let mut per_variable = vec![0usize; n_var];
            for entries in &jacobian {
                for (position, _) in entries {
                    per_variable[*position] += 1;
                }
            }
            out.push_str(&format!("k{}\n", n_var - 1));
            let mut total = 0;
            for count in &per_variable[..n_var - 1] {
                total += count;
                out.push_str(&format!("{total}\n"));
            }
        }
        // the linear part of each constraint
        for (position, entries) in jacobian.iter().enumerate() {
            if entries.is_empty() {
                continue;
            }
            out.push_str(&format!("J{position} {}\n", entries.len()));
            for (variable, coefficient) in entries {
                out.push_str(&format!("{variable} {}\n", number(*coefficient)));
            }
        }
        // the linear part of the objective
        if !gradient.is_empty() {
            out.push_str(&format!("G0 {}\n", gradient.len()));
            for (variable, coefficient) in &gradient {
                out.push_str(&format!("{variable} {}\n", number(*coefficient)));
            }
        }
        out
    }

    /// Write the `.nl` file, and the names of its variables and
    /// constraints to files with the endings `.col` and `.row`.
    pub fn write_files(&self, filename: &Path, name: &str) -> Result<()> {
        std::fs::write(filename, self.nl_text(name))?;
        let lines = |names: Vec<&str>| names.iter().map(|n| format!("{n}\n")).collect::<String>();
        std::fs::write(filename.with_extension("col"), lines(self.variable_names()))?;
        std::fs::write(filename.with_extension("row"), lines(self.constraint_names()))?;
        Ok(())
    }

    /// Take the values of a solution, in the order of the `.nl` file.
    fn take_solution(&mut self, primal: &[f64]) {
        let values: Vec<f64> = self.layout.place.iter().map(|position| primal[*position]).collect();
        self.solution = self.columns.iter().zip(&values).map(|(column, value)| (column.name.clone(), *value)).collect();
        self.objective_value = if self.has_objective { self.objective.eval(&values) } else { 0.0 };
    }
}

impl Converter for NlConverter {
    fn can_convert(&mut self, m: &Gekko) -> Result<()> {
        if m.time.is_some() {
            return Err(GekkoError::Model(TIME_SET.to_string()));
        }
        base_can_convert(m)?;
        self.read_connections(m)
    }

    fn add_constant(&mut self, _m: &Gekko, data: &ItemData) -> Result<()> {
        self.items.insert(data.name.clone(), Item::Number(NlConverter::single(data)?));
        Ok(())
    }

    fn add_parameter(&mut self, m: &Gekko, data: &ItemData) -> Result<()> {
        let pin = self.pins.get(&data.name).copied().unwrap_or_default();
        let value = pin.value.unwrap_or(NlConverter::single(data)?);
        // the solver may change an FV or MV with STATUS 1, and a
        // parameter that was freed
        let adjustable = m.params.get(data.index).and_then(|p| p.fv()).and_then(|d| d.status) == Some(1);
        let item = if (adjustable || pin.free) && !pin.fixed {
            Item::Column(self.add_column(data, value, false))
        } else {
            if !value.is_finite() {
                return Err(refuse(format!("The value of {} is not a number.", data.name)));
            }
            self.items.insert(data.name.clone(), Item::Number(value));
            Item::Number(value)
        };
        self.parameters.push(item);
        Ok(())
    }

    fn add_variable(&mut self, _m: &Gekko, data: &ItemData) -> Result<()> {
        let pin = self.pins.get(&data.name).copied().unwrap_or_default();
        let value = pin.value.unwrap_or(NlConverter::single(data)?);
        let column = self.add_column(data, value, pin.fixed);
        self.variables.push(column);
        Ok(())
    }

    fn add_intermediate(&mut self, _m: &Gekko, data: &ItemData) -> Result<()> {
        let plain = ItemData { integer: false, lower: None, upper: None, ..data.clone() };
        let column = self.add_column(&plain, 0.0, false);
        self.intermediates.push(column);
        Ok(())
    }

    fn add_constraint(&mut self, m: &Gekko, constraint: Constraint<'_>) -> Result<()> {
        match constraint {
            Constraint::Intermediate { index, expr, .. } => {
                let column = *self
                    .intermediates
                    .get(index)
                    .ok_or_else(|| refuse("An intermediate has an equation before it is declared."))?;
                let mut form = self.form(m, &[(false, expr)])?;
                // the first guess is the value of the expression
                let start = form.eval(&self.column_values());
                if start.is_finite() {
                    self.columns[column].start = start;
                }
                form.negate();
                *form.linear.entry(column).or_insert(0.0) += 1.0;
                self.push_row(form, RowKind::Equal);
            }
            Constraint::Relation(relation) => {
                let (lhs, rhs) = relation.sides();
                let form = self.form(m, &[(false, lhs), (true, rhs)])?;
                let kind = match relation.op() {
                    RelOp::Eq => RowKind::Equal,
                    RelOp::Le | RelOp::Lt => RowKind::AtMost,
                    RelOp::Ge | RelOp::Gt => RowKind::AtLeast,
                };
                self.push_row(form, kind);
            }
            Constraint::Text(text) => {
                return Err(refuse(format!(
                    "An equation given as text cannot be converted to an .nl file: `{text}`. Write it with m.equation and the model's variables."
                )));
            }
        }
        Ok(())
    }

    fn add_objective(&mut self, m: &Gekko, objective: Objective<'_>) -> Result<()> {
        let Some(expr) = objective.expr else {
            return Err(refuse(format!(
                "An objective given as text cannot be converted to an .nl file: `{}`.",
                objective.text
            )));
        };
        let form = self.form(m, &[(objective.maximize, expr)])?;
        self.objective.constant += form.constant;
        for (column, coefficient) in form.linear {
            *self.objective.linear.entry(column).or_insert(0.0) += coefficient;
        }
        self.objective.nonlinear.extend(form.nonlinear);
        self.has_objective = true;
        Ok(())
    }

    fn add_prebuilt_object(&mut self, m: &Gekko, object: &PrebuiltObject) -> Result<()> {
        let mut form = Form::default();
        match object.kind.as_str() {
            "sum" => {
                form.add(false, self.named(object, object.one("y")?)?);
                for name in object.many("x")? {
                    form.add(true, self.named(object, name)?);
                }
            }
            "abs" => {
                form.add(false, self.named(object, object.one("y")?)?);
                form.add(true, Node::fun(Fun::Abs, self.named(object, object.one("x")?)?));
            }
            "sign" => {
                let x = self.named(object, object.one("x")?)?;
                form.add(false, self.named(object, object.one("y")?)?);
                let sign = match x {
                    Node::Num(value) => Node::Num(if value >= 0.0 { 1.0 } else { -1.0 }),
                    x => Node::If(
                        Cmp::Ge,
                        Box::new(x),
                        Box::new(Node::Num(0.0)),
                        Box::new(Node::Num(1.0)),
                        Box::new(Node::Num(-1.0)),
                    ),
                };
                form.add(true, sign);
            }
            "max" | "min" => {
                let largest = object.kind == "max";
                let mut terms = Vec::new();
                for name in object.many("x")? {
                    terms.push(self.named(object, name)?);
                }
                if terms.len() < 2 {
                    return Err(GekkoError::Model(format!(
                        "The {} object {} needs two connections to `x`.",
                        object.kind, object.name
                    )));
                }
                form.add(false, self.named(object, object.one("y")?)?);
                let extreme = if terms.iter().all(|term| matches!(term, Node::Num(_))) {
                    Node::Num(Node::Extreme(largest, terms).eval(&[]))
                } else {
                    Node::Extreme(largest, terms)
                };
                form.add(true, extreme);
            }
            "pwl" => {
                let path = m.path.join(format!("{}.txt", object.name));
                let text = std::fs::read_to_string(&path).map_err(|err| {
                    GekkoError::Io(std::io::Error::new(err.kind(), format!("{}: {err}", path.display())))
                })?;
                let mut points: Vec<(f64, f64)> = Vec::new();
                for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                    let mut cells = line.split(',').map(|cell| cell.trim().parse::<f64>());
                    match (cells.next(), cells.next()) {
                        (Some(Ok(x)), Some(Ok(y))) => points.push((x, y)),
                        _ => {
                            return Err(GekkoError::Parse(format!(
                                "{}: expected two numbers in line `{line}`",
                                path.display()
                            )));
                        }
                    }
                }
                if points.len() < 3 {
                    return Err(GekkoError::Model("The pwl function requires at least 3 data points".to_string()));
                }
                let x = self.named(object, object.one("x")?)?;
                form.add(false, self.named(object, object.one("y")?)?);
                // the line through two points, used past the ends too
                let segment = |i: usize| -> Node {
                    let ((x1, y1), (x2, y2)) = (points[i], points[i + 1]);
                    let slope = (y2 - y1) / (x2 - x1);
                    let offset = Node::sum(vec![(false, x.clone()), (true, Node::Num(x1))]);
                    Node::sum(vec![(false, Node::bin(Bin::Mul, Node::Num(slope), offset)), (false, Node::Num(y1))])
                };
                // if x <= x[1] then line 0 else if x <= x[2] then line 1 ...
                let last = points.len() - 2;
                let mut value = segment(last);
                for i in (0..last).rev() {
                    value = Node::If(
                        Cmp::Le,
                        Box::new(x.clone()),
                        Box::new(Node::Num(points[i + 1].0)),
                        Box::new(segment(i)),
                        Box::new(value),
                    );
                }
                let value = match x {
                    Node::Num(_) => Node::Num(value.eval(&[])),
                    _ => value,
                };
                form.add(true, value);
            }
            kind => {
                return Err(GekkoError::Model(format!(
                    "The {kind} object could not be converted to NL equivalent. It may not implemented within the module or entirely incompatible with the NL format."
                )));
            }
        }
        self.push_row(form, RowKind::Equal);
        Ok(())
    }

    fn convert(&mut self, m: &Gekko) -> Result<()> {
        *self = NlConverter::new();
        convert_model(self, m)?;
        self.add_links()?;
        self.finish();
        Ok(())
    }

    fn set_solver(&mut self, m: &Gekko) -> Result<()> {
        self.solver = extension_solver(m)?;
        Ok(())
    }

    fn set_options(&mut self, m: &Gekko) -> Result<()> {
        self.solver_options = option_pairs(m);
        Ok(())
    }

    fn solve(&mut self, m: &mut Gekko, disp: bool) -> Result<()> {
        let stub = m.name.clone();
        self.write_files(&m.path.join(format!("{stub}.nl")), &stub)?;
        let solution = m.path.join(format!("{stub}.sol"));
        // an earlier solution must not be read as the answer of this solve
        let _ = std::fs::remove_file(&solution);
        let mut args = vec![stub.clone(), "-AMPL".to_string()];
        args.extend(self.solver_options.iter().cloned());
        let start = Instant::now();
        let finished = run_program(m, "Solver", &self.solver, &args, disp)?;
        m.options.solvetime = start.elapsed().as_secs_f64();
        std::fs::write(m.path.join("output.txt"), &finished.output)?;
        m.output = finished.output;
        let Ok(text) = std::fs::read_to_string(&solution) else {
            let code = finished.code.map(|code| format!(" (exit code {code})")).unwrap_or_default();
            let status = format!(
                "Solver `{}` did not write the solution file {stub}.sol{code}\n{}",
                self.solver,
                tail(&m.output, 20)
            );
            return handle_status(m, StatusClass::Error, status.trim_end(), disp);
        };
        let sol = read_sol(&text)?;
        let result = solve_result_name(sol.solve_result_num);
        let mut status = format!("{result} - Solver exit code: {}", sol.solve_result_num);
        if !sol.message.is_empty() {
            status.push('\n');
            status.push_str(&sol.message);
        }
        m.options.appinfo = sol.solve_result_num;
        handle_status(m, StatusClass::of_solve_result(result), &status, disp)?;
        if sol.primal.len() != self.columns.len() {
            m.options.solvestatus = 0;
            m.options.appstatus = 0;
            return Err(GekkoError::Parse(format!(
                "The solution file {stub}.sol has {} values for {} variables.",
                sol.primal.len(),
                self.columns.len()
            )));
        }
        self.take_solution(&sol.primal);
        Ok(())
    }

    fn parameter_value(&self, name: &str) -> Option<f64> {
        match self.items.get(name) {
            Some(Item::Number(value)) => Some(*value),
            _ => self.solution.get(name).copied(),
        }
    }

    fn variable_value(&self, name: &str) -> Option<f64> {
        self.solution.get(name).copied()
    }

    fn objective_values(&self) -> Vec<f64> {
        vec![self.objective_value]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_short() {
        assert_eq!(number(25.0), "25");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(2.5), "2.5");
        assert_eq!(number(1e-6), "1e-06");
        assert_eq!(number(1e20), "1e+20");
        assert_eq!(number(-3.0), "-3");
    }

    #[test]
    fn sums_fold_numbers_and_keep_signs() {
        let x = || Node::Var(0);
        let y = || Node::Var(1);
        assert_eq!(Node::sum(vec![]), Node::Num(0.0));
        assert_eq!(Node::sum(vec![(false, Node::Num(2.0)), (true, Node::Num(0.5))]), Node::Num(1.5));
        assert_eq!(Node::sum(vec![(true, x())]), Node::Neg(Box::new(x())));
        assert_eq!(Node::sum(vec![(false, x()), (true, y())]), Node::Bin(Bin::Sub, Box::new(x()), Box::new(y())));
        assert_eq!(
            Node::sum(vec![(false, x()), (false, Node::Num(1.0)), (true, Node::Num(3.0))]),
            Node::Bin(Bin::Sub, Box::new(x()), Box::new(Node::Num(2.0)))
        );
        assert_eq!(
            Node::sum(vec![(true, x()), (false, y())]),
            Node::Sum(vec![Node::Neg(Box::new(x())), y()])
        );
    }

    #[test]
    fn a_form_splits_linear_and_nonlinear_terms() {
        let mut form = Form::default();
        // 2*(x - 3) - x*y + y/4
        form.add(
            false,
            Node::bin(Bin::Mul, Node::Num(2.0), Node::sum(vec![(false, Node::Var(0)), (true, Node::Num(3.0))])),
        );
        form.add(true, Node::bin(Bin::Mul, Node::Var(0), Node::Var(1)));
        form.add(false, Node::bin(Bin::Div, Node::Var(1), Node::Num(4.0)));
        assert_eq!(form.constant, -6.0);
        assert_eq!(form.linear.get(&0), Some(&2.0));
        assert_eq!(form.linear.get(&1), Some(&0.25));
        assert_eq!(form.nonlinear.len(), 1);
        assert!(form.nonlinear[0].0);
        assert_eq!(form.eval(&[5.0, 2.0]), 2.0 * 2.0 - 10.0 + 0.5);
        assert_eq!(form.entries().into_iter().collect::<Vec<_>>(), vec![(0, 2.0), (1, 0.25)]);
    }

    #[test]
    fn functions_of_numbers_are_calculated() {
        assert_eq!(Node::fun(Fun::Sqrt, Node::Num(4.0)), Node::Num(2.0));
        // not a number: left for the solver to report
        assert!(matches!(Node::fun(Fun::Log, Node::Num(-1.0)), Node::Fun(Fun::Log, _)));
        assert!(matches!(Node::bin(Bin::Div, Node::Num(1.0), Node::Num(0.0)), Node::Bin(Bin::Div, _, _)));
    }
}
