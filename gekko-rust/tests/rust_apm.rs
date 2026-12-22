//! The rules for a Rust build of the `apm` executable and for CPOPT:
//! which environment the executable is given, the CPOPT report, and a
//! run the executable refuses. The executable is a script that records
//! what it was given and hands back prepared solution files.

mod common;
mod models;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use common::fixture;
use gekko::prelude::*;

/// Tests that change the process environment run one at a time.
static ENV: Mutex<()> = Mutex::new(());

/// A stand-in for `apm` in its own folder.
struct Fake {
    dir: PathBuf,
    exe: PathBuf,
}

impl Fake {
    fn new(tag: &str) -> Fake {
        let dir = std::env::temp_dir().join(format!("gekko_rust_fake_apm_{}_{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["results.json", "options.json"] {
            std::fs::write(dir.join(file), fixture("hs71", file)).unwrap();
        }
        let exe;
        #[cfg(windows)]
        {
            exe = dir.join("apm_fake.cmd");
            let script = "@echo off\r\n\
                set > \"%~dp0env.txt\"\r\n\
                echo %* > \"%~dp0args.txt\"\r\n\
                dir /b > \"%~dp0folder.txt\"\r\n\
                copy /Y \"%~dp0results.json\" results.json > nul\r\n\
                copy /Y \"%~dp0options.json\" options.json > nul\r\n\
                if exist \"%~dp0cpopt_solution.json\" copy /Y \"%~dp0cpopt_solution.json\" cpopt_solution.json > nul\r\n\
                if exist \"%~dp0stderr.txt\" type \"%~dp0stderr.txt\" 1>&2\r\n\
                echo  Successful solution\r\n";
            std::fs::write(&exe, script).unwrap();
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            exe = dir.join("apm_fake");
            // only what the shell has built in: PATH holds the model folder alone
            let script = "#!/bin/sh\n\
                d=\"${0%/*}\"\n\
                set > \"$d/env.txt\"\n\
                echo \"$@\" > \"$d/args.txt\"\n\
                for f in *; do echo \"$f\"; done > \"$d/folder.txt\"\n\
                give() { while IFS= read -r line || [ -n \"$line\" ]; do printf '%s\\n' \"$line\"; done < \"$d/$1\" > \"$1\"; }\n\
                give results.json\n\
                give options.json\n\
                if [ -f \"$d/cpopt_solution.json\" ]; then give cpopt_solution.json; fi\n\
                if [ -f \"$d/stderr.txt\" ]; then while IFS= read -r line; do printf '%s\\n' \"$line\" 1>&2; done < \"$d/stderr.txt\"; fi\n\
                echo ' Successful solution'\n";
            std::fs::write(&exe, script).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Fake { dir, exe }
    }

    /// Mark the stand-in as a Rust build of `apm`.
    fn rust(self) -> Fake {
        let mut marker = self.exe.clone().into_os_string();
        marker.push(".rust");
        std::fs::write(marker, "").unwrap();
        self
    }

    fn put(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), text).unwrap();
    }

    fn remove(&self, file: &str) {
        let _ = std::fs::remove_file(self.dir.join(file));
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join(file)).unwrap()
    }

    /// The environment the stand-in was started with.
    fn env(&self, key: &str) -> Option<String> {
        self.read("env.txt").lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.eq_ignore_ascii_case(key)).then(|| value.trim_matches('\'').to_string())
        })
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn model(fake: &Fake) -> models::Hs71 {
    let mut t = models::hs71();
    t.m.remove_files_on_drop(true);
    t.m.set_apm_exe(&fake.exe);
    t
}

fn same_path(a: &str, b: &Path) -> bool {
    a.replace('\\', "/").trim_end_matches('/').eq_ignore_ascii_case(b.display().to_string().replace('\\', "/").trim_end_matches('/'))
}

#[test]
fn the_executable_gets_the_model_name_and_a_clean_environment() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    std::env::set_var("CPOPT_TRACE", "2");
    std::env::set_var("APM_EXTRA", "on");
    std::env::set_var("UNRELATED_GEKKO_TEST", "x");
    let fake = Fake::new("plain");
    let models::Hs71 { mut m, x } = model(&fake);
    m.solve(Disp::Off).unwrap();
    for key in ["CPOPT_TRACE", "APM_EXTRA", "UNRELATED_GEKKO_TEST"] {
        std::env::remove_var(key);
    }
    assert_eq!(fake.read("args.txt").trim(), "hs71");
    assert!(same_path(&fake.env("PATH").unwrap(), m.path()), "PATH is the model's folder");
    // not a Rust build: nothing is forwarded and no switch is set
    for key in ["UNRELATED_GEKKO_TEST", "CPOPT_TRACE", "APM_EXTRA", "APM_GEKKO_STORE", "CPOPT_APM_SOLUTION_FILE"] {
        assert_eq!(fake.env(key), None, "{key}");
    }
    // the solution the executable left is loaded
    assert!((m[x[1]].value[0] - 4.74299963).abs() < 1e-8);
    assert_eq!(m.options.appstatus, 1);
    assert_eq!((m.model_class(), m.solver_engine()), (None, None));
    // the input files were in the folder when it started, an earlier answer was not
    let folder = fake.read("folder.txt");
    for file in ["hs71.apm", "hs71.csv", "hs71.info", "measurements.dbs"] {
        assert!(folder.lines().any(|l| l.trim() == file), "{file} in {folder}");
    }
    m.solve(Disp::Off).unwrap();
    let folder = fake.read("folder.txt");
    for file in ["results.json", "options.json"] {
        assert!(!folder.lines().any(|l| l.trim() == file), "{file} was removed before the second run");
    }
}

#[test]
fn a_rust_build_gets_its_switches_and_the_forwarded_variables() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    std::env::set_var("CPOPT_TRACE", "2");
    std::env::set_var("APM_EXTRA", "on");
    std::env::set_var("UNRELATED_GEKKO_TEST", "x");
    let fake = Fake::new("rust").rust();
    let models::Hs71 { mut m, .. } = model(&fake);
    m.solve(Disp::Off).unwrap();
    for key in ["CPOPT_TRACE", "APM_EXTRA", "UNRELATED_GEKKO_TEST"] {
        std::env::remove_var(key);
    }
    assert_eq!(fake.env("CPOPT_TRACE").as_deref(), Some("2"));
    assert_eq!(fake.env("APM_EXTRA").as_deref(), Some("on"));
    assert_eq!(fake.env("APM_GEKKO_STORE").as_deref(), Some("1"));
    assert_eq!(fake.env("UNRELATED_GEKKO_TEST"), None);
    assert_eq!(fake.env("CPOPT_APM_SOLUTION_FILE"), None, "only asked for with CPOPT");
}

#[test]
fn cpopt_asks_for_its_report_and_reads_it() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let fake = Fake::new("cpopt");
    fake.put("cpopt_solution.json", r#"{"model_class": "NLP", "engine": "cpopt-nlp"}"#);
    let models::Hs71 { mut m, .. } = model(&fake);
    m.options.solver = Solver::Cpopt;
    m.solver_options = vec!["time_limit 5".to_string()];
    m.solve(Disp::Off).unwrap();
    assert_eq!(fake.env("CPOPT_APM_SOLUTION_FILE").as_deref(), Some("1"));
    assert_eq!(fake.env("APM_GEKKO_STORE").as_deref(), Some("1"));
    assert_eq!((m.model_class(), m.solver_engine()), (Some("NLP"), Some("cpopt-nlp")));
    assert_eq!(std::fs::read_to_string(m.path().join("cpopt.opt")).unwrap(), "time_limit 5\n");

    // the report of an earlier solve is not reused
    fake.remove("cpopt_solution.json");
    m.solve(Disp::Off).unwrap();
    assert!(!fake.read("folder.txt").lines().any(|l| l.trim() == "cpopt_solution.json"));
    assert_eq!((m.model_class(), m.solver_engine()), (None, None));
}

#[test]
fn a_run_that_a_rust_build_refuses_is_an_error() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let fake = Fake::new("refuse").rust();
    fake.put("stderr.txt", "@refuse: object type lti is not ported\nmore detail\n");
    let models::Hs71 { mut m, .. } = model(&fake);
    let err = m.solve(Disp::Off).unwrap_err();
    assert_eq!(
        err.to_string(),
        "@error: Solution Not Found (apm refused the run)\n@refuse: object type lti is not ported"
    );
    // with debug 0 the error is not raised, as in Python
    assert!(m.solve(SolveArgs { disp: false, debug: 0 }).is_ok());
}

#[test]
fn an_error_in_the_output_is_returned_from_where_it_starts() {
    let _guard = ENV.lock().unwrap_or_else(|p| p.into_inner());
    let fake = Fake::new("error");
    // a stand-in that prints an error and leaves no solution
    #[cfg(windows)]
    std::fs::write(&fake.exe, "@echo off\r\necho  APMonitor\r\necho  @error: Model Expression\r\necho  STOPPING...\r\n").unwrap();
    #[cfg(not(windows))]
    std::fs::write(&fake.exe, "#!/bin/sh\necho ' APMonitor'\necho ' @error: Model Expression'\necho ' STOPPING...'\n").unwrap();
    let models::Hs71 { mut m, .. } = model(&fake);
    let err = m.solve(Disp::Off).unwrap_err();
    match err {
        GekkoError::Apm(text) => {
            assert!(text.starts_with("@error: Model Expression"), "{text:?}");
            assert!(text.contains("STOPPING..."));
        }
        other => panic!("expected the solver's error, got {other:?}"),
    }
    assert!(m.output().contains("APMonitor"));
}
