//! Expressions and relations.
//!
//! An expression is a tree. It is turned into APMonitor text by the model
//! that owns its variables, with the same parentheses that Python GEKKO
//! writes, so that a model gives the same `.apm` file from either language.

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, Div, Mul, Neg, Sub};
use std::sync::Arc;

use crate::num::Num;

/// Kind of named item an expression can refer to.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymKind {
    Const,
    Param,
    Var,
    Inter,
}

/// Reference to a named item of one model.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sym {
    pub(crate) model: u32,
    pub(crate) kind: SymKind,
    pub(crate) index: u32,
}

/// One part of a function written as text around its argument.
pub(crate) enum Piece {
    Lit(&'static str),
    Arg,
}

pub(crate) enum Op {
    Num(Num),
    Sym(Sym),
    /// Time derivative of a variable, written `$name`.
    Dt(Sym),
    /// Text written as given.
    Text(Box<str>),
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Neg,
    /// `name(argument)`
    Call(&'static str),
    /// A function written from pieces, the argument possibly more than once.
    Template(&'static [Piece]),
}

pub(crate) struct Node {
    pub(crate) op: Op,
    pub(crate) a: Option<Expr>,
    pub(crate) b: Option<Expr>,
}

impl Drop for Node {
    // A long sum is a deep tree. Children are released in a loop so that
    // dropping it does not use one stack frame per term.
    fn drop(&mut self) {
        if self.a.is_none() && self.b.is_none() {
            return;
        }
        let mut stack: Vec<Expr> = Vec::new();
        stack.extend(self.a.take());
        stack.extend(self.b.take());
        while let Some(expr) = stack.pop() {
            if let Ok(mut node) = Arc::try_unwrap(expr.0) {
                stack.extend(node.a.take());
                stack.extend(node.b.take());
            }
        }
    }
}

/// An expression of numbers, constants, parameters, variables and
/// intermediates.
///
/// Expressions are built with `+ - * /`, with [`Operand::pow`] and with the
/// functions of [`Operand`]. Cloning is cheap: the tree is shared.
#[derive(Clone)]
pub struct Expr(pub(crate) Arc<Node>);

/// Python class of the object an expression stands for. Python gives the
/// right operand of a comparison priority when its class derives from the
/// class of the left operand, which changes the side each one is written on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PyClass {
    Number,
    Base,
    Param,
    Fv,
    Mv,
    Var,
    Sv,
    Cv,
    Inter,
    Deriv,
}

impl PyClass {
    fn derives_from(self, parent: PyClass) -> bool {
        use PyClass::*;
        match (self, parent) {
            (Number, _) | (_, Number) => false,
            (Base, _) => false,
            (_, Base) => true,
            (Fv, Param) | (Mv, Param) | (Mv, Fv) => true,
            (Sv, Var) | (Cv, Var) | (Cv, Sv) => true,
            _ => false,
        }
    }
}

/// Gives the names of a model's items while an expression is written.
pub(crate) trait Names {
    fn name(&self, sym: Sym) -> &str;
    fn class(&self, sym: Sym) -> PyClass;
}

enum Work<'a> {
    Expr(&'a Expr),
    Lit(&'static str),
}

impl Expr {
    pub(crate) fn leaf(op: Op) -> Expr {
        Expr(Arc::new(Node { op, a: None, b: None }))
    }

    pub(crate) fn unary(op: Op, a: Expr) -> Expr {
        Expr(Arc::new(Node { op, a: Some(a), b: None }))
    }

    pub(crate) fn binary(op: Op, a: Expr, b: Expr) -> Expr {
        // Two numbers are calculated, as Python calculates them before
        // GEKKO sees an expression.
        if let (Op::Num(x), Op::Num(y)) = (&a.0.op, &b.0.op) {
            if let Some(n) = fold(&op, *x, *y) {
                return Expr::from(n);
            }
        }
        Expr(Arc::new(Node { op, a: Some(a), b: Some(b) }))
    }

    /// The negative: of a number the number, of anything else `(-x)`.
    pub(crate) fn negative(a: Expr) -> Expr {
        match a.0.op {
            Op::Num(Num::Int(i)) if i != i64::MIN => Expr::from(Num::Int(-i)),
            Op::Num(Num::Float(f)) => Expr::from(Num::Float(-f)),
            _ => Expr::unary(Op::Neg, a),
        }
    }

    pub(crate) fn sym(sym: Sym) -> Expr {
        Expr::leaf(Op::Sym(sym))
    }

    pub(crate) fn dt(sym: Sym) -> Expr {
        Expr::leaf(Op::Dt(sym))
    }

    /// Text written into the model as given. For names that APMonitor
    /// defines and this crate does not, such as the variables of an object.
    pub fn text(text: impl Into<String>) -> Expr {
        Expr::leaf(Op::Text(text.into().into_boxed_str()))
    }

    pub(crate) fn op(&self) -> &Op {
        &self.0.op
    }

    pub(crate) fn args(&self) -> (Option<&Expr>, Option<&Expr>) {
        (self.0.a.as_ref(), self.0.b.as_ref())
    }

    /// The number, for an expression that is only a number.
    pub fn as_number(&self) -> Option<Num> {
        match self.0.op {
            Op::Num(n) => Some(n),
            _ => None,
        }
    }

    pub(crate) fn as_sym(&self) -> Option<Sym> {
        match self.0.op {
            Op::Sym(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn class(&self, names: &dyn Names) -> PyClass {
        match &self.0.op {
            Op::Num(_) => PyClass::Number,
            Op::Sym(s) => names.class(*s),
            Op::Dt(_) => PyClass::Deriv,
            _ => PyClass::Base,
        }
    }

    /// Append the APMonitor text of the expression to `out`.
    pub(crate) fn render(&self, names: &dyn Names, out: &mut String) {
        let mut stack = vec![Work::Expr(self)];
        while let Some(work) = stack.pop() {
            let expr = match work {
                Work::Lit(text) => {
                    out.push_str(text);
                    continue;
                }
                Work::Expr(expr) => expr,
            };
            let node = &*expr.0;
            let a = node.a.as_ref();
            let b = node.b.as_ref();
            match &node.op {
                Op::Num(n) => out.push_str(&n.py()),
                Op::Sym(s) => out.push_str(names.name(*s)),
                Op::Dt(s) => {
                    out.push('$');
                    out.push_str(names.name(*s));
                }
                Op::Text(text) => out.push_str(text),
                Op::Add | Op::Sub => {
                    let sign = if matches!(node.op, Op::Add) { "+" } else { "-" };
                    stack.push(Work::Lit(")"));
                    stack.push(Work::Expr(b.expect("right operand")));
                    stack.push(Work::Lit(sign));
                    stack.push(Work::Expr(a.expect("left operand")));
                    stack.push(Work::Lit("("));
                }
                Op::Mul | Op::Pow => {
                    let sign = if matches!(node.op, Op::Mul) { ")*(" } else { ")^(" };
                    stack.push(Work::Lit("))"));
                    stack.push(Work::Expr(b.expect("right operand")));
                    stack.push(Work::Lit(sign));
                    stack.push(Work::Expr(a.expect("left operand")));
                    stack.push(Work::Lit("(("));
                }
                Op::Div => {
                    let a = a.expect("left operand");
                    let b = b.expect("right operand");
                    // Python writes number/x as (2/x) and x/y as ((x)/(y))
                    if matches!(a.0.op, Op::Num(_)) {
                        stack.push(Work::Lit(")"));
                        stack.push(Work::Expr(b));
                        stack.push(Work::Lit("/"));
                        stack.push(Work::Expr(a));
                        stack.push(Work::Lit("("));
                    } else {
                        stack.push(Work::Lit("))"));
                        stack.push(Work::Expr(b));
                        stack.push(Work::Lit(")/("));
                        stack.push(Work::Expr(a));
                        stack.push(Work::Lit("(("));
                    }
                }
                Op::Neg => {
                    stack.push(Work::Lit(")"));
                    stack.push(Work::Expr(a.expect("operand")));
                    stack.push(Work::Lit("(-"));
                }
                Op::Call(name) => {
                    stack.push(Work::Lit(")"));
                    stack.push(Work::Expr(a.expect("argument")));
                    stack.push(Work::Lit("("));
                    stack.push(Work::Lit(name));
                }
                Op::Template(pieces) => {
                    let a = a.expect("argument");
                    for piece in pieces.iter().rev() {
                        match piece {
                            Piece::Lit(text) => stack.push(Work::Lit(text)),
                            Piece::Arg => stack.push(Work::Expr(a)),
                        }
                    }
                }
            }
        }
    }
}

/// Result of an operation on two numbers with Python's rules, or `None`
/// where Python gives an error or a complex number.
fn fold(op: &Op, x: Num, y: Num) -> Option<Num> {
    let float = |v: f64| if v.is_finite() { Some(Num::Float(v)) } else { None };
    match (op, x, y) {
        (Op::Add, Num::Int(a), Num::Int(b)) => a.checked_add(b).map(Num::Int),
        (Op::Sub, Num::Int(a), Num::Int(b)) => a.checked_sub(b).map(Num::Int),
        (Op::Mul, Num::Int(a), Num::Int(b)) => a.checked_mul(b).map(Num::Int),
        (Op::Pow, Num::Int(a), Num::Int(b)) if b >= 0 => {
            u32::try_from(b).ok().and_then(|e| a.checked_pow(e)).map(Num::Int)
        }
        (Op::Add, a, b) => float(a.as_f64() + b.as_f64()),
        (Op::Sub, a, b) => float(a.as_f64() - b.as_f64()),
        (Op::Mul, a, b) => float(a.as_f64() * b.as_f64()),
        (Op::Div, a, b) if b.as_f64() != 0.0 => float(a.as_f64() / b.as_f64()),
        (Op::Pow, a, b) => float(a.as_f64().powf(b.as_f64())),
        _ => None,
    }
}

struct DebugNames;

impl Names for DebugNames {
    fn name(&self, _sym: Sym) -> &str {
        "?"
    }
    fn class(&self, _sym: Sym) -> PyClass {
        PyClass::Base
    }
}

impl fmt::Debug for Expr {
    /// Shows the structure with `?` for names. Use `Gekko::text` for the
    /// text with names.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        self.render(&DebugNames, &mut out);
        write!(f, "Expr({out})")
    }
}

impl From<Num> for Expr {
    fn from(n: Num) -> Expr {
        Expr::leaf(Op::Num(n))
    }
}

impl From<&Expr> for Expr {
    fn from(e: &Expr) -> Expr {
        e.clone()
    }
}

macro_rules! expr_from_number {
    ($($t:ty),*) => {$(
        impl From<$t> for Expr {
            fn from(v: $t) -> Expr { Expr::leaf(Op::Num(Num::from(v))) }
        }
    )*};
}
expr_from_number!(f64, f32, i8, i16, i32, i64, u8, u16, u32, usize);

/// Comparison of a relation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelOp {
    /// `=`
    Eq,
    /// `<=`
    Le,
    /// `>=`
    Ge,
    /// `<`
    Lt,
    /// `>`
    Gt,
}

impl RelOp {
    fn text(self) -> &'static str {
        match self {
            RelOp::Eq => "=",
            RelOp::Le => "<=",
            RelOp::Ge => ">=",
            RelOp::Lt => "<",
            RelOp::Gt => ">",
        }
    }

    fn mirrored(self) -> RelOp {
        match self {
            RelOp::Eq => RelOp::Eq,
            RelOp::Le => RelOp::Ge,
            RelOp::Ge => RelOp::Le,
            RelOp::Lt => RelOp::Gt,
            RelOp::Gt => RelOp::Lt,
        }
    }
}

/// An equation or inequality between two expressions.
#[derive(Clone, Debug)]
pub struct Relation {
    pub(crate) lhs: Expr,
    pub(crate) op: RelOp,
    pub(crate) rhs: Expr,
}

impl Relation {
    /// Relation `lhs op rhs`.
    pub fn new(lhs: impl Into<Expr>, op: RelOp, rhs: impl Into<Expr>) -> Relation {
        Relation { lhs: lhs.into(), op, rhs: rhs.into() }
    }

    /// The comparison.
    pub fn op(&self) -> RelOp {
        self.op
    }

    /// Left and right side as given.
    pub fn sides(&self) -> (&Expr, &Expr) {
        (&self.lhs, &self.rhs)
    }

    /// Append the APMonitor text to `out`.
    ///
    /// Python writes `expression == variable` as `variable=expression`:
    /// a comparison is handed to the right operand first when its class
    /// derives from the class of the left one, and to the right operand
    /// when the left one is a number. The same sides are written here.
    pub(crate) fn render(&self, names: &dyn Names, out: &mut String) {
        let left = self.lhs.class(names);
        let right = self.rhs.class(names);
        let swap = (left == PyClass::Number && right != PyClass::Number) || right.derives_from(left);
        if swap {
            self.rhs.render(names, out);
            out.push_str(self.op.mirrored().text());
            self.lhs.render(names, out);
        } else {
            self.lhs.render(names, out);
            out.push_str(self.op.text());
            self.rhs.render(names, out);
        }
    }
}

static ASINH: [Piece; 5] = [
    Piece::Lit("log("),
    Piece::Arg,
    Piece::Lit("+sqrt(("),
    Piece::Arg,
    Piece::Lit(")^2+1))"),
];
static ACOSH: [Piece; 5] = [
    Piece::Lit("log("),
    Piece::Arg,
    Piece::Lit("+sqrt(("),
    Piece::Arg,
    Piece::Lit(")^2-1))"),
];
static ATANH: [Piece; 5] = [
    Piece::Lit("(0.5*log((1+"),
    Piece::Arg,
    Piece::Lit(")/(1-"),
    Piece::Arg,
    Piece::Lit(")))"),
];

macro_rules! call_fn {
    ($(#[$doc:meta])* $name:ident, $text:literal) => {
        $(#[$doc])*
        fn $name(self) -> Expr {
            Expr::unary(Op::Call($text), self.into())
        }
    };
}

/// Methods of everything that can be used in an expression: expressions
/// and the handles of constants, parameters, variables and intermediates.
///
/// Rust cannot overload `==`, `<=` and `>=` to return an equation, so
/// relations are methods: `x.eq(y)`, `x.le(y)`, `x.ge(y)`.
pub trait Operand: Into<Expr> + Sized {
    /// `self` to the power `exponent` (`**` in Python).
    fn pow(self, exponent: impl Into<Expr>) -> Expr {
        Expr::binary(Op::Pow, self.into(), exponent.into())
    }

    /// Equation `self = rhs`.
    fn eq(self, rhs: impl Into<Expr>) -> Relation {
        Relation::new(self, RelOp::Eq, rhs)
    }

    /// Inequality `self <= rhs`.
    fn le(self, rhs: impl Into<Expr>) -> Relation {
        Relation::new(self, RelOp::Le, rhs)
    }

    /// Inequality `self >= rhs`.
    fn ge(self, rhs: impl Into<Expr>) -> Relation {
        Relation::new(self, RelOp::Ge, rhs)
    }

    /// Inequality `self < rhs`.
    fn lt(self, rhs: impl Into<Expr>) -> Relation {
        Relation::new(self, RelOp::Lt, rhs)
    }

    /// Inequality `self > rhs`.
    fn gt(self, rhs: impl Into<Expr>) -> Relation {
        Relation::new(self, RelOp::Gt, rhs)
    }

    call_fn!(
        /// Absolute value. Not continuously differentiable: see `Gekko::abs2` and `Gekko::abs3`.
        abs, "abs");
    call_fn!(
        /// Sine.
        sin, "sin");
    call_fn!(
        /// Cosine.
        cos, "cos");
    call_fn!(
        /// Tangent.
        tan, "tan");
    call_fn!(
        /// Inverse sine.
        asin, "asin");
    call_fn!(
        /// Inverse cosine.
        acos, "acos");
    call_fn!(
        /// Inverse tangent.
        atan, "atan");
    call_fn!(
        /// Hyperbolic sine.
        sinh, "sinh");
    call_fn!(
        /// Hyperbolic cosine.
        cosh, "cosh");
    call_fn!(
        /// Hyperbolic tangent.
        tanh, "tanh");
    call_fn!(
        /// e to the power `self`.
        exp, "exp");
    call_fn!(
        /// Natural logarithm.
        log, "log");
    call_fn!(
        /// Base 10 logarithm.
        log10, "log10");
    call_fn!(
        /// Square root.
        sqrt, "sqrt");
    call_fn!(
        /// Error function.
        erf, "erf");
    call_fn!(
        /// Complementary error function.
        erfc, "erfc");
    call_fn!(
        /// Sigmoid function 1/(1+exp(-x)).
        sigmoid, "sigmd");

    /// Inverse hyperbolic sine, written with `log` and `sqrt`.
    fn asinh(self) -> Expr {
        Expr::unary(Op::Template(&ASINH), self.into())
    }

    /// Inverse hyperbolic cosine, written with `log` and `sqrt`.
    fn acosh(self) -> Expr {
        Expr::unary(Op::Template(&ACOSH), self.into())
    }

    /// Inverse hyperbolic tangent, written with `log`.
    fn atanh(self) -> Expr {
        Expr::unary(Op::Template(&ATANH), self.into())
    }
}

impl Operand for Expr {}
impl Operand for &Expr {}

/// Implements `+ - * /` and negation for a type that converts to `Expr`.
macro_rules! operators {
    ($($t:ty),*) => {$(
        impl<R: Into<Expr>> Add<R> for $t {
            type Output = Expr;
            fn add(self, rhs: R) -> Expr { Expr::binary(Op::Add, self.into(), rhs.into()) }
        }
        impl<R: Into<Expr>> Sub<R> for $t {
            type Output = Expr;
            fn sub(self, rhs: R) -> Expr { Expr::binary(Op::Sub, self.into(), rhs.into()) }
        }
        impl<R: Into<Expr>> Mul<R> for $t {
            type Output = Expr;
            fn mul(self, rhs: R) -> Expr { Expr::binary(Op::Mul, self.into(), rhs.into()) }
        }
        impl<R: Into<Expr>> Div<R> for $t {
            type Output = Expr;
            fn div(self, rhs: R) -> Expr { Expr::binary(Op::Div, self.into(), rhs.into()) }
        }
        impl Neg for $t {
            type Output = Expr;
            fn neg(self) -> Expr { Expr::negative(self.into()) }
        }
    )*};
}
pub(crate) use operators;

/// Implements `number op T` for one number type and a list of types.
macro_rules! number_on_left {
    ($n:ty => $($t:ty),*) => {$(
        impl Add<$t> for $n {
            type Output = Expr;
            fn add(self, rhs: $t) -> Expr { Expr::binary(Op::Add, Expr::from(self), rhs.into()) }
        }
        impl Sub<$t> for $n {
            type Output = Expr;
            fn sub(self, rhs: $t) -> Expr { Expr::binary(Op::Sub, Expr::from(self), rhs.into()) }
        }
        impl Mul<$t> for $n {
            type Output = Expr;
            fn mul(self, rhs: $t) -> Expr { Expr::binary(Op::Mul, Expr::from(self), rhs.into()) }
        }
        impl Div<$t> for $n {
            type Output = Expr;
            fn div(self, rhs: $t) -> Expr { Expr::binary(Op::Div, Expr::from(self), rhs.into()) }
        }
    )*};
}
pub(crate) use number_on_left;

operators!(Expr, &Expr);
// One integer type and one real type only: with more, the type of a
// literal in `(2 * x).eq(y)` cannot be inferred.
number_on_left!(f64 => Expr, &Expr);
number_on_left!(i32 => Expr, &Expr);

impl<T: Into<Expr>> Sum<T> for Expr {
    /// Starts from 0 as Python's `sum` does: `(((0+a)+b)+c)`.
    fn sum<I: Iterator<Item = T>>(iter: I) -> Expr {
        iter.fold(Expr::from(0), |total, term| total + term.into())
    }
}
