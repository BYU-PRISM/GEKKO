//! The AMPL converter (`gk_solver_extension_amplpy.py` in Python).
//!
//! The model is written as AMPL statements with the text that Python's
//! `AMPLConverter` writes. Expressions are written from their trees with
//! the parentheses of the model file; the steps Python then makes on the
//! text of an equation are made here too: signs that meet are joined
//! (`x+-2` becomes `x-2`), `<` and `>` become `<=` and `>=`, and the
//! sigmoid function is written as `(1/(1+exp(-x)))`.
//!
//! Python hands the statements to the `amplpy` library. Here the `ampl`
//! program is run on them: see [`AmplConverter`].

use std::collections::HashMap;
use std::time::Instant;

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Op, Piece, RelOp, Relation};
use crate::model::Gekko;

use super::{
    base_can_convert, convert_model, extension_solver, handle_status, run_program, tail, Constraint, Converter,
    ItemData, Objective, PrebuiltObject, StatusClass,
};

/// Stand for `sigmd(` and its closing parenthesis while Python's steps on
/// the text of an equation are made.
const SIGMOID_OPEN: &str = "\u{1}";
const SIGMOID_CLOSE: &str = "\u{2}";

const TIME_SET: &str = "Differential equations are not supported by AMPL, so the model could not be converted. Make sure `m.time` is not defined when using the AMPLPY solver extension.";
const DIFFERENTIAL: &str =
    "Differential equations are not supported by AMPL, so the model could not be converted.";
const NOT_CONVERTED: &str = "Couldn't convert the GEKKO model into an equivalent AMPLPY model. One of the functions in the GEKKO model may not be convertible to AMPL, or the conversion was done incorrectly. ";

enum Work<'a> {
    Expr(&'a Expr),
    Lit(&'static str),
}

/// Append the text of an expression as the model file has it, with marks
/// in place of `sigmd(` and its closing parenthesis. `refused` is set for
/// a function that AMPL does not have.
fn render(m: &Gekko, expr: &Expr, out: &mut String, refused: &mut bool) {
    let mut stack = vec![Work::Expr(expr)];
    while let Some(work) = stack.pop() {
        let expr = match work {
            Work::Lit(text) => {
                out.push_str(text);
                continue;
            }
            Work::Expr(expr) => expr,
        };
        let (a, b) = expr.args();
        match (expr.op(), a, b) {
            (Op::Num(n), _, _) => out.push_str(&n.py()),
            (Op::Sym(s), _, _) => out.push_str(m.name_of(*s)),
            (Op::Dt(s), _, _) => {
                out.push('$');
                out.push_str(m.name_of(*s));
            }
            (Op::Text(text), _, _) => out.push_str(text),
            (Op::Add, Some(a), Some(b)) | (Op::Sub, Some(a), Some(b)) => {
                let sign = if matches!(expr.op(), Op::Add) { "+" } else { "-" };
                stack.push(Work::Lit(")"));
                stack.push(Work::Expr(b));
                stack.push(Work::Lit(sign));
                stack.push(Work::Expr(a));
                stack.push(Work::Lit("("));
            }
            (Op::Mul, Some(a), Some(b)) | (Op::Pow, Some(a), Some(b)) => {
                let sign = if matches!(expr.op(), Op::Mul) { ")*(" } else { ")^(" };
                stack.push(Work::Lit("))"));
                stack.push(Work::Expr(b));
                stack.push(Work::Lit(sign));
                stack.push(Work::Expr(a));
                stack.push(Work::Lit("(("));
            }
            (Op::Div, Some(a), Some(b)) => {
                // number/x is written (2/x) and x/y is written ((x)/(y))
                let number = matches!(a.op(), Op::Num(_));
                stack.push(Work::Lit(if number { ")" } else { "))" }));
                stack.push(Work::Expr(b));
                stack.push(Work::Lit(if number { "/" } else { ")/(" }));
                stack.push(Work::Expr(a));
                stack.push(Work::Lit(if number { "(" } else { "((" }));
            }
            (Op::Neg, Some(a), _) => {
                stack.push(Work::Lit(")"));
                stack.push(Work::Expr(a));
                stack.push(Work::Lit("(-"));
            }
            (Op::Call(name), Some(a), _) => {
                if *name == "sigmd" {
                    stack.push(Work::Lit(SIGMOID_CLOSE));
                    stack.push(Work::Expr(a));
                    stack.push(Work::Lit(SIGMOID_OPEN));
                } else {
                    if matches!(*name, "erf" | "erfc") {
                        *refused = true;
                    }
                    stack.push(Work::Lit(")"));
                    stack.push(Work::Expr(a));
                    stack.push(Work::Lit("("));
                    stack.push(Work::Lit(name));
                }
            }
            (Op::Template(pieces), Some(a), _) => {
                for piece in pieces.iter().rev() {
                    match piece {
                        Piece::Lit(text) => stack.push(Work::Lit(text)),
                        Piece::Arg => stack.push(Work::Expr(a)),
                    }
                }
            }
            // an operator without its operands is not built by this crate
            _ => {}
        }
    }
}

fn op_text(op: RelOp) -> &'static str {
    match op {
        RelOp::Eq => "=",
        RelOp::Le => "<=",
        RelOp::Ge => ">=",
        RelOp::Lt => "<",
        RelOp::Gt => ">",
    }
}

fn mirrored(op: RelOp) -> RelOp {
    match op {
        RelOp::Eq => RelOp::Eq,
        RelOp::Le => RelOp::Ge,
        RelOp::Ge => RelOp::Le,
        RelOp::Lt => RelOp::Gt,
        RelOp::Gt => RelOp::Lt,
    }
}

/// The text of a relation with the sides in the order of the model file:
/// Python writes `expression == variable` as `variable=expression`.
fn render_relation(m: &Gekko, relation: &Relation, refused: &mut bool) -> String {
    let (lhs, rhs) = relation.sides();
    let as_given = format!("{}{}{}", m.text(lhs), op_text(relation.op()), m.text(rhs));
    let (first, op, second) = if as_given == m.relation_text(relation) {
        (lhs, relation.op(), rhs)
    } else {
        (rhs, mirrored(relation.op()), lhs)
    };
    let mut out = String::new();
    render(m, first, &mut out, refused);
    out.push_str(op_text(op));
    render(m, second, &mut out, refused);
    out
}

/// Python's replacement of `sigmd(x)` in the text of an equation, for
/// text that did not come from an expression tree.
fn expand_sigmoid_text(equation: String) -> Result<String> {
    let bad = || GekkoError::Model(format!("{NOT_CONVERTED}\nThe sigmoid function could not be read in \"{equation}\""));
    let mut text: Vec<char> = equation.chars().collect();
    let pattern: Vec<char> = "sigmd".chars().collect();
    let find = |text: &[char], pattern: &[char]| text.windows(pattern.len()).position(|w| w == pattern);
    let mut rounds = 0;
    while let Some(start) = find(&text, &pattern) {
        rounds += 1;
        if rounds > 10_000 {
            return Err(bad());
        }
        let mut at = start + 6;
        let first = *text.get(at).ok_or_else(bad)?;
        let mut open = 1 + usize::from(first == '(');
        let mut argument: Vec<char> = Vec::new();
        while open > 0 {
            argument.push(*text.get(at).ok_or_else(bad)?);
            at += 1;
            match text.get(at).ok_or_else(bad)? {
                '(' => open += 1,
                ')' => open -= 1,
                _ => {}
            }
        }
        let call: Vec<char> = text[start..=at].to_vec();
        let mut replacement: Vec<char> = "(1/(1+exp(-".chars().collect();
        replacement.extend(argument);
        replacement.extend(")))".chars());
        // every occurrence, as str.replace does
        let mut next: Vec<char> = Vec::with_capacity(text.len() + replacement.len());
        let mut i = 0;
        while i < text.len() {
            if text[i..].starts_with(&call) {
                next.extend(&replacement);
                i += call.len();
            } else {
                next.push(text[i]);
                i += 1;
            }
        }
        text = next;
    }
    Ok(text.into_iter().collect())
}

/// Write the sigmoid function in place of its marks, and in any text that
/// was not written from a tree.
fn expand_sigmoid(text: &str) -> Result<String> {
    let text = text.replace(SIGMOID_OPEN, "(1/(1+exp(-").replace(SIGMOID_CLOSE, ")))");
    if text.contains("sigmd") {
        expand_sigmoid_text(text)
    } else {
        Ok(text)
    }
}

/// The steps of Python's `convert_equation` on the text of an equation.
fn convert_equation(equation: &str) -> Result<String> {
    // signs that meet, such as x+-2 from adding a negative number
    let equation = equation.replace("++", "+").replace("--", "+").replace("+-", "-").replace("-+", "-");
    if equation.contains('$') {
        return Err(GekkoError::Model(DIFFERENTIAL.to_string()));
    }
    // some solvers do not take a strict inequality
    let mut out = String::with_capacity(equation.len() + 2);
    let mut chars = equation.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if (c == '>' || c == '<') && chars.peek() != Some(&'=') {
            out.push('=');
        }
    }
    expand_sigmoid(&out)
}

/// Converter of a model to AMPL statements (`AMPLConverter` in Python).
///
/// To solve, the statements are written to `<name>.mod` in the model's
/// folder with a script `<name>.run` that selects the solver, gives it
/// the options of `m.solver_options`, solves, and prints every value to
/// `<name>.ampl.out`. The `ampl` program is run on the script and its
/// output is kept in `output.txt`, as Python keeps the solver's output.
#[derive(Clone, Debug, Default)]
pub struct AmplConverter {
    statements: Vec<String>,
    /// Statements that AMPL is known to refuse, as positions from 0.
    refused: Vec<usize>,
    equations_num: usize,
    names: Vec<String>,
    objectives: Vec<String>,
    solver: String,
    solver_options: String,
    values: HashMap<String, f64>,
}

impl AmplConverter {
    /// A converter with no statements.
    pub fn new() -> AmplConverter {
        AmplConverter::default()
    }

    /// The statements so far, one per line of the model file.
    pub fn statements(&self) -> &[String] {
        &self.statements
    }

    /// The statements, giving up the converter.
    pub fn into_statements(self) -> Vec<String> {
        self.statements
    }

    /// The text of the model file: every statement on its own line.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for statement in &self.statements {
            text.push_str(statement);
            text.push('\n');
        }
        text
    }

    /// The error Python gives when AMPL refuses a statement, for the first
    /// statement that AMPL is known to refuse: one with an array as a
    /// value, or with the functions `erf` or `erfc`.
    pub fn check(&self) -> Result<()> {
        match self.refused.first() {
            Some(line) => Err(GekkoError::Model(format!(
                "{NOT_CONVERTED}\nLine {}: \"{}\"",
                line + 1,
                self.statements[*line]
            ))),
            None => Ok(()),
        }
    }

    fn declare(&mut self, keyword: &str, data: &ItemData, integer: bool) {
        let mut text = format!("{keyword} {}", data.name);
        if integer {
            text.push_str(" integer");
        }
        if let Some(lower) = data.lower {
            text.push_str(&format!(" >= {}", lower.py()));
        }
        if let Some(upper) = data.upper {
            text.push_str(&format!(" <= {}", upper.py()));
        }
        text.push_str(&format!(" := {}", data.value_text));
        text.push(';');
        if data.values.len() != 1 {
            self.refused.push(self.statements.len());
        }
        self.names.push(data.name.clone());
        self.statements.push(text);
    }

    fn push_constraint(&mut self, constraint: &str, refused: bool) {
        self.equations_num += 1;
        if refused {
            self.refused.push(self.statements.len());
        }
        self.statements.push(format!("subject to constraint{}: {constraint};", self.equations_num));
    }

    /// The numbers of a piecewise linear object, as written in its file.
    fn pwl_points(m: &Gekko, name: &str) -> Result<(Vec<String>, Vec<String>)> {
        let path = m.path.join(format!("{name}.txt"));
        let text = std::fs::read_to_string(&path).map_err(|err| {
            GekkoError::Io(std::io::Error::new(err.kind(), format!("{}: {err}", path.display())))
        })?;
        let mut x_values = Vec::new();
        let mut y_values = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut cells = line.split(',');
            match (cells.next(), cells.next()) {
                (Some(x), Some(y)) => {
                    x_values.push(x.to_string());
                    y_values.push(y.to_string());
                }
                _ => {
                    return Err(GekkoError::Parse(format!("{}: expected `x,y` in line `{line}`", path.display())));
                }
            }
        }
        Ok((x_values, y_values))
    }

    fn run_script(&self, m: &Gekko) -> String {
        let name = &m.name;
        let out = format!("{name}.ampl.out");
        let mut script = format!("model '{name}.mod';\n");
        script.push_str(&format!("option solver '{}';\n", self.solver));
        let program = std::path::Path::new(&self.solver)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(&self.solver)
            .to_string();
        script.push_str(&format!("option {program}_options '{}';\n", self.solver_options));
        script.push_str("solve;\n");
        script.push_str(&format!("printf \"solve_result %s\\n\", solve_result > '{out}';\n"));
        script.push_str(&format!("printf \"solve_result_num %d\\n\", solve_result_num > '{out}';\n"));
        for item in self.names.iter().chain(&self.objectives) {
            script.push_str(&format!("printf \"{item} %.17g\\n\", {item} > '{out}';\n"));
        }
        script.push_str(&format!("close '{out}';\n"));
        script
    }
}

impl Converter for AmplConverter {
    fn can_convert(&mut self, m: &Gekko) -> Result<()> {
        base_can_convert(m)?;
        // AMPL has no differential equations: the time must not be set
        if m.time.is_some() {
            return Err(GekkoError::Model(TIME_SET.to_string()));
        }
        Ok(())
    }

    fn add_constant(&mut self, m: &Gekko, data: &ItemData) -> Result<()> {
        self.add_parameter(m, data)
    }

    fn add_parameter(&mut self, _m: &Gekko, data: &ItemData) -> Result<()> {
        self.declare("param", data, false);
        Ok(())
    }

    fn add_variable(&mut self, _m: &Gekko, data: &ItemData) -> Result<()> {
        self.declare("var", data, data.integer);
        Ok(())
    }

    fn add_intermediate(&mut self, m: &Gekko, data: &ItemData) -> Result<()> {
        self.add_variable(m, data)
    }

    fn add_constraint(&mut self, m: &Gekko, constraint: Constraint<'_>) -> Result<()> {
        let mut refused = false;
        let text = match constraint {
            Constraint::Intermediate { name, expr, .. } => {
                let mut text = format!("{name}=");
                render(m, expr, &mut text, &mut refused);
                text
            }
            Constraint::Relation(relation) => render_relation(m, relation, &mut refused),
            Constraint::Text(text) => text.to_string(),
        };
        let text = convert_equation(&text)?;
        self.push_constraint(&text, refused);
        Ok(())
    }

    fn add_objective(&mut self, m: &Gekko, objective: Objective<'_>) -> Result<()> {
        self.equations_num += 1;
        let kind = if objective.maximize { "maximize" } else { "minimize" };
        let name = format!("objective{}", self.equations_num);
        let mut refused = false;
        // Python writes the text of an objective as the model file has it,
        // without the steps it makes on an equation
        let value = match objective.expr {
            Some(expr) => {
                let mut text = String::new();
                render(m, expr, &mut text, &mut refused);
                text
            }
            None => objective.text.split_once(' ').map(|(_, rest)| rest).unwrap_or(objective.text).to_string(),
        };
        if value.contains('$') {
            return Err(GekkoError::Model(DIFFERENTIAL.to_string()));
        }
        let value = expand_sigmoid(&value)?;
        if refused {
            self.refused.push(self.statements.len());
        }
        self.statements.push(format!("{kind} {name}:{value};"));
        self.objectives.push(name);
        Ok(())
    }

    fn add_prebuilt_object(&mut self, m: &Gekko, object: &PrebuiltObject) -> Result<()> {
        match object.kind.as_str() {
            "sum" => {
                let mut equation = format!("{} = 0", object.one("y")?);
                for variable in object.many("x")? {
                    equation.push_str(&format!(" + {variable}"));
                }
                self.push_constraint(&equation, false);
            }
            "abs" => {
                let equation = format!("{} = abs({})", object.one("y")?, object.one("x")?);
                self.push_constraint(&equation, false);
            }
            "sign" => {
                let equation = format!("{} = if {}>=0 then 1 else -1", object.one("y")?, object.one("x")?);
                self.push_constraint(&equation, false);
            }
            "max" | "min" => {
                let x = object.many("x")?;
                if x.len() < 2 {
                    return Err(GekkoError::Model(format!(
                        "The {} object {} needs two connections to `x`.",
                        object.kind, object.name
                    )));
                }
                let equation = format!("{} = {}({}, {})", object.one("y")?, object.kind, x[0], x[1]);
                self.push_constraint(&equation, false);
            }
            "pwl" => {
                let (x_values, y_values) = AmplConverter::pwl_points(m, &object.name)?;
                let count = x_values.len();
                if count < 3 {
                    return Err(GekkoError::Model("The pwl function requires at least 3 data points".to_string()));
                }
                let x = object.one("x")?;
                let y = object.one("y")?;
                let mut equations: Vec<String> = Vec::new();
                // one piece below the data, one for each interval, one above
                for i in 0..=count {
                    let point = match i {
                        0 => 0,
                        i if i == count => count - 2,
                        i => i - 1,
                    };
                    let (x1, y1) = (&x_values[point], &y_values[point]);
                    let (x2, y2) = (&x_values[point + 1], &y_values[point + 1]);
                    let segment = format!("((({y2} - {y1}) / ({x2} - {x1})) * ({x} - {x1}) + {y1})");
                    let condition = if i == 0 {
                        format!("if ({x} <= {x1}) then 1 else 0")
                    } else if i == count {
                        format!("if ({x} > {x2}) and ({x} != {x2}) then 1 else 0")
                    } else {
                        format!("if ({x} > {x1}) and ({x} <= {x2}) and ({x} != {x1}) then 1 else 0")
                    };
                    equations.push(format!("({segment}) * ({condition})"));
                }
                self.push_constraint(&format!("{y} = {}", equations.join(" + ")), false);
            }
            kind => {
                return Err(GekkoError::Model(format!(
                    "The {kind} object could not be converted to AMPL equivalent. It may not implemented within the module or entirely incompatible with AMPL."
                )));
            }
        }
        Ok(())
    }

    fn convert(&mut self, m: &Gekko) -> Result<()> {
        convert_model(self, m)?;
        // Python gives every statement to AMPL, which refuses some
        self.check()
    }

    fn set_solver(&mut self, m: &Gekko) -> Result<()> {
        self.solver = extension_solver(m)?;
        Ok(())
    }

    fn set_options(&mut self, m: &Gekko) -> Result<()> {
        self.solver_options = super::option_pairs(m).iter().map(|pair| format!("{pair} ")).collect();
        Ok(())
    }

    fn solve(&mut self, m: &mut Gekko, disp: bool) -> Result<()> {
        let results = m.path.join(format!("{}.ampl.out", m.name));
        let _ = std::fs::remove_file(&results);
        std::fs::write(m.path.join(format!("{}.mod", m.name)), self.text())?;
        let script = format!("{}.run", m.name);
        std::fs::write(m.path.join(&script), self.run_script(m))?;
        let ampl = m.extension.ampl.clone().unwrap_or_else(|| "ampl".to_string());
        let start = Instant::now();
        let finished = run_program(m, "AMPL program", &ampl, &[script], disp)?;
        m.options.solvetime = start.elapsed().as_secs_f64();
        std::fs::write(m.path.join("output.txt"), &finished.output)?;
        m.output = finished.output;
        let Ok(text) = std::fs::read_to_string(&results) else {
            // AMPL stopped before the values were printed
            return Err(GekkoError::Model(format!("{NOT_CONVERTED}\n{}", tail(&m.output, 20))));
        };
        let mut status = String::new();
        let mut status_num: i64 = 0;
        self.values.clear();
        for line in text.lines() {
            let Some((name, value)) = line.trim().split_once(' ') else { continue };
            match name {
                "solve_result" => status = value.trim().to_string(),
                "solve_result_num" => status_num = value.trim().parse::<f64>().unwrap_or(0.0) as i64,
                _ => {
                    if let Ok(number) = value.trim().parse::<f64>() {
                        self.values.insert(name.to_string(), number);
                    }
                }
            }
        }
        m.options.appinfo = status_num;
        handle_status(
            m,
            StatusClass::of_solve_result(&status),
            &format!("{status} - Solver exit code: {status_num}"),
            disp,
        )
    }

    fn parameter_value(&self, name: &str) -> Option<f64> {
        self.values.get(name).copied()
    }

    fn variable_value(&self, name: &str) -> Option<f64> {
        self.values.get(name).copied()
    }

    fn objective_values(&self) -> Vec<f64> {
        self.objectives.iter().filter_map(|name| self.values.get(name).copied()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equation_text_is_converted_as_python_converts_it() {
        assert_eq!(convert_equation("(x+-2)--3=y").unwrap(), "(x-2)+3=y");
        assert_eq!(convert_equation("x<y").unwrap(), "x<=y");
        assert_eq!(convert_equation("x>y").unwrap(), "x>=y");
        assert_eq!(convert_equation("x<=y").unwrap(), "x<=y");
        assert_eq!(convert_equation("x>=y").unwrap(), "x>=y");
        assert_eq!(convert_equation("sigmd(x)=1").unwrap(), "(1/(1+exp(-x)))=1");
        assert_eq!(
            convert_equation("sigmd((x+y))+sigmd(sigmd(x))=sigmd((x+y))").unwrap(),
            "(1/(1+exp(-(x+y))))+(1/(1+exp(-(1/(1+exp(-x))))))=(1/(1+exp(-(x+y))))"
        );
        assert_eq!(convert_equation("$x=1").unwrap_err().to_string(), DIFFERENTIAL);
        assert!(convert_equation("sigmd(x=1").is_err());
    }

    #[test]
    fn marks_are_replaced_after_the_signs_are_joined() {
        // Python joins the signs before it writes the sigmoid function
        let text = format!("{SIGMOID_OPEN}-2{SIGMOID_CLOSE}+-x=0");
        assert_eq!(convert_equation(&text).unwrap(), "(1/(1+exp(--2)))-x=0");
    }
}
