//! Solving: write the files, run APMonitor and load the solution.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::Duration;

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::model::Gekko;
use crate::options::{Solver, SolverExtension};

/// Whether APMonitor's output is shown during a solve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disp {
    /// Do not show the output.
    Off,
    /// Show the output as it is produced.
    On,
}

/// Arguments of a solve (`disp` and `debug` in Python).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolveArgs {
    /// Show APMonitor's output.
    pub disp: bool,
    /// 0: do not return an error when APMonitor reports one.
    /// 1 (default): return APMonitor's errors.
    /// 2: the same.
    /// 3: also check the model's names and options before and after the solve.
    pub debug: u8,
}

impl Default for SolveArgs {
    fn default() -> SolveArgs {
        SolveArgs { disp: true, debug: 1 }
    }
}

impl From<Disp> for SolveArgs {
    fn from(disp: Disp) -> SolveArgs {
        SolveArgs { disp: disp == Disp::On, debug: 1 }
    }
}

impl From<bool> for SolveArgs {
    fn from(disp: bool) -> SolveArgs {
        SolveArgs { disp, debug: 1 }
    }
}

impl SolveArgs {
    /// Arguments with a debug level.
    pub fn debug(mut self, level: u8) -> SolveArgs {
        self.debug = level;
        self
    }
}

/// An `apm` executable and how it was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApmExe {
    /// Path of the executable.
    pub path: PathBuf,
    /// True for the Rust build of APMonitor: named by `GEKKO_APM_EXE`, or
    /// with a file `<executable>.rust` next to it, or one of the `apm_rust*`
    /// files that GEKKO distributes. It is given the
    /// `APM_*` and `CPOPT_*` environment variables.
    pub rust: bool,
}

/// File name of the executable for this platform. One executable runs all
/// solvers. Windows Subsystem for Linux runs the Linux build.
fn platform_exe() -> Result<&'static str> {
    if cfg!(windows) {
        Ok("apm_rust.exe")
    } else if cfg!(target_os = "macos") {
        Ok("apm_rust_mac")
    } else if cfg!(target_os = "linux") {
        if cfg!(target_arch = "aarch64") {
            Ok("apm_rust_aarch64")
        } else if cfg!(target_arch = "arm") {
            Ok("apm_rust_arm")
        } else {
            Ok("apm_rust")
        }
    } else {
        Err(GekkoError::Unsupported(format!(
            "Platform {} not supported for local solve, use a remote model",
            std::env::consts::OS
        )))
    }
}

/// The `bin` folder of an installed Python GEKKO, asked from Python once.
pub(crate) fn python_gekko_bin() -> Option<PathBuf> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let code = "import importlib.util as u, os; s = u.find_spec('gekko'); print(os.path.join(os.path.dirname(s.origin), 'bin') if s and s.origin else '')";
        for python in ["python", "python3"] {
            let output = Command::new(python).args(["-c", code]).stdin(Stdio::null()).stderr(Stdio::null()).output();
            if let Ok(output) = output {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if output.status.success() && !text.is_empty() {
                    let path = PathBuf::from(text);
                    if path.is_dir() {
                        return Some(path);
                    }
                }
            }
        }
        None
    })
    .clone()
}

fn on_path(file: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(file)).find(|candidate| candidate.is_file())
}

fn is_rust_apm(path: &Path) -> bool {
    if path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("apm_rust")) {
        return true;
    }
    let mut marker = path.as_os_str().to_os_string();
    marker.push(".rust");
    Path::new(&marker).is_file()
}

impl Gekko {
    /// Find the `apm` executable for a local solve (`apm_rust*`). Searched in order:
    ///
    /// 1. the path given to `set_apm_exe`
    /// 2. the environment variable `GEKKO_APM_EXE`
    /// 3. the environment variable `APM_EXE`
    /// 4. `../gekko/bin` beside this crate's source (a checkout of the GEKKO repository)
    /// 5. the `bin` folder of an installed Python GEKKO
    /// 6. the folders of `PATH`
    pub fn find_apm(&self) -> Result<ApmExe> {
        let mut searched: Vec<PathBuf> = Vec::new();
        if let Some(path) = &self.apm_exe {
            if path.is_file() {
                return Ok(ApmExe { path: path.clone(), rust: is_rust_apm(path) });
            }
            searched.push(path.clone());
        }
        if let Some(path) = std::env::var_os("GEKKO_APM_EXE").filter(|v| !v.is_empty()) {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Ok(ApmExe { path, rust: true });
            }
            searched.push(path);
        }
        if let Some(path) = std::env::var_os("APM_EXE").filter(|v| !v.is_empty()) {
            let path = PathBuf::from(path);
            if path.is_file() {
                let rust = is_rust_apm(&path);
                return Ok(ApmExe { path, rust });
            }
            searched.push(path);
        }
        let file = platform_exe()?;
        let in_repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("gekko").join("bin").join(file);
        if in_repository.is_file() {
            let rust = is_rust_apm(&in_repository);
            return Ok(ApmExe { path: in_repository, rust });
        }
        searched.push(in_repository);
        if let Some(bin) = python_gekko_bin() {
            let path = bin.join(file);
            if path.is_file() {
                let rust = is_rust_apm(&path);
                return Ok(ApmExe { path, rust });
            }
            searched.push(path);
        }
        if let Some(path) = on_path(file) {
            let rust = is_rust_apm(&path);
            return Ok(ApmExe { path, rust });
        }
        searched.push(PathBuf::from("PATH"));
        Err(GekkoError::ApmNotFound(searched))
    }

    /// Solve the model (`m.solve` in Python): write the files, run
    /// APMonitor and load the solution into the model.
    ///
    /// ```no_run
    /// # use gekko::prelude::*;
    /// # let mut m = Gekko::new();
    /// m.solve(Disp::Off)?;                        // quiet
    /// m.solve(Disp::On)?;                         // show APMonitor's output
    /// m.solve(SolveArgs::default().debug(0))?;    // no error for a failed solve
    /// # Ok::<(), GekkoError>(())
    /// ```
    pub fn solve(&mut self, args: impl Into<SolveArgs>) -> Result<()> {
        let args: SolveArgs = args.into();
        self.warnings.clear();
        self.output.clear();
        self.model_class = None;
        self.solver_engine = None;
        let solver = self.options.solver;
        let has_integer = self.vars.iter().any(|v| v.base().integer) || self.params.iter().any(|p| p.base().integer);
        if has_integer && !solver.handles_integers() {
            let message = format!(
                "WARNING: Integer variables detected, but the selected solver (SOLVER={})\n         does not support mixed-integer optimization.\n         Integer constraints will be relaxed.\n         Use SOLVER=1 (APOPT) or SOLVER=3 (CPOPT) for integer enforcement.",
                solver.number()
            );
            if args.disp {
                println!("{message}");
            }
            self.warn(message);
        }
        if self.options.solver_extension != SolverExtension::Off {
            return self.solve_with_extension(args);
        }
        if solver == Solver::Cpopt && self.remote {
            return Err(GekkoError::Model(
                "CPOPT (SOLVER=3) requires a local model. IPOPT is SOLVER=5 in GEKKO 2.0.0 and newer.".to_string(),
            ));
        }
        self.write_files()?;
        self.run(args)
    }

    /// Run APMonitor on the files that are in the model's folder and load
    /// the solution. `solve` is `write_files` followed by `run`: use the
    /// two calls to look at or change the files before they are solved.
    pub fn run(&mut self, args: impl Into<SolveArgs>) -> Result<()> {
        let args: SolveArgs = args.into();
        if args.debug >= 3 {
            self.name_check()?;
        }
        let staged = self.staged_inputs.take();
        let solved = self.solve_and_load(args);
        // what this solve was given, for the next solve of the same model
        self.input_layout = match staged {
            Some(observed) if solved.is_ok() && self.options.appstatus == 1 && self.options.solvestatus == 1 => {
                let size = if self.options.imode == 2 {
                    let values = self.params.iter().map(|p| p.base().value.len());
                    values.chain(self.vars.iter().map(|v| v.base().value.len())).max().unwrap_or(1)
                } else {
                    1
                };
                Some(crate::model::InputLayout {
                    imode: self.options.imode,
                    identity: (self.path.clone(), self.name.clone()),
                    size,
                    observed,
                    counts: (self.vars.len(), self.params.len()),
                })
            }
            _ => None,
        };
        solved?;
        if args.debug >= 3 {
            self.verify_input_options()?;
            self.gk_logic_tree();
        }
        Ok(())
    }

    fn solve_and_load(&mut self, args: SolveArgs) -> Result<()> {
        if self.remote {
            self.solve_remote(args)?;
        } else {
            self.solve_local(args)?;
        }
        self.sanitize_results_json()?;
        self.load_results()?;
        self.load_json()?;
        Ok(())
    }

    fn solve_local(&mut self, args: SolveArgs) -> Result<()> {
        let exe = self.find_apm()?;
        let solver = self.options.solver;
        let mut env: Vec<(String, String)> = vec![("PATH".to_string(), self.path.display().to_string())];
        let report = self.path.join("cpopt_solution.json");
        if solver == Solver::Cpopt {
            env.push(("CPOPT_APM_SOLUTION_FILE".to_string(), "1".to_string()));
            env.push(("APM_GEKKO_STORE".to_string(), "1".to_string()));
            let _ = std::fs::remove_file(&report);
        }
        // the executable that GEKKO distributes, not one that the user named
        let bundled = exe.rust
            && self.apm_exe.as_ref().map_or(true, |path| *path != exe.path)
            && std::env::var_os("GEKKO_APM_EXE").map_or(true, |v| v.is_empty());
        if exe.rust {
            env.push(("APM_GEKKO_STORE".to_string(), "1".to_string()));
            for (key, value) in std::env::vars() {
                let upper = key.to_uppercase();
                if upper.starts_with("CPOPT_") || upper.starts_with("APM_") {
                    env.push((key, value));
                }
            }
        }
        if bundled {
            // the settings that Python GEKKO gives the executable for each solver
            let mut defaults: Vec<&str> = Vec::new();
            if solver == Solver::Cpopt {
                if self.options.imode == 3 {
                    defaults.push("OPT");
                }
            } else {
                if matches!(solver, Solver::All | Solver::Ipopt) {
                    defaults.push("IPOPT");
                }
                defaults.extend(["SIM", "OPT", "IVP", "DAE"]);
            }
            for name in defaults {
                let key = format!("APM_SHARED_{name}");
                if !env.iter().any(|(k, _)| *k == key) {
                    env.push((key, "1".to_string()));
                }
            }
        }
        // an earlier solution must not be read as the answer of this solve
        for file in ["options.json", "results.json", "results.csv"] {
            let _ = std::fs::remove_file(self.path.join(file));
        }
        let mut command = Command::new(&exe.path);
        command
            .arg(&self.name)
            .current_dir(&self.path)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // no console window
        }
        let mut child = command.spawn().map_err(|err| {
            GekkoError::Io(std::io::Error::new(err.kind(), format!("could not run {}: {err}", exe.path.display())))
        })?;
        let max_time = self.options.max_time.min(1.0e6);
        let (outs, errs) = run_to_end(&mut child, args.disp, max_time)?;
        if solver == Solver::Cpopt {
            if let Ok(text) = std::fs::read_to_string(&report) {
                if let Ok(info) = Json::parse(&text) {
                    self.model_class = info.get("model_class").and_then(Json::as_str).map(str::to_string);
                    self.solver_engine = info.get("engine").and_then(Json::as_str).map(str::to_string);
                }
            }
        }
        let mut apm_error = match outs.find("@error") {
            Some(i) => Some(outs[i..].to_string()),
            None => None,
        };
        self.output = outs;
        let profile = env.iter().any(|(k, v)| k == "CPOPT_APM_PROFILE" && v == "1");
        // the Rust executable writes diagnostics to the error stream on every solve
        let show = if exe.rust {
            args.disp || args.debug > 1 || errs.contains("@refuse") || profile
        } else {
            true
        };
        if !errs.trim().is_empty() && show {
            let label = if exe.rust { "APMonitor:" } else { "Error:" };
            eprintln!("{label} {errs}");
        }
        if exe.rust {
            if let Some(i) = errs.find("@refuse") {
                let line = errs[i..].lines().next().unwrap_or("");
                let hint = if bundled { "\nThe local executable does not have this feature. A remote solve may have it." } else { "" };
                apm_error = Some(format!("@error: Solution Not Found (apm refused the run)\n{line}{hint}"));
            }
        }
        if bundled && apm_error.is_none() && !self.path.join("results.json").is_file() {
            // the solver stopped at a point that has no valid results
            let mut text = "@error: Solution Not Found".to_string();
            // a model feature that the local executable does not have
            if let Some(line) = errs.lines().find(|l| l.contains("unsupported syntax") || l.contains("not supported")) {
                let line: String = line.trim().chars().take(300).collect();
                text.push_str(&format!("\n{line}\nThe local executable does not have this feature. A remote solve may have it."));
            }
            apm_error = Some(text);
        }
        if args.debug >= 1 {
            if let Some(text) = apm_error {
                return Err(GekkoError::Apm(text));
            }
        }
        Ok(())
    }
}

/// Stop a process and every process that it started.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Read the output of the process until it ends or the time limit passes.
fn run_to_end(child: &mut Child, disp: bool, max_time: f64) -> Result<(String, String)> {
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped errors");
    let (done, finished) = mpsc::channel::<()>();
    let out_thread = std::thread::spawn(move || {
        let mut all = String::new();
        let mut reader = BufReader::new(stdout);
        let mut raw: Vec<u8> = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&raw).replace('\r', "");
                    if disp {
                        print!("{line}");
                    }
                    all.push_str(&line);
                }
            }
        }
        let _ = done.send(());
        all
    });
    let err_thread = std::thread::spawn(move || {
        let mut raw: Vec<u8> = Vec::new();
        let _ = stderr.read_to_end(&mut raw);
        String::from_utf8_lossy(&raw).replace('\r', "")
    });
    let limit = if max_time.is_finite() && max_time > 0.0 { max_time } else { 1.0e6 };
    let timed_out = finished.recv_timeout(Duration::from_secs_f64(limit)).is_err() && {
        // the output can close before the process ends: give it a moment
        !matches!(child.try_wait(), Ok(Some(_)))
    };
    if timed_out {
        kill_tree(child);
    }
    let _ = child.wait();
    let outs = out_thread.join().unwrap_or_default();
    let errs = err_thread.join().unwrap_or_default();
    if timed_out {
        return Err(GekkoError::Timeout(limit));
    }
    Ok((outs, errs))
}
