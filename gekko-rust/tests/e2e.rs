//! Models of the Python end-to-end tests (`e2e/*_test.py`): the files
//! written and the solution are compared with Python's.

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
fn cruise_control() {
    check(models::e2e_cruise(), "e2e_cruise");
}

#[test]
fn fishing_optimization() {
    check(models::e2e_fishing(), "e2e_fishing");
}

#[test]
fn benchmark_2() {
    check(models::e2e_benchmark2(), "e2e_benchmark2");
}

#[test]
fn benchmark_3() {
    check(models::e2e_benchmark3(), "e2e_benchmark3");
}

#[test]
fn benchmark_4() {
    check(models::e2e_benchmark4(), "e2e_benchmark4");
}

/// Simulate, then estimate five parameters from data: two solves of one
/// model, with the files of each solve compared with Python's.
#[test]
fn hiv_estimation() {
    let data = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/hiv_data.csv")).unwrap();
    let log_v: Vec<f64> =
        data.lines().filter(|l| !l.trim().is_empty()).map(|l| l.split(',').nth(1).unwrap().trim().parse().unwrap()).collect();
    assert_eq!(log_v.len(), 61);
    let mut t = models::e2e_hiv();
    t.m.remove_files_on_drop(true);
    for step in 1..=models::HIV_STEPS {
        models::e2e_hiv_step(&mut t, step, &log_v);
        t.m.write_files().unwrap();
        assert_folder_matches(&t.m, &format!("e2e_hiv/cycle{step}"));
        if !apm_available() {
            eprintln!("e2e_hiv: files of the first solve compared, not solved: no apm executable");
            return;
        }
        t.m.run(Disp::Off).unwrap();
        let want = common::expected("e2e_hiv");
        let want = &want.as_array().unwrap()[step - 1];
        for (name, values) in want.members() {
            let Some(values) = values.as_f64_vec() else { continue };
            let Some(got) = t.m.value_of(name) else { continue };
            common::like(got, &values, &format!("e2e_hiv solve {step} {name}"));
        }
    }
    // the fitted parameters of the Python test
    let fitted: Vec<f64> = t.lg10_kr[..5].iter().map(|k| t.m[*k].value.last()).collect();
    assert!(fitted.iter().all(|v| v.is_finite()));
}
