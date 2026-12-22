//! Trained machine learning models as GEKKO expressions (`gekko.ML` in Python).
//!
//! Python's `ML.py` takes a trained scikit-learn, GPflow or Keras object and
//! writes its prediction as intermediates and equations of a model, so that
//! the prediction can be an objective or a constraint. Rust cannot read
//! those Python objects, so every type of this module takes the trained
//! model as **plain data** (the numbers `ML.py` reads from the object) and
//! builds the same intermediates, variables, equations and objects in the
//! same order. The model file is the one Python writes for the same model.
//!
//! ```no_run
//! use gekko::ml::{MlModel, Predictor};
//! use gekko::prelude::*;
//!
//! fn main() -> Result<(), GekkoError> {
//!     // a model exported with tools/export_sklearn.py
//!     let text = std::fs::read_to_string("svr.json")?;
//!     let model = MlModel::from_json_str(&text)?;
//!     let mut m = Gekko::new();
//!     let x1 = m.var(Init::value(0.5).lb(0).ub(1));
//!     let x2 = m.var(Init::value(0.5).lb(0).ub(1));
//!     let y = model.predict_dyn(&mut m, &[x1.into(), x2.into()])?.one()?;
//!     m.minimize(y);
//!     m.solve(Disp::Off)?;
//!     m.cleanup();
//!     Ok(())
//! }
//! ```
//!
//! # Types
//!
//! | Python | Rust | JSON `type` |
//! |---|---|---|
//! | `Gekko_GPR` | [`GekkoGpr`], kernels [`Kernel`] | `gpr` |
//! | `Gekko_SVR` | [`GekkoSvr`] | `svr` |
//! | `Gekko_NN_Sklearn`, `GekkoDense_sk` | [`GekkoNnSklearn`], [`DenseLayer`] | `nn_sklearn` |
//! | `Gekko_NN_TF`, `GekkoDense_tf` | [`GekkoNnTf`], [`DenseLayer`] | `nn_tf` |
//! | `Gekko_Scaled_Model` | [`GekkoScaledModel`], [`Scaler`] | `scaled` |
//! | `Gekko_LinearRegression` | [`GekkoLinearRegression`] | `linear_regression` |
//! | `Gekko_DecisionTree` | [`GekkoDecisionTree`], [`TreeData`] | `decision_tree` |
//! | `Gekko_RandomForest` | [`GekkoRandomForest`] | `random_forest` |
//! | `Gekko_GradientBooster` | [`GekkoGradientBooster`] | `gradient_booster` |
//! | `Gekko_LinearTree` | [`GekkoLinearTree`] | `linear_tree` |
//! | `Delta` | [`Delta`] | `delta` |
//! | `Bootstrap` | [`Bootstrap`] | `bootstrap` |
//! | `Conformist` | [`Conformist`] | `conformist` |
//!
//! In Python a model keeps the GEKKO model it was made for (`self.m`). Here
//! the GEKKO model is an argument of `predict`.
//!
//! # JSON schema, version 1
//!
//! `tools/export_sklearn.py` writes this from a trained model. Every model
//! is one object:
//!
//! ```text
//! {"format": "gekko-ml", "version": 1, "type": "<type>", ...}
//! ```
//!
//! `format` and `version` may be left out of a model that is nested in
//! another one. A number written without a decimal point or exponent is an
//! integer and is written into the GEKKO model as Python writes an `int`
//! (`2`, not `2.0`): scikit-learn keeps the Python type of a fixed
//! hyperparameter, and `ML.py` passes it into the text. `vector` is an
//! array of numbers (one number is read as a vector of one), `matrix` an
//! array of rows.
//!
//! * `gpr`: `alpha` vector (`alpha_`), `x_train` matrix (`X_train_`),
//!   `l_inv` matrix (`numpy.linalg.inv(L_)`, which `ML.py` computes) or
//!   `l` matrix (`L_`, inverted here when `l_inv` is absent),
//!   `y_train_std` and `y_train_mean` numbers (1.0 and 0.0 when left out or
//!   when `normalize_y` is false), `kernel` object (`kernel_`):
//!   * `{"type": "rbf", "length_scale": number or vector}`
//!   * `{"type": "matern", "length_scale": number or vector, "nu": 0.5, 1.5 or 2.5}`
//!   * `{"type": "constant", "constant_value": number}`
//!   * `{"type": "white", "noise_level": number}`
//!   * `{"type": "rational_quadratic", "alpha": number, "length_scale": number}`
//!   * `{"type": "exp_sine_squared", "periodicity": number, "length_scale": number}`
//!   * `{"type": "dot_product", "sigma_0": number}`
//!   * `{"type": "sum", "k1": kernel, "k2": kernel}`
//!   * `{"type": "product", "k1": kernel, "k2": kernel}`
//!   * `{"type": "exponentiation", "kernel": kernel, "exponent": number}`
//! * `svr`: `kernel` (`"rbf"`, `"poly"`, `"linear"` or `"sigmoid"`),
//!   `dual_coef` vector (`dual_coef_[0]`), `intercept` (`intercept_[0]`),
//!   `gamma` (`_gamma`), `support_vectors` matrix, `degree`, `coef0`,
//!   `epsilon`.
//! * `nn_sklearn`: `coefs` array of matrices (`coefs_`, inputs by outputs),
//!   `intercepts` array of vectors, `activation` text, `dtype`
//!   (`"float64"`, or `"float32"` for single precision weights).
//! * `nn_tf`: `layers` array of `{"name", "weights" matrix (inputs by
//!   outputs), "bias" vector, "activation"}`, `dtype` (`"float32"` unless
//!   given). A layer whose name contains `dropout` or `input` is skipped,
//!   as Python skips it, and needs only its name.
//! * `scaled`: `model` (any model), `scaler_x` and `scaler_y`: `null`,
//!   `{"type": "standard", "mean": vector, "scale": vector}` or
//!   `{"type": "minmax", "data_min": vector, "data_max": vector}`.
//! * `linear_regression`: `coef` vector (`coef_[0]`), `intercept`
//!   (`intercept_[0]`).
//! * `decision_tree`: `tree` object with the arrays of `tree_`:
//!   `children_left`, `children_right`, `feature`, `threshold`, `value`
//!   (one number per node: `value[i].flatten()[0]`), `n_node_samples`.
//!   Optional `ifo` (2 or 3, default 2) and `eps` (default 0.001), the
//!   arguments of the Python class.
//! * `random_forest`: `estimators` array of tree objects, `ifo`, `eps`.
//! * `gradient_booster`: `f0` (`init_.constant_[0][0]`), `learning_rate`,
//!   `estimators` array of tree objects (`estimators_[:, 0]`), `ifo`, `eps`.
//! * `linear_tree`: `nodes` array from `summary()`: a split is
//!   `{"id", "col", "th", "children": [left, right]}`, a leaf is
//!   `{"id", "coef" vector, "intercept"}`. Optional `ifo` and `eps`
//!   (default 0).
//! * `delta`: `model`, `x` matrix (the training inputs), `s` number,
//!   optional `g` matrix (`numpy.linalg.inv(X.T @ X)`, computed here when
//!   absent).
//! * `bootstrap`: `models` array of models.
//! * `conformist`: `model`, `u` number.
//!
//! # Differences from Python
//!
//! * `gpflow_to_sklearn` is not ported: it trains a scikit-learn model.
//!   Export the scikit-learn model that it returns.
//! * The inverse of the Cholesky factor (`l_inv`) and of `X'X` (`g`) are
//!   read from the JSON so that the digits are NumPy's. Computed here from
//!   `l` or `x` they are equal to rounding, not to the last digit.
//! * Student's t for [`Delta`] is computed in this module (SciPy's
//!   `t.isf` in Python). [`DeltaArgs::t`] gives the value directly.
//! * The number of inputs is checked against the model. Python reads
//!   past the end (an `IndexError`) or silently ignores extra features.
//! * A tree without a split, a Matern kernel with `nu` other than 0.5, 1.5
//!   or 2.5 and an SVR kernel other than the four above return an error.
//!   Python writes a model that cannot be solved, or a constant.
//! * What Python does wrongly is kept, so that both give the same model,
//!   and a warning is added to `Gekko::warnings` where it is known (the
//!   list is emptied by the next solve): see
//!   [`Kernel::is_flattened_exactly`] and [`DenseLayer::activation`].
//! * A wrapper asks its model for a standard deviation through
//!   [`Predictor::predict_std_dyn`]. For a tree that is the share of the
//!   training samples in the leaf, as in Python, where the second argument
//!   of `predict` is `return_proba`. For a linear tree it is an error;
//!   Python returns the conditions of the leaves there.
//! * [`Prediction`] stands for what Python returns as one item or as a
//!   list (a network returns a list of its output nodes).

use std::fmt;
use std::ops::{Add, Mul};

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Operand};
use crate::json::Json;
use crate::model::Gekko;
use crate::num::{float_repr, Num};
use crate::vars::{Intermediate, Var};

/// Name of the JSON format this module reads.
pub const FORMAT: &str = "gekko-ml";
/// Version of the JSON format this module reads.
pub const VERSION: i64 = 1;

fn model_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Model(text.into())
}

fn unsupported(text: impl Into<String>) -> GekkoError {
    GekkoError::Unsupported(text.into())
}

fn e(n: Num) -> Expr {
    Expr::from(n)
}

// ------------------------------------------------------------ numpy's ways

/// `m.sum` of a NumPy array in Python: one expression `(((0+a)+b)+c)` for
/// up to 1000 terms and less than 15000 characters, otherwise a sum object.
fn np_sum(m: &mut Gekko, items: Vec<Expr>) -> Expr {
    if items.len() <= 1000 {
        let total: Expr = items.iter().sum();
        if m.text(&total).len() < 15000 {
            return total;
        }
    }
    m.sum(items).into()
}

/// `numpy.dot` of two object vectors: `a0*b0 + a1*b1 + ...` without a
/// leading zero.
fn np_dot(a: &[Expr], b: &[Expr]) -> Result<Expr> {
    if a.len() != b.len() || a.is_empty() {
        return Err(model_error(format!("shapes ({},) and ({},) not aligned", a.len(), b.len())));
    }
    let mut total = &a[0] * &b[0];
    for (x, y) in a.iter().zip(b).skip(1) {
        total = total + x * y;
    }
    Ok(total)
}

fn exprs(values: &[Num]) -> Vec<Expr> {
    values.iter().map(|v| e(*v)).collect()
}

fn check_inputs(x: &[Expr], features: usize, what: &str) -> Result<()> {
    if x.len() != features || x.is_empty() {
        return Err(model_error(format!("{what}: {} inputs given, the model has {features} features", x.len())));
    }
    Ok(())
}

/// Text of a single precision number as NumPy's `str(numpy.float32)`.
fn float32_repr(x: f32) -> String {
    if !x.is_finite() || x == 0.0 {
        return float_repr(x as f64);
    }
    let sci = format!("{:e}", x);
    let (mantissa, exponent) = sci.split_once('e').expect("exponent form");
    let exponent: i32 = exponent.parse().expect("exponent");
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let count = digits.len() as i32;
    let mut out = String::new();
    if x < 0.0 {
        out.push('-');
    }
    if !(-4..16).contains(&exponent) {
        out.push_str(&digits[..1]);
        if count > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exponent.abs()));
    } else if exponent < 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-exponent - 1) as usize));
        out.push_str(&digits);
    } else if count <= exponent + 1 {
        out.push_str(&digits);
        out.push_str(&"0".repeat((exponent + 1 - count) as usize));
        out.push_str(".0");
    } else {
        let split = (exponent + 1) as usize;
        out.push_str(&digits[..split]);
        out.push('.');
        out.push_str(&digits[split..]);
    }
    out
}

// ------------------------------------------------------------ linear algebra

/// Inverse of a lower triangular matrix by forward substitution.
#[allow(clippy::needless_range_loop)]
pub fn invert_lower(l: &[Vec<f64>]) -> Result<Vec<Vec<f64>>> {
    let n = l.len();
    if l.iter().any(|row| row.len() != n) {
        return Err(model_error("the Cholesky factor must be square"));
    }
    let mut inv = vec![vec![0.0; n]; n];
    for j in 0..n {
        for i in j..n {
            if l[i][i] == 0.0 {
                return Err(model_error("the Cholesky factor is singular"));
            }
            let mut total = if i == j { 1.0 } else { 0.0 };
            for k in j..i {
                total -= l[i][k] * inv[k][j];
            }
            inv[i][j] = total / l[i][i];
        }
    }
    Ok(inv)
}

/// Inverse of a square matrix by elimination with partial pivoting.
pub fn invert(a: &[Vec<f64>]) -> Result<Vec<Vec<f64>>> {
    let n = a.len();
    if a.iter().any(|row| row.len() != n) {
        return Err(model_error("Last 2 dimensions of the array must be square"));
    }
    let mut w: Vec<Vec<f64>> = a
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut r = row.clone();
            r.extend((0..n).map(|j| if i == j { 1.0 } else { 0.0 }));
            r
        })
        .collect();
    for col in 0..n {
        let pivot = (col..n).max_by(|a, b| w[*a][col].abs().total_cmp(&w[*b][col].abs())).expect("a row");
        if w[pivot][col] == 0.0 {
            return Err(model_error("Singular matrix"));
        }
        w.swap(col, pivot);
        let d = w[col][col];
        for v in w[col].iter_mut() {
            *v /= d;
        }
        for row in 0..n {
            if row != col && w[row][col] != 0.0 {
                let f = w[row][col];
                let pivot_row = w[col].clone();
                for (v, p) in w[row].iter_mut().zip(&pivot_row) {
                    *v -= f * p;
                }
            }
        }
    }
    Ok(w.into_iter().map(|row| row[n..].to_vec()).collect())
}

fn ln_gamma(x: f64) -> f64 {
    // Lanczos approximation, g = 7, 9 terms
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let t = x + 7.5;
    let mut a = C[0];
    for (i, c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Regularized incomplete beta function I_x(a, b) by its continued fraction.
fn incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if x > (a + 1.0) / (a + b + 2.0) {
        return 1.0 - incomplete_beta(b, a, 1.0 - x);
    }
    let front = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp() / a;
    let tiny = 1e-300;
    let mut c = 1.0;
    let mut d = 1.0 - (a + b) * x / (a + 1.0);
    d = if d.abs() < tiny { 1.0 / tiny } else { 1.0 / d };
    let mut h = d;
    for k in 1..500 {
        let k = k as f64;
        let even = k * (b - k) * x / ((a + 2.0 * k - 1.0) * (a + 2.0 * k));
        d = 1.0 + even * d;
        d = if d.abs() < tiny { 1.0 / tiny } else { 1.0 / d };
        c = 1.0 + even / c;
        if c.abs() < tiny {
            c = tiny;
        }
        h *= d * c;
        let odd = -(a + k) * (a + b + k) * x / ((a + 2.0 * k) * (a + 2.0 * k + 1.0));
        d = 1.0 + odd * d;
        d = if d.abs() < tiny { 1.0 / tiny } else { 1.0 / d };
        c = 1.0 + odd / c;
        if c.abs() < tiny {
            c = tiny;
        }
        let step = d * c;
        h *= step;
        if (step - 1.0).abs() < 1e-16 {
            break;
        }
    }
    front * h
}

/// Upper tail probability of Student's t distribution with `df` degrees of
/// freedom: P(T > t).
pub fn student_t_sf(t: f64, df: f64) -> f64 {
    let tail = 0.5 * incomplete_beta(0.5 * df, 0.5, df / (df + t * t));
    if t >= 0.0 {
        tail
    } else {
        1.0 - tail
    }
}

/// The value that Student's t exceeds with probability `q`
/// (`scipy.stats.t.isf(q, df)`). NaN for `q` outside (0, 1) or `df` not
/// positive.
pub fn student_t_isf(q: f64, df: f64) -> f64 {
    if q.is_nan() || df.is_nan() || q <= 0.0 || q >= 1.0 || df <= 0.0 {
        return f64::NAN;
    }
    if q == 0.5 {
        return 0.0;
    }
    if q > 0.5 {
        return -student_t_isf(1.0 - q, df);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    while student_t_sf(hi, df) > q && hi < 1e300 {
        lo = hi;
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mid == lo || mid == hi {
            break;
        }
        if student_t_sf(mid, df) > q {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

// --------------------------------------------------------------------- JSON

fn parse_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Parse(format!("gekko-ml: {}", text.into()))
}

fn field<'a>(json: &'a Json, key: &str) -> Result<&'a Json> {
    match json.get(key) {
        Some(Json::Null) | None => Err(parse_error(format!("\"{key}\" is missing"))),
        Some(value) => Ok(value),
    }
}

fn optional<'a>(json: &'a Json, key: &str) -> Option<&'a Json> {
    json.get(key).filter(|v| **v != Json::Null)
}

fn to_num(json: &Json, key: &str) -> Result<Num> {
    match json {
        Json::Number(v, true) if v.abs() < 9.0e15 => Ok(Num::Int(*v as i64)),
        Json::Number(v, _) => Ok(Num::Float(*v)),
        Json::Bool(b) => Ok(Num::Int(*b as i64)),
        _ => Err(parse_error(format!("\"{key}\" must be a number"))),
    }
}

fn num(json: &Json, key: &str) -> Result<Num> {
    to_num(field(json, key)?, key)
}

fn num_or(json: &Json, key: &str, default: Num) -> Result<Num> {
    match optional(json, key) {
        Some(value) => to_num(value, key),
        None => Ok(default),
    }
}

fn to_vector(json: &Json, key: &str) -> Result<Vec<Num>> {
    match json {
        Json::Array(items) => items.iter().map(|v| to_num(v, key)).collect(),
        other => Ok(vec![to_num(other, key)?]),
    }
}

fn vector(json: &Json, key: &str) -> Result<Vec<Num>> {
    to_vector(field(json, key)?, key)
}

fn to_matrix(json: &Json, key: &str) -> Result<Vec<Vec<Num>>> {
    let rows = json.as_array().ok_or_else(|| parse_error(format!("\"{key}\" must be an array of rows")))?;
    let rows: Vec<Vec<Num>> = rows.iter().map(|row| to_vector(row, key)).collect::<Result<_>>()?;
    if rows.windows(2).any(|pair| pair[0].len() != pair[1].len()) {
        return Err(parse_error(format!("the rows of \"{key}\" must have one length")));
    }
    Ok(rows)
}

fn matrix(json: &Json, key: &str) -> Result<Vec<Vec<Num>>> {
    to_matrix(field(json, key)?, key)
}

fn text<'a>(json: &'a Json, key: &str) -> Result<&'a str> {
    field(json, key)?.as_str().ok_or_else(|| parse_error(format!("\"{key}\" must be text")))
}

fn array<'a>(json: &'a Json, key: &str) -> Result<&'a [Json]> {
    field(json, key)?.as_array().ok_or_else(|| parse_error(format!("\"{key}\" must be an array")))
}

fn ints(json: &Json, key: &str) -> Result<Vec<i64>> {
    Ok(vector(json, key)?.iter().map(|v| v.as_f64() as i64).collect())
}

fn floats(rows: &[Vec<Num>]) -> Vec<Vec<f64>> {
    rows.iter().map(|row| row.iter().map(|v| v.as_f64()).collect()).collect()
}

fn nums(rows: Vec<Vec<f64>>) -> Vec<Vec<Num>> {
    rows.into_iter().map(|row| row.into_iter().map(Num::Float).collect()).collect()
}

/// Check `format`, `version` and `type` of a model object.
fn check_head(json: &Json, kind: &str) -> Result<()> {
    if !matches!(json, Json::Object(_)) {
        return Err(parse_error("a model must be a JSON object"));
    }
    if let Some(format) = optional(json, "format") {
        if format.as_str() != Some(FORMAT) {
            return Err(parse_error(format!("\"format\" must be \"{FORMAT}\"")));
        }
    }
    if let Some(version) = optional(json, "version") {
        if version.as_f64() != Some(VERSION as f64) {
            return Err(unsupported(format!(
                "gekko-ml: version {} is not supported, this crate reads version {VERSION}",
                version.as_f64().map(|v| Num::Float(v).py()).unwrap_or_else(|| "?".to_string()).trim_end_matches(".0")
            )));
        }
    }
    let found = text(json, "type")?;
    if found != kind {
        return Err(parse_error(format!("\"type\" is \"{found}\", expected \"{kind}\"")));
    }
    Ok(())
}

fn is_float32(json: &Json, default: bool) -> Result<bool> {
    match optional(json, "dtype").map(|v| v.as_str()) {
        None => Ok(default),
        Some(Some("float32")) => Ok(true),
        Some(Some("float64")) => Ok(false),
        Some(_) => Err(parse_error("\"dtype\" must be \"float32\" or \"float64\"")),
    }
}

// --------------------------------------------------------------- prediction

/// What `predict` of a model returns in Python: one item, or a list.
#[derive(Clone, Debug)]
pub enum Prediction {
    /// One expression.
    One(Expr),
    /// A list of expressions, as a neural network with its output nodes.
    Many(Vec<Expr>),
}

impl Prediction {
    /// The single expression. An error for a list: Python's wrappers
    /// (`Delta`, `Bootstrap`, `Conformist`) do not work with a model that
    /// returns a list either.
    pub fn one(self) -> Result<Expr> {
        match self {
            Prediction::One(expr) => Ok(expr),
            Prediction::Many(_) => Err(unsupported(
                "the model returns a list of predictions where a single prediction is needed",
            )),
        }
    }

    /// Every expression, in order.
    pub fn into_vec(self) -> Vec<Expr> {
        match self {
            Prediction::One(expr) => vec![expr],
            Prediction::Many(list) => list,
        }
    }
}

/// A model that predicts from inputs: what the wrappers ([`GekkoScaledModel`],
/// [`Delta`], [`Bootstrap`], [`Conformist`]) wrap.
pub trait Predictor: fmt::Debug {
    /// `model.predict(x)` in Python.
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction>;

    /// `model.predict(x, True)` in Python: the prediction and its
    /// uncertainty. An error for a model whose Python `predict` does not
    /// take or does not honour the second argument.
    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)>;
}

// ------------------------------------------------------------------ kernels

/// A kernel of a Gaussian process (`sklearn.gaussian_process.kernels`).
///
/// Kernels combine with `+` and `*` as in scikit-learn.
#[derive(Clone, Debug, PartialEq)]
pub enum Kernel {
    /// Radial basis function. One length scale, or one per feature.
    Rbf {
        /// Length scale: one number, or one per feature.
        length_scale: Vec<Num>,
    },
    /// Matern kernel with `nu` 0.5, 1.5 or 2.5.
    Matern {
        /// Length scale: one number, or one per feature.
        length_scale: Vec<Num>,
        /// Smoothness: 0.5, 1.5 or 2.5.
        nu: Num,
    },
    /// A constant.
    Constant {
        /// The constant.
        constant_value: Num,
    },
    /// Noise: its level for a point with itself, 0 between two points.
    White {
        /// Noise level.
        noise_level: Num,
    },
    /// Rational quadratic kernel.
    RationalQuadratic {
        /// Scale mixture parameter.
        alpha: Num,
        /// Length scale.
        length_scale: Num,
    },
    /// Periodic kernel.
    ExpSineSquared {
        /// Period.
        periodicity: Num,
        /// Length scale.
        length_scale: Num,
    },
    /// Dot product kernel.
    DotProduct {
        /// Inhomogeneity.
        sigma_0: Num,
    },
    /// `k1 + k2`
    Sum(Box<Kernel>, Box<Kernel>),
    /// `k1 * k2`
    Product(Box<Kernel>, Box<Kernel>),
    /// `kernel ** exponent`
    Exponentiation {
        /// The kernel that is raised.
        kernel: Box<Kernel>,
        /// The power.
        exponent: Num,
    },
}

impl Add for Kernel {
    type Output = Kernel;
    fn add(self, rhs: Kernel) -> Kernel {
        Kernel::Sum(Box::new(self), Box::new(rhs))
    }
}

impl Mul for Kernel {
    type Output = Kernel;
    fn mul(self, rhs: Kernel) -> Kernel {
        Kernel::Product(Box::new(self), Box::new(rhs))
    }
}

/// One function of a flattened kernel: a basic kernel, or a kernel that is
/// raised to a power as a whole.
#[derive(Clone, Debug)]
enum KernelFn {
    Leaf(Kernel),
    Nested(FlatKernel),
}

/// A kernel as `Gekko_GPR_Kernel` holds it: a sum of products of functions,
/// raised to a power.
#[derive(Clone, Debug)]
struct FlatKernel {
    functions: Vec<Vec<KernelFn>>,
    exponent: Num,
}

impl Kernel {
    /// RBF kernel with one length scale.
    pub fn rbf(length_scale: impl Into<Num>) -> Kernel {
        Kernel::Rbf { length_scale: vec![length_scale.into()] }
    }

    /// Matern kernel with one length scale.
    pub fn matern(length_scale: impl Into<Num>, nu: impl Into<Num>) -> Kernel {
        Kernel::Matern { length_scale: vec![length_scale.into()], nu: nu.into() }
    }

    /// Constant kernel.
    pub fn constant(constant_value: impl Into<Num>) -> Kernel {
        Kernel::Constant { constant_value: constant_value.into() }
    }

    /// White noise kernel.
    pub fn white(noise_level: impl Into<Num>) -> Kernel {
        Kernel::White { noise_level: noise_level.into() }
    }

    /// Rational quadratic kernel.
    pub fn rational_quadratic(length_scale: impl Into<Num>, alpha: impl Into<Num>) -> Kernel {
        Kernel::RationalQuadratic { alpha: alpha.into(), length_scale: length_scale.into() }
    }

    /// Periodic kernel.
    pub fn exp_sine_squared(length_scale: impl Into<Num>, periodicity: impl Into<Num>) -> Kernel {
        Kernel::ExpSineSquared { periodicity: periodicity.into(), length_scale: length_scale.into() }
    }

    /// Dot product kernel.
    pub fn dot_product(sigma_0: impl Into<Num>) -> Kernel {
        Kernel::DotProduct { sigma_0: sigma_0.into() }
    }

    /// This kernel raised to a power.
    pub fn pow(self, exponent: impl Into<Num>) -> Kernel {
        Kernel::Exponentiation { kernel: Box::new(self), exponent: exponent.into() }
    }

    /// Read a kernel object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<Kernel> {
        let sub = |key: &str| -> Result<Box<Kernel>> { Ok(Box::new(Kernel::from_json(field(json, key)?)?)) };
        Ok(match text(json, "type")? {
            "rbf" => Kernel::Rbf { length_scale: vector(json, "length_scale")? },
            "matern" => Kernel::Matern { length_scale: vector(json, "length_scale")?, nu: num(json, "nu")? },
            "constant" => Kernel::Constant { constant_value: num(json, "constant_value")? },
            "white" => Kernel::White { noise_level: num(json, "noise_level")? },
            "rational_quadratic" => {
                Kernel::RationalQuadratic { alpha: num(json, "alpha")?, length_scale: num(json, "length_scale")? }
            }
            "exp_sine_squared" => Kernel::ExpSineSquared {
                periodicity: num(json, "periodicity")?,
                length_scale: num(json, "length_scale")?,
            },
            "dot_product" => Kernel::DotProduct { sigma_0: num(json, "sigma_0")? },
            "sum" => Kernel::Sum(sub("k1")?, sub("k2")?),
            "product" => Kernel::Product(sub("k1")?, sub("k2")?),
            "exponentiation" => Kernel::Exponentiation { kernel: sub("kernel")?, exponent: num(json, "exponent")? },
            other => return Err(unsupported(format!("gekko-ml: kernel \"{other}\" is not supported"))),
        })
    }

    fn is_composite(&self) -> bool {
        matches!(self, Kernel::Sum(..) | Kernel::Product(..))
    }

    /// False when Python's `Gekko_GPR_Kernel.build` turns this kernel into
    /// a different one.
    ///
    /// Python keeps a kernel as a sum of products and appends each basic
    /// kernel to the last product or starts a new one. That is right for a
    /// sum of products written left to right, such as `c * rbf + white`.
    /// It is wrong for a product whose right side is a sum or a product,
    /// and for a product whose left side contains a sum:
    /// `(a + b) * c` becomes `a + b * c`, `a * (b + c)` becomes
    /// `a + b + c` and `a * (b * c)` becomes `a + b * c`.
    ///
    /// This module builds what Python builds, so that both give the same
    /// model; `GekkoGpr::predict` adds a warning to the model for such a
    /// kernel.
    pub fn is_flattened_exactly(&self) -> bool {
        fn has_sum(k: &Kernel) -> bool {
            match k {
                Kernel::Sum(..) => true,
                Kernel::Product(a, b) => has_sum(a) || has_sum(b),
                _ => false,
            }
        }
        match self {
            Kernel::Sum(a, b) => a.is_flattened_exactly() && b.is_flattened_exactly(),
            Kernel::Product(a, b) => !has_sum(a) && a.is_flattened_exactly() && !b.is_composite() && b.is_flattened_exactly(),
            Kernel::Exponentiation { kernel, .. } => kernel.is_flattened_exactly(),
            _ => true,
        }
    }

    /// `Gekko_GPR_Kernel(kernel)`: a power at the top is taken off, the
    /// rest is flattened.
    fn flatten(&self) -> FlatKernel {
        let (kernel, exponent) = match self {
            Kernel::Exponentiation { kernel, exponent } => (&**kernel, *exponent),
            other => (other, Num::Int(1)),
        };
        let mut flat = FlatKernel { functions: Vec::new(), exponent };
        flat.build(kernel, false);
        flat
    }

    /// The value for inputs `xi` and a training point `xp`, or for `xi`
    /// with itself when `xp` is `None`. Adds the intermediates Python adds.
    fn call(&self, m: &mut Gekko, xi: &[Expr], xp: Option<&[Expr]>) -> Result<Expr> {
        let same = xp.is_none();
        let xp = xp.unwrap_or(xi);
        // squared distance, each difference divided by a length scale when given
        let r2 = |l: Option<&[Num]>| -> Result<Expr> {
            if let Some(l) = l {
                if l.len() != xi.len() {
                    return Err(model_error(format!(
                        "the kernel has {} length scales for {} inputs",
                        l.len(),
                        xi.len()
                    )));
                }
            }
            let term = |j: usize| -> Expr {
                let d = (&xi[j] - &xp[j]).pow(2);
                match l {
                    Some(l) => d * (1 / e(l[j])).pow(2),
                    None => d,
                }
            };
            let mut d = term(0);
            for j in 1..xi.len() {
                d = d + term(j);
            }
            Ok(d)
        };
        let value = match self {
            Kernel::Rbf { length_scale: l } => {
                if l.len() == 1 {
                    (-r2(None)? / (2 * e(l[0]).pow(2))).exp()
                } else {
                    (-r2(Some(l))? / 2).exp()
                }
            }
            Kernel::Matern { length_scale: l, nu } => {
                let iso = l.len() == 1;
                let nu = nu.as_f64();
                if nu == 0.5 {
                    if iso {
                        (-r2(None)?.sqrt() / e(l[0])).exp()
                    } else {
                        (-r2(Some(l))?.sqrt()).exp()
                    }
                } else if nu == 1.5 {
                    let s3 = Expr::from(3f64.sqrt());
                    if iso {
                        (1 + (&s3 / e(l[0])) * r2(None)?.sqrt()) * ((-&s3 / e(l[0])) * r2(None)?.sqrt()).exp()
                    } else {
                        (1 + &s3 * r2(Some(l))?.sqrt()) * (-&s3 * r2(Some(l))?.sqrt()).exp()
                    }
                } else if nu == 2.5 {
                    let s5 = Expr::from(5f64.sqrt());
                    if iso {
                        (1 + (&s5 * r2(None)?.sqrt() / e(l[0])) + 5 * r2(None)? / (3 * e(l[0]).pow(2)))
                            * (-&s5 * r2(None)?.sqrt() / e(l[0])).exp()
                    } else {
                        (1 + (&s5 * r2(Some(l))?.sqrt()) + 5 * r2(Some(l))? / 3) * (-&s5 * r2(Some(l))?.sqrt()).exp()
                    }
                } else {
                    return Err(unsupported(
                        "only matern 1/2, 3/2, and 5/2 is supported. please use a different kernel.",
                    ));
                }
            }
            Kernel::Constant { constant_value } => e(*constant_value),
            Kernel::White { noise_level } => {
                if same {
                    e(*noise_level)
                } else {
                    Expr::from(0)
                }
            }
            Kernel::RationalQuadratic { alpha, length_scale } => {
                // not an intermediate in Python
                return Ok((1 + r2(None)? / (2 * e(*alpha) * e(*length_scale).pow(2))).pow(-e(*alpha)));
            }
            Kernel::ExpSineSquared { periodicity, length_scale } => {
                let d = r2(None)?.sqrt();
                let sine = (std::f64::consts::PI * d / e(*periodicity)).sin();
                (-(2 * sine.pow(2) / e(*length_scale).pow(2))).exp()
            }
            Kernel::DotProduct { sigma_0 } => {
                let mut dotsum: Expr = m.intermediate(&xi[0] * &xp[0]).into();
                for j in 1..xi.len() {
                    dotsum = dotsum + m.intermediate(&xi[j] * &xp[j]);
                }
                e(*sigma_0).pow(2) + dotsum
            }
            Kernel::Sum(..) | Kernel::Product(..) | Kernel::Exponentiation { .. } => {
                return self.flatten().call(m, xi, if same { None } else { Some(xp) });
            }
        };
        Ok(m.intermediate(value).into())
    }
}

impl FlatKernel {
    /// Python's recursive `build`: `product` says that the kernel is the
    /// right side of a product.
    fn build(&mut self, kernel: &Kernel, product: bool) {
        match kernel {
            Kernel::Sum(k1, k2) => {
                self.build(k1, false);
                self.build(k2, false);
            }
            Kernel::Product(k1, k2) => {
                self.build(k1, false);
                self.build(k2, true);
            }
            leaf => {
                let function = match leaf {
                    Kernel::Exponentiation { .. } => KernelFn::Nested(leaf.flatten()),
                    other => KernelFn::Leaf(other.clone()),
                };
                match self.functions.last_mut() {
                    Some(last) if product => last.push(function),
                    _ => self.functions.push(vec![function]),
                }
            }
        }
    }

    fn call(&self, m: &mut Gekko, xi: &[Expr], xp: Option<&[Expr]>) -> Result<Expr> {
        let mut fsum: Option<Expr> = None;
        for term in &self.functions {
            let mut fproduct: Option<Expr> = None;
            for function in term {
                let value = match function {
                    KernelFn::Leaf(kernel) => kernel.call(m, xi, xp)?,
                    KernelFn::Nested(flat) => flat.call(m, xi, xp)?,
                };
                fproduct = Some(match fproduct {
                    None => value,
                    Some(product) => product * value,
                });
            }
            let fproduct = fproduct.expect("a term has a function");
            fsum = Some(match fsum {
                None => fproduct,
                Some(sum) => sum + fproduct,
            });
        }
        let fsum = fsum.ok_or_else(|| model_error("the kernel is empty"))?;
        if self.exponent.as_f64() != 1.0 {
            Ok(fsum.pow(e(self.exponent)))
        } else {
            Ok(fsum)
        }
    }
}

impl fmt::Display for Kernel {
    /// The terms of the flattened kernel, in the layout of Python's
    /// `str(Gekko_GPR_Kernel)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn list(values: &[Num]) -> String {
            format!("[{}]", values.iter().map(|v| v.py()).collect::<Vec<_>>().join(", "))
        }
        fn name(function: &KernelFn) -> String {
            match function {
                KernelFn::Nested(flat) => format!("{}", Shown(flat)),
                KernelFn::Leaf(kernel) => match kernel {
                    Kernel::Rbf { length_scale } => format!("RBF {}", list(length_scale)),
                    Kernel::Matern { length_scale, nu } => format!("Matern{} {}", nu.py(), list(length_scale)),
                    Kernel::Constant { constant_value } => format!("Constant {}", list(&[*constant_value])),
                    Kernel::White { noise_level } => format!("White {}", list(&[*noise_level])),
                    Kernel::RationalQuadratic { alpha, length_scale } => {
                        format!("RationalQuadratic [{}, {}]", alpha.py(), list(&[*length_scale]))
                    }
                    Kernel::ExpSineSquared { periodicity, length_scale } => {
                        format!("ExpSineSquared [{}, {}]", periodicity.py(), list(&[*length_scale]))
                    }
                    Kernel::DotProduct { sigma_0 } => format!("DotProduct {}", list(&[*sigma_0])),
                    _ => String::new(),
                },
            }
        }
        struct Shown<'a>(&'a FlatKernel);
        impl fmt::Display for Shown<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for (i, term) in self.0.functions.iter().enumerate() {
                    if i != 0 {
                        writeln!(f, "+")?;
                    }
                    writeln!(f, "Term {}", i + 1)?;
                    for (j, function) in term.iter().enumerate() {
                        if j != 0 {
                            writeln!(f, "*")?;
                        }
                        writeln!(f, "  {}", name(function))?;
                    }
                }
                if self.0.exponent.as_f64() != 1.0 {
                    writeln!(f, "pow: {}", self.0.exponent.py())?;
                }
                Ok(())
            }
        }
        write!(f, "{}", Shown(&self.flatten()))
    }
}

// ---------------------------------------------------------------------- GPR

/// A Gaussian process regressor (`Gekko_GPR` for a scikit-learn
/// `GaussianProcessRegressor`).
#[derive(Clone, Debug)]
pub struct GekkoGpr {
    /// Weights of the training points (`alpha_`).
    pub alpha: Vec<Num>,
    /// Training inputs, one row per point (`X_train_`).
    pub x_train: Vec<Vec<Num>>,
    /// Inverse of the Cholesky factor of the kernel matrix
    /// (`numpy.linalg.inv(L_)`). Needed for the standard deviation only.
    pub l_inv: Vec<Vec<Num>>,
    /// Standard deviation of the training outputs, 1.0 unless normalized.
    pub y_train_std: Num,
    /// Mean of the training outputs, 0.0 unless normalized.
    pub y_train_mean: Num,
    /// The fitted kernel (`kernel_`).
    pub kernel: Kernel,
}

impl GekkoGpr {
    /// A regressor without normalization. `l_inv` may be empty when only
    /// the mean is predicted.
    pub fn new(kernel: Kernel, x_train: Vec<Vec<Num>>, alpha: Vec<Num>, l_inv: Vec<Vec<Num>>) -> GekkoGpr {
        GekkoGpr { alpha, x_train, l_inv, y_train_std: Num::Float(1.0), y_train_mean: Num::Float(0.0), kernel }
    }

    /// The inverse that `l_inv` needs, from the Cholesky factor `L_`.
    pub fn invert_cholesky(l: &[Vec<Num>]) -> Result<Vec<Vec<Num>>> {
        Ok(nums(invert_lower(&floats(l))?))
    }

    /// Read a `gpr` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoGpr> {
        check_head(json, "gpr")?;
        let l_inv = match optional(json, "l_inv") {
            Some(value) => to_matrix(value, "l_inv")?,
            None => match optional(json, "l") {
                Some(value) => GekkoGpr::invert_cholesky(&to_matrix(value, "l")?)?,
                None => Vec::new(),
            },
        };
        let normalize = !matches!(json.get("normalize_y"), Some(Json::Bool(false)));
        let gpr = GekkoGpr {
            alpha: vector(json, "alpha")?,
            x_train: matrix(json, "x_train")?,
            l_inv,
            y_train_std: if normalize { num_or(json, "y_train_std", Num::Float(1.0))? } else { Num::Float(1.0) },
            y_train_mean: if normalize { num_or(json, "y_train_mean", Num::Float(0.0))? } else { Num::Float(0.0) },
            kernel: Kernel::from_json(field(json, "kernel")?)?,
        };
        if gpr.alpha.len() != gpr.x_train.len() {
            return Err(parse_error("\"alpha\" and \"x_train\" must have one length"));
        }
        Ok(gpr)
    }

    /// Read a `gpr` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoGpr> {
        GekkoGpr::from_json(&Json::parse(text)?)
    }

    fn build(&self, m: &mut Gekko, x: &[Expr], with_std: bool) -> Result<(Intermediate, Option<Intermediate>)> {
        let features = self.x_train.first().map(|row| row.len()).unwrap_or(0);
        check_inputs(x, features, "Gekko_GPR")?;
        if self.alpha.len() != self.x_train.len() {
            return Err(model_error("Gekko_GPR: alpha and x_train must have one length"));
        }
        if !self.kernel.is_flattened_exactly() {
            m.warn(
                "Warning: Gekko_GPR flattens this kernel into another one (a product with a sum or a product \
                 on its right side, or a sum on its left side). The prediction is that of Python GEKKO, not \
                 that of the trained model.",
            );
        }
        let flat = self.kernel.flatten();
        // covariance of the inputs with each training point
        let mut kl: Vec<Expr> = Vec::with_capacity(self.alpha.len());
        for row in &self.x_train {
            kl.push(flat.call(m, x, Some(&exprs(row)))?);
        }
        let weighted: Vec<Expr> = self.alpha.iter().zip(&kl).map(|(a, k)| e(*a) * k).collect();
        let total = np_sum(m, weighted);
        let prediction = m.intermediate(total * e(self.y_train_std) + e(self.y_train_mean));
        if !with_std {
            return Ok((m.intermediate(prediction), None));
        }
        let n = kl.len();
        if self.l_inv.len() != n || self.l_inv.iter().any(|row| row.len() != n) {
            return Err(model_error(format!(
                "Gekko_GPR: the standard deviation needs l_inv with {n} rows and columns"
            )));
        }
        let ks = flat.call(m, x, None)?;
        let mut v: Vec<Expr> = Vec::with_capacity(n);
        for row in &self.l_inv {
            let terms: Vec<Expr> = row.iter().zip(&kl).map(|(l, k)| e(*l) * k).collect();
            let total = np_sum(m, terms);
            v.push(m.intermediate(total).into());
        }
        let squares: Vec<Expr> = v.iter().map(|vi| vi * vi).collect();
        let vtv = np_sum(m, squares);
        let var = ks - vtv;
        let std = (var * e(self.y_train_std).pow(2)).sqrt();
        let mean = m.intermediate(prediction);
        let std = m.intermediate(std);
        Ok((mean, Some(std)))
    }

    /// The predicted mean for the inputs `x`, one expression per feature.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        Ok(self.build(m, x, false)?.0)
    }

    /// The predicted mean and standard deviation (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let (mean, std) = self.build(m, x, true)?;
        Ok((mean, std.expect("built with the standard deviation")))
    }
}

impl Predictor for GekkoGpr {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, std) = self.predict_std(m, x)?;
        Ok((Prediction::One(mean.into()), Prediction::One(std.into())))
    }
}

// ---------------------------------------------------------------------- SVR

/// Kernel of a support vector regressor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvrKernel {
    /// `exp(-gamma * |x - x'|^2)`
    Rbf,
    /// `(gamma * x.x' + coef0) ^ degree`
    Poly,
    /// `x.x'`
    Linear,
    /// `tanh(gamma * x.x' + coef0)`
    Sigmoid,
}

/// A support vector regressor (`Gekko_SVR` for a scikit-learn `SVR`).
#[derive(Clone, Debug)]
pub struct GekkoSvr {
    /// The kernel.
    pub kernel: SvrKernel,
    /// Weight of each support vector (`dual_coef_[0]`).
    pub dual_coef: Vec<Num>,
    /// Constant (`intercept_[0]`).
    pub intercept: Num,
    /// Kernel coefficient (`_gamma`).
    pub gamma: Num,
    /// The support vectors, one row each.
    pub support_vectors: Vec<Vec<Num>>,
    /// Degree of the polynomial kernel.
    pub degree: Num,
    /// Constant of the polynomial and sigmoid kernels.
    pub coef0: Num,
    /// Width of the tube: what `predict_std` returns as the uncertainty.
    pub epsilon: Num,
}

impl GekkoSvr {
    /// Read an `svr` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoSvr> {
        check_head(json, "svr")?;
        let kernel = match text(json, "kernel")? {
            "rbf" => SvrKernel::Rbf,
            "poly" => SvrKernel::Poly,
            "linear" => SvrKernel::Linear,
            "sigmoid" => SvrKernel::Sigmoid,
            other => return Err(unsupported(format!("gekko-ml: SVR kernel \"{other}\" is not supported"))),
        };
        Ok(GekkoSvr {
            kernel,
            dual_coef: vector(json, "dual_coef")?,
            intercept: num(json, "intercept")?,
            gamma: num_or(json, "gamma", Num::Float(1.0))?,
            support_vectors: matrix(json, "support_vectors")?,
            degree: num_or(json, "degree", Num::Int(3))?,
            coef0: num_or(json, "coef0", Num::Float(0.0))?,
            epsilon: num_or(json, "epsilon", Num::Float(0.1))?,
        })
    }

    /// Read an `svr` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoSvr> {
        GekkoSvr::from_json(&Json::parse(text)?)
    }

    fn k(&self, xi: &[Expr], xp: &[Expr]) -> Result<Expr> {
        Ok(match self.kernel {
            SvrKernel::Rbf => {
                let mut d = (&xi[0] - &xp[0]).pow(2);
                for j in 1..xi.len() {
                    d = d + (&xi[j] - &xp[j]).pow(2);
                }
                (-e(self.gamma) * d).exp()
            }
            SvrKernel::Poly => (e(self.gamma) * np_dot(xi, xp)? + e(self.coef0)).pow(e(self.degree)),
            SvrKernel::Linear => np_dot(xi, xp)?,
            SvrKernel::Sigmoid => (e(self.gamma) * np_dot(xi, xp)? + e(self.coef0)).tanh(),
        })
    }

    fn decision(&self, m: &mut Gekko, x: &[Expr]) -> Result<Expr> {
        let features = self.support_vectors.first().map(|row| row.len()).unwrap_or(0);
        check_inputs(x, features, "Gekko_SVR")?;
        if self.dual_coef.len() != self.support_vectors.len() {
            return Err(model_error("Gekko_SVR: dual_coef and support_vectors must have one length"));
        }
        let mut decision: Option<Expr> = None;
        for (a, sv) in self.dual_coef.iter().zip(&self.support_vectors) {
            let term: Expr = m.intermediate(e(*a) * self.k(x, &exprs(sv))?).into();
            decision = Some(match decision {
                None => term,
                Some(d) => d + term,
            });
        }
        Ok(decision.expect("at least one support vector") + e(self.intercept))
    }

    /// The prediction for the inputs `x`, one expression per feature.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        let decision = self.decision(m, x)?;
        Ok(m.intermediate(decision))
    }

    /// The prediction and `epsilon` (`return_std=True`). As Python notes,
    /// the margin of the regressor is not a good measure of uncertainty.
    pub fn predict_std(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let decision = self.decision(m, x)?;
        let mean = m.intermediate(decision);
        Ok((mean, m.intermediate(e(self.epsilon))))
    }
}

impl Predictor for GekkoSvr {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, std) = self.predict_std(m, x)?;
        Ok((Prediction::One(mean.into()), Prediction::One(std.into())))
    }
}

// ---------------------------------------------------------- neural networks

/// How `relu` is written: scikit-learn networks use `max3` (a binary
/// variable), Keras networks `max2` (a complementarity object), as the two
/// Python classes do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relu {
    Max3,
    Max2,
}

/// A dense layer of a neural network (`GekkoDense_sk`, `GekkoDense_tf`).
#[derive(Clone, Debug)]
pub struct DenseLayer {
    /// Name of the layer (Keras), empty for scikit-learn.
    pub name: String,
    /// Weights: one row per input, one column per node.
    pub weights: Vec<Vec<Num>>,
    /// Bias of each node.
    pub bias: Vec<Num>,
    /// Name of the activation: `relu`, `sigmoid`, `tanh`, `softsign`,
    /// `exponential`, `softplus`, `elu` or `selu`. Any other name is the
    /// identity, as in Python. That includes scikit-learn's `logistic`:
    /// Python GEKKO does not know the name and a network trained with it
    /// is predicted without its activation. `predict` adds a warning for a
    /// name that is not `identity` or `linear`.
    pub activation: String,
}

const KNOWN_ACTIVATIONS: [&str; 8] =
    ["relu", "sigmoid", "tanh", "softsign", "exponential", "softplus", "elu", "selu"];

impl DenseLayer {
    /// A layer from its weights (inputs by nodes), biases and activation.
    pub fn new(weights: Vec<Vec<Num>>, bias: Vec<Num>, activation: &str) -> DenseLayer {
        DenseLayer { name: String::new(), weights, bias, activation: activation.to_string() }
    }

    fn check(&self, inputs: usize) -> Result<()> {
        let nodes = self.bias.len();
        if self.weights.len() != inputs || self.weights.iter().any(|row| row.len() != nodes) || nodes == 0 {
            return Err(model_error(format!(
                "a dense layer with {} by {} weights and {nodes} biases was given {inputs} inputs",
                self.weights.len(),
                self.weights.first().map(|row| row.len()).unwrap_or(0)
            )));
        }
        Ok(())
    }

    fn activate(&self, m: &mut Gekko, x: Expr, relu: Relu) -> Expr {
        match self.activation.as_str() {
            "relu" => match relu {
                Relu::Max3 => m.max3(0, x).into(),
                Relu::Max2 => m.max2(0, x).into(),
            },
            "sigmoid" => 1 / (1 + (-x).exp()),
            "tanh" => x.tanh(),
            "softsign" => {
                let abs = m.abs2(&x);
                x / (abs + 1)
            }
            "exponential" => x.exp(),
            "softplus" => (x.exp() + 1).log(),
            "elu" => {
                let alpha = 1.0;
                m.if3(&x, alpha * (x.clone().exp() - 1), &x).into()
            }
            "selu" => {
                let alpha = Expr::from(1.67326324);
                let scale = Expr::from(1.05070098);
                m.if3(&x, &scale * alpha * (x.clone().exp() - 1), &scale * &x).into()
            }
            _ => x,
        }
    }

    /// The nodes of this layer for the inputs `x`.
    fn forward(&self, m: &mut Gekko, x: &[Expr], skip_activation: bool, relu: Relu, float32: bool) -> Result<Vec<Expr>> {
        self.check(x.len())?;
        let name = self.activation.as_str();
        if !skip_activation && !KNOWN_ACTIVATIONS.contains(&name) && !matches!(name, "identity" | "linear") {
            m.warn(format!("Warning: activation '{name}' is not known to GEKKO and is used as the identity"));
        }
        let mut nodes = Vec::with_capacity(self.bias.len());
        for (i, bias) in self.bias.iter().enumerate() {
            let terms: Vec<Expr> = self.weights.iter().zip(x).map(|(row, xj)| e(row[i]) * xj).collect();
            // NumPy keeps a single precision bias as it is, and its text is shorter
            let bias = match bias {
                Num::Float(b) if float32 => Expr::text(float32_repr(*b as f32)),
                other => e(*other),
            };
            let z = np_sum(m, terms) + bias;
            let a = if skip_activation { z } else { self.activate(m, z, relu) };
            nodes.push(m.intermediate(a).into());
        }
        Ok(nodes)
    }
}

fn layer_from_json(name: &str, weights: &Json, bias: &Json, activation: &str) -> Result<DenseLayer> {
    Ok(DenseLayer {
        name: name.to_string(),
        weights: to_matrix(weights, "weights")?,
        bias: to_vector(bias, "bias")?,
        activation: activation.to_string(),
    })
}

/// A multilayer perceptron of scikit-learn (`Gekko_NN_Sklearn` for an
/// `MLPRegressor`). Every layer but the last has the activation of the
/// model; the last layer has none.
#[derive(Clone, Debug)]
pub struct GekkoNnSklearn {
    /// The layers, from the inputs to the outputs. The activation of the
    /// last one is not used.
    pub layers: Vec<DenseLayer>,
    /// True when the weights are single precision numbers (`float32`).
    pub float32: bool,
}

impl GekkoNnSklearn {
    /// A network from `coefs_` (one matrix per layer, inputs by nodes),
    /// `intercepts_` and the name of the activation.
    pub fn new(coefs: Vec<Vec<Vec<Num>>>, intercepts: Vec<Vec<Num>>, activation: &str) -> Result<GekkoNnSklearn> {
        if coefs.len() != intercepts.len() || coefs.is_empty() {
            return Err(model_error("Gekko_NN_Sklearn: coefs and intercepts must have one length"));
        }
        let layers = coefs.into_iter().zip(intercepts).map(|(w, b)| DenseLayer::new(w, b, activation)).collect();
        Ok(GekkoNnSklearn { layers, float32: false })
    }

    /// Read an `nn_sklearn` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoNnSklearn> {
        check_head(json, "nn_sklearn")?;
        let activation = text(json, "activation")?;
        let coefs = array(json, "coefs")?;
        let intercepts = array(json, "intercepts")?;
        if coefs.len() != intercepts.len() || coefs.is_empty() {
            return Err(parse_error("\"coefs\" and \"intercepts\" must have one length"));
        }
        let layers = coefs
            .iter()
            .zip(intercepts)
            .map(|(w, b)| layer_from_json("", w, b, activation))
            .collect::<Result<Vec<_>>>()?;
        Ok(GekkoNnSklearn { layers, float32: is_float32(json, false)? })
    }

    /// Read an `nn_sklearn` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoNnSklearn> {
        GekkoNnSklearn::from_json(&Json::parse(text)?)
    }

    fn forward(&self, m: &mut Gekko, x: &[Expr]) -> Result<Vec<Expr>> {
        let mut l = x.to_vec();
        for (i, layer) in self.layers.iter().enumerate() {
            l = layer.forward(m, &l, i == self.layers.len() - 1, Relu::Max3, self.float32)?;
        }
        Ok(l)
    }

    /// The outputs of the network for the inputs `x`: one expression per
    /// output node, each an intermediate of the model.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Vec<Expr>> {
        self.forward(m, x)
    }
}

impl Predictor for GekkoNnSklearn {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::Many(self.predict(m, x)?))
    }

    fn predict_std_dyn(&self, _m: &mut Gekko, _x: &[Expr]) -> Result<(Prediction, Prediction)> {
        Err(unsupported("Gekko_NN_Sklearn.predict() takes 2 positional arguments but 3 were given"))
    }
}

/// A Keras network of dense layers (`Gekko_NN_TF`). Each layer has its own
/// activation.
#[derive(Clone, Debug)]
pub struct GekkoNnTf {
    /// The dense layers, from the inputs to the outputs.
    pub layers: Vec<DenseLayer>,
    /// True when the weights are single precision numbers (`float32`), the
    /// usual type of a Keras model.
    pub float32: bool,
}

impl GekkoNnTf {
    /// Read an `nn_tf` object of the JSON schema. Layers whose name
    /// contains `dropout` or `input` are skipped, as in Python.
    pub fn from_json(json: &Json) -> Result<GekkoNnTf> {
        check_head(json, "nn_tf")?;
        let mut layers = Vec::new();
        for item in array(json, "layers")? {
            let name = optional(item, "name").and_then(Json::as_str).unwrap_or("");
            if name.contains("dropout") || name.contains("input") {
                continue;
            }
            let activation = optional(item, "activation").and_then(Json::as_str).unwrap_or("linear");
            layers.push(layer_from_json(name, field(item, "weights")?, field(item, "bias")?, activation)?);
        }
        if layers.is_empty() {
            return Err(parse_error("\"layers\" has no dense layer"));
        }
        Ok(GekkoNnTf { layers, float32: is_float32(json, true)? })
    }

    /// Read an `nn_tf` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoNnTf> {
        GekkoNnTf::from_json(&Json::parse(text)?)
    }

    /// Every output node of the network for the inputs `x` (`forward`).
    pub fn forward(&self, m: &mut Gekko, x: &[Expr]) -> Result<Vec<Expr>> {
        let mut l = x.to_vec();
        for layer in &self.layers {
            l = layer.forward(m, &l, false, Relu::Max2, self.float32)?;
        }
        Ok(l)
    }

    /// The first output node of the network for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Expr> {
        let mut outputs = self.forward(m, x)?;
        Ok(outputs.swap_remove(0))
    }
}

impl Predictor for GekkoNnTf {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?))
    }

    fn predict_std_dyn(&self, _m: &mut Gekko, _x: &[Expr]) -> Result<(Prediction, Prediction)> {
        Err(unsupported("Gekko_NN_TF.predict() returns no standard deviation"))
    }
}

// ------------------------------------------------------------------ scalers

/// A scikit-learn scaler of inputs or outputs.
#[derive(Clone, Debug, PartialEq)]
pub enum Scaler {
    /// `StandardScaler`: `(x - mean) / scale`.
    Standard {
        /// `mean_`
        mean: Vec<Num>,
        /// `scale_`
        scale: Vec<Num>,
    },
    /// `MinMaxScaler`: `(x - data_min) / (data_max - data_min)`. As in
    /// Python the feature range is taken as (0, 1).
    MinMax {
        /// `data_min_`
        data_min: Vec<Num>,
        /// `data_max_`
        data_max: Vec<Num>,
    },
}

impl Scaler {
    /// Read a scaler object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<Scaler> {
        match text(json, "type")? {
            "standard" => Ok(Scaler::Standard { mean: vector(json, "mean")?, scale: vector(json, "scale")? }),
            "minmax" => {
                Ok(Scaler::MinMax { data_min: vector(json, "data_min")?, data_max: vector(json, "data_max")? })
            }
            other => Err(unsupported(format!("gekko-ml: scaler \"{other}\" is not supported"))),
        }
    }

    /// Offset and factor of each feature: (mean, scale) or (min, range).
    fn parts(&self, count: usize) -> Result<(Vec<Expr>, Vec<Expr>)> {
        let (offset, factor): (Vec<Expr>, Vec<Expr>) = match self {
            Scaler::Standard { mean, scale } => (exprs(mean), exprs(scale)),
            Scaler::MinMax { data_min, data_max } => {
                (exprs(data_min), data_max.iter().zip(data_min).map(|(hi, lo)| e(*hi) - e(*lo)).collect())
            }
        };
        if offset.len() < count || factor.len() < count {
            return Err(model_error(format!(
                "index {} is out of bounds for a scaler with {} features",
                offset.len().min(factor.len()),
                offset.len().min(factor.len())
            )));
        }
        Ok((offset, factor))
    }
}

/// A model with scaled inputs, scaled outputs or both (`Gekko_Scaled_Model`).
#[derive(Debug)]
pub struct GekkoScaledModel {
    /// The model that predicts in scaled units.
    pub model: Box<dyn Predictor>,
    /// Scaler of the inputs.
    pub scaler_x: Option<Scaler>,
    /// Scaler of the outputs.
    pub scaler_y: Option<Scaler>,
}

impl GekkoScaledModel {
    /// Wrap a model with the scalers of its inputs and outputs.
    pub fn new(model: impl Predictor + 'static, scaler_x: Option<Scaler>, scaler_y: Option<Scaler>) -> GekkoScaledModel {
        GekkoScaledModel { model: Box::new(model), scaler_x, scaler_y }
    }

    /// Read a `scaled` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoScaledModel> {
        check_head(json, "scaled")?;
        let scaler = |key: &str| -> Result<Option<Scaler>> { optional(json, key).map(Scaler::from_json).transpose() };
        Ok(GekkoScaledModel {
            model: Box::new(MlModel::from_json(field(json, "model")?)?),
            scaler_x: scaler("scaler_x")?,
            scaler_y: scaler("scaler_y")?,
        })
    }

    /// Read a `scaled` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoScaledModel> {
        GekkoScaledModel::from_json(&Json::parse(text)?)
    }

    fn scale_inputs(&self, m: &mut Gekko, x: &[Expr]) -> Result<Vec<Expr>> {
        match &self.scaler_x {
            None => Ok(x.to_vec()),
            Some(scaler) => {
                let (offset, factor) = scaler.parts(x.len())?;
                Ok((0..x.len()).map(|k| m.intermediate((&x[k] - &offset[k]) / &factor[k]).into()).collect())
            }
        }
    }

    fn wrap(mut items: Vec<Expr>) -> Prediction {
        if items.len() == 1 {
            Prediction::One(items.remove(0))
        } else {
            Prediction::Many(items)
        }
    }

    /// The prediction in the units of the data: one expression, or a list
    /// for a model with several outputs.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        let xs = self.scale_inputs(m, x)?;
        let mut pred = self.model.predict_dyn(m, &xs)?.into_vec();
        if let Some(scaler) = &self.scaler_y {
            let (offset, factor) = scaler.parts(pred.len())?;
            pred = (0..pred.len()).map(|k| m.intermediate(&pred[k] * &factor[k] + &offset[k]).into()).collect();
        }
        Ok(GekkoScaledModel::wrap(pred))
    }

    /// The prediction and its uncertainty in the units of the data
    /// (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let xs = self.scale_inputs(m, x)?;
        let (pred, std) = self.model.predict_std_dyn(m, &xs)?;
        let (mut pred, mut std) = (pred.into_vec(), std.into_vec());
        if let Some(scaler) = &self.scaler_y {
            let (offset, factor) = scaler.parts(pred.len().max(std.len()))?;
            pred = (0..pred.len()).map(|k| m.intermediate(&pred[k] * &factor[k] + &offset[k]).into()).collect();
            std = (0..std.len()).map(|k| m.intermediate(&std[k] * &factor[k]).into()).collect();
        }
        if pred.len() == 1 {
            // Python returns the first of each
            std.truncate(1);
        }
        Ok((GekkoScaledModel::wrap(pred), GekkoScaledModel::wrap(std)))
    }
}

impl Predictor for GekkoScaledModel {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        self.predict(m, x)
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        self.predict_std(m, x)
    }
}

// -------------------------------------------------------- linear regression

/// A linear regression (`Gekko_LinearRegression`).
#[derive(Clone, Debug)]
pub struct GekkoLinearRegression {
    /// Coefficient of each feature (`coef_[0]`).
    pub coef: Vec<Num>,
    /// Constant (`intercept_[0]`).
    pub intercept: Num,
}

impl GekkoLinearRegression {
    /// A regression from its coefficients and constant.
    pub fn new(coef: Vec<Num>, intercept: impl Into<Num>) -> GekkoLinearRegression {
        GekkoLinearRegression { coef, intercept: intercept.into() }
    }

    /// Read a `linear_regression` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoLinearRegression> {
        check_head(json, "linear_regression")?;
        Ok(GekkoLinearRegression { coef: vector(json, "coef")?, intercept: num(json, "intercept")? })
    }

    /// Read a `linear_regression` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoLinearRegression> {
        GekkoLinearRegression::from_json(&Json::parse(text)?)
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        check_inputs(x, self.coef.len(), "Gekko_LinearRegression")?;
        let pred = np_dot(x, &exprs(&self.coef))?;
        Ok(m.intermediate(pred + e(self.intercept)))
    }

    /// The prediction and a standard deviation of 0 (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let mean = self.predict(m, x)?;
        Ok((mean, m.intermediate(0)))
    }
}

impl Predictor for GekkoLinearRegression {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, std) = self.predict_std(m, x)?;
        Ok((Prediction::One(mean.into()), Prediction::One(std.into())))
    }
}

// -------------------------------------------------------------------- trees

/// One condition on the way to a leaf: feature, threshold and the side
/// (false: at or below the threshold, true: above it).
type Condition = (usize, Num, bool);

/// `comp` of the Python tree classes: 1 when the condition holds, else 0,
/// from `if2` or `if3`. `eps` keeps a value at the threshold off both sides.
fn compare(m: &mut Gekko, x: &[Expr], condition: &Condition, ifo: i64, eps: Num) -> Result<Var> {
    let (feature, threshold, above) = condition;
    let input = x
        .get(*feature)
        .ok_or_else(|| model_error(format!("the tree splits on feature {feature}, {} inputs given", x.len())))?;
    let (test, x1, x2) = if *above {
        (e(*threshold) - input + e(eps), 1, 0)
    } else {
        (e(*threshold) - input - e(eps), 0, 1)
    };
    Ok(if ifo == 3 { m.if3(test, x1, x2) } else { m.if2(test, x1, x2) })
}

/// The product of the conditions of one leaf, and its intermediate.
fn leaf_condition(m: &mut Gekko, x: &[Expr], conditions: &[Condition], ifo: i64, eps: Num) -> Result<(Expr, Intermediate)> {
    let mut cond: Option<Expr> = None;
    for condition in conditions {
        let tc = compare(m, x, condition, ifo, eps)?;
        cond = Some(match cond {
            None => tc.into(),
            Some(c) => c * tc,
        });
    }
    let cond = cond.ok_or_else(|| model_error("the tree has no split: a prediction needs at least one condition"))?;
    let inter = m.intermediate(&cond);
    Ok((cond, inter))
}

/// The arrays of a fitted scikit-learn tree (`tree_`).
#[derive(Clone, Debug, PartialEq)]
pub struct TreeData {
    /// Left child of each node, -1 for a leaf.
    pub children_left: Vec<i64>,
    /// Right child of each node, -1 for a leaf.
    pub children_right: Vec<i64>,
    /// Feature each node splits on.
    pub feature: Vec<i64>,
    /// Threshold of each node: at or below goes left.
    pub threshold: Vec<Num>,
    /// Value of each node (one output).
    pub value: Vec<Num>,
    /// Number of training samples that reached each node.
    pub n_node_samples: Vec<Num>,
}

impl TreeData {
    /// Read a tree object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<TreeData> {
        let tree = TreeData {
            children_left: ints(json, "children_left")?,
            children_right: ints(json, "children_right")?,
            feature: ints(json, "feature")?,
            threshold: vector(json, "threshold")?,
            value: vector(json, "value")?,
            n_node_samples: vector(json, "n_node_samples")?,
        };
        let n = tree.children_left.len();
        if [tree.children_right.len(), tree.feature.len(), tree.threshold.len(), tree.value.len(), tree.n_node_samples.len()]
            .iter()
            .any(|len| *len != n)
            || n == 0
        {
            return Err(parse_error("the arrays of a tree must have one length"));
        }
        Ok(tree)
    }

    /// Each leaf with the conditions that lead to it, left branches first
    /// (`_print_leaves`).
    fn leaves(&self) -> Result<Vec<(usize, Vec<Condition>)>> {
        let n = self.children_left.len();
        let mut out = Vec::new();
        // (node, conditions so far); the right branch is pushed first so that the left one is taken first
        let mut stack: Vec<(usize, Vec<Condition>)> = vec![(0, Vec::new())];
        let mut visited = 0;
        while let Some((i, conditions)) = stack.pop() {
            visited += 1;
            if i >= n || visited > n {
                return Err(model_error("the tree is not valid: a child is out of range or reached twice"));
            }
            if self.children_left[i] != self.children_right[i] {
                let feature = usize::try_from(self.feature[i]).map_err(|_| model_error("the tree is not valid"))?;
                let (left, right) = (self.children_left[i], self.children_right[i]);
                if left < 0 || right < 0 {
                    return Err(model_error("the tree is not valid: a split needs two children"));
                }
                let mut below = conditions.clone();
                below.push((feature, self.threshold[i], false));
                let mut above = conditions;
                above.push((feature, self.threshold[i], true));
                stack.push((right as usize, above));
                stack.push((left as usize, below));
            } else {
                out.push((i, conditions));
            }
        }
        Ok(out)
    }

    /// Python's `Gekko_DecisionTree.predict` without its last
    /// intermediates: the prediction, the condition of each leaf and the
    /// probability of the leaf that is reached.
    fn predict(&self, m: &mut Gekko, x: &[Expr], ifo: i64, eps: Num, with_proba: bool) -> Result<(Expr, Vec<Intermediate>, Expr)> {
        let total = self.n_node_samples[0];
        let mut pred = Expr::from(0);
        let mut proba = Expr::from(0);
        let mut conds = Vec::new();
        for (leaf, conditions) in self.leaves()? {
            let (cond, inter) = leaf_condition(m, x, &conditions, ifo, eps)?;
            conds.push(inter);
            pred = pred + &cond * e(self.value[leaf]);
            if with_proba {
                proba = proba + cond * (e(self.n_node_samples[leaf]) / e(total));
            }
        }
        Ok((pred, conds, proba))
    }
}

fn tree_options(json: &Json, default_eps: Num) -> Result<(i64, Num)> {
    Ok((num_or(json, "ifo", Num::Int(2))?.as_f64() as i64, num_or(json, "eps", default_eps)?))
}

/// A regression tree (`Gekko_DecisionTree` for a `DecisionTreeRegressor`).
///
/// Each split becomes an `if2` (a complementarity object, `ifo` 2) or an
/// `if3` (a binary variable, `ifo` 3).
#[derive(Clone, Debug)]
pub struct GekkoDecisionTree {
    /// The fitted tree.
    pub tree: TreeData,
    /// 3 for `if3`, anything else for `if2`.
    pub ifo: i64,
    /// Margin at a threshold. 0.001 unless set.
    pub eps: Num,
}

impl GekkoDecisionTree {
    /// A tree with `if2` and a margin of 0.001.
    pub fn new(tree: TreeData) -> GekkoDecisionTree {
        GekkoDecisionTree { tree, ifo: 2, eps: Num::Float(1e-3) }
    }

    /// Read a `decision_tree` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoDecisionTree> {
        check_head(json, "decision_tree")?;
        let (ifo, eps) = tree_options(json, Num::Float(1e-3))?;
        Ok(GekkoDecisionTree { tree: TreeData::from_json(field(json, "tree")?)?, ifo, eps })
    }

    /// Read a `decision_tree` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoDecisionTree> {
        GekkoDecisionTree::from_json(&Json::parse(text)?)
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        let (pred, _, _) = self.tree.predict(m, x, self.ifo, self.eps, false)?;
        Ok(m.intermediate(pred))
    }

    /// The prediction and the share of the training samples in the leaf
    /// that is reached (`return_proba=True`).
    pub fn predict_proba(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let (pred, _, proba) = self.tree.predict(m, x, self.ifo, self.eps, true)?;
        let pred = m.intermediate(pred);
        Ok((pred, m.intermediate(proba)))
    }

    /// The prediction and, for each leaf, an intermediate that is 1 when
    /// the leaf is reached (`return_conds=True`).
    pub fn predict_conds(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Vec<Intermediate>)> {
        let (pred, conds, _) = self.tree.predict(m, x, self.ifo, self.eps, false)?;
        Ok((m.intermediate(pred), conds))
    }
}

impl Predictor for GekkoDecisionTree {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    /// The second argument of the Python method is `return_proba`.
    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (pred, proba) = self.predict_proba(m, x)?;
        Ok((Prediction::One(pred.into()), Prediction::One(proba.into())))
    }
}

fn no_std(class: &str) -> GekkoError {
    unsupported(format!("{class}.predict() takes 2 positional arguments but 3 were given"))
}

/// A random forest (`Gekko_RandomForest` for a `RandomForestRegressor`):
/// the mean of its trees.
#[derive(Clone, Debug)]
pub struct GekkoRandomForest {
    /// The trees (`estimators_`).
    pub estimators: Vec<TreeData>,
    /// 3 for `if3`, anything else for `if2`.
    pub ifo: i64,
    /// Margin at a threshold. 0.001 unless set.
    pub eps: Num,
}

impl GekkoRandomForest {
    /// A forest with `if2` and a margin of 0.001.
    pub fn new(estimators: Vec<TreeData>) -> GekkoRandomForest {
        GekkoRandomForest { estimators, ifo: 2, eps: Num::Float(1e-3) }
    }

    /// Read a `random_forest` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoRandomForest> {
        check_head(json, "random_forest")?;
        let (ifo, eps) = tree_options(json, Num::Float(1e-3))?;
        let estimators = array(json, "estimators")?.iter().map(TreeData::from_json).collect::<Result<_>>()?;
        Ok(GekkoRandomForest { estimators, ifo, eps })
    }

    /// Read a `random_forest` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoRandomForest> {
        GekkoRandomForest::from_json(&Json::parse(text)?)
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        let n = self.estimators.len();
        let mut pred = Expr::from(0);
        for tree in &self.estimators {
            let (one, _, _) = tree.predict(m, x, self.ifo, self.eps, false)?;
            pred = pred + m.intermediate(one) / n;
        }
        Ok(m.intermediate(pred))
    }
}

impl Predictor for GekkoRandomForest {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, _m: &mut Gekko, _x: &[Expr]) -> Result<(Prediction, Prediction)> {
        Err(no_std("Gekko_RandomForest"))
    }
}

/// Gradient boosted trees (`Gekko_GradientBooster` for a
/// `GradientBoostingRegressor`): a constant plus the learning rate times
/// each tree.
#[derive(Clone, Debug)]
pub struct GekkoGradientBooster {
    /// Starting prediction (`init_.constant_[0][0]`).
    pub f0: Num,
    /// Learning rate.
    pub learning_rate: Num,
    /// The trees (`estimators_[:, 0]`).
    pub estimators: Vec<TreeData>,
    /// 3 for `if3`, anything else for `if2`.
    pub ifo: i64,
    /// Margin at a threshold. 0.001 unless set.
    pub eps: Num,
}

impl GekkoGradientBooster {
    /// Boosted trees with `if2` and a margin of 0.001.
    pub fn new(f0: impl Into<Num>, learning_rate: impl Into<Num>, estimators: Vec<TreeData>) -> GekkoGradientBooster {
        GekkoGradientBooster { f0: f0.into(), learning_rate: learning_rate.into(), estimators, ifo: 2, eps: Num::Float(1e-3) }
    }

    /// Read a `gradient_booster` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoGradientBooster> {
        check_head(json, "gradient_booster")?;
        let (ifo, eps) = tree_options(json, Num::Float(1e-3))?;
        let estimators = array(json, "estimators")?.iter().map(TreeData::from_json).collect::<Result<_>>()?;
        Ok(GekkoGradientBooster { f0: num(json, "f0")?, learning_rate: num(json, "learning_rate")?, estimators, ifo, eps })
    }

    /// Read a `gradient_booster` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoGradientBooster> {
        GekkoGradientBooster::from_json(&Json::parse(text)?)
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        let mut pred = e(self.f0);
        for tree in &self.estimators {
            let (one, _, _) = tree.predict(m, x, self.ifo, self.eps, false)?;
            pred = pred + e(self.learning_rate) * m.intermediate(one);
        }
        Ok(m.intermediate(pred))
    }
}

impl Predictor for GekkoGradientBooster {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, _m: &mut Gekko, _x: &[Expr]) -> Result<(Prediction, Prediction)> {
        Err(no_std("Gekko_GradientBooster"))
    }
}

/// A node of a linear tree, from `summary()` of the linear-tree package.
#[derive(Clone, Debug, PartialEq)]
pub enum LinearTreeNode {
    /// A split: at or below the threshold goes to the first child.
    Split {
        /// Feature that is compared.
        col: usize,
        /// Threshold.
        th: Num,
        /// Identifiers of the two children.
        children: (i64, i64),
    },
    /// A leaf with its linear model.
    Leaf {
        /// Coefficient of each feature.
        coef: Vec<Num>,
        /// Constant.
        intercept: Num,
    },
}

/// A tree with a linear model in each leaf (`Gekko_LinearTree` for a
/// `LinearTreeRegressor`).
#[derive(Clone, Debug)]
pub struct GekkoLinearTree {
    /// The nodes with their identifiers. The root is node 0.
    pub nodes: Vec<(i64, LinearTreeNode)>,
    /// 3 for `if3`, anything else for `if2`.
    pub ifo: i64,
    /// Margin at a threshold. 0 unless set.
    pub eps: Num,
}

impl GekkoLinearTree {
    /// A linear tree with `if2` and no margin.
    pub fn new(nodes: Vec<(i64, LinearTreeNode)>) -> GekkoLinearTree {
        GekkoLinearTree { nodes, ifo: 2, eps: Num::Int(0) }
    }

    /// Read a `linear_tree` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<GekkoLinearTree> {
        check_head(json, "linear_tree")?;
        let (ifo, eps) = tree_options(json, Num::Int(0))?;
        let mut nodes = Vec::new();
        for item in array(json, "nodes")? {
            let id = num(item, "id")?.as_f64() as i64;
            let node = if optional(item, "children").is_some() {
                let children = ints(item, "children")?;
                if children.len() != 2 {
                    return Err(parse_error("\"children\" must have two entries"));
                }
                LinearTreeNode::Split {
                    col: num(item, "col")?.as_f64() as usize,
                    th: num(item, "th")?,
                    children: (children[0], children[1]),
                }
            } else {
                LinearTreeNode::Leaf { coef: vector(item, "coef")?, intercept: num(item, "intercept")? }
            };
            nodes.push((id, node));
        }
        Ok(GekkoLinearTree { nodes, ifo, eps })
    }

    /// Read a `linear_tree` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<GekkoLinearTree> {
        GekkoLinearTree::from_json(&Json::parse(text)?)
    }

    fn node(&self, id: i64) -> Result<&LinearTreeNode> {
        self.nodes
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, node)| node)
            .ok_or_else(|| model_error(format!("the linear tree has no node {id}")))
    }

    fn leaves(&self) -> Result<Vec<(i64, Vec<Condition>)>> {
        let mut out = Vec::new();
        let mut stack: Vec<(i64, Vec<Condition>)> = vec![(0, Vec::new())];
        let mut visited = 0;
        while let Some((id, conditions)) = stack.pop() {
            visited += 1;
            if visited > self.nodes.len() {
                return Err(model_error("the linear tree is not valid: a node is reached twice"));
            }
            match self.node(id)? {
                LinearTreeNode::Split { col, th, children } => {
                    let mut below = conditions.clone();
                    below.push((*col, *th, false));
                    let mut above = conditions;
                    above.push((*col, *th, true));
                    stack.push((children.1, above));
                    stack.push((children.0, below));
                }
                LinearTreeNode::Leaf { .. } => out.push((id, conditions)),
            }
        }
        Ok(out)
    }

    fn build(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Expr, Vec<Intermediate>)> {
        let mut pred = Expr::from(0);
        let mut conds = Vec::new();
        for (id, conditions) in self.leaves()? {
            let (cond, inter) = leaf_condition(m, x, &conditions, self.ifo, self.eps)?;
            conds.push(inter);
            if let LinearTreeNode::Leaf { coef, intercept } = self.node(id)? {
                check_inputs(x, coef.len(), "Gekko_LinearTree")?;
                pred = pred + cond * (np_dot(&exprs(coef), x)? + e(*intercept));
            }
        }
        Ok((pred, conds))
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, x: &[Expr]) -> Result<Intermediate> {
        let (pred, _) = self.build(m, x)?;
        Ok(m.intermediate(pred))
    }

    /// The prediction and, for each leaf, an intermediate that is 1 when
    /// the leaf is reached (`return_conds=True`).
    pub fn predict_conds(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Intermediate, Vec<Intermediate>)> {
        let (pred, conds) = self.build(m, x)?;
        Ok((m.intermediate(pred), conds))
    }
}

impl Predictor for GekkoLinearTree {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    /// The second argument of the Python method is `return_conds`: a
    /// wrapper that asks for a standard deviation gets the conditions of
    /// the leaves in Python. That is an error here.
    fn predict_std_dyn(&self, _m: &mut Gekko, _x: &[Expr]) -> Result<(Prediction, Prediction)> {
        Err(unsupported("Gekko_LinearTree.predict() returns no standard deviation"))
    }
}

// ----------------------------------------------------- uncertainty wrappers

/// Arguments of [`Delta::predict_std`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeltaArgs {
    /// Confidence level. 0.9 unless set.
    pub conf: f64,
    /// 0 for a confidence interval, 1 for a prediction interval (`PI`).
    pub pi: Num,
    /// Student's t to use instead of the value computed here
    /// (`scipy.stats.t.isf((1 - conf) / 2, n - p)`).
    pub t: Option<f64>,
}

impl Default for DeltaArgs {
    fn default() -> DeltaArgs {
        DeltaArgs { conf: 0.9, pi: Num::Int(0), t: None }
    }
}

/// Uncertainty of a linear model by the delta method (`Delta`).
#[derive(Debug)]
pub struct Delta {
    /// The model that predicts.
    pub model: Box<dyn Predictor>,
    /// The training inputs, one row per point.
    pub x: Vec<Vec<Num>>,
    /// Standard error of the regression.
    pub s: Num,
    /// `(X'X)^-1` as NumPy computed it. Computed from `x` when `None`.
    pub g: Option<Vec<Vec<Num>>>,
}

impl Delta {
    /// The delta method for `model` with training inputs `x` and standard
    /// error `s`.
    pub fn new(model: impl Predictor + 'static, x: Vec<Vec<Num>>, s: impl Into<Num>) -> Delta {
        Delta { model: Box::new(model), x, s: s.into(), g: None }
    }

    /// Read a `delta` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<Delta> {
        check_head(json, "delta")?;
        Ok(Delta {
            model: Box::new(MlModel::from_json(field(json, "model")?)?),
            x: matrix(json, "x")?,
            s: num(json, "s")?,
            g: optional(json, "g").map(|g| to_matrix(g, "g")).transpose()?,
        })
    }

    /// Read a `delta` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<Delta> {
        Delta::from_json(&Json::parse(text)?)
    }

    /// `(X'X)^-1`: the matrix that was given, or the inverse computed here.
    pub fn covariance(&self) -> Result<Vec<Vec<Num>>> {
        if let Some(g) = &self.g {
            return Ok(g.clone());
        }
        let x = floats(&self.x);
        let p = x.first().map(|row| row.len()).unwrap_or(0);
        let xtx: Vec<Vec<f64>> =
            (0..p).map(|i| (0..p).map(|j| x.iter().map(|row| row[i] * row[j]).sum()).collect()).collect();
        Ok(nums(invert(&xtx)?))
    }

    /// Student's t for a confidence level: `t.isf((1 - conf) / 2, n - p)`.
    pub fn t_value(&self, conf: f64) -> Result<f64> {
        let n = self.x.len();
        let p = self.covariance()?.len();
        if n <= p {
            return Err(model_error("Delta: more training points than features are needed"));
        }
        Ok(student_t_isf((1.0 - conf) / 2.0, (n - p) as f64))
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, xi: &[Expr]) -> Result<Intermediate> {
        let decision = self.model.predict_dyn(m, xi)?.one()?;
        Ok(m.intermediate(decision))
    }

    /// The prediction and the half width of its interval
    /// (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, xi: &[Expr], args: DeltaArgs) -> Result<(Intermediate, Intermediate)> {
        let decision = self.model.predict_dyn(m, xi)?.one()?;
        let g = self.covariance()?;
        check_inputs(xi, g.len(), "Delta")?;
        let t = match args.t {
            Some(t) => t,
            None => self.t_value(args.conf)?,
        };
        // x' G x as numpy.dot(numpy.dot(xi, G), xi)
        let mut xg = Vec::with_capacity(g.len());
        for j in 0..g.len() {
            let column: Vec<Expr> = g.iter().map(|row| e(row[j])).collect();
            xg.push(np_dot(xi, &column)?);
        }
        let quad = np_dot(&xg, xi)?;
        let u = e(self.s) * t * (e(args.pi) + quad).sqrt();
        let mean = m.intermediate(decision);
        Ok((mean, m.intermediate(u)))
    }
}

impl Predictor for Delta {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, u) = self.predict_std(m, x, DeltaArgs::default())?;
        Ok((Prediction::One(mean.into()), Prediction::One(u.into())))
    }
}

/// Mean and spread of several models that were trained on resampled data
/// (`Bootstrap`).
#[derive(Debug)]
pub struct Bootstrap {
    /// The models.
    pub models: Vec<Box<dyn Predictor>>,
}

impl Bootstrap {
    /// The bootstrap of `models`.
    pub fn new(models: Vec<Box<dyn Predictor>>) -> Bootstrap {
        Bootstrap { models }
    }

    /// Read a `bootstrap` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<Bootstrap> {
        check_head(json, "bootstrap")?;
        let mut models: Vec<Box<dyn Predictor>> = Vec::new();
        for item in array(json, "models")? {
            models.push(Box::new(MlModel::from_json(item)?));
        }
        Ok(Bootstrap { models })
    }

    /// Read a `bootstrap` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<Bootstrap> {
        Bootstrap::from_json(&Json::parse(text)?)
    }

    fn build(&self, m: &mut Gekko, xi: &[Expr]) -> Result<(Expr, Vec<Expr>)> {
        let count = self.models.len();
        let mut decision: Expr = m.intermediate(0).into();
        let mut predictions = Vec::with_capacity(count);
        for model in &self.models {
            let pred = model.predict_dyn(m, xi)?.one()?;
            decision = decision + m.intermediate(&pred / count);
            predictions.push(pred);
        }
        Ok((decision, predictions))
    }

    /// The mean of the predictions of the models.
    pub fn predict(&self, m: &mut Gekko, xi: &[Expr]) -> Result<Intermediate> {
        let (decision, _) = self.build(m, xi)?;
        Ok(m.intermediate(decision))
    }

    /// The mean and the sample standard deviation of the predictions
    /// (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, xi: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let (decision, predictions) = self.build(m, xi)?;
        let mut ss: Expr = m.intermediate(0).into();
        for pred in &predictions {
            ss = ss + m.intermediate((pred - &decision).pow(2));
        }
        let std = (ss / (self.models.len() as i64 - 1)).sqrt();
        let mean = m.intermediate(decision);
        Ok((mean, m.intermediate(std)))
    }
}

impl Predictor for Bootstrap {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, std) = self.predict_std(m, x)?;
        Ok((Prediction::One(mean.into()), Prediction::One(std.into())))
    }
}

/// A model with a constant uncertainty from conformal prediction
/// (`Conformist`).
#[derive(Debug)]
pub struct Conformist {
    /// The model that predicts.
    pub model: Box<dyn Predictor>,
    /// The uncertainty.
    pub u: Num,
}

impl Conformist {
    /// `model` with the uncertainty `u`.
    pub fn new(model: impl Predictor + 'static, u: impl Into<Num>) -> Conformist {
        Conformist { model: Box::new(model), u: u.into() }
    }

    /// Read a `conformist` object of the JSON schema.
    pub fn from_json(json: &Json) -> Result<Conformist> {
        check_head(json, "conformist")?;
        Ok(Conformist { model: Box::new(MlModel::from_json(field(json, "model")?)?), u: num(json, "u")? })
    }

    /// Read a `conformist` object from JSON text.
    pub fn from_json_str(text: &str) -> Result<Conformist> {
        Conformist::from_json(&Json::parse(text)?)
    }

    /// The prediction for the inputs `x`.
    pub fn predict(&self, m: &mut Gekko, xi: &[Expr]) -> Result<Intermediate> {
        let decision = self.model.predict_dyn(m, xi)?.one()?;
        Ok(m.intermediate(decision))
    }

    /// The prediction and the uncertainty (`return_std=True`).
    pub fn predict_std(&self, m: &mut Gekko, xi: &[Expr]) -> Result<(Intermediate, Intermediate)> {
        let mean = self.predict(m, xi)?;
        Ok((mean, m.intermediate(e(self.u))))
    }
}

impl Predictor for Conformist {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        Ok(Prediction::One(self.predict(m, x)?.into()))
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        let (mean, u) = self.predict_std(m, x)?;
        Ok((Prediction::One(mean.into()), Prediction::One(u.into())))
    }
}

// ---------------------------------------------------------------- any model

/// Any model of this module, as read from JSON by its `type`.
#[derive(Debug)]
pub enum MlModel {
    /// `gpr`
    Gpr(GekkoGpr),
    /// `svr`
    Svr(GekkoSvr),
    /// `nn_sklearn`
    NnSklearn(GekkoNnSklearn),
    /// `nn_tf`
    NnTf(GekkoNnTf),
    /// `scaled`
    Scaled(GekkoScaledModel),
    /// `linear_regression`
    LinearRegression(GekkoLinearRegression),
    /// `decision_tree`
    DecisionTree(GekkoDecisionTree),
    /// `random_forest`
    RandomForest(GekkoRandomForest),
    /// `gradient_booster`
    GradientBooster(GekkoGradientBooster),
    /// `linear_tree`
    LinearTree(GekkoLinearTree),
    /// `delta`
    Delta(Delta),
    /// `bootstrap`
    Bootstrap(Bootstrap),
    /// `conformist`
    Conformist(Conformist),
}

impl MlModel {
    /// Read a model object of the JSON schema, of any type.
    pub fn from_json(json: &Json) -> Result<MlModel> {
        if !matches!(json, Json::Object(_)) {
            return Err(parse_error("a model must be a JSON object"));
        }
        Ok(match text(json, "type")? {
            "gpr" => MlModel::Gpr(GekkoGpr::from_json(json)?),
            "svr" => MlModel::Svr(GekkoSvr::from_json(json)?),
            "nn_sklearn" => MlModel::NnSklearn(GekkoNnSklearn::from_json(json)?),
            "nn_tf" => MlModel::NnTf(GekkoNnTf::from_json(json)?),
            "scaled" => MlModel::Scaled(GekkoScaledModel::from_json(json)?),
            "linear_regression" => MlModel::LinearRegression(GekkoLinearRegression::from_json(json)?),
            "decision_tree" => MlModel::DecisionTree(GekkoDecisionTree::from_json(json)?),
            "random_forest" => MlModel::RandomForest(GekkoRandomForest::from_json(json)?),
            "gradient_booster" => MlModel::GradientBooster(GekkoGradientBooster::from_json(json)?),
            "linear_tree" => MlModel::LinearTree(GekkoLinearTree::from_json(json)?),
            "delta" => MlModel::Delta(Delta::from_json(json)?),
            "bootstrap" => MlModel::Bootstrap(Bootstrap::from_json(json)?),
            "conformist" => MlModel::Conformist(Conformist::from_json(json)?),
            other => return Err(unsupported(format!("gekko-ml: model type \"{other}\" is not supported"))),
        })
    }

    /// Read a model from JSON text.
    pub fn from_json_str(text: &str) -> Result<MlModel> {
        MlModel::from_json(&Json::parse(text)?)
    }

    /// The `type` of the JSON schema.
    pub fn type_name(&self) -> &'static str {
        match self {
            MlModel::Gpr(_) => "gpr",
            MlModel::Svr(_) => "svr",
            MlModel::NnSklearn(_) => "nn_sklearn",
            MlModel::NnTf(_) => "nn_tf",
            MlModel::Scaled(_) => "scaled",
            MlModel::LinearRegression(_) => "linear_regression",
            MlModel::DecisionTree(_) => "decision_tree",
            MlModel::RandomForest(_) => "random_forest",
            MlModel::GradientBooster(_) => "gradient_booster",
            MlModel::LinearTree(_) => "linear_tree",
            MlModel::Delta(_) => "delta",
            MlModel::Bootstrap(_) => "bootstrap",
            MlModel::Conformist(_) => "conformist",
        }
    }

    fn inner(&self) -> &dyn Predictor {
        match self {
            MlModel::Gpr(model) => model,
            MlModel::Svr(model) => model,
            MlModel::NnSklearn(model) => model,
            MlModel::NnTf(model) => model,
            MlModel::Scaled(model) => model,
            MlModel::LinearRegression(model) => model,
            MlModel::DecisionTree(model) => model,
            MlModel::RandomForest(model) => model,
            MlModel::GradientBooster(model) => model,
            MlModel::LinearTree(model) => model,
            MlModel::Delta(model) => model,
            MlModel::Bootstrap(model) => model,
            MlModel::Conformist(model) => model,
        }
    }
}

impl Predictor for MlModel {
    fn predict_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<Prediction> {
        self.inner().predict_dyn(m, x)
    }

    fn predict_std_dyn(&self, m: &mut Gekko, x: &[Expr]) -> Result<(Prediction, Prediction)> {
        self.inner().predict_std_dyn(m, x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_precision_numbers_print_as_numpy_prints_them() {
        let cases: [(f32, &str); 9] = [
            (0.1, "0.1"),
            (-0.2, "-0.2"),
            (0.25, "0.25"),
            (1.0, "1.0"),
            (1e-5, "1e-05"),
            (123456.7, "123456.7"),
            (1e16, "1e+16"),
            (0.0, "0.0"),
            (16777216.0, "16777216.0"),
        ];
        for (value, text) in cases {
            assert_eq!(float32_repr(value), text);
        }
    }

    #[test]
    fn students_t_matches_tables_closed_forms_and_integration() {
        // upper percentage points as printed in statistical tables (3 decimals)
        let table = [
            (0.025, 1.0, 12.706),
            (0.05, 5.0, 2.015),
            (0.025, 5.0, 2.571),
            (0.025, 10.0, 2.228),
            (0.05, 20.0, 1.725),
            (0.005, 30.0, 2.750),
            (0.1, 2.0, 1.886),
            (0.25, 4.0, 0.741),
            (0.025, 120.0, 1.980),
        ];
        for (q, df, want) in table {
            let got = student_t_isf(q, df);
            assert!((got - want).abs() < 6e-4, "isf({q}, {df}) = {got}, tables give {want}");
            assert!((student_t_sf(got, df) - q).abs() < 1e-13, "round trip of {q}, {df}");
        }
        // closed forms: one degree of freedom is Cauchy, two has t = (1 - 2q) / sqrt(2 q (1 - q))
        for q in [0.4_f64, 0.1, 0.03, 0.004] {
            let cauchy = (std::f64::consts::PI * (0.5 - q)).tan();
            assert!((student_t_isf(q, 1.0) - cauchy).abs() < 1e-10 * cauchy, "df 1, q {q}");
            let two = (1.0 - 2.0 * q) / (2.0 * q * (1.0 - q)).sqrt();
            assert!((student_t_isf(q, 2.0) - two).abs() < 1e-10 * two, "df 2, q {q}");
        }
        // the tail against Simpson's rule on the density, from 0 to t
        for df in [3.0_f64, 5.0, 7.5, 12.0, 40.0] {
            let norm = (ln_gamma(0.5 * (df + 1.0)) - ln_gamma(0.5 * df)).exp() / (df * std::f64::consts::PI).sqrt();
            let density = |t: f64| norm * (1.0 + t * t / df).powf(-0.5 * (df + 1.0));
            for t in [0.3_f64, 1.0, 2.5, 4.0] {
                let n = 4000;
                let h = t / n as f64;
                let mut area = density(0.0) + density(t);
                for i in 1..n {
                    area += density(i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
                }
                let tail = 0.5 - area * h / 3.0;
                assert!((student_t_sf(t, df) - tail).abs() < 1e-11, "sf({t}, {df})");
                assert!((student_t_sf(-t, df) - (1.0 - tail)).abs() < 1e-11);
            }
        }
        assert_eq!(student_t_isf(0.5, 3.0), 0.0);
        assert!((student_t_isf(0.975, 10.0) + student_t_isf(0.025, 10.0)).abs() < 1e-12);
        assert!(student_t_isf(0.0, 3.0).is_nan());
        assert!(student_t_isf(0.1, 0.0).is_nan());
        // ln_gamma against factorials
        assert!((ln_gamma(5.0) - 24f64.ln()).abs() < 1e-13);
        assert!((ln_gamma(0.5) - std::f64::consts::PI.sqrt().ln()).abs() < 1e-13);
    }

    #[test]
    fn inverses_multiply_back_to_the_identity() {
        let l = vec![vec![2.0, 0.0, 0.0], vec![0.5, 1.5, 0.0], vec![-1.0, 0.25, 0.8]];
        let inv = invert_lower(&l).unwrap();
        let a = vec![vec![4.0, 1.0, 0.5], vec![1.0, 3.0, 0.2], vec![0.5, 0.2, 2.0]];
        let ainv = invert(&a).unwrap();
        for i in 0..3 {
            assert!(inv[i].iter().skip(i + 1).all(|v| *v == 0.0), "upper part is zero");
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                let got: f64 = (0..3).map(|k| l[i][k] * inv[k][j]).sum();
                assert!((got - want).abs() < 1e-14);
                let got: f64 = (0..3).map(|k| a[i][k] * ainv[k][j]).sum();
                assert!((got - want).abs() < 1e-14);
            }
        }
        assert!(invert(&[vec![1.0, 2.0], vec![2.0, 4.0]]).is_err());
        assert!(invert_lower(&[vec![0.0]]).is_err());
    }

    #[test]
    fn kernels_flatten_as_python_flattens_them() {
        let (a, b, c) = (Kernel::constant(2.0), Kernel::rbf(1.0), Kernel::white(0.1));
        let shape = |k: &Kernel| k.flatten().functions.iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(shape(&(a.clone() * b.clone() + c.clone())), vec![2, 1]);
        assert!((a.clone() * b.clone() + c.clone()).is_flattened_exactly());
        assert_eq!(shape(&(a.clone() * b.clone() * c.clone())), vec![3]);
        assert!((a.clone() * b.clone() * c.clone()).is_flattened_exactly());
        // the three shapes Python gets wrong
        let sum_times = (a.clone() + b.clone()) * c.clone();
        assert_eq!(shape(&sum_times), vec![1, 2]);
        assert!(!sum_times.is_flattened_exactly());
        let times_sum = a.clone() * (b.clone() + c.clone());
        assert_eq!(shape(&times_sum), vec![1, 1, 1]);
        assert!(!times_sum.is_flattened_exactly());
        let times_product = a.clone() * (b.clone() * c.clone());
        assert_eq!(shape(&times_product), vec![1, 2]);
        assert!(!times_product.is_flattened_exactly());
        // a power is one function
        let power = a.clone() * (b.clone() + c.clone()).pow(2);
        assert_eq!(shape(&power), vec![2]);
        assert!(power.is_flattened_exactly());
        assert_eq!(format!("{}", a * b + c), "Term 1\n  Constant [2.0]\n*\n  RBF [1.0]\n+\nTerm 2\n  White [0.1]\n");
    }
}
