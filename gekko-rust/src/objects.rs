//! Objects: prebuilt model parts that APMonitor provides, and functions
//! made from equations.
//!
//! * Functions with continuous derivatives made from an APMonitor object
//!   (`abs2`, `max2`, `min2`, `sign2`, `if2`).
//! * The same functions with a binary variable (`abs3`, `max3`, `min3`,
//!   `sign3`, `if3`, `sos1`). They select solver APOPT unless a solver
//!   that handles integers is already selected.
//! * Data fits (`pwl`, `cspline`, `bspline`).
//! * Linear models (`arx`, `state_space`, `delay`), linear constraints
//!   (`axb`) and a quadratic objective (`qobj`).
//! * `sum`, `vsum`, `integral`, `periodic`.
//!
//! Each follows the Python method of the same name: same object names,
//! same connections and the same data files.

use std::fs;

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Operand, RelOp, Relation, Sym, SymKind};
use crate::model::Gekko;
use crate::num::{float_repr, Num};
use crate::options::Solver;
use crate::vars::{Cv, Init, Mv, Param, Quantity, Sv, Var, Variable};

fn model_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Model(text.into())
}

/// Text of one number as numpy's `%1.25s` writes it.
fn cell(v: f64) -> String {
    let text = float_repr(v);
    if text.len() > 25 {
        text.chars().take(25).collect()
    } else {
        text
    }
}

/// The text `numpy.savetxt` writes for a matrix.
fn matrix_text(rows: &[Vec<f64>], delimiter: &str) -> String {
    let mut text = String::new();
    for row in rows {
        let cells: Vec<String> = row.iter().map(|v| cell(*v)).collect();
        text.push_str(&cells.join(delimiter));
        text.push('\n');
    }
    text
}

/// The text `numpy.savetxt` writes for a vector: one number per line.
fn vector_text(values: &[f64]) -> String {
    let mut text = String::new();
    for v in values {
        text.push_str(&cell(*v));
        text.push('\n');
    }
    text
}

fn is_rectangular(rows: &[Vec<f64>]) -> bool {
    rows.windows(2).all(|pair| pair[0].len() == pair[1].len())
}

fn transpose(rows: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let columns = rows.first().map(|r| r.len()).unwrap_or(0);
    (0..columns).map(|j| rows.iter().map(|row| row[j]).collect()).collect()
}

/// Sort both arrays by `x`, keeping the order of equal values.
fn sorted_pairs(x: &[f64], y: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut order: Vec<usize> = (0..x.len()).collect();
    order.sort_by(|a, b| x[*a].partial_cmp(&x[*b]).unwrap_or(std::cmp::Ordering::Equal));
    (order.iter().map(|i| x[*i]).collect(), order.iter().map(|i| y[*i]).collect())
}

/// An ARX time-series model, as `Gekko::sysid` returns and `Gekko::arx` uses:
///
/// `y[k+1] = sum(a[i] * y[k-i]) + sum(b[i] * u[k-i]) + c`
#[derive(Clone, Debug, PartialEq)]
pub struct ArxModel {
    /// Output coefficients, `na` rows by `ny` columns.
    pub a: Vec<Vec<f64>>,
    /// Input coefficients for each output: `ny` by `nb` rows by `nu` columns.
    pub b: Vec<Vec<Vec<f64>>>,
    /// Constant of each output, `ny` values.
    pub c: Vec<f64>,
}

/// A linear time-invariant model in state-space form for `Gekko::state_space`:
///
/// `E dx/dt = A x + B u`, `y = C x + D u`
#[derive(Clone, Debug, PartialEq)]
pub struct StateSpace {
    a: Vec<Vec<f64>>,
    b: Vec<Vec<f64>>,
    c: Vec<Vec<f64>>,
    d: Option<Vec<Vec<f64>>>,
    e: Option<Vec<Vec<f64>>>,
    discrete: bool,
    dense: bool,
}

impl StateSpace {
    /// Model with `n` states, `m` inputs and `p` outputs: `a` is n by n,
    /// `b` is n by m and `c` is p by n.
    pub fn new(a: Vec<Vec<f64>>, b: Vec<Vec<f64>>, c: Vec<Vec<f64>>) -> StateSpace {
        StateSpace { a, b, c, d: None, e: None, discrete: false, dense: false }
    }

    /// Direct term from inputs to outputs, p by m.
    pub fn d(mut self, d: Vec<Vec<f64>>) -> StateSpace {
        self.d = Some(d);
        self
    }

    /// Matrix on the derivatives, n by n.
    pub fn e(mut self, e: Vec<Vec<f64>>) -> StateSpace {
        self.e = Some(e);
        self
    }

    /// A discrete-time model: `x[k+1] = A x[k] + B u[k]`.
    pub fn discrete(mut self, discrete: bool) -> StateSpace {
        self.discrete = discrete;
        self
    }

    /// Write the matrices in full instead of as nonzero entries.
    pub fn dense(mut self, dense: bool) -> StateSpace {
        self.dense = dense;
        self
    }
}

/// Linear equations or inequalities `A x = b`, `A x < b` or `A x > b` for
/// `Gekko::axb`.
#[derive(Clone, Debug, PartialEq)]
pub struct Axb {
    a: Vec<Vec<f64>>,
    b: Vec<Vec<f64>>,
    etype: char,
    sparse: bool,
}

impl Axb {
    /// Dense form: `a` has one row per equation, `b` one value per equation.
    pub fn dense(a: Vec<Vec<f64>>, b: Vec<f64>) -> Axb {
        Axb { a, b: vec![b], etype: '=', sparse: false }
    }

    /// Sparse (coordinate) form: `a` is three rows `[rows, columns, values]`
    /// and `b` is two rows `[rows, values]`, with indices from 1.
    pub fn sparse(a: [Vec<f64>; 3], b: [Vec<f64>; 2]) -> Axb {
        Axb { a: a.to_vec(), b: b.to_vec(), etype: '=', sparse: true }
    }

    /// `'='`, `'<'` or `'>'`. `=` unless set.
    pub fn etype(mut self, etype: char) -> Axb {
        self.etype = etype;
        self
    }
}

/// A quadratic objective `1/2 x' A x + b' x` for `Gekko::qobj`.
#[derive(Clone, Debug, PartialEq)]
pub struct Qobj {
    b: Vec<Vec<f64>>,
    a: Vec<Vec<f64>>,
    maximize: bool,
    sparse: bool,
}

impl Qobj {
    /// Dense form: `b` has one value per variable and `a` is square, or
    /// empty for a linear objective.
    pub fn dense(b: Vec<f64>, a: Vec<Vec<f64>>) -> Qobj {
        Qobj { b: vec![b], a, maximize: false, sparse: false }
    }

    /// Sparse (coordinate) form: `b` is two rows `[rows, values]` and `a`
    /// is three rows `[rows, columns, values]` or empty, with indices from 1.
    pub fn sparse(b: [Vec<f64>; 2], a: Vec<Vec<f64>>) -> Qobj {
        Qobj { b: b.to_vec(), a, maximize: false, sparse: true }
    }

    /// Maximize instead of minimize.
    pub fn maximize(mut self, maximize: bool) -> Qobj {
        self.maximize = maximize;
        self
    }
}

/// Data for a two-dimensional spline, for `Gekko::bspline`.
#[derive(Clone, Debug, PartialEq)]
pub struct Bspline {
    x: Vec<f64>,
    y: Vec<f64>,
    z: Vec<Vec<f64>>,
    data: bool,
    kx: i64,
    ky: i64,
    sf: Option<Num>,
}

impl Bspline {
    /// Fit a spline to data: `z` has one row per `x` value and one column
    /// per `y` value.
    pub fn data(x: Vec<f64>, y: Vec<f64>, z: Vec<Vec<f64>>) -> Bspline {
        Bspline { x, y, z, data: true, kx: 3, ky: 3, sf: None }
    }

    /// Use the knots `tx`, `ty` and coefficients `c` of a spline that was
    /// fitted elsewhere.
    pub fn knots(tx: Vec<f64>, ty: Vec<f64>, c: Vec<f64>) -> Bspline {
        Bspline { x: tx, y: ty, z: c.into_iter().map(|v| vec![v]).collect(), data: false, kx: 3, ky: 3, sf: None }
    }

    /// Degree of the spline in x. 3 unless set.
    pub fn kx(mut self, kx: i64) -> Bspline {
        self.kx = kx;
        self
    }

    /// Degree of the spline in y. 3 unless set.
    pub fn ky(mut self, ky: i64) -> Bspline {
        self.ky = ky;
        self
    }

    /// Smoothing factor. One hundredth of the number of data points unless set.
    pub fn sf(mut self, sf: impl Into<Num>) -> Bspline {
        self.sf = Some(sf.into());
        self
    }
}

impl Gekko {
    fn object_name(&self, prefix: &str) -> String {
        format!("{prefix}{}", self.objects.len() + 1)
    }

    fn extra_file(&mut self, file: &str, text: String) -> Result<()> {
        fs::write(self.path.join(file), text)?;
        self.extra_files.push(file.to_string());
        Ok(())
    }

    fn connect_text(&mut self, sym: Sym, target: &str) {
        let name = self.name_of(sym).to_string();
        self.connections.push(format!("{name} = {target}"));
    }

    /// The parameter or variable of `x`, or a new variable set equal to `x`
    /// when `x` is an expression.
    fn input(&mut self, x: Expr) -> Sym {
        if let Some(sym) = x.as_sym() {
            if matches!(sym.kind, SymKind::Param | SymKind::Var) {
                return sym;
            }
        }
        let v = self.var(());
        self.equation(Relation::new(v, RelOp::Eq, x));
        v.sym()
    }

    /// Binary variables need a solver that handles integers.
    fn use_integer_solver(&mut self) {
        if !self.options.solver.handles_integers() {
            self.options.solver = Solver::Apopt;
        }
    }

    fn one_input_object(&mut self, x: Expr, prefix: &str, kind: &str) -> Var {
        let xin = self.input(x);
        let name = self.object_name(prefix);
        self.objects.push(format!("{name} = {kind}"));
        self.connect_text(xin, &format!("{name}.x"));
        let y = self.var(());
        self.connect_text(y.sym(), &format!("{name}.y"));
        y
    }

    fn two_input_object(&mut self, x1: Expr, x2: Expr, prefix: &str, kind: &str) -> Var {
        let xin1 = self.input(x1);
        let xin2 = self.input(x2);
        let name = self.object_name(prefix);
        self.objects.push(format!("{name} = {kind}"));
        self.connect_text(xin1, &format!("{name}.x[1]"));
        self.connect_text(xin2, &format!("{name}.x[2]"));
        let y = self.var(());
        self.connect_text(y.sym(), &format!("{name}.y"));
        y
    }

    /// Absolute value with continuous first and second derivatives, as a
    /// complementarity problem (`m.abs2`).
    pub fn abs2(&mut self, x: impl Into<Expr>) -> Var {
        self.one_input_object(x.into(), "abs2_", "abs")
    }

    /// Sign (-1 or 1) with continuous derivatives (`m.sign2`).
    pub fn sign2(&mut self, x: impl Into<Expr>) -> Var {
        self.one_input_object(x.into(), "sign2_", "sign")
    }

    /// Larger of two values with continuous derivatives (`m.max2`).
    pub fn max2(&mut self, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        self.two_input_object(x1.into(), x2.into(), "max2_", "max")
    }

    /// Smaller of two values with continuous derivatives (`m.min2`).
    pub fn min2(&mut self, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        self.two_input_object(x1.into(), x2.into(), "min2_", "min")
    }

    /// `x1` when `condition` is negative, otherwise `x2`, with continuous
    /// derivatives (`m.if2`).
    pub fn if2(&mut self, condition: impl Into<Expr>, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        let b = self.var(Init::value(0.01).lb(0).ub(1));
        let y = self.var(());
        let sign = self.sign2(condition);
        self.equation(b.eq(0.5 + 0.5 * sign));
        self.equation(y.eq((1 - b) * x1.into() + b * x2.into()));
        y
    }

    /// Absolute value with a binary variable (`m.abs3`).
    pub fn abs3(&mut self, x: impl Into<Expr>) -> Var {
        let x: Expr = x.into();
        let intb = self.var(Init::value(0).lb(0).ub(1).integer());
        let y = self.var(());
        self.equation(((1 - intb) * &x).le(0));
        self.equation((intb * (-&x)).le(0));
        self.equation(y.eq((1 - intb) * (-&x) + intb * &x));
        self.use_integer_solver();
        y
    }

    /// Sign (-1 or 1) with a binary variable (`m.sign3`).
    pub fn sign3(&mut self, x: impl Into<Expr>) -> Var {
        let x: Expr = x.into();
        let intb = self.var(Init::value(0).lb(0).ub(1).integer());
        let y = self.var(());
        self.equation(((1 - intb) * &x).le(0));
        self.equation((intb * (-&x)).le(0));
        self.equation((y + 1).eq(intb * 2));
        self.use_integer_solver();
        y
    }

    /// `x1` when `condition` is negative, otherwise `x2`, with a binary
    /// variable (`m.if3`).
    pub fn if3(&mut self, condition: impl Into<Expr>, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        let condition: Expr = condition.into();
        let intb = self.var(Init::value(0.01).lb(0).ub(1).integer());
        let y = self.var(());
        self.equation(((1 - intb) * &condition).le(0));
        self.equation((intb * &condition).ge(0));
        self.equation(y.eq((1 - intb) * x1.into() + intb * x2.into()));
        self.use_integer_solver();
        y
    }

    /// Larger of two values with a binary variable (`m.max3`).
    pub fn max3(&mut self, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        let (x1, x2): (Expr, Expr) = (x1.into(), x2.into());
        let intb = self.var(Init::value(0).lb(0).ub(1).integer());
        let y = self.var(());
        self.equation(((1 - intb) * (&x2 - &x1)).le(0));
        self.equation((intb * (&x1 - &x2)).le(0));
        self.equation(y.eq((1 - intb) * &x1 + intb * &x2));
        self.use_integer_solver();
        y
    }

    /// Smaller of two values with a binary variable (`m.min3`).
    pub fn min3(&mut self, x1: impl Into<Expr>, x2: impl Into<Expr>) -> Var {
        let (x1, x2): (Expr, Expr) = (x1.into(), x2.into());
        let intb = self.var(Init::value(0).lb(0).ub(1).integer());
        let y = self.var(());
        self.equation(((1 - intb) * (&x1 - &x2)).le(0));
        self.equation((intb * (&x2 - &x1)).le(0));
        self.equation(y.eq((1 - intb) * &x1 + intb * &x2));
        self.use_integer_solver();
        y
    }

    /// One value out of a list: a special ordered set of type 1 (`m.sos1`).
    pub fn sos1<T: Into<Num> + Copy>(&mut self, values: &[T]) -> Var {
        let intb: Vec<Var> = (0..values.len()).map(|_| self.var(Init::value(0.01).lb(0).ub(1).integer())).collect();
        let y = self.var(());
        self.equation(intb.iter().sum::<Expr>().eq(1));
        let total: Expr = values.iter().zip(&intb).map(|(v, b)| Expr::from((*v).into()) * *b).sum();
        let x = self.intermediate(total);
        self.equation(y.eq(x));
        self.use_integer_solver();
        y
    }

    /// Integral of an expression over time (`m.integral`).
    pub fn integral(&mut self, x: impl Into<Expr>) -> Var {
        let y = self.var(0);
        self.equation(y.dt().eq(x));
        y
    }

    /// Sum of a list as an object (`m.sum` with a list in Python). For a
    /// long list this is faster for APMonitor than one long expression,
    /// which `items.iter().sum::<Expr>()` writes.
    pub fn sum<T: Into<Expr>>(&mut self, items: impl IntoIterator<Item = T>) -> Var {
        let items: Vec<Expr> = items.into_iter().map(Into::into).collect();
        let name = self.object_name("sum_");
        self.objects.push(format!("{name} = sum({})", items.len()));
        for (i, item) in items.into_iter().enumerate() {
            let xin = self.input(item);
            self.connect_text(xin, &format!("{name}.x[{}]", i + 1));
        }
        let y = self.var(());
        self.connect_text(y.sym(), &format!("{name}.y"));
        y
    }

    /// Covariance of two lists of the same length (`m.cov(x, y)`).
    ///
    /// `ddof` is the number subtracted from the count in the divisor: 1
    /// for the sample covariance (Python's default), 0 for the population
    /// covariance. A number in a list becomes a parameter. The result can
    /// be named.
    pub fn cov<X: Into<Expr>, Y: Into<Expr>>(
        &mut self,
        x: impl IntoIterator<Item = X>,
        y: impl IntoIterator<Item = Y>,
        ddof: usize,
        name: Option<&str>,
    ) -> Result<Var> {
        let xv = self.cov_vector(x.into_iter().map(Into::into).collect(), "x")?;
        let yv = self.cov_vector(y.into_iter().map(Into::into).collect(), "y")?;
        if xv.len() != yv.len() {
            return Err(model_error(format!(
                "x and y length mismatch: len(x)={} vs len(y)={}",
                xv.len(),
                yv.len()
            )));
        }
        self.cov_1d(&xv, &yv, ddof, name)
    }

    /// Covariance matrix of several lists of the same length (`m.cov(x)`
    /// with a list of vectors). With a name, the entries are named
    /// `<name>_<row>_<column>`.
    pub fn cov_matrix<X: Into<Expr>>(
        &mut self,
        x: impl IntoIterator<Item = Vec<X>>,
        ddof: usize,
        name: Option<&str>,
    ) -> Result<Vec<Vec<Var>>> {
        let rows: Vec<Vec<X>> = x.into_iter().collect();
        if rows.is_empty() {
            return Err(model_error("x must not be empty"));
        }
        let mut vectors: Vec<Vec<Expr>> = Vec::new();
        for (k, row) in rows.into_iter().enumerate() {
            vectors.push(self.cov_vector(row.into_iter().map(Into::into).collect(), &format!("x[{k}]"))?);
        }
        let nobs = vectors[0].len();
        for (k, v) in vectors.iter().enumerate().skip(1) {
            if v.len() != nobs {
                return Err(model_error(format!(
                    "All vectors in x must have the same length. x[0] has {nobs} but x[{k}] has {}",
                    v.len()
                )));
            }
        }
        let p = vectors.len();
        let mut matrix = Vec::with_capacity(p);
        for i in 0..p {
            let mut row = Vec::with_capacity(p);
            for j in 0..p {
                let entry = name.map(|n| format!("{n}_{i}_{j}"));
                row.push(self.cov_1d(&vectors[i], &vectors[j], ddof, entry.as_deref())?);
            }
            matrix.push(row);
        }
        Ok(matrix)
    }

    /// A list for `cov`: not empty, numbers as parameters.
    fn cov_vector(&mut self, items: Vec<Expr>, what: &str) -> Result<Vec<Expr>> {
        if items.is_empty() {
            return Err(model_error(format!("{what} must not be empty")));
        }
        Ok(items
            .into_iter()
            .map(|item| match item.as_number() {
                Some(number) => Expr::from(self.param(number.as_f64())),
                None => item,
            })
            .collect())
    }

    fn cov_1d(&mut self, xv: &[Expr], yv: &[Expr], ddof: usize, name: Option<&str>) -> Result<Var> {
        let n = xv.len();
        if ddof >= n {
            return Err(model_error(format!("ddof must satisfy 0 <= ddof < N (N={n}), got ddof={ddof}")));
        }
        let count = Expr::from(Num::Int(n as i64));
        let xm = self.sum(xv.iter().cloned()) / count.clone();
        let ym = self.sum(yv.iter().cloned()) / count;
        let c = match name {
            Some(name) => self.var(Init::new().named(name)),
            None => self.var(()),
        };
        let products: Vec<Expr> =
            xv.iter().zip(yv).map(|(x, y)| (x.clone() - xm.clone()) * (y.clone() - ym.clone())).collect();
        let total = self.sum(products);
        self.equation(c.eq(total / Expr::from(Num::Int((n - ddof) as i64))));
        Ok(c)
    }

    /// Sum of one variable over the data or time direction (`m.vsum`).
    pub fn vsum(&mut self, x: impl Quantity) -> Var {
        let name = self.object_name("vsum_obj_");
        self.objects.push(format!("{name} = vsum"));
        self.connect_text(x.quantity_sym(), &format!("{name}.x"));
        let y = self.var(());
        self.connect_text(y.sym(), &format!("{name}.y"));
        y
    }

    /// Make the last value of a variable equal to its first (`m.periodic`).
    /// The variable must be calculated: a `Var`, `Sv`, `Cv` or `Mv`.
    pub fn periodic(&mut self, v: impl Quantity) -> Result<()> {
        let sym = v.quantity_sym();
        if sym.kind == SymKind::Param && self.params[sym.index as usize].type_name() != Some("MV") {
            return Err(model_error("Variable must be calculated and dynamic (Var,SV,CV,MV)"));
        }
        let name = self.object_name("periodic_obj_");
        self.objects.push(format!("{name} = periodic"));
        self.connect_text(sym, &format!("{name}.x"));
        Ok(())
    }

    fn bound_to_data(&mut self, sym: Sym, x_data: &[f64]) {
        let (first, last) = (x_data[0], x_data[x_data.len() - 1]);
        let base = match sym.kind {
            SymKind::Param => self.params[sym.index as usize].base_mut(),
            _ => self.vars[sym.index as usize].base_mut(),
        };
        base.lower = Some(Num::Float(first));
        base.upper = Some(Num::Float(last));
    }

    /// Piecewise linear function through data points: `y = f(x)` (`m.pwl`).
    /// With `bound_x` the bounds of `x` are set to the range of the data.
    pub fn pwl(&mut self, x: impl Quantity, y: impl Variable, x_data: &[f64], y_data: &[f64], bound_x: bool) -> Result<()> {
        if x_data.len() != y_data.len() {
            return Err(model_error("Data arrays must have the same length"));
        }
        if x_data.is_empty() {
            return Err(model_error("Data arrays must not be empty"));
        }
        let (x_data, y_data) = sorted_pairs(x_data, y_data);
        let name = self.object_name("pwl");
        self.objects.push(format!("{name} = pwl"));
        let rows: Vec<Vec<f64>> = x_data.iter().zip(&y_data).map(|(a, b)| vec![*a, *b]).collect();
        self.extra_file(&format!("{name}.txt"), matrix_text(&rows, ","))?;
        self.connect_text(x.quantity_sym(), &format!("{name}.x"));
        self.connect_text(y.quantity_sym(), &format!("{name}.y"));
        if bound_x {
            self.bound_to_data(x.quantity_sym(), &x_data);
        }
        Ok(())
    }

    /// Cubic spline through data points: `y = f(x)` (`m.cspline`).
    /// With `bound_x` the bounds of `x` are set to the range of the data.
    pub fn cspline(&mut self, x: impl Quantity, y: impl Variable, x_data: &[f64], y_data: &[f64], bound_x: bool) -> Result<()> {
        if x_data.len() != y_data.len() {
            return Err(model_error("Data arrays must have the same length"));
        }
        if x_data.is_empty() {
            return Err(model_error("Data arrays must not be empty"));
        }
        let (x_data, y_data) = sorted_pairs(x_data, y_data);
        let name = self.object_name("cspline");
        self.objects.push(format!("{name} = cspline"));
        let mut text = String::from("x_data,y_data\n");
        for (a, b) in x_data.iter().zip(&y_data) {
            text.push_str(&format!("{},{}\n", cell(*a), cell(*b)));
        }
        self.extra_file(&format!("{name}.csv"), text)?;
        self.connect_text(x.quantity_sym(), &format!("{name}.x_data"));
        self.connect_text(y.quantity_sym(), &format!("{name}.y_data"));
        if bound_x {
            self.bound_to_data(x.quantity_sym(), &x_data);
        }
        Ok(())
    }

    /// Two-dimensional spline: `z = f(x, y)` (`m.bspline`).
    pub fn bspline(&mut self, x: impl Quantity, y: impl Quantity, z: impl Variable, spline: &Bspline) -> Result<()> {
        let increasing = |v: &[f64]| v.windows(2).all(|pair| pair[1] - pair[0] >= 0.0);
        if !increasing(&spline.x) || !increasing(&spline.y) {
            return Err(model_error("x_data and y_data must be strictly increasing"));
        }
        if spline.data {
            let shape_ok = spline.z.len() == spline.x.len() && spline.z.iter().all(|row| row.len() == spline.y.len());
            if !shape_ok {
                return Err(model_error("z_data must be of size (x_data.size,y_data.size)"));
            }
        }
        let name = self.object_name("bspline");
        self.objects.push(format!("{name} = bspline"));
        let (fx, fy, fz) = if spline.data { ("_x.csv", "_y.csv", "_z.csv") } else { ("_tx.csv", "_ty.csv", "_c.csv") };
        self.extra_file(&format!("{name}{fx}"), vector_text(&spline.x))?;
        self.extra_file(&format!("{name}{fy}"), vector_text(&spline.y))?;
        self.extra_file(&format!("{name}{fz}"), matrix_text(&spline.z, ","))?;
        let info = format!("{name}_info.csv");
        self.extra_files.push(info.clone());
        let sf = match spline.sf {
            Some(sf) => sf.py(),
            None => float_repr((spline.x.len() * spline.y.len()) as f64 * (0.1 * 0.1)),
        };
        fs::write(self.path.join(&info), format!("{}\n{}\n{}\n", spline.kx, spline.ky, sf))?;
        self.connect_text(x.quantity_sym(), &format!("{name}.x"));
        self.connect_text(y.quantity_sym(), &format!("{name}.y"));
        self.connect_text(z.quantity_sym(), &format!("{name}.z"));
        Ok(())
    }

    /// Sizes (na, ny, nb, nu) of an ARX model after checking its shape.
    fn arx_sizes(p: &ArxModel) -> Result<(usize, usize, usize, usize)> {
        let na = p.a.len();
        let ny = p.a.first().map(|row| row.len()).unwrap_or(0);
        if !is_rectangular(&p.a) || ny == 0 {
            return Err(model_error("a dimension must be (na,ny)"));
        }
        if ny != p.b.len() {
            return Err(model_error("b (ny x (nb,nu)) dimension must by consistent with a matrix (na,ny)"));
        }
        let nb = p.b[0].len();
        let nu = p.b[0].first().map(|row| row.len()).unwrap_or(0);
        if nb == 0 || nu == 0 || p.b.iter().any(|out| out.len() != nb || out.iter().any(|row| row.len() != nu)) {
            return Err(model_error("b dimension must be (ny,nb,nu)"));
        }
        if !p.c.is_empty() && p.c.len() != ny {
            return Err(model_error(format!("c (ny) dimension must be length {ny}")));
        }
        Ok((na, ny, nb, nu))
    }

    fn arx_object(&mut self, p: &ArxModel, y: &[Sym], u: &[Sym]) -> Result<()> {
        let (na, ny, nb, nu) = Gekko::arx_sizes(p)?;
        if y.len() != ny {
            return Err(model_error(format!("arx input y must be an array of length {ny}")));
        }
        if u.len() != nu {
            return Err(model_error(format!("arx input u must be an array of length {nu}")));
        }
        let name = self.object_name("sysa");
        self.objects.push(format!("{name} = arx"));
        let header = format!("{nu} !inputs \n{ny} !outputs \n{nb} !number of input terms \n{na} !number of output terms \n");
        self.extra_file(&format!("{name}.txt"), header)?;
        self.extra_file(&format!("{name}.alpha.txt"), matrix_text(&p.a, ", "))?;
        let mut beta = String::new();
        for output in &p.b {
            beta.push_str(&matrix_text(output, ", "));
        }
        self.extra_file(&format!("{name}.beta.txt"), beta)?;
        let c = if p.c.is_empty() { vec![0.0; ny] } else { p.c.clone() };
        self.extra_file(&format!("{name}.gamma.txt"), vector_text(&c))?;
        for (i, sym) in u.iter().enumerate() {
            let target = if nu == 1 { format!("{name}.u") } else { format!("{name}.u[{}]", i + 1) };
            self.connect_text(*sym, &target);
        }
        for (i, sym) in y.iter().enumerate() {
            let target = if ny == 1 { format!("{name}.y") } else { format!("{name}.y[{}]", i + 1) };
            self.connect_text(*sym, &target);
        }
        Ok(())
    }

    /// Add an ARX time-series model with new outputs and inputs (`m.arx`).
    /// Returns the output variables and the input parameters.
    pub fn arx(&mut self, p: &ArxModel) -> Result<(Vec<Var>, Vec<Param>)> {
        let (_, ny, _, nu) = Gekko::arx_sizes(p)?;
        let y: Vec<Var> = (0..ny).map(|_| self.var(())).collect();
        let u: Vec<Param> = (0..nu).map(|_| self.param(())).collect();
        let y_syms: Vec<Sym> = y.iter().map(|v| v.sym()).collect();
        let u_syms: Vec<Sym> = u.iter().map(|v| v.sym()).collect();
        self.arx_object(p, &y_syms, &u_syms)?;
        Ok((y, u))
    }

    /// Add an ARX time-series model between existing outputs `y` and
    /// inputs `u` (`m.arx(p, y, u)`).
    pub fn arx_with<Y: Quantity, U: Quantity>(&mut self, p: &ArxModel, y: &[Y], u: &[U]) -> Result<()> {
        let y_syms: Vec<Sym> = y.iter().map(|v| v.quantity_sym()).collect();
        let u_syms: Vec<Sym> = u.iter().map(|v| v.quantity_sym()).collect();
        self.arx_object(p, &y_syms, &u_syms)
    }

    /// Make `y` the value `u` had `steps` time points earlier (`m.delay`).
    pub fn delay(&mut self, u: impl Into<Expr>, y: impl Into<Expr>, steps: usize) -> Result<()> {
        if steps < 1 {
            return Err(model_error("Gekko delay number of steps must be a positive integer >=1"));
        }
        let uin = self.input(u.into());
        let yin = self.input(y.into());
        let mut b = vec![vec![0.0]; steps];
        b[steps - 1][0] = 1.0;
        let p = ArxModel { a: vec![vec![0.0]], b: vec![b], c: vec![0.0] };
        self.arx_object(&p, &[yin], &[uin])
    }

    /// Add a linear model in state-space form (`m.state_space`). Returns
    /// the states, the outputs and the inputs.
    pub fn state_space(&mut self, ss: &StateSpace) -> Result<(Vec<Sv>, Vec<Cv>, Vec<Mv>)> {
        let n = ss.a.len();
        let m = ss.b.first().map(|row| row.len()).unwrap_or(0);
        let p = ss.c.len();
        let shape = |matrix: &[Vec<f64>], rows: usize, columns: usize| {
            matrix.len() == rows && matrix.iter().all(|row| row.len() == columns)
        };
        if !shape(&ss.a, n, n) || !shape(&ss.b, n, m) || !shape(&ss.c, p, n) {
            return Err(model_error("Inconsistent matrix sizes."));
        }
        if let Some(d) = &ss.d {
            if !shape(d, p, m) {
                return Err(model_error("Inconsistent matrix size for D (pxm)."));
            }
        }
        if let Some(e) = &ss.e {
            if !shape(e, n, n) {
                return Err(model_error("Inconsistent matrix size for E (nxn)."));
            }
        }
        let name = self.object_name("statespace");
        self.objects.push(format!("{name} = lti"));
        let header = format!(
            "{}{}{m} !inputs \n{n} !states \n{p} !outputs \n",
            if ss.dense { "dense, " } else { "sparse, " },
            if ss.discrete { "discrete \n" } else { "continuous \n" }
        );
        self.extra_file(&format!("{name}.txt"), header)?;
        // nonzero entries as row, column, value, column by column
        let entries = |matrix: &[Vec<f64>]| -> Vec<Vec<f64>> {
            let columns = matrix.first().map(|row| row.len()).unwrap_or(0);
            let mut out = Vec::new();
            for j in 0..columns {
                for (i, row) in matrix.iter().enumerate() {
                    if row[j] != 0.0 {
                        out.push(vec![(i + 1) as f64, (j + 1) as f64, row[j]]);
                    }
                }
            }
            out
        };
        let mut matrices: Vec<(&str, &Vec<Vec<f64>>)> = vec![("a", &ss.a), ("b", &ss.b), ("c", &ss.c)];
        if let Some(d) = &ss.d {
            matrices.push(("d", d));
        }
        if let Some(e) = &ss.e {
            matrices.push(("e", e));
        }
        for (letter, matrix) in matrices {
            let text = if ss.dense { matrix_text(matrix, " ") } else { matrix_text(&entries(matrix), " ") };
            self.extra_file(&format!("{name}.{letter}.txt"), text)?;
        }
        let x: Vec<Sv> = (0..n).map(|_| self.sv(())).collect();
        let y: Vec<Cv> = (0..p).map(|_| self.cv(())).collect();
        let u: Vec<Mv> = (0..m).map(|_| self.mv(())).collect();
        for (i, v) in x.iter().enumerate() {
            self.connect_text(v.sym(), &format!("{name}.x[{}]", i + 1));
        }
        for (i, v) in u.iter().enumerate() {
            self.connect_text(v.sym(), &format!("{name}.u[{}]", i + 1));
        }
        for (i, v) in y.iter().enumerate() {
            self.connect_text(v.sym(), &format!("{name}.y[{}]", i + 1));
        }
        Ok((x, y, u))
    }

    /// Rows, columns and the matrices of `axb` as they are written.
    fn axb_shape(spec: &Axb) -> Result<(usize, usize, Vec<Vec<f64>>, Vec<Vec<f64>>)> {
        if !matches!(spec.etype, '=' | '<' | '>') {
            return Err(model_error("etype must start with either, '=', '<', or '>'"));
        }
        if !is_rectangular(&spec.a) || !is_rectangular(&spec.b) || spec.a.is_empty() {
            return Err(model_error("Each input (A and b) must be a list of rows of the same length"));
        }
        if spec.sparse {
            let a = transpose(&spec.a);
            let b = transpose(&spec.b);
            let r_max = a.iter().map(|row| row[0]).fold(0.0, f64::max) as usize;
            let c_max = a.iter().map(|row| row[1]).fold(0.0, f64::max) as usize;
            Ok((r_max, c_max, a, b))
        } else {
            let r_max = spec.a.len();
            let c_max = spec.a[0].len();
            if spec.b[0].len() != r_max {
                return Err(model_error("The number of A matrix rows and b vector size must be the same"));
            }
            Ok((r_max, c_max, spec.a.clone(), spec.b[0].iter().map(|v| vec![*v]).collect()))
        }
    }

    fn axb_object(&mut self, spec: &Axb, x: &[Sym]) -> Result<()> {
        let (r_max, c_max, a, b) = Gekko::axb_shape(spec)?;
        if x.len() != c_max {
            return Err(model_error("Optional x must have same length as number of A columns"));
        }
        let name = self.object_name("axb");
        self.objects.push(format!("{name} = axb"));
        let header = format!(
            "{}Ax{}b\n{r_max} ! m = number of rows of A and b size \n{c_max} ! n = number of cols of A and x size \n",
            if spec.sparse { "sparse, " } else { "dense, " },
            spec.etype
        );
        self.extra_file(&format!("{name}.txt"), header)?;
        self.extra_file(&format!("{name}.a.txt"), matrix_text(&a, ","))?;
        self.extra_file(&format!("{name}.b.txt"), matrix_text(&b, ","))?;
        for (i, sym) in x.iter().enumerate() {
            self.connect_text(*sym, &format!("{name}.x[{}]", i + 1));
        }
        Ok(())
    }

    /// Add linear equations or inequalities with new variables (`m.axb`).
    /// Returns the variables.
    pub fn axb(&mut self, spec: &Axb) -> Result<Vec<Var>> {
        let (_, c_max, _, _) = Gekko::axb_shape(spec)?;
        let x: Vec<Var> = (0..c_max).map(|_| self.var(())).collect();
        let syms: Vec<Sym> = x.iter().map(|v| v.sym()).collect();
        self.axb_object(spec, &syms)?;
        Ok(x)
    }

    /// Add linear equations or inequalities in existing parameters or
    /// variables `x` (`m.axb(A, b, x)`).
    pub fn axb_with<Q: Quantity>(&mut self, spec: &Axb, x: &[Q]) -> Result<()> {
        let syms: Vec<Sym> = x.iter().map(|v| v.quantity_sym()).collect();
        self.axb_object(spec, &syms)
    }

    /// Number of variables and the matrices of `qobj` as they are written.
    fn qobj_shape(spec: &Qobj) -> Result<(usize, Option<usize>, Vec<Vec<f64>>, Vec<Vec<f64>>)> {
        if !is_rectangular(&spec.a) || !is_rectangular(&spec.b) || spec.b.is_empty() {
            return Err(model_error("QOBJ inputs must be lists of rows of the same length"));
        }
        let b: Vec<Vec<f64>> =
            if spec.sparse { transpose(&spec.b) } else { spec.b[0].iter().map(|v| vec![*v]).collect() };
        if spec.sparse && spec.b.len() != 2 {
            return Err(model_error("The b vector must be in COO form as [row,value] with 2 rows"));
        }
        // Python writes the transpose of A in both forms
        let a = transpose(&spec.a);
        let mut columns = None;
        if !spec.a.is_empty() {
            if spec.sparse {
                if spec.a.len() != 3 {
                    return Err(model_error("The A matrix must be in COO form as [row,col,value] with 3 rows"));
                }
                columns = Some(a.iter().map(|row| row[1]).fold(0.0, f64::max) as usize);
            } else {
                if spec.a.len() != spec.a[0].len() {
                    return Err(model_error("QOBJ: A matrix must have same number of rows and columns"));
                }
                columns = Some(spec.a.len());
            }
        }
        let nx = if spec.sparse { b.iter().map(|row| row[0]).fold(0.0, f64::max) as usize } else { b.len() };
        Ok((nx, columns, a, b))
    }

    fn qobj_object(&mut self, spec: &Qobj, x: &[Sym], given: bool) -> Result<()> {
        let (nx, columns, a, b) = Gekko::qobj_shape(spec)?;
        if given {
            if x.len() != nx {
                let text = if spec.sparse {
                    "Optional x must have same dimension as sparse b"
                } else {
                    "Optional x must have same dimension as b"
                };
                return Err(model_error(text));
            }
            if columns.is_some_and(|c| c != x.len()) {
                return Err(model_error("Optional x must have same dimension as A"));
            }
        }
        let name = self.object_name("qobj");
        self.objects.push(format!("{name} = qobj"));
        let header = format!(
            "{}{}{} ! n = number of variables \n",
            if spec.sparse { "sparse, " } else { "dense, " },
            if spec.maximize { "maximize\n" } else { "minimize\n" },
            x.len()
        );
        self.extra_file(&format!("{name}.txt"), header)?;
        if !spec.a.is_empty() {
            self.extra_file(&format!("{name}.a.txt"), matrix_text(&a, ","))?;
        }
        self.extra_file(&format!("{name}.b.txt"), matrix_text(&b, ","))?;
        for (i, sym) in x.iter().enumerate() {
            self.connect_text(*sym, &format!("{name}.x[{}]", i + 1));
        }
        Ok(())
    }

    /// Add a quadratic objective with new variables (`m.qobj`). Returns
    /// the variables.
    pub fn qobj(&mut self, spec: &Qobj) -> Result<Vec<Var>> {
        let (nx, _, _, _) = Gekko::qobj_shape(spec)?;
        let x: Vec<Var> = (0..nx).map(|_| self.var(())).collect();
        let syms: Vec<Sym> = x.iter().map(|v| v.sym()).collect();
        self.qobj_object(spec, &syms, false)?;
        Ok(x)
    }

    /// Add a quadratic objective in existing parameters or variables `x`
    /// (`m.qobj(b, A, x)`).
    pub fn qobj_with<Q: Quantity>(&mut self, spec: &Qobj, x: &[Q]) -> Result<()> {
        let syms: Vec<Sym> = x.iter().map(|v| v.quantity_sym()).collect();
        self.qobj_object(spec, &syms, true)
    }
}
