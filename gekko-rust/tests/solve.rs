//! Models are solved with the local apm executable and the solution is
//! compared with the one Python GEKKO held for the same model
//! (expected.json of each fixture).
//!
//! The tests pass without checking anything when no executable is found.

mod common;
mod models;

use common::{apm_available, assert_same_solution};
use gekko::prelude::*;

macro_rules! need_apm {
    () => {
        if !apm_available() {
            eprintln!("skipped: no apm executable");
            return;
        }
    };
}

#[test]
fn hs71_solves_like_python() {
    need_apm!();
    let mut t = models::hs71();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let [x1, x2, x3, x4] = t.x;
    let m = &t.m;
    assert_same_solution(
        m,
        "hs71",
        &[("v1", &m[x1].value), ("v2", &m[x2].value), ("v3", &m[x3].value), ("v4", &m[x4].value)],
    );
    assert!((m.options.objfcnval - 17.0140171).abs() < 1e-5);
    assert_eq!(m.options.cyclecount, 1);
    assert!(m.output().contains("Successful solution"));
}

#[test]
fn mpc_solves_like_python() {
    need_apm!();
    let mut t = models::mpc();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let m = &t.m;
    assert_same_solution(
        m,
        "mpc",
        &[("u", &m[t.u].value), ("y", &m[t.y].value), ("gain", &m[t.gain].value), ("s", &m[t.s].value)],
    );
    // options that APMonitor reports for each variable
    assert_eq!(m[t.u].pred.len(), 11);
    assert_eq!(m[t.u].dpred.len(), 10);
    assert!((m[t.u].newval.unwrap() - m[t.u].value[1]).abs() < 1e-6);
    assert_eq!(m[t.y].pred.len(), 11);
    assert!((m[t.y].pred[10] - m[t.y].value[10]).abs() < 1e-6);
    assert_eq!(m[t.s].pred.len(), 11);
    assert!(m[t.gain].newval.is_some());
}

#[test]
fn estimation_solves_like_python() {
    need_apm!();
    let mut t = models::estimation();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let m = &t.m;
    assert_same_solution(m, "estimation", &[("k", &m[t.k].value), ("y", &m[t.y].value)]);
}

#[test]
fn connections_solve_like_python() {
    need_apm!();
    let mut t = models::connections();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let m = &t.m;
    assert_same_solution(
        m,
        "connections",
        &[
            ("x", &m[t.x].value),
            ("y", &m[t.y].value),
            ("z", &m[t.z].value),
            ("w", &m[t.w].value),
            ("f", &m[t.f].value),
            ("u", &m[t.u].value),
        ],
    );
    assert!((m[t.x].value[5] - 0.5).abs() < 1e-6, "x is fixed at the end");
    assert!((m[t.z].value[3] - 0.25).abs() < 1e-6, "z is fixed at step 3");
}

#[test]
fn integer_solves_like_python() {
    need_apm!();
    let mut t = models::integer();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let [x1, x2, x3, x4] = t.x;
    let m = &t.m;
    assert_same_solution(
        m,
        "integer",
        &[("v1", &m[x1].value), ("v2", &m[x2].value), ("int_v3", &m[x3].value), ("int_v4", &m[x4].value)],
    );
    assert_eq!(m[x3].value[0].fract(), 0.0);
    assert_eq!(m[x4].value[0].fract(), 0.0);
    assert!(m.warnings().is_empty(), "APOPT handles integers: no warning");
}

#[test]
fn simulation_solves_like_python() {
    need_apm!();
    let mut t = models::simulation();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let m = &t.m;
    assert_same_solution(m, "simulation", &[("y", &m[t.y].value)]);
    assert_eq!(m[t.y].value.len(), 11);
}

#[test]
fn a_second_solve_starts_from_the_first() {
    need_apm!();
    let mut t = models::hs71();
    t.m.remove_files_on_drop(true);
    t.m.solve(Disp::Off).unwrap();
    let first = t.m[t.x[1]].value[0];
    t.m.solve(Disp::Off).unwrap();
    assert_eq!(t.m.options.cyclecount, 2);
    assert!((t.m[t.x[1]].value[0] - first).abs() < 1e-6);
    // values did not change between the solves: no new data file content
    assert_eq!(t.m.csv_status(), gekko::CsvStatus::None);
}

#[test]
fn an_infeasible_model_is_an_error() {
    need_apm!();
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(1.0).lb(0.0).ub(1.0));
    m.equation(x.eq(5));
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Apm(_)), "{err:?}");
    assert!(err.to_string().contains("@error"), "{err}");
    // debug 0: no error is returned for a failed solve
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let x = m.var(Init::value(1.0).lb(0.0).ub(1.0));
    m.equation(x.eq(5));
    assert!(m.solve(SolveArgs { disp: false, debug: 0 }).is_ok());
    assert_eq!(m.options.appstatus, 0);
}

#[test]
fn the_time_limit_stops_the_run() {
    need_apm!();
    // a large dynamic problem that cannot finish in a tenth of a second
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.set_time(linspace(0.0, 10.0, 4001));
    let xs = m.array(40, |m| m.var(1.0));
    let u = m.mv(Init::value(0.0).lb(-1.0).ub(1.0));
    m[u].status = Some(1);
    for (i, x) in xs.iter().enumerate() {
        let next = xs[(i + 1) % xs.len()];
        m.equation(x.dt().eq(-(*x) * next + u + (*x).sin()));
        m.minimize(x.pow(2));
    }
    m.options.imode = 6;
    m.options.max_time = 0.1;
    let start = std::time::Instant::now();
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Timeout(_)), "{err:?}");
    assert_eq!(err.to_string(), "Time Limit Exceeded: 0.1");
    assert!(start.elapsed().as_secs_f64() < 20.0);
}

#[test]
fn a_missing_executable_is_reported() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.set_apm_exe("no/such/apm");
    // the explicit path is searched first and listed when nothing is found
    match m.find_apm() {
        Ok(found) => assert!(found.path.is_file()),
        Err(GekkoError::ApmNotFound(searched)) => assert!(searched[0].ends_with("no/such/apm")),
        Err(other) => panic!("{other:?}"),
    }
}

/// Values that Python held after cycle `n` (from 1) of a cycle fixture.
fn cycle_expected(name: &str, n: usize, var: &str) -> Vec<f64> {
    common::expected(name).as_array().unwrap()[n - 1].get(var).unwrap().as_f64_vec().unwrap()
}

#[test]
fn a_controller_cycles_like_python() {
    need_apm!();
    let mut t = models::cycle();
    t.m.remove_files_on_drop(true);
    for step in 1..=models::CYCLE_STEPS {
        models::cycle_step(&mut t, step);
        t.m.write_files().unwrap();
        // the files APMonitor is given are those Python gave it in this cycle
        common::assert_folder_matches(&t.m, &format!("cycle/cycle{step}"));
        t.m.run(Disp::Off).unwrap();
        let m = &t.m;
        common::like(&m[t.u].value, &cycle_expected("cycle", step, "u"), &format!("cycle {step} u"));
        common::like(&m[t.y].value, &cycle_expected("cycle", step, "y"), &format!("cycle {step} y"));
        common::like(&m[t.k].value, &cycle_expected("cycle", step, "k"), &format!("cycle {step} k"));
        common::like(&m[t.d].value, &cycle_expected("cycle", step, "d"), &format!("cycle {step} d"));
        assert_eq!(m.options.cyclecount, step as i64);
    }
}

#[test]
fn a_regression_with_data_solves_like_python() {
    need_apm!();
    let mut t = models::regression();
    t.m.remove_files_on_drop(true);
    for step in 1..=models::REGRESSION_STEPS {
        models::regression_step(&mut t, step);
        t.m.write_files().unwrap();
        common::assert_folder_matches(&t.m, &format!("regression/cycle{step}"));
        t.m.run(Disp::Off).unwrap();
        let m = &t.m;
        common::like(&m[t.a].value, &cycle_expected("regression", step, "a"), &format!("cycle {step} a"));
        common::like(&m[t.b].value, &cycle_expected("regression", step, "b"), &format!("cycle {step} b"));
        common::like(&m[t.x].value, &cycle_expected("regression", step, "x"), &format!("cycle {step} x"));
        common::like(&m[t.y].value, &cycle_expected("regression", step, "y"), &format!("cycle {step} y"));
    }
}

/// CPOPT runs in the same executable (`apm_rust*`) as the other solvers.
#[test]
fn cpopt_solves_continuous_and_integer_models() {
    let mut t = models::hs71();
    t.m.remove_files_on_drop(true);
    t.m.options.solver = Solver::Cpopt;
    match t.m.find_apm() {
        Ok(exe) if exe.rust => {}
        _ => {
            eprintln!("skipped: no Rust version of the apm executable");
            return;
        }
    }
    t.m.solve(Disp::Off).unwrap();
    assert_eq!(t.m.model_class(), Some("NLP"));
    assert!((t.m.options.objfcnval - 17.0140171).abs() < 1e-5);

    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.options.solver = Solver::Cpopt;
    let x = m.var(Init::value(1).lb(0).ub(4).integer());
    let y = m.var(Init::value(1).lb(0).ub(4));
    m.equation((x * y).ge(3));
    m.minimize((x - 1.6) * (x - 1.6) + y);
    m.solve(Disp::Off).unwrap();
    assert_eq!(m.model_class(), Some("MINLP"));
    assert!((m[x].value[0] - 2.0).abs() < 1e-6, "{:?}", m[x].value);
    assert!((m[y].value[0] - 1.5).abs() < 1e-5, "{:?}", m[y].value);
}
