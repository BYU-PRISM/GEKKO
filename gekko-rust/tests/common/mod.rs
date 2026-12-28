//! Helpers shared by the test files.
#![allow(dead_code)]

use std::path::PathBuf;

use gekko::prelude::*;

/// Folder of one frozen Python fixture.
pub fn fixture_dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

/// A fixture file with line feeds only.
pub fn fixture(name: &str, file: &str) -> String {
    let path = fixture_dir(name).join(file);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .replace("\r\n", "\n")
}

/// True when the fixture has this file.
pub fn has_fixture(name: &str, file: &str) -> bool {
    fixture_dir(name).join(file).is_file()
}

/// A file that the model wrote.
pub fn written(m: &Gekko, file: &str) -> String {
    let path = m.path().join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// Options whose Python default is an integer for a real option or the
/// reverse (`CTRL_TIME = 60`, `PRED_HOR = 1.0`, `FILTER = 1`). They are
/// compared as numbers. See docs/DIFFERENCES.md.
const NUMERIC_ONLY: [&str; 3] = ["APM.CTRL_TIME", "APM.PRED_HOR", "APM.FILTER"];

/// Compare two option files line by line.
pub fn assert_same_dbs(rust: &str, python: &str, what: &str) {
    let rust_lines: Vec<&str> = rust.lines().collect();
    let python_lines: Vec<&str> = python.lines().collect();
    assert_eq!(rust_lines.len(), python_lines.len(), "{what}: number of lines\n--- rust\n{rust}\n--- python\n{python}");
    for (r, p) in rust_lines.iter().zip(&python_lines) {
        if r == p {
            continue;
        }
        let (rn, rv) = r.split_once(" = ").expect("name = value");
        let (pn, pv) = p.split_once(" = ").expect("name = value");
        assert_eq!(rn, pn, "{what}: option names differ");
        assert!(NUMERIC_ONLY.contains(&rn), "{what}: line differs\n  rust:   {r}\n  python: {p}");
        assert_eq!(rv.parse::<f64>().unwrap(), pv.parse::<f64>().unwrap(), "{what}: {rn}");
    }
}

/// Write the input files of `m` and compare each with the file Python
/// GEKKO wrote for the same model.
pub fn assert_same_files(m: &mut Gekko, name: &str) {
    m.remove_files_on_drop(true);
    m.write_files().expect("write files");
    let apm = format!("{name}.apm");
    assert_eq!(written(m, &apm), fixture(name, &apm), "{apm}");
    let csv = format!("{name}.csv");
    if has_fixture(name, &csv) {
        assert_eq!(written(m, &csv), fixture(name, &csv), "{csv}");
    } else {
        assert!(!m.path().join(&csv).exists(), "{csv} written, Python wrote none");
    }
    let info = format!("{name}.info");
    assert_eq!(written(m, &info), fixture(name, &info), "{info}");
    assert_same_dbs(&written(m, "measurements.dbs"), &fixture(name, "measurements.dbs"), name);
    for opt in ["apopt.opt", "ipopt.opt", "cpopt.opt"] {
        if has_fixture(name, opt) {
            assert_eq!(written(m, opt), fixture(name, opt), "{opt}");
        } else {
            assert!(!m.path().join(opt).exists(), "{opt} written, Python wrote none");
        }
    }
}

/// Compare every input file in one fixture folder (such as `cycle/cycle2`)
/// with the file of the same name in the model's folder.
pub fn assert_folder_matches(m: &Gekko, folder: &str) {
    let dir = fixture_dir(folder);
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display())) {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().to_string();
        // local_error.txt is Python's error of the solve, not an input file
        if !path.is_file() || file.ends_with(".json") || file == "local_error.txt" {
            continue;
        }
        let python = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        let rust = written(m, &file);
        if file == "measurements.dbs" {
            assert_same_dbs(&rust, &python, folder);
        } else {
            assert_eq!(rust, python, "{folder}/{file}");
        }
        checked += 1;
    }
    assert!(checked >= 3, "{folder}: only {checked} files compared");
}

/// Values that Python GEKKO held after solving the fixture.
pub fn expected(name: &str) -> gekko::json::Json {
    gekko::json::Json::parse(&fixture(name, "expected.json")).expect("expected.json")
}

/// Compare with a value Python reported, as the e2e tests of Python do:
/// absolute 1e-5 plus relative 1e-6.
pub fn like(got: &[f64], want: &[f64], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 1e-5 + 1e-6 * w.abs(), "{what}[{i}]: got {g}, Python {w}");
    }
}

/// Compare the solution of `m` with the solution Python held.
pub fn assert_same_solution(m: &Gekko, name: &str, vars: &[(&str, &[f64])]) {
    let want = expected(name);
    for (var, got) in vars {
        let python = ["variables", "parameters", "intermediates"]
            .iter()
            .find_map(|group| want.get(group).and_then(|g| g.get(var)))
            .unwrap_or_else(|| panic!("{var} not in expected.json"))
            .as_f64_vec()
            .unwrap();
        like(got, &python, var);
    }
    let objective = want.get("objfcnval").unwrap().as_f64().unwrap();
    like(&[m.options.objfcnval], &[objective], "objective");
    assert_eq!(m.options.appstatus, want.get("appstatus").unwrap().as_f64().unwrap() as i64, "APPSTATUS");
}

/// Compare every parameter, variable and intermediate of `m` with the
/// value Python held after solving the fixture, and the objective.
pub fn assert_all_values_match(m: &Gekko, name: &str) {
    let want = expected(name);
    let mut compared = 0;
    for group in ["variables", "parameters", "intermediates"] {
        for (var, values) in want.get(group).unwrap().members() {
            let got = m.value_of(var).unwrap_or_else(|| panic!("{name}: {var} is not in the Rust model"));
            like(got, &values.as_f64_vec().unwrap(), &format!("{name} {var}"));
            compared += 1;
        }
    }
    assert!(compared > 0);
    let objective = want.get("objfcnval").unwrap().as_f64().unwrap();
    like(&[m.options.objfcnval], &[objective], &format!("{name} objective"));
    assert_eq!(m.options.appstatus, want.get("appstatus").unwrap().as_f64().unwrap() as i64, "{name} APPSTATUS");
}

/// True when an apm executable is available for solving.
pub fn apm_available() -> bool {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.find_apm().is_ok()
}
