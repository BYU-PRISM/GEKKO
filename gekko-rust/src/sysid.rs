//! System identification: fit an ARX time-series model to data
//! (`m.sysid` in Python).

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::model::Gekko;
use crate::objects::ArxModel;
use crate::solve::SolveArgs;

/// How the data is shifted before the fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    /// No shift: the model has no constant term.
    None,
    /// Subtract the first row of the data.
    Init,
    /// Subtract the mean of the data.
    Mean,
    /// Fit the constant term (the default).
    Calc,
}

/// What the fit minimizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pred {
    /// The error of the model's own prediction over the whole data set
    /// (output error). Solved with APMonitor. The default.
    Model,
    /// The error of the prediction one step ahead from the measurements
    /// (ARX). A linear least-squares fit: fast, no solver needed.
    Meas,
}

/// Settings of `Gekko::sysid`. `SysidOptions::default()` has Python's defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct SysidOptions {
    /// Number of output terms.
    pub na: usize,
    /// Number of input terms.
    pub nb: usize,
    /// Input delay in time steps.
    pub nk: usize,
    /// Shift of the data.
    pub shift: Shift,
    /// Scale inputs and outputs to a range of 1 before the fit.
    pub scale: bool,
    /// 1 or more shows the solver's output and the result.
    pub diaglevel: i64,
    /// What the fit minimizes.
    pub pred: Pred,
    /// Weight of the fit in the objective.
    pub objf: f64,
}

impl Default for SysidOptions {
    fn default() -> SysidOptions {
        SysidOptions { na: 1, nb: 1, nk: 0, shift: Shift::Calc, scale: true, diaglevel: 0, pred: Pred::Model, objf: 100.0 }
    }
}

/// Result of `Gekko::sysid`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sysid {
    /// Predicted outputs, one row per time point and one column per output.
    pub ypred: Vec<Vec<f64>>,
    /// The fitted model, for `Gekko::arx`.
    pub model: ArxModel,
    /// Steady-state gain of each output (row) to each input (column).
    pub gain: Vec<Vec<f64>>,
}

/// Python's `'%e' % v`: six decimals and an exponent of at least two digits.
pub(crate) fn py_e(v: f64) -> String {
    let text = format!("{v:.6e}");
    match text.split_once('e') {
        Some((mantissa, exponent)) => {
            let (sign, digits) = match exponent.strip_prefix('-') {
                Some(rest) => ('-', rest),
                None => ('+', exponent),
            };
            format!("{mantissa}e{sign}{digits:0>2}")
        }
        None => text,
    }
}

/// Least-squares solution of `a x = b` of smallest norm, by a one-sided
/// Jacobi singular value decomposition. `a` is given by columns.
pub(crate) fn lstsq(columns: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = columns.len();
    let mut u: Vec<Vec<f64>> = columns.to_vec();
    let mut v: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    let dot = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(a, b)| a * b).sum::<f64>();
    for _sweep in 0..100 {
        let mut rotated = false;
        for p in 0..n {
            for q in (p + 1)..n {
                let alpha = dot(&u[p], &u[p]);
                let beta = dot(&u[q], &u[q]);
                let gamma = dot(&u[p], &u[q]);
                if gamma == 0.0 || gamma.abs() <= 1e-15 * (alpha * beta).sqrt() {
                    continue;
                }
                rotated = true;
                let zeta = (beta - alpha) / (2.0 * gamma);
                let t = zeta.signum() / (zeta.abs() + (1.0 + zeta * zeta).sqrt());
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = c * t;
                for matrix in [&mut u, &mut v] {
                    let (left, right) = matrix.split_at_mut(q);
                    for (x, y) in left[p].iter_mut().zip(right[0].iter_mut()) {
                        let (xp, xq) = (*x, *y);
                        *x = c * xp - s * xq;
                        *y = s * xp + c * xq;
                    }
                }
            }
        }
        if !rotated {
            break;
        }
    }
    let sigma2: Vec<f64> = u.iter().map(|column| dot(column, column)).collect();
    let largest = sigma2.iter().cloned().fold(0.0, f64::max);
    let mut x = vec![0.0; n];
    for j in 0..n {
        // singular values below 1e-15 of the largest are dropped
        if sigma2[j] <= 1e-30 * largest || sigma2[j] == 0.0 {
            continue;
        }
        let weight = dot(&u[j], b) / sigma2[j];
        for (xi, vij) in x.iter_mut().zip(&v[j]) {
            *xi += vij * weight;
        }
    }
    x
}

fn model_error(text: &str) -> GekkoError {
    GekkoError::Model(text.to_string())
}

impl Gekko {
    /// Fit a linear time-series (ARX) model to data (`m.sysid`).
    ///
    /// `t` holds the time points, `u` one row of inputs per time point and
    /// `y` one row of outputs per time point. The model is
    ///
    /// `y[k+1] = sum(a[i] * y[k-i]) + sum(b[i] * u[k-i]) + c`
    ///
    /// The result holds the predicted outputs, the model for
    /// [`Gekko::arx`] and the steady-state gains.
    pub fn sysid(&mut self, t: &[f64], u: &[Vec<f64>], y: &[Vec<f64>], options: &SysidOptions) -> Result<Sysid> {
        let n = u.len();
        let nu = u.first().map(|row| row.len()).unwrap_or(0);
        let ny = y.first().map(|row| row.len()).unwrap_or(0);
        if ny == 0 || nu == 0 || t.is_empty() {
            return Err(model_error("time (t), inputs (u), outputs (y) must contain data"));
        }
        if t.len() != n || t.len() != y.len() || u.iter().any(|r| r.len() != nu) || y.iter().any(|r| r.len() != ny) {
            return Err(model_error("Data rows must be equal for t,u,y"));
        }
        let (na, nk) = (options.na, options.nk);
        let nbk = options.nb + nk;
        let m = na.max(nbk);
        if n <= m {
            return Err(model_error("sysid needs more data rows than model terms"));
        }
        let mut u: Vec<Vec<f64>> = u.to_vec();
        let mut y: Vec<Vec<f64>> = y.to_vec();
        let column = |data: &[Vec<f64>], j: usize| -> Vec<f64> { data.iter().map(|row| row[j]).collect() };
        let min = |v: &[f64]| v.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = |v: &[f64]| v.iter().cloned().fold(f64::NEG_INFINITY, f64::max);

        // scale each input and output to a range of 1
        let mut ks = vec![vec![1.0; nu]; ny];
        let (mut y_min, mut y_range) = (vec![0.0; ny], vec![1.0; ny]);
        let (mut u_min, mut u_range) = (vec![0.0; nu], vec![1.0; nu]);
        if options.scale {
            for j in 0..ny {
                let c = column(&y, j);
                y_min[j] = min(&c);
                y_range[j] = f64::max(1.0, max(&c) - y_min[j]);
            }
            for j in 0..nu {
                let c = column(&u, j);
                u_min[j] = min(&c);
                u_range[j] = f64::max(1.0, max(&c) - u_min[j]);
            }
            for i in 0..n {
                for j in 0..nu {
                    u[i][j] = (u[i][j] - u_min[j]) / u_range[j];
                }
                for j in 0..ny {
                    y[i][j] = (y[i][j] - y_min[j]) / y_range[j];
                }
            }
            for i in 0..ny {
                for j in 0..nu {
                    ks[i][j] = y_range[i] / u_range[j];
                }
            }
        }

        // shift
        let (u_ss, y_ss): (Vec<f64>, Vec<f64>) = match options.shift {
            Shift::Init => (u[0].clone(), y[0].clone()),
            Shift::Mean => (
                (0..nu).map(|j| column(&u, j).iter().sum::<f64>() / n as f64).collect(),
                (0..ny).map(|j| column(&y, j).iter().sum::<f64>() / n as f64).collect(),
            ),
            _ => (vec![0.0; nu], vec![0.0; ny]),
        };
        if matches!(options.shift, Shift::Init | Shift::Mean) {
            for i in 0..n {
                for j in 0..nu {
                    u[i][j] -= u_ss[j];
                }
                for j in 0..ny {
                    y[i][j] -= y_ss[j];
                }
            }
        }

        // least-squares fit of each output, one step ahead
        let mut alpha = vec![vec![0.0; ny]; na];
        let mut beta = vec![vec![vec![0.0; nu]; nbk]; ny];
        let mut gamma = vec![0.0; ny];
        let mut ypred = vec![vec![0.0; ny]; n];
        for i in 0..ny {
            let yc = column(&y, i);
            let mut columns: Vec<Vec<f64>> = Vec::new();
            for j in 0..na {
                columns.push(yc[m - j - 1..n - j - 1].to_vec());
            }
            for j in 0..nu {
                let uc = column(&u, j);
                for k in 0..nbk {
                    columns.push(uc[m - k - 1..n - k - 1].to_vec());
                }
            }
            if options.shift == Shift::Calc {
                columns.push(vec![1.0; n - m]);
            }
            let params = lstsq(&columns, &yc[m..n]);
            for j in 0..na {
                alpha[j][i] = params[j];
            }
            for j in 0..nu {
                for k in 0..nbk {
                    beta[i][k][j] = params[na + j * nbk + k];
                }
            }
            gamma[i] = if options.shift == Shift::Calc { params[params.len() - 1] } else { 0.0 };
            for j in 0..m {
                ypred[j][i] = y[j][i];
            }
            for j in m..n {
                for k in 0..na {
                    ypred[j][i] += alpha[k][i] * ypred[j - 1 - k][i];
                }
                for iu in 0..nu {
                    for k in 0..nbk {
                        ypred[j][i] += beta[i][k][iu] * u[j - 1 - k][iu];
                    }
                }
                ypred[j][i] += gamma[i];
            }
        }

        // steady-state gain
        let mut gain = vec![vec![0.0; nu]; ny];
        for j in 0..ny {
            for k in 0..nu {
                let sa: f64 = (0..na).map(|kk| alpha[kk][j]).sum();
                let sb: f64 = (0..nbk).map(|kk| beta[j][kk][k]).sum();
                gain[j][k] = sb / (1.0 - sa);
            }
        }

        if options.pred == Pred::Model {
            if n >= 1000 {
                self.warn("sysid recommendation: switch to pred='meas' for faster solution");
            }
            let mut syid = Gekko::builder().remote(self.remote).server(self.server.clone()).build()?;
            syid.options.solver = crate::options::Solver::Ipopt;
            if let Some(exe) = &self.apm_exe {
                syid.set_apm_exe(exe.clone());
            }
            let mut raw: Vec<String> = Vec::new();
            for line in [
                "Objects".to_string(),
                format!("  sum_a[1:ny] = sum({na})"),
                format!("  sum_b[1:ny][1::nu] = sum({nbk})"),
                "End Objects".to_string(),
                "  ".to_string(),
                "Connections".to_string(),
                "  a[1:na][1::ny] = sum_a[1::ny].x[1:na]".to_string(),
                "  b[1:nb][1::nu][1:::ny] = sum_b[1:::ny][1::nu].x[1:nb]".to_string(),
                "  sum_a[1:ny] = sum_a[1:ny].y".to_string(),
                "  sum_b[1:ny][1::nu] = sum_b[1:ny][1::nu].y".to_string(),
                "End Connections".to_string(),
                "  ".to_string(),
                "Constants".to_string(),
                format!("  n = {n}"),
                format!("  nu = {nu}"),
                format!("  ny = {ny}"),
                format!("  na = {na}"),
                format!("  nb = {nbk}"),
                format!("  m = {m}"),
                "  ".to_string(),
                "Parameters".to_string(),
                "  a[1:na][1::ny] = 0.9 !>= 0.00001 <= 0.9999999".to_string(),
                "  b[1:nb][1::nu][1:::ny] = 0".to_string(),
                "  c[1:ny] = 0".to_string(),
                "  u[1:n][1::nu]".to_string(),
                "  y[1:m][1::ny]".to_string(),
                "  z[1:n][1::ny]".to_string(),
                "  Ks[1:ny][1::nu] = 1".to_string(),
                "  ".to_string(),
                "Variables".to_string(),
                "  y[m+1:n][1::ny] = 0".to_string(),
                "  sum_a[1:ny] = 0 !<= 1".to_string(),
                "  sum_b[1:ny][1::nu] = 0".to_string(),
                "  K[1:ny][1::nu] = 0 >=-1e8 <=1e8".to_string(),
                "  ".to_string(),
                "Equations".to_string(),
            ] {
                raw.push(line);
            }
            let mut eqn = String::from("  y[m+1:n][1::ny] = a[1][1::ny]*y[m:n-1][1::ny]");
            for j in 1..=nu {
                eqn.push_str(&format!("+b[1][{j}][1::ny]*u[m:n-1][{j}]"));
                for i in 2..=nbk {
                    eqn.push_str(&format!("+b[{i}][{j}][1::ny]*u[m-{}:n-{i}][{j}]", i - 1));
                }
            }
            for i in 2..=na {
                eqn.push_str(&format!("+a[{i}][1::ny]*y[m-{}:n-{i}][1::ny]", i - 1));
            }
            eqn.push_str("+c[1::ny]");
            raw.push(eqn);
            raw.push(String::new());
            raw.push("  K[1:ny][1::nu] * (1 - sum_a[1:ny]) = Ks[1:ny][1::nu] * sum_b[1:ny][1::nu]".to_string());
            raw.push(format!("  minimize {} * (y[m+1:n][1::ny] - z[m+1:n][1::ny])^2", py_e(options.objf)));
            raw.push("  minimize 1e-3 * a[1:na][1::ny]^2".to_string());
            raw.push("  minimize 1e-3 * b[1:nb][1::nu][1:::ny]^2".to_string());
            raw.push("  minimize 1e-3 * c[1:ny]^2".to_string());
            raw.push("File *.csv".to_string());
            for j in 1..=nu {
                for i in 1..=n {
                    raw.push(format!("u[{i}][{j}], {}", py_e(u[i - 1][j - 1])));
                }
            }
            for name in ["z", "y"] {
                for k in 1..=ny {
                    for i in 1..=n {
                        raw.push(format!("{name}[{i}][{k}], {}", py_e(y[i - 1][k - 1])));
                    }
                }
            }
            for k in 1..=ny {
                for j in 1..=nu {
                    raw.push(format!("Ks[{k}][{j}], {}", py_e(ks[k - 1][j - 1])));
                    raw.push(format!("K[{k}][{j}], {}", py_e(gain[k - 1][j - 1])));
                }
            }
            for j in 1..=na {
                for k in 1..=ny {
                    raw.push(format!("a[{j}][{k}], {}", py_e(alpha[j - 1][k - 1])));
                }
            }
            for k in 1..=ny {
                for j in 1..=nbk {
                    for kk in 1..=nu {
                        raw.push(format!("b[{j}][{kk}][{k}], {}", py_e(beta[k - 1][j - 1][kk - 1])));
                    }
                }
            }
            for j in 1..=ny {
                raw.push(format!("c[{j}], {}", py_e(gamma[j - 1])));
            }
            raw.push("End File".to_string());
            raw.push("File overrides.dbs".to_string());
            raw.push(" apm.solver=3".to_string());
            raw.push(" apm.imode=2".to_string());
            raw.push(" apm.max_iter=800".to_string());
            raw.push(format!(" apm.diaglevel={}", options.diaglevel - 1));
            for i in 1..=ny {
                let status = if options.shift == Shift::Calc { 1 } else { 0 };
                raw.push(format!(" c[{i}].status={status}"));
            }
            for k in 1..=ny {
                for i in 1..=na {
                    raw.push(format!(" a[{i}][{k}].status=1"));
                }
            }
            for k in 1..=ny {
                for j in 1..=nu {
                    for i in 1..=nbk {
                        let status = if i <= nk { 0 } else { 1 };
                        raw.push(format!(" b[{i}][{j}][{k}].status={status}"));
                    }
                }
            }
            raw.push("End File".to_string());
            raw.push("File *.info".to_string());
            for i in 1..=ny {
                raw.push(format!("FV, c[{i}]"));
            }
            for k in 1..=ny {
                for i in 1..=na {
                    raw.push(format!("FV, a[{i}][{k}]"));
                }
            }
            for k in 1..=ny {
                for j in 1..=nu {
                    for i in 1..=nbk {
                        raw.push(format!("FV, b[{i}][{j}][{k}]"));
                    }
                }
            }
            raw.push("End File".to_string());
            for line in raw {
                syid.raw(line);
            }
            let solved = syid.solve(SolveArgs { disp: options.diaglevel >= 1, debug: 1 });
            let text = std::fs::read_to_string(syid.path().join("results.json"));
            // the identification model is not needed after its solution is read
            syid.cleanup();
            solved?;
            let sol = Json::parse(&text?)?;
            let read = |name: String| -> Result<f64> {
                sol.get(&name)
                    .and_then(Json::as_f64_vec)
                    .and_then(|values| values.first().copied())
                    .ok_or_else(|| GekkoError::Parse(format!("sysid: {name} is not in the solution")))
            };
            for j in 0..ny {
                for i in 0..n {
                    ypred[i][j] = read(format!("y[{}][{}]", i + 1, j + 1))?;
                }
            }
            for j in 1..=ny {
                for i in 1..=na {
                    alpha[i - 1][j - 1] = read(format!("a[{i}][{j}]"))?;
                }
            }
            for k in 1..=ny {
                for j in 1..=nu {
                    for i in 1..=nbk {
                        beta[k - 1][i - 1][j - 1] = read(format!("b[{i}][{j}][{k}]"))?;
                    }
                }
            }
            for i in 1..=ny {
                gamma[i - 1] = read(format!("c[{i}]"))?;
            }
            for j in 1..=ny {
                for i in 1..=nu {
                    gain[j - 1][i - 1] = read(format!("k[{j}][{i}]"))?;
                }
            }
        }

        // undo the shift
        if matches!(options.shift, Shift::Init | Shift::Mean) {
            for i in 0..ny {
                gamma[i] = y_ss[i];
                for j in 0..na {
                    gamma[i] -= y_ss[i] * alpha[j][i];
                }
                for j in 0..nu {
                    for k in 0..nbk {
                        gamma[i] -= u_ss[j] * beta[i][k][j];
                    }
                }
            }
        }
        for row in ypred.iter_mut() {
            for j in 0..ny {
                row[j] += y_ss[j];
            }
        }
        // undo the scaling
        if options.scale {
            for i in 0..ny {
                gamma[i] *= y_range[i];
                for j in 0..nbk {
                    for k in 0..nu {
                        beta[i][j][k] = beta[i][j][k] * y_range[i] / u_range[k];
                    }
                }
            }
            for i in 0..ny {
                let mut bsum = 0.0;
                for j in 0..nu {
                    bsum += (0..nbk).map(|k| beta[i][k][j]).sum::<f64>() * u_min[j];
                }
                let alpha_sum: f64 = (0..na).map(|k| alpha[k][i]).sum();
                gamma[i] = gamma[i] + y_min[i] * (1.0 - alpha_sum) - bsum;
            }
            for row in ypred.iter_mut() {
                for j in 0..ny {
                    row[j] = row[j] * y_range[j] + y_min[j];
                }
            }
        }
        // steady-state gains in the units of u and y
        for j in 0..ny {
            let sa: f64 = (0..na).map(|i| alpha[i][j]).sum();
            for k in 0..nu {
                let sb: f64 = (0..nbk).map(|i| beta[j][i][k]).sum();
                gain[j][k] = sb / (1.0 - sa);
            }
        }
        let model = ArxModel { a: alpha, b: beta, c: gamma };
        if options.diaglevel >= 1 {
            println!("---Final---\nGain\n{gain:?}\nalpha\n{:?}\nbeta\n{:?}\ngamma\n{:?}", model.a, model.b, model.c);
        }
        Ok(Sysid { ypred, model, gain })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponent_format_is_pythons() {
        assert_eq!(py_e(100.0), "1.000000e+02");
        assert_eq!(py_e(0.0), "0.000000e+00");
        assert_eq!(py_e(-0.00123456789), "-1.234568e-03");
        assert_eq!(py_e(1.5e120), "1.500000e+120");
    }

    #[test]
    fn least_squares_fits_a_line() {
        // y = 2 x + 1
        let x = vec![0.0, 1.0, 2.0, 3.0];
        let ones = vec![1.0; 4];
        let y = vec![1.0, 3.0, 5.0, 7.0];
        let p = lstsq(&[x, ones], &y);
        assert!((p[0] - 2.0).abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12, "{p:?}");
    }

    #[test]
    fn least_squares_gives_the_smallest_solution_when_columns_repeat() {
        let x = vec![1.0, 2.0, 3.0];
        let y = vec![2.0, 4.0, 6.0];
        let p = lstsq(&[x.clone(), x], &y);
        assert!((p[0] - 1.0).abs() < 1e-10 && (p[1] - 1.0).abs() < 1e-10, "{p:?}");
    }
}
