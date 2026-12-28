//! The model checks of debug level 3 (`gk_debug.py` in Python) and the
//! functions that remove a model's files.

mod common;
mod models;

use common::apm_available;
use gekko::prelude::*;

fn model() -> Gekko {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m
}

#[test]
fn a_name_used_twice_is_an_error() {
    let mut m = model();
    m.var(Init::value(1.0).named("x"));
    m.param(Init::value(1.0).named("x"));
    assert_eq!(m.name_check().unwrap_err().to_string(), "x is used multiple times");
}

#[test]
fn a_reserved_name_is_an_error() {
    for name in ["abs", "sqrt", "vsum", "max2"] {
        let mut m = model();
        m.var(Init::value(1.0).named(name));
        assert_eq!(
            m.name_check().unwrap_err().to_string(),
            format!("{name} is an illegal name (reserved function name)")
        );
    }
}

#[test]
fn object_names_are_checked_with_the_other_names() {
    let mut m = model();
    let x = m.var(1.0);
    m.abs2(x);
    m.sum([x, x]);
    assert!(m.name_check().is_ok());
    // an item with the name of an object
    m.var(Init::new().named("abs2_1"));
    assert_eq!(m.name_check().unwrap_err().to_string(), "abs2_1 is used multiple times");
}

#[test]
fn names_with_a_meaning_to_apmonitor_give_a_warning() {
    let mut m = model();
    m.var(Init::value(1.0).named("objective"));
    m.var(Init::value(1.0).named("slk_1"));
    m.name_check().unwrap();
    assert_eq!(
        m.warnings(),
        [
            "Warning: objective is added to the objective function (name starts with 'obj')",
            "Warning: slk_1 is a slack variable (name starts with 'slk') -- lower bound of zero"
        ]
    );
}

#[test]
fn options_without_an_effect_are_reported() {
    // control with the squared-error form and dead-band set points
    let mut m = model();
    m.set_time(linspace(0.0, 1.0, 3));
    let y = m.cv(Init::value(0.0).named("y"));
    m[y].status = Some(1);
    m[y].sphi = Some(2.0);
    m[y].tr_open = Some(1.0);
    m[y].tau = Some(5.0);
    m[y].tr_init = Some(1);
    m.options.imode = 6;
    m.options.cv_type = 2;
    m.options.csv_read = 1;
    assert_eq!(
        m.gk_logic_tree(),
        [
            "Warning: Variables will not be initialized with CSV_READ=1",
            "Warning: Use SP (not SPHI and SPLO) when CV_TYPE is 2",
            "Warning: Trajectory time constant (TAU) longer than time horizon and TR_INIT not 0",
            "Warning: TR_OPEN only for CV_TYPE=1"
        ]
    );

    // control with the dead-band form and a single set point
    let mut m = model();
    let y = m.cv(0.0);
    m[y].status = Some(1);
    m[y].sp = Some(2.0);
    m.options.imode = 3;
    m.options.cv_type = 1;
    assert_eq!(m.gk_logic_tree(), ["Warning: Use SPHI and SPLO (not SP) when CV_TYPE is 1"]);

    // estimation
    let mut m = model();
    let y = m.cv(0.0);
    m[y].status = Some(1);
    m[y].meas_gap = Some(0.1);
    m[y].meas = Some(1.0);
    m[y].fstatus = Some(0.0);
    let k = m.fv(1.0);
    m[k].meas = Some(2.0);
    m[k].fstatus = Some(0.0);
    m.options.imode = 5;
    m.options.ev_type = 2;
    m.options.cyclecount = 2;
    assert_eq!(
        m.gk_logic_tree(),
        [
            "Warning: All variables were time shifted on subsequent resolves",
            "Warning: STATUS of CVs has no effect in estimation. Use FSTATUS.",
            "Warning: MEAS_GAP only for EV_TYPE=1",
            "Warning: MEAS not used when FSTATUS = 0",
            "Warning: MEAS not used when FSTATUS = 0"
        ]
    );

    // nothing to report
    let mut m = model();
    m.var(1.0);
    assert!(m.gk_logic_tree().is_empty());
}

#[test]
fn a_solve_at_debug_level_three_runs_every_check() {
    if !apm_available() {
        return;
    }
    let mut t = models::mpc().m;
    t.remove_files_on_drop(true);
    t.solve(SolveArgs { disp: false, debug: 3 }).unwrap();
    // every option that was sent is the option APMonitor reports
    assert_eq!(t.verify_input_options().unwrap(), Vec::<String>::new());

    // a repeated name stops the solve before APMonitor runs
    let mut m = model();
    let x = m.var(Init::value(1.0).named("x"));
    m.param(Init::value(1.0).named("x"));
    m.equation(x.eq(1));
    let err = m.solve(SolveArgs { disp: false, debug: 3 }).unwrap_err();
    assert_eq!(err.to_string(), "x is used multiple times");
    assert!(!m.path().join("results.json").exists());
}

#[test]
fn an_option_that_apmonitor_changed_is_found() {
    if !apm_available() {
        return;
    }
    let mut t = models::mpc().m;
    t.remove_files_on_drop(true);
    t.solve(Disp::Off).unwrap();
    // change what the model believes it sent
    t.options.max_iter += 7;
    t.options.otol *= 3.0;
    let wrong = t.verify_input_options().unwrap();
    assert!(wrong.contains(&"MAX_ITER".to_string()) && wrong.contains(&"OTOL".to_string()), "{wrong:?}");
    assert!(t.warnings().iter().any(|w| w == "MAX_ITER was not written correctly"));
}

#[test]
fn files_are_removed() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    let x = m.var(1.0);
    m.equation(x.eq(2));
    m.write_files().unwrap();
    let path = m.path().to_path_buf();
    let name = m.name().to_string();
    for extra in ["a.t0", "b.dxdt", "keep.txt"] {
        std::fs::write(path.join(extra), "x").unwrap();
    }
    assert!(path.join(format!("{name}.csv")).exists());

    // clear_data: the data file and the restart files
    m.clear_data().unwrap();
    for gone in [format!("{name}.csv"), "a.t0".to_string(), "b.dxdt".to_string()] {
        assert!(!path.join(&gone).exists(), "{gone}");
    }
    assert!(path.join("keep.txt").exists() && path.join(format!("{name}.apm")).exists());

    // clear: every file, the folder stays
    m.clear().unwrap();
    assert!(path.is_dir());
    assert_eq!(std::fs::read_dir(&path).unwrap().count(), 0);

    // cleanup: the folder
    m.cleanup();
    assert!(!path.exists());
    m.cleanup(); // a second call reports and does not fail
}

#[test]
fn a_model_keeps_its_files_unless_asked_to_remove_them() {
    let kept = {
        let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
        let x = m.var(1.0);
        m.equation(x.eq(2));
        m.write_files().unwrap();
        m.path().to_path_buf()
    };
    assert!(kept.is_dir(), "files stay after the model is dropped, as in Python");
    std::fs::remove_dir_all(&kept).unwrap();

    let removed = {
        let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
        m.remove_files_on_drop(true);
        m.write_files().unwrap();
        m.path().to_path_buf()
    };
    assert!(!removed.exists());
}
