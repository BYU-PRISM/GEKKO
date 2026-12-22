//! Read an APMonitor model file into a model, or convert it to Rust source
//! (`utilities/apm2gekko.py` in Python).
//!
//! Python's tool turns a `.apm` file into a Python script that builds the
//! model with GEKKO. Here there are two ways to the same model:
//!
//! * [`Gekko::from_apm`] and [`Gekko::from_apm_text`] build the model
//!   directly.
//! * [`to_rust_source`] writes the Rust program that builds it, and
//!   [`convert_apm`] saves that program beside the model file.
//!
//! ```
//! use gekko::prelude::*;
//!
//! let apm = "Model
//! Variables
//!   x = 1, >= 0, <= 5
//!   y = 2
//! End Variables
//! Equations
//!   x + y = 5
//!   minimize (x-3)^2 + y^2
//! End Equations
//! End Model";
//! let mut m = Gekko::from_apm_text(apm)?;
//! assert_eq!(m.value_of("x"), Some(&[1.0][..]));
//! assert!(m.model_text().contains("(x+y)=5"));
//! assert!(gekko::apm2gekko::to_rust_source(apm)?.contains("m.equation((x + y).eq(5));"));
//! # m.cleanup();
//! # Ok::<(), GekkoError>(())
//! ```
//!
//! # What is read
//!
//! The sections Constants, Parameters, Variables, Intermediates and
//! Equations (with `minimize` and `maximize` lines), as in Python.
//! Declarations become constants, parameters and variables with their
//! values and bounds; a name that starts with `int_` is an integer
//! parameter or variable. An intermediate, equation or objective is read
//! as an expression of the declared names, with the operators
//! `+ - * / ^`, the functions of APMonitor and `$x` for a time
//! derivative, and is written back by this crate exactly as Python GEKKO
//! writes the same expression. One that cannot be read (an unknown
//! function, nesting deeper than 256 levels) is kept as its text, and
//! [`Gekko::warnings`] says so.
//!
//! Beyond Python: `from_apm` also keeps the lines of the Connections,
//! Objects and Compounds sections and the lines after `End Model` as
//! text, so that a model file written by GEKKO is read back whole. The
//! data files of objects are not part of the model file: copy them into
//! the folder of the model. `to_rust_source` writes connections, and
//! refuses a model with objects or compounds, which have no general form
//! in the modeling interface.
//!
//! The model file does not say which parameters are FV or MV and which
//! variables are SV or CV: all are read as `Param` and `Var`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Operand, RelOp, Relation};
use crate::model::{clean_name, Gekko};
use crate::num::Num;
use crate::vars::{Init, Var};

/// Deepest nesting of an expression that is read. A deeper one is kept as text.
const MAX_DEPTH: usize = 256;

/// The functions of APMonitor, as written in a model file.
const FUNCTIONS: [&str; 17] = [
    "abs", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "exp", "log", "log10", "sqrt", "erf",
    "erfc", "sigmd",
];

// ---------------------------------------------------------- expressions

#[derive(Clone, Debug, PartialEq)]
enum Ast {
    Num(Num),
    Name(String),
    /// Time derivative, `$name`.
    Dt(String),
    Neg(Box<Ast>),
    /// One of `+ - * / ^`.
    Bin(char, Box<Ast>, Box<Ast>),
    /// A function of APMonitor.
    Call(&'static str, Box<Ast>),
    /// `asinh`, `acosh` or `atanh`, which GEKKO writes with `log` and `sqrt`.
    Template(&'static str, Box<Ast>),
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(Num),
    Name(String),
    Dt(String),
    Op(char),
    Open,
    Close,
    Rel(RelOp),
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// A name, with the indexes and members that APMonitor allows: `x`, `x[2]`, `obj.y[1]`.
fn name_end(chars: &[char], start: usize) -> usize {
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        if c.is_alphanumeric() || c == '_' || c == '.' {
            i += 1;
        } else if c == '[' {
            match chars[i..].iter().position(|c| *c == ']') {
                Some(close) => i += close + 1,
                None => break,
            }
        } else {
            break;
        }
    }
    i
}

fn parse_number(text: &str) -> Option<Num> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() {
        return None;
    }
    if digits.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(value) = text.parse::<i64>() {
            return Some(Num::Int(value));
        }
    }
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    // Fortran writes the exponent with D
    let value = text.replace(['d', 'D'], "e").parse::<f64>().ok()?;
    value.is_finite().then_some(Num::Float(value))
}

fn lex(text: &str) -> std::result::Result<Vec<Tok>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && next.is_some_and(|n| n.is_ascii_digit())) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && matches!(chars[i], 'e' | 'E' | 'd' | 'D') {
                let sign = matches!(chars.get(i + 1), Some('+') | Some('-')) as usize;
                if chars.get(i + 1 + sign).is_some_and(|d| d.is_ascii_digit()) {
                    i += 1 + sign;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let number: String = chars[start..i].iter().collect();
            tokens.push(Tok::Num(parse_number(&number).ok_or_else(|| format!("{number} is not a number"))?));
        } else if is_name_start(c) {
            let end = name_end(&chars, i);
            tokens.push(Tok::Name(chars[i..end].iter().collect()));
            i = end;
        } else if c == '$' {
            if !next.is_some_and(is_name_start) {
                return Err("$ without a name".to_string());
            }
            let end = name_end(&chars, i + 1);
            tokens.push(Tok::Dt(chars[i + 1..end].iter().collect()));
            i = end;
        } else {
            let (token, width) = match (c, next) {
                ('*', Some('*')) => (Tok::Op('^'), 2),
                ('<', Some('=')) => (Tok::Rel(RelOp::Le), 2),
                ('>', Some('=')) => (Tok::Rel(RelOp::Ge), 2),
                ('=', Some('=')) => (Tok::Rel(RelOp::Eq), 2),
                ('<', _) => (Tok::Rel(RelOp::Lt), 1),
                ('>', _) => (Tok::Rel(RelOp::Gt), 1),
                ('=', _) => (Tok::Rel(RelOp::Eq), 1),
                ('+' | '-' | '*' | '/' | '^', _) => (Tok::Op(c), 1),
                ('(', _) => (Tok::Open, 1),
                (')', _) => (Tok::Close, 1),
                _ => return Err(format!("unexpected character {c}")),
            };
            tokens.push(token);
            i += width;
        }
    }
    Ok(tokens)
}

/// The result of two numbers, as Python calculates it before GEKKO sees an
/// expression, or `None` where the two stay an expression.
fn fold(op: char, a: Num, b: Num) -> Option<Num> {
    let (a, b) = (Expr::from(a), Expr::from(b));
    let result = match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => a / b,
        _ => a.pow(b),
    };
    result.as_number()
}

fn is_int(ast: &Ast, value: i64) -> bool {
    *ast == Ast::Num(Num::Int(value))
}

/// `log(x+sqrt((x)^2+1))` is asinh(x) and `log(x+sqrt((x)^2-1))` is acosh(x).
fn call(name: &'static str, arg: Ast) -> Ast {
    if name == "log" {
        if let Ast::Bin('+', x, root) = &arg {
            if let Ast::Call("sqrt", inner) = &**root {
                if let Ast::Bin(sign @ ('+' | '-'), square, one) = &**inner {
                    if let Ast::Bin('^', base, two) = &**square {
                        if base == x && is_int(two, 2) && is_int(one, 1) {
                            let template = if *sign == '+' { "asinh" } else { "acosh" };
                            return Ast::Template(template, x.clone());
                        }
                    }
                }
            }
        }
    }
    Ast::Call(name, Box::new(arg))
}

/// `0.5*log((1+x)/(1-x))` is atanh(x).
fn binary(op: char, a: Ast, b: Ast) -> Ast {
    if let (Ast::Num(x), Ast::Num(y)) = (&a, &b) {
        if let Some(n) = fold(op, *x, *y) {
            return Ast::Num(n);
        }
    }
    if op == '*' && a == Ast::Num(Num::Float(0.5)) {
        if let Ast::Call("log", ratio) = &b {
            if let Ast::Bin('/', top, bottom) = &**ratio {
                if let (Ast::Bin('+', one, x), Ast::Bin('-', one2, x2)) = (&**top, &**bottom) {
                    if is_int(one, 1) && is_int(one2, 1) && x == x2 {
                        return Ast::Template("atanh", x.clone());
                    }
                }
            }
        }
    }
    Ast::Bin(op, Box::new(a), Box::new(b))
}

fn negative(a: Ast) -> Ast {
    match a {
        Ast::Num(Num::Int(i)) if i != i64::MIN => Ast::Num(Num::Int(-i)),
        Ast::Num(Num::Float(f)) => Ast::Num(Num::Float(-f)),
        other => Ast::Neg(Box::new(other)),
    }
}

/// Reads an expression with the precedence of Python, which is how the
/// script of Python's tool reads it: `^` before the sign, the sign before
/// `*` and `/`, and those before `+` and `-`.
struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
}

type Parsed = std::result::Result<(Ast, usize), String>;

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn deeper(depth: usize) -> std::result::Result<usize, String> {
        if depth >= MAX_DEPTH {
            Err(format!("nested deeper than {MAX_DEPTH} levels"))
        } else {
            Ok(depth + 1)
        }
    }

    fn sum(&mut self, level: usize) -> Parsed {
        let (mut left, mut depth) = self.term(level)?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.pos += 1;
            let (right, right_depth) = self.term(level)?;
            depth = Self::deeper(depth.max(right_depth))?;
            left = binary(op, left, right);
        }
        Ok((left, depth))
    }

    fn term(&mut self, level: usize) -> Parsed {
        let (mut left, mut depth) = self.unary(level)?;
        while let Some(Tok::Op(op @ ('*' | '/'))) = self.peek().cloned() {
            self.pos += 1;
            let (right, right_depth) = self.unary(level)?;
            depth = Self::deeper(depth.max(right_depth))?;
            left = binary(op, left, right);
        }
        Ok((left, depth))
    }

    fn unary(&mut self, level: usize) -> Parsed {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.pos += 1;
                let (operand, depth) = self.unary(Self::deeper(level)?)?;
                Ok((negative(operand), Self::deeper(depth)?))
            }
            Some(Tok::Op('+')) => {
                self.pos += 1;
                self.unary(Self::deeper(level)?)
            }
            _ => self.power(level),
        }
    }

    fn power(&mut self, level: usize) -> Parsed {
        let (base, depth) = self.atom(level)?;
        if self.peek() == Some(&Tok::Op('^')) {
            self.pos += 1;
            let (exponent, exponent_depth) = self.unary(Self::deeper(level)?)?;
            return Ok((binary('^', base, exponent), Self::deeper(depth.max(exponent_depth))?));
        }
        Ok((base, depth))
    }

    fn atom(&mut self, level: usize) -> Parsed {
        let token = self.peek().cloned().ok_or("the expression ends early")?;
        self.pos += 1;
        match token {
            Tok::Num(n) => Ok((Ast::Num(n), 1)),
            Tok::Dt(name) => Ok((Ast::Dt(name), 1)),
            Tok::Name(name) => {
                if self.peek() != Some(&Tok::Open) {
                    return Ok((Ast::Name(name), 1));
                }
                let lower = name.to_lowercase();
                let function =
                    FUNCTIONS.iter().find(|f| **f == lower).ok_or_else(|| format!("unknown function {name}"))?;
                self.pos += 1;
                let (arg, depth) = self.sum(Self::deeper(level)?)?;
                self.close()?;
                Ok((call(function, arg), Self::deeper(depth)?))
            }
            Tok::Open => {
                let inner = self.sum(Self::deeper(level)?)?;
                self.close()?;
                Ok(inner)
            }
            other => Err(format!("unexpected {other:?}")),
        }
    }

    fn close(&mut self) -> std::result::Result<(), String> {
        if self.peek() == Some(&Tok::Close) {
            self.pos += 1;
            Ok(())
        } else {
            Err("a parenthesis is not closed".to_string())
        }
    }
}

fn parse_expression(text: &str) -> std::result::Result<Ast, String> {
    let mut parser = Parser { tokens: lex(text)?, pos: 0 };
    let (ast, _) = parser.sum(0)?;
    match parser.peek() {
        None => Ok(ast),
        Some(token) => Err(format!("unexpected {token:?}")),
    }
}

fn parse_relation(text: &str) -> std::result::Result<(Ast, RelOp, Ast), String> {
    let mut parser = Parser { tokens: lex(text)?, pos: 0 };
    let (lhs, _) = parser.sum(0)?;
    let op = match parser.peek() {
        Some(Tok::Rel(op)) => *op,
        _ => return Err("no =, <, <=, > or >=".to_string()),
    };
    parser.pos += 1;
    let (rhs, _) = parser.sum(0)?;
    match parser.peek() {
        None => Ok((lhs, op, rhs)),
        Some(token) => Err(format!("unexpected {token:?}")),
    }
}

// ----------------------------------------------------------- model file

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Constants,
    Parameters,
    Variables,
    Intermediates,
    Equations,
    Connections,
    Objects,
    Compounds,
}

const SECTIONS: [(&str, Section); 8] = [
    ("constants", Section::Constants),
    ("parameters", Section::Parameters),
    ("variables", Section::Variables),
    ("intermediates", Section::Intermediates),
    ("equations", Section::Equations),
    ("connections", Section::Connections),
    ("objects", Section::Objects),
    ("compounds", Section::Compounds),
];

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Constants => "Constants",
            Section::Parameters => "Parameters",
            Section::Variables => "Variables",
            Section::Intermediates => "Intermediates",
            Section::Equations => "Equations",
            Section::Connections => "Connections",
            Section::Objects => "Objects",
            Section::Compounds => "Compounds",
        }
    }
}

/// A constant, parameter or variable as declared in the file.
#[derive(Clone, Debug)]
struct Declaration {
    name: String,
    value: Option<Num>,
    lower: Option<Num>,
    upper: Option<Num>,
}

#[derive(Clone, Debug)]
enum Item {
    Header(Section),
    Comment(String),
    Constant(Declaration),
    Parameter(Declaration),
    Variable(Declaration),
    Intermediate { name: String, text: String, ast: Option<Ast> },
    Equation { text: String, relation: Option<(Ast, RelOp, Ast)> },
    Objective { maximize: bool, text: String, ast: Option<Ast> },
    Connection(String),
    Object(String),
    Compound(String),
    Raw(String),
}

/// One line of the file that was read.
#[derive(Clone, Debug)]
struct Line {
    number: usize,
    item: Item,
    /// The comment at the end of the line.
    comment: Option<String>,
    /// Why an expression is kept as text.
    kept_as_text: Option<String>,
}

fn parse_error(number: usize, message: impl std::fmt::Display) -> GekkoError {
    GekkoError::Parse(format!("line {number}: {message}"))
}

fn is_plain_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(is_name_start) && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// `name`, `name = value`, and bounds after commas: `name = 1, <= 5, >= 0`.
fn parse_declaration(content: &str, number: usize) -> Result<Declaration> {
    let end = content.find(|c: char| c.is_whitespace() || matches!(c, '=' | '<' | '>' | ',')).unwrap_or(content.len());
    let name = &content[..end];
    if !is_plain_name(name) {
        return Err(parse_error(number, format!("{content:?} does not declare a name")));
    }
    let mut declaration = Declaration { name: name.to_string(), value: None, lower: None, upper: None };
    for part in content[end..].split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (slot, rest) = if let Some(rest) = part.strip_prefix("<=").or_else(|| part.strip_prefix('<')) {
            (&mut declaration.upper, rest)
        } else if let Some(rest) = part.strip_prefix(">=").or_else(|| part.strip_prefix('>')) {
            (&mut declaration.lower, rest)
        } else if let Some(rest) = part.strip_prefix('=') {
            (&mut declaration.value, rest)
        } else {
            return Err(parse_error(number, format!("{part:?} is not a value or a bound of {name}")));
        };
        *slot = Some(
            parse_number(rest).ok_or_else(|| parse_error(number, format!("{:?} is not a number", rest.trim())))?,
        );
    }
    Ok(declaration)
}

/// Read the lines of a model file.
fn parse_model(text: &str) -> Result<Vec<Line>> {
    let mut lines: Vec<Line> = Vec::new();
    let mut section: Option<Section> = None;
    let mut after_model = false;
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let mut push = |item: Item, comment: Option<String>, kept_as_text: Option<String>| {
            lines.push(Line { number, item, comment, kept_as_text });
        };
        if after_model {
            push(Item::Raw(raw.trim_end_matches('\r').to_string()), None, None);
            continue;
        }
        let line = raw.trim();
        let (content, comment) = match line.split_once('!') {
            Some((content, comment)) => (content.trim(), Some(comment.to_string())),
            None => (line, None),
        };
        if content.is_empty() {
            if let Some(comment) = comment {
                push(Item::Comment(comment), None, None);
            }
            continue;
        }
        // the lines that open and close the model and its sections
        let lower = content.to_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        match words.as_slice() {
            ["model"] | ["model", _] if section.is_none() => continue,
            ["end", "model"] => {
                // what follows the model is kept as it is
                after_model = true;
                continue;
            }
            [word] => {
                if let Some((_, found)) = SECTIONS.iter().find(|(name, _)| name == word) {
                    section = Some(*found);
                    push(Item::Header(*found), comment, None);
                    continue;
                }
            }
            ["end", word] if SECTIONS.iter().any(|(name, _)| name == word) => {
                section = None;
                continue;
            }
            _ => {}
        }
        match section {
            None => return Err(parse_error(number, format!("{content:?} is outside the sections of a model"))),
            Some(Section::Constants) => {
                let declaration = parse_declaration(content, number)?;
                if declaration.value.is_none() {
                    return Err(parse_error(number, format!("the constant {} has no value", declaration.name)));
                }
                push(Item::Constant(declaration), comment, None);
            }
            Some(Section::Parameters) => push(Item::Parameter(parse_declaration(content, number)?), comment, None),
            Some(Section::Variables) => push(Item::Variable(parse_declaration(content, number)?), comment, None),
            Some(Section::Intermediates) => {
                let (name, rhs) = content
                    .split_once('=')
                    .ok_or_else(|| parse_error(number, format!("{content:?} is not name = expression")))?;
                let (name, rhs) = (name.trim(), rhs.trim());
                if !is_plain_name(name) {
                    return Err(parse_error(number, format!("{name:?} is not the name of an intermediate")));
                }
                let parsed = parse_expression(rhs);
                let kept = parsed.as_ref().err().cloned();
                push(Item::Intermediate { name: name.to_string(), text: rhs.to_string(), ast: parsed.ok() }, comment, kept);
            }
            Some(Section::Equations) => {
                let objective = ["minimize", "maximize"].iter().position(|word| {
                    lower.starts_with(word) && lower[word.len()..].starts_with(|c: char| c.is_whitespace())
                });
                if let Some(which) = objective {
                    let rhs = content[8..].trim();
                    let parsed = parse_expression(rhs);
                    let kept = parsed.as_ref().err().cloned();
                    push(Item::Objective { maximize: which == 1, text: rhs.to_string(), ast: parsed.ok() }, comment, kept);
                } else {
                    let parsed = parse_relation(content);
                    let kept = parsed.as_ref().err().cloned();
                    push(Item::Equation { text: content.to_string(), relation: parsed.ok() }, comment, kept);
                }
            }
            Some(Section::Connections) => push(Item::Connection(content.to_string()), comment, None),
            Some(Section::Objects) => push(Item::Object(content.to_string()), comment, None),
            Some(Section::Compounds) => push(Item::Compound(content.to_string()), comment, None),
        }
    }
    // empty lines at the end of the file are not part of the model
    while matches!(lines.last(), Some(Line { item: Item::Raw(text), .. }) if text.trim().is_empty()) {
        lines.pop();
    }
    Ok(lines)
}

// ------------------------------------------------------- build a model

/// What a name of the file stands for in the model.
struct Named {
    expr: Expr,
    var: Option<Var>,
}

fn apply(name: &str, arg: Expr) -> Expr {
    match name {
        "abs" => arg.abs(),
        "sin" => arg.sin(),
        "cos" => arg.cos(),
        "tan" => arg.tan(),
        "asin" => arg.asin(),
        "acos" => arg.acos(),
        "atan" => arg.atan(),
        "sinh" => arg.sinh(),
        "cosh" => arg.cosh(),
        "tanh" => arg.tanh(),
        "exp" => arg.exp(),
        "log" => arg.log(),
        "log10" => arg.log10(),
        "sqrt" => arg.sqrt(),
        "erf" => arg.erf(),
        "erfc" => arg.erfc(),
        "sigmd" => arg.sigmoid(),
        "asinh" => arg.asinh(),
        "acosh" => arg.acosh(),
        _ => arg.atanh(),
    }
}

fn to_expr(ast: &Ast, names: &HashMap<String, Named>) -> Expr {
    match ast {
        Ast::Num(n) => Expr::from(*n),
        Ast::Name(name) => match names.get(&name.to_lowercase()) {
            Some(named) => named.expr.clone(),
            // a name that APMonitor defines, such as a variable of an object
            None => Expr::text(name.clone()),
        },
        Ast::Dt(name) => match names.get(&name.to_lowercase()).and_then(|named| named.var) {
            Some(var) => var.dt(),
            None => Expr::text(format!("${name}")),
        },
        Ast::Neg(a) => -to_expr(a, names),
        Ast::Bin(op, a, b) => {
            let (a, b) = (to_expr(a, names), to_expr(b, names));
            match op {
                '+' => a + b,
                '-' => a - b,
                '*' => a * b,
                '/' => a / b,
                _ => a.pow(b),
            }
        }
        Ast::Call(name, arg) | Ast::Template(name, arg) => apply(name, to_expr(arg, names)),
    }
}

fn init_of(declaration: &Declaration) -> (Init, bool) {
    let integer = declaration.name.to_lowercase().starts_with("int_") && declaration.name.len() > 4;
    let mut init = match declaration.value {
        Some(value) => Init::value(value),
        None => Init::new(),
    };
    if let Some(lower) = declaration.lower {
        init = init.lb(lower);
    }
    if let Some(upper) = declaration.upper {
        init = init.ub(upper);
    }
    if integer {
        (init.integer().named(&declaration.name[4..]), true)
    } else {
        (init.named(declaration.name.as_str()), false)
    }
}

impl Gekko {
    /// Build a model from an APMonitor model file (`.apm`). The model is
    /// named after the file. See [`apm2gekko`](crate::apm2gekko) for what
    /// is read.
    ///
    /// ```no_run
    /// use gekko::prelude::*;
    /// let mut m = Gekko::from_apm("reactor.apm")?;
    /// m.solve(Disp::Off)?;
    /// # Ok::<(), GekkoError>(())
    /// ```
    ///
    /// # Errors
    /// When the file cannot be read, and for a line that is not understood
    /// (`line N: ...`).
    pub fn from_apm(path: impl AsRef<Path>) -> Result<Gekko> {
        let path = path.as_ref();
        let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
        let lines = parse_model(&text)?;
        let mut builder = Gekko::builder();
        if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()).filter(|stem| !stem.is_empty()) {
            builder = builder.name(stem);
        }
        let mut m = builder.build()?;
        m.add_apm_lines(&lines);
        Ok(m)
    }

    /// Build a model from the text of an APMonitor model file.
    ///
    /// # Errors
    /// For a line that is not understood (`line N: ...`).
    pub fn from_apm_text(text: &str) -> Result<Gekko> {
        let lines = parse_model(text)?;
        let mut m = Gekko::builder().build()?;
        m.add_apm_lines(&lines);
        Ok(m)
    }

    /// Add what the text of an APMonitor model file declares to this
    /// model: for a model that was made with a name or for a remote solve.
    /// Nothing is added when the text is not understood.
    ///
    /// # Errors
    /// For a line that is not understood (`line N: ...`).
    pub fn load_apm_text(&mut self, text: &str) -> Result<()> {
        let lines = parse_model(text)?;
        self.add_apm_lines(&lines);
        Ok(())
    }

    fn add_apm_lines(&mut self, lines: &[Line]) {
        let mut names: HashMap<String, Named> = HashMap::new();
        // names that are in the model already
        let existing: Vec<(String, Expr)> = (self.constants.iter().enumerate())
            .map(|(i, c)| (c.name.clone(), crate::vars::Const { model: self.id, index: i as u32 }.into()))
            .chain((self.intermediates.iter().enumerate()).map(|(i, c)| {
                (c.name.clone(), crate::vars::Intermediate { model: self.id, index: i as u32 }.into())
            }))
            .chain(
                (self.params.iter().enumerate())
                    .map(|(i, p)| (p.base().name.clone(), crate::vars::Param { model: self.id, index: i as u32 }.into())),
            )
            .collect();
        for (name, expr) in existing {
            names.insert(name, Named { expr, var: None });
        }
        for (i, v) in self.vars.iter().enumerate() {
            let var = Var { model: self.id, index: i as u32 };
            names.insert(v.base().name.clone(), Named { expr: var.into(), var: Some(var) });
        }
        for line in lines {
            if let Some(why) = &line.kept_as_text {
                self.warn(format!("apm2gekko: line {} is kept as text ({why})", line.number));
            }
            match &line.item {
                Item::Header(_) | Item::Comment(_) => {}
                Item::Constant(declaration) => {
                    let value = declaration.value.unwrap_or(Num::Int(0));
                    let constant = self.constant(Init::value(value).named(declaration.name.as_str()));
                    names.insert(self[constant].name.clone(), Named { expr: constant.into(), var: None });
                }
                Item::Parameter(declaration) => {
                    let (init, _) = init_of(declaration);
                    let param = self.param(init);
                    let base = self.params[param.index()].base_mut();
                    if declaration.value.is_none() {
                        // the value is not in the model file: it is in the data file, or APMonitor's default
                        base.value.scalar = false;
                    }
                    names.insert(base.name.clone(), Named { expr: param.into(), var: None });
                }
                Item::Variable(declaration) => {
                    let (init, _) = init_of(declaration);
                    let var = self.var(init);
                    let base = self.vars[var.index()].base_mut();
                    if declaration.value.is_none() {
                        base.value.scalar = false;
                    }
                    names.insert(base.name.clone(), Named { expr: var.into(), var: Some(var) });
                }
                Item::Intermediate { name, text, ast } => {
                    let expr = match ast {
                        Some(ast) => to_expr(ast, &names),
                        None => Expr::text(text.clone()),
                    };
                    let intermediate = self.intermediate_named(name, expr);
                    names.insert(self[intermediate].name.clone(), Named { expr: intermediate.into(), var: None });
                }
                Item::Equation { text, relation } => match relation {
                    Some((lhs, op, rhs)) => {
                        self.equation(Relation::new(to_expr(lhs, &names), *op, to_expr(rhs, &names)));
                    }
                    None => {
                        self.equation_text(text.clone());
                    }
                },
                Item::Objective { maximize, text, ast } => {
                    let expr = match ast {
                        Some(ast) => to_expr(ast, &names),
                        None => Expr::text(text.clone()),
                    };
                    if *maximize {
                        self.maximize(expr);
                    } else {
                        self.minimize(expr);
                    }
                }
                Item::Connection(text) => self.connections.push(text.clone()),
                Item::Object(text) => self.objects.push(text.clone()),
                Item::Compound(text) => self.compounds.push(text.clone()),
                Item::Raw(text) => self.raw.push(text.clone()),
            }
        }
        // names such as i3 are taken: the next name without one starts after them
        let taken = (self.constants.iter().map(|c| c.name.as_str()))
            .chain(self.intermediates.iter().map(|i| i.name.as_str()))
            .filter_map(|name| name.strip_prefix('i')?.parse::<usize>().ok())
            .max();
        if let Some(taken) = taken {
            self.unnamed_count = self.unnamed_count.max(taken + 1);
        }
    }
}

// --------------------------------------------------------- Rust source

const KEYWORDS: [&str; 52] = [
    "as", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl",
    "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "static", "struct", "super",
    "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "abstract", "become", "box", "do",
    "final", "macro", "override", "priv", "try", "typeof", "unsized", "virtual", "yield", "gen", "union",
];

/// The Rust name for a name of the model.
fn ident(name: &str) -> String {
    let mut out = clean_name(name);
    if !out.starts_with(is_name_start) || out == "_" {
        out.insert_str(0, "v_");
    }
    // `m` is the model in the program
    if out == "m" || KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

fn literal(n: Num) -> String {
    match n {
        Num::Int(i) if i32::try_from(i).is_ok() => i.to_string(),
        Num::Int(i) => format!("{i}i64"),
        Num::Float(f) if f.is_nan() => "f64::NAN".to_string(),
        Num::Float(f) if f.is_infinite() => (if f > 0.0 { "f64::INFINITY" } else { "f64::NEG_INFINITY" }).to_string(),
        Num::Float(f) => format!("{f:?}"),
    }
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Prec {
    Add,
    Mul,
    Unary,
    Atom,
}

struct Code {
    text: String,
    prec: Prec,
    /// The number, for a literal.
    number: Option<Num>,
}

impl Code {
    fn atom(text: String) -> Code {
        Code { text, prec: Prec::Atom, number: None }
    }

    /// Something a method can be called on.
    fn receiver(&self) -> String {
        if self.number.is_some() {
            format!("Expr::from({})", self.text)
        } else if self.prec < Prec::Atom {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }
}

/// The names of the program: Rust name and whether it has a time derivative.
type Idents = HashMap<String, (String, bool)>;

fn code(ast: &Ast, idents: &Idents) -> Code {
    match ast {
        Ast::Num(n) => {
            let negative = n.as_f64() < 0.0 || (n.as_f64() == 0.0 && n.as_f64().is_sign_negative());
            Code { text: literal(*n), prec: if negative { Prec::Unary } else { Prec::Atom }, number: Some(*n) }
        }
        Ast::Name(name) => match idents.get(&name.to_lowercase()) {
            Some((ident, _)) => Code::atom(ident.clone()),
            None => Code::atom(format!("Expr::text({name:?})")),
        },
        Ast::Dt(name) => match idents.get(&name.to_lowercase()) {
            Some((ident, true)) => Code::atom(format!("{ident}.dt()")),
            _ => Code::atom(format!("Expr::text({:?})", format!("${name}"))),
        },
        Ast::Neg(a) => {
            let a = code(a, idents);
            let text = if a.prec < Prec::Unary { format!("-({})", a.text) } else { format!("-{}", a.text) };
            Code { text, prec: Prec::Unary, number: None }
        }
        Ast::Bin('^', a, b) => Code::atom(format!("{}.pow({})", code(a, idents).receiver(), code(b, idents).text)),
        Ast::Bin(op, a, b) => {
            let prec = if matches!(op, '+' | '-') { Prec::Add } else { Prec::Mul };
            let (a, b) = (code(a, idents), code(b, idents));
            // a number on the left of an operator must be an i32 or an f64, and the right side an expression
            let plain = |n: Num| matches!(n, Num::Float(_)) || matches!(n, Num::Int(i) if i32::try_from(i).is_ok());
            let left = match a.number {
                Some(n) if b.number.is_some() || !plain(n) => a.receiver(),
                Some(_) => a.text.clone(),
                None if a.prec < prec => format!("({})", a.text),
                None => a.text.clone(),
            };
            let right = if b.number.is_none() && b.prec <= prec { format!("({})", b.text) } else { b.text.clone() };
            Code { text: format!("{left} {op} {right}"), prec, number: None }
        }
        Ast::Call(name, arg) | Ast::Template(name, arg) => {
            let method = if *name == "sigmd" { "sigmoid" } else { name };
            Code::atom(format!("{}.{method}()", code(arg, idents).receiver()))
        }
    }
}

fn relation_method(op: RelOp) -> &'static str {
    match op {
        RelOp::Eq => "eq",
        RelOp::Le => "le",
        RelOp::Ge => "ge",
        RelOp::Lt => "lt",
        RelOp::Gt => "gt",
    }
}

fn init_code(declaration: &Declaration, default_value: Option<Num>) -> String {
    let integer = declaration.name.to_lowercase().starts_with("int_") && declaration.name.len() > 4;
    let mut text = match declaration.value.or(default_value) {
        Some(value) => format!("Init::value({})", literal(value)),
        None => "Init::new()".to_string(),
    };
    if let Some(lower) = declaration.lower {
        text.push_str(&format!(".lb({})", literal(lower)));
    }
    if let Some(upper) = declaration.upper {
        text.push_str(&format!(".ub({})", literal(upper)));
    }
    if integer {
        text.push_str(&format!(".integer().named({:?})", &declaration.name[4..]));
    } else {
        text.push_str(&format!(".named({:?})", declaration.name));
    }
    text
}

/// The Rust program that builds the model of an APMonitor model file with
/// this crate and solves it: the counterpart of the Python script that
/// Python's `convertAPM` writes.
///
/// ```
/// let source = gekko::apm2gekko::to_rust_source(
///     "Variables\n x = 1, >= 0\nEnd Variables\nEquations\n x^2 = 2\nEnd Equations",
/// )?;
/// assert!(source.contains(r#"let x = m.var(Init::value(1).lb(0).named("x"));"#));
/// assert!(source.contains("m.equation(x.pow(2).eq(2));"));
/// # Ok::<(), gekko::GekkoError>(())
/// ```
///
/// As in Python, a variable without a value starts at 1, the default of
/// APMonitor, and a comment of the file is a comment of the program.
/// Other than in Python:
///
/// * a parameter without a value is declared without one (Python writes a
///   line that is not valid);
/// * `maximize` is written with `m.maximize` (Python negates the first
///   term only), and `acos`, `asin` and `atan` are functions (Python
///   writes `am.cos(`);
/// * the sections are found without regard to case and the lines of
///   Connections are written as connections (Python reads them as
///   equations);
/// * the program prints `run_directory = <folder>` before it solves, for
///   [`mcp::run_model_program`](crate::mcp::run_model_program).
///
/// # Errors
/// For a line that is not understood (`line N: ...`), and for a model with
/// objects or compounds.
pub fn to_rust_source(apm_text: &str) -> Result<String> {
    let lines = parse_model(apm_text)?;
    let mut idents: Idents = HashMap::new();
    let mut out = String::from(
        "// Converted from an APMonitor model by gekko::apm2gekko.\n#![allow(unused_variables)]\n\nuse gekko::prelude::*;\n\nfn main() -> Result<(), GekkoError> {\n    let mut m = Gekko::new();\n",
    );
    for line in &lines {
        let mut declare = |declaration: &Declaration, has_dt: bool| {
            let name = ident(&declaration.name);
            idents.insert(clean_name(&declaration.name), (name.clone(), has_dt));
            name
        };
        let statement = match &line.item {
            Item::Header(section) => {
                if matches!(section, Section::Objects | Section::Compounds) {
                    return Err(GekkoError::Unsupported(format!(
                        "line {}: the {} section cannot be written as Rust source. Read the file with Gekko::from_apm.",
                        line.number,
                        section.title()
                    )));
                }
                format!("\n    // {}", section.title())
            }
            Item::Comment(text) => format!("    //{text}"),
            Item::Constant(declaration) => {
                let init = init_code(declaration, None);
                format!("    let {} = m.constant({init});", declare(declaration, false))
            }
            Item::Parameter(declaration) => {
                let init = init_code(declaration, None);
                format!("    let {} = m.param({init});", declare(declaration, false))
            }
            Item::Variable(declaration) => {
                let init = init_code(declaration, Some(Num::Int(1)));
                format!("    let {} = m.var({init});", declare(declaration, true))
            }
            Item::Intermediate { name, text, ast } => {
                let expr = match ast {
                    Some(ast) => code(ast, &idents).text,
                    None => format!("Expr::text({text:?})"),
                };
                let rust_name = ident(name);
                idents.insert(clean_name(name), (rust_name.clone(), false));
                format!("    let {rust_name} = m.intermediate_named({name:?}, {expr});")
            }
            Item::Equation { text, relation } => match relation {
                Some((lhs, op, rhs)) => format!(
                    "    m.equation({}.{}({}));",
                    code(lhs, &idents).receiver(),
                    relation_method(*op),
                    code(rhs, &idents).text
                ),
                None => format!("    m.equation_text({text:?});"),
            },
            Item::Objective { maximize, text, ast } => {
                let expr = match ast {
                    Some(ast) => code(ast, &idents).text,
                    None => format!("Expr::text({text:?})"),
                };
                format!("    m.{}({expr});", if *maximize { "maximize" } else { "minimize" })
            }
            Item::Connection(text) => {
                let (first, second) = text.split_once('=').ok_or_else(|| {
                    parse_error(line.number, format!("{text:?} is not a connection of two names"))
                })?;
                let target = match second.trim().to_lowercase().as_str() {
                    "fixed" => "Target::Fixed".to_string(),
                    "calculated" => "Target::Calculated".to_string(),
                    _ => format!("{second:?}"),
                };
                format!("    m.connection(Connection::new({first:?}).to({target}))?;")
            }
            Item::Object(_) | Item::Compound(_) => unreachable!("refused at the header of the section"),
            Item::Raw(text) => format!("    m.raw({text:?});"),
        };
        out.push_str(&statement);
        if line.kept_as_text.is_some() {
            out.push_str(" // kept as text");
        }
        if let Some(comment) = &line.comment {
            out.push_str(&format!(" //{comment}"));
        }
        out.push('\n');
    }
    out.push_str("\n    println!(\"run_directory = {}\", m.path().display());\n    m.solve(Disp::On)?;\n    Ok(())\n}\n");
    Ok(out)
}

/// Convert an APMonitor model file to a Rust program beside it
/// (`convertAPM` in Python): `reactor.apm` gives `reactor_converted.rs`.
/// Returns the path of the program.
///
/// # Errors
/// When the file cannot be read or written, and the errors of
/// [`to_rust_source`].
pub fn convert_apm(modelfile: impl AsRef<Path>) -> Result<PathBuf> {
    let modelfile = modelfile.as_ref();
    let text = String::from_utf8_lossy(&std::fs::read(modelfile)?).into_owned();
    let source = to_rust_source(&text)?;
    let stem = modelfile.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let target = modelfile.with_file_name(format!("{stem}_converted.rs"));
    std::fs::write(&target, source)?;
    Ok(target)
}

/// The command line of the converter (`python apm2gekko.py model.apm` in
/// Python): `args` holds the path of the model file. Returns 0 when the
/// program was written, 1 for a file that cannot be converted and 2 when
/// the path is missing.
///
/// ```no_run
/// fn main() {
///     let args: Vec<String> = std::env::args().skip(1).collect();
///     std::process::exit(gekko::apm2gekko::main(&args));
/// }
/// ```
pub fn main<S: AsRef<str>>(args: &[S]) -> i32 {
    let Some(path) = args.first() else {
        eprintln!("usage: apm2gekko MODEL.apm");
        return 2;
    };
    match convert_apm(path.as_ref()) {
        Ok(target) => {
            println!("{}", target.display());
            0
        }
        Err(err) => {
            eprintln!("apm2gekko: {}: {err}", path.as_ref());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rust(expression: &str) -> String {
        let mut idents: Idents = HashMap::new();
        for name in ["x", "y", "k"] {
            idents.insert(name.to_string(), (name.to_string(), name != "k"));
        }
        code(&parse_expression(expression).unwrap(), &idents).text
    }

    #[test]
    fn expressions_are_read_with_python_s_precedence() {
        assert_eq!(rust("x+y*2"), "x + y * 2");
        assert_eq!(rust("(x+y)*2"), "(x + y) * 2");
        assert_eq!(rust("x-(y-2)"), "x - (y - 2)");
        assert_eq!(rust("x-y-2"), "x - y - 2");
        assert_eq!(rust("-x^2"), "-x.pow(2)");
        assert_eq!(rust("-k*x"), "-k * x");
        assert_eq!(rust("x^-2"), "x.pow(-2)");
        assert_eq!(rust("2^x^y"), "Expr::from(2).pow(x.pow(y))");
        assert_eq!(rust("(x+y)^2"), "(x + y).pow(2)");
        assert_eq!(rust("x**2"), "x.pow(2)");
        assert_eq!(rust("2*3*x"), "6 * x");
        assert_eq!(rust("1/0*x"), "Expr::from(1) / 0 * x");
        assert_eq!(rust("3000000000*x"), "Expr::from(3000000000i64) * x");
        assert_eq!(rust("1e-6*x + 1.5E+3"), "1e-6 * x + 1500.0");
        assert_eq!(rust("sin(x)+SQRT(x*y)+sigmd(2)"), "x.sin() + (x * y).sqrt() + Expr::from(2).sigmoid()");
        assert_eq!(rust("$x + $k + obj.y[1]"), "x.dt() + Expr::text(\"$k\") + Expr::text(\"obj.y[1]\")");
        assert_eq!(rust("log(x+sqrt((x)^2+1))"), "x.asinh()");
        assert_eq!(rust("log((x+y)+sqrt(((x+y))^2-1))"), "(x + y).acosh()");
        assert_eq!(rust("(0.5*log((1+x)/(1-x)))"), "x.atanh()");
        assert_eq!(rust("log(x+sqrt((y)^2+1))"), "(x + (y.pow(2) + 1).sqrt()).log()");
    }

    #[test]
    fn what_is_not_an_expression_is_refused() {
        for text in ["x +", "(x", "x)", "floor(x)", "x # y", "$", "x y", "1.2.3"] {
            assert!(parse_expression(text).is_err(), "{text}");
        }
        assert!(parse_relation("x + y").is_err());
        assert!(parse_relation("x = y = 2").is_err());
        let deep = format!("{}x{}", "(".repeat(300), ")".repeat(300));
        assert!(parse_expression(&deep).unwrap_err().contains("nested"));
        let long: String = (0..300).map(|_| "x+").collect::<String>() + "x";
        assert!(parse_expression(&long).unwrap_err().contains("nested"));
    }

    #[test]
    fn declarations_are_read() {
        let d = parse_declaration("v1 = 1, <= 5, >= 1", 1).unwrap();
        assert_eq!((d.value, d.lower, d.upper), (Some(Num::Int(1)), Some(Num::Int(1)), Some(Num::Int(5))));
        let d = parse_declaration("x<= 5.0", 1).unwrap();
        assert_eq!((d.name.as_str(), d.value, d.upper), ("x", None, Some(Num::Float(5.0))));
        let d = parse_declaration("y = 1.0d-3 , >0 , <10", 1).unwrap();
        assert_eq!((d.value, d.lower, d.upper), (Some(Num::Float(0.001)), Some(Num::Int(0)), Some(Num::Int(10))));
        assert!(parse_declaration("x[1:3] = 1", 4).unwrap_err().to_string().starts_with("line 4: "));
        assert!(parse_declaration("x = 2*k", 1).is_err());
        assert!(parse_declaration("x 5", 1).is_err());
    }

    #[test]
    fn names_are_valid_in_rust() {
        assert_eq!(ident("x1"), "x1");
        assert_eq!(ident("Feed Rate"), "feed_rate");
        assert_eq!(ident("m"), "m_");
        assert_eq!(ident("type"), "type_");
        assert_eq!(ident("loop"), "loop_");
    }
}
