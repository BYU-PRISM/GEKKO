//! Objects: the files written for each object are compared with the files
//! Python GEKKO wrote (model, data, options and the object's own data
//! files), then the model is solved and every value is compared with the
//! value Python held.

mod common;
mod models;

use common::{apm_available, assert_all_values_match, assert_folder_matches};
use gekko::prelude::*;

fn check(mut m: Gekko, name: &str) {
    m.remove_files_on_drop(true);
    m.write_files().unwrap();
    assert_folder_matches(&m, name);
    if !apm_available() {
        eprintln!("{name}: files compared, not solved: no apm executable");
        return;
    }
    m.run(Disp::Off).unwrap();
    assert_all_values_match(&m, name);
}

#[test]
fn functions_with_continuous_derivatives() {
    check(models::logic2(), "logic2");
}

#[test]
fn functions_with_binary_variables() {
    let m = models::logic3();
    assert_eq!(m.options.solver, Solver::Apopt, "binary variables select APOPT");
    check(m, "logic3");
}

#[test]
fn a_solver_that_handles_integers_is_kept() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.options.solver = Solver::Cpopt;
    let x = m.var(1.0);
    m.abs3(x);
    assert_eq!(m.options.solver, Solver::Cpopt);
}

#[test]
fn piecewise_linear_and_splines() {
    check(models::splines(), "splines");
}

#[test]
fn bspline_from_knots_and_coefficients() {
    check(models::bspline_knots(), "bspline_knots");
}

#[test]
fn arx_and_delay() {
    check(models::arx(), "arx");
}

#[test]
fn state_space() {
    check(models::statespace(), "statespace");
}

#[test]
fn linear_constraints_and_quadratic_objective() {
    check(models::linear(), "linear");
}

#[test]
fn sum_integral_and_periodic() {
    check(models::sums(), "sums");
}

#[test]
fn vsum_over_data() {
    check(models::vsum(), "vsum");
}

#[test]
fn covariance() {
    check(models::cov(), "cov");
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.param(1.0);
    let none: Vec<Expr> = Vec::new();
    assert_eq!(m.cov(none.clone(), vec![x], 1, None).unwrap_err().to_string(), "x must not be empty");
    assert_eq!(
        m.cov(vec![x, x], vec![x], 1, None).unwrap_err().to_string(),
        "x and y length mismatch: len(x)=2 vs len(y)=1"
    );
    assert_eq!(
        m.cov(vec![x], vec![x], 1, None).unwrap_err().to_string(),
        "ddof must satisfy 0 <= ddof < N (N=1), got ddof=1"
    );
    assert_eq!(
        m.cov_matrix(vec![vec![x, x], vec![x]], 0, None).unwrap_err().to_string(),
        "All vectors in x must have the same length. x[0] has 2 but x[1] has 1"
    );
}

#[test]
fn objects_check_their_arguments() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.param(1.0);
    let y = m.var(());
    let err = m.pwl(x, y, &[1.0, 2.0], &[1.0], false).unwrap_err();
    assert_eq!(err.to_string(), "Data arrays must have the same length");
    let err = m.periodic(x).unwrap_err();
    assert_eq!(err.to_string(), "Variable must be calculated and dynamic (Var,SV,CV,MV)");
    let fv = m.fv(1.0);
    assert!(m.periodic(fv).is_err());
    let mv = m.mv(1.0);
    assert!(m.periodic(mv).is_ok());
    let err = m.delay(x, y, 0).unwrap_err();
    assert!(err.to_string().contains("positive integer"));
    let err = m.state_space(&StateSpace::new(vec![vec![1.0, 2.0]], vec![vec![1.0]], vec![vec![1.0]])).unwrap_err();
    assert_eq!(err.to_string(), "Inconsistent matrix sizes.");
    let err = m.axb(&Axb::dense(vec![vec![1.0, 2.0]], vec![1.0, 2.0])).unwrap_err();
    assert_eq!(err.to_string(), "The number of A matrix rows and b vector size must be the same");
    let err = m.qobj_with(&Qobj::dense(vec![1.0, 2.0], vec![]), &[y]).unwrap_err();
    assert_eq!(err.to_string(), "Optional x must have same dimension as b");
    let bad = ArxModel { a: vec![vec![0.5]], b: vec![vec![vec![1.0]]], c: vec![0.0, 1.0] };
    assert_eq!(m.arx(&bad).unwrap_err().to_string(), "c (ny) dimension must be length 1");
}

fn matrix(json: &gekko::json::Json) -> Vec<Vec<f64>> {
    json.as_array().unwrap().iter().map(|row| row.as_f64_vec().unwrap()).collect()
}

/// `m.sysid` gives the model, prediction and gains that Python gives for
/// the same data and settings.
#[test]
fn system_identification_matches_python() {
    let data = gekko::json::Json::parse(&common::fixture("sysid", "data.json")).unwrap();
    let t = data.get("t").unwrap().as_f64_vec().unwrap();
    let u = matrix(data.get("u").unwrap());
    let y = matrix(data.get("y").unwrap());
    for case in data.get("cases").unwrap().as_array().unwrap() {
        let s = case.get("settings").unwrap();
        let int = |key: &str, default: usize| s.get(key).and_then(|v| v.as_f64()).map(|v| v as usize).unwrap_or(default);
        let options = SysidOptions {
            na: int("na", 1),
            nb: int("nb", 1),
            nk: int("nk", 0),
            shift: match s.get("shift").and_then(|v| v.as_str()) {
                Some("init") => Shift::Init,
                Some("mean") => Shift::Mean,
                Some("none") => Shift::None,
                _ => Shift::Calc,
            },
            scale: !matches!(s.get("scale"), Some(gekko::json::Json::Bool(false))),
            pred: if s.get("pred").unwrap().as_str() == Some("model") { Pred::Model } else { Pred::Meas },
            ..SysidOptions::default()
        };
        if options.pred == Pred::Model && !apm_available() {
            continue;
        }
        // the least-squares fit is compared tightly, the solved fit as solutions are
        let tol = if options.pred == Pred::Meas { 1e-8 } else { 2e-5 };
        let close = |got: f64, want: f64, what: &str| {
            assert!((got - want).abs() <= tol * (1.0 + want.abs()), "{options:?} {what}: got {got}, Python {want}");
        };
        let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
        m.remove_files_on_drop(true);
        let fit = m.sysid(&t, &u, &y, &options).unwrap();
        let a = matrix(case.get("a").unwrap());
        for (i, row) in a.iter().enumerate() {
            for (j, want) in row.iter().enumerate() {
                close(fit.model.a[i][j], *want, "a");
            }
        }
        let b = case.get("b").unwrap().as_array().unwrap();
        for (i, output) in b.iter().enumerate() {
            for (j, row) in matrix(output).iter().enumerate() {
                for (k, want) in row.iter().enumerate() {
                    close(fit.model.b[i][j][k], *want, "b");
                }
            }
        }
        for (i, want) in case.get("c").unwrap().as_f64_vec().unwrap().iter().enumerate() {
            close(fit.model.c[i], *want, "c");
        }
        for (i, row) in matrix(case.get("K").unwrap()).iter().enumerate() {
            for (j, want) in row.iter().enumerate() {
                close(fit.gain[i][j], *want, "gain");
            }
        }
        for (i, row) in matrix(case.get("ypred").unwrap()).iter().enumerate() {
            for (j, want) in row.iter().enumerate() {
                close(fit.ypred[i][j], *want, "ypred");
            }
        }
    }
}
