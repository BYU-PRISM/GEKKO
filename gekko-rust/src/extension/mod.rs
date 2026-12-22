//! Solver extensions: solve a model with a solver outside APMonitor
//! (`gk_solver_extension*.py` in Python).
//!
//! A steady-state model is converted to another form, a solver for that
//! form is run, and the solution is stored back into the model:
//!
//! * [`SolverExtension::Ampl`] writes an AMPL model (`.mod`) with the text
//!   that Python's AMPLPY converter writes, and runs the `ampl` program.
//!   [`Gekko::generate_ampl_file`] writes the file without solving.
//! * [`SolverExtension::Nl`] writes an `.nl` file from the expression
//!   trees of the model and runs an AMPL-interface solver on it
//!   (`ipopt`, `bonmin`, `couenne`, `scip`, ...). It has the place of
//!   Python's Pyomo converter, which writes an `.nl` file through Pyomo.
//!
//! ```no_run
//! use gekko::prelude::*;
//!
//! fn main() -> Result<(), GekkoError> {
//!     let mut m = Gekko::new();
//!     let x = m.var(());
//!     let y = m.var(());
//!     m.equations([(3 * x + 2 * y).eq(1), (x + 2 * y).eq(0)]);
//!     m.options.solver_extension = SolverExtension::Nl;
//!     m.extension.solver = Some("ipopt".to_string());
//!     m.solve(Disp::Off)?;
//!     println!("{} {}", m[x].value[0], m[y].value[0]);
//!     m.cleanup();
//!     Ok(())
//! }
//! ```
//!
//! The solver's own options are taken from `m.solver_options`, as in
//! Python (`"max_iter 100"` is given to the solver as `max_iter=100`).
//!
//! A converter is a type with the [`Converter`] trait, the Rust form of
//! Python's `GKConverter`. [`solve_with_converter`] runs one.

pub mod ampl;
pub mod nl;

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::error::{GekkoError, Result};
use crate::expr::{Expr, Relation};
use crate::model::Gekko;
use crate::num::Num;
use crate::options::SolverExtension;
use crate::solve::SolveArgs;
use crate::value::Value;

pub use ampl::AmplConverter;
pub use nl::{read_sol, NlConverter, SolFile};

/// Settings of the solver extension (`m.extension`).
///
/// In Python the solver is named with `m.options.SOLVER = "ipopt"`. In
/// Rust `options.solver` is one of APMonitor's solvers, so the name for
/// the extension is kept here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionOptions {
    /// Name or path of the solver, such as `ipopt`, `bonmin`, `couenne`,
    /// `scip` or `/opt/coin/bin/ipopt`. A name is looked for in the
    /// folders of `PATH`. Must be set before a solve with an extension.
    pub solver: Option<String>,
    /// Name or path of the AMPL program for [`SolverExtension::Ampl`].
    /// `ampl` on `PATH` unless set.
    pub ampl: Option<String>,
    /// A program and its arguments to put in front of the command, such
    /// as `["wsl"]` to run the solver in the Windows Subsystem for Linux.
    /// Empty unless set. With a launcher the solver or AMPL program is
    /// handed to it as written and is not looked for on `PATH`.
    pub launcher: Vec<String>,
}

const NOT_RECOGNIZED: &str =
    "Solver extension library not recognized. Use 0 or 'AMPL' for AMPLPY, or 1 or 'PYOMO' for PYOMO.";

impl SolverExtension {
    /// The number Python uses: 0 off, 1 AMPL, 2 NL (`PYOMO` in Python).
    pub fn number(self) -> i64 {
        match self {
            SolverExtension::Off => 0,
            SolverExtension::Ampl => 1,
            SolverExtension::Nl => 2,
        }
    }

    /// Extension for a number 0 to 2.
    pub fn from_number(number: i64) -> Result<SolverExtension> {
        match number {
            0 => Ok(SolverExtension::Off),
            1 => Ok(SolverExtension::Ampl),
            2 => Ok(SolverExtension::Nl),
            _ => Err(GekkoError::Model(NOT_RECOGNIZED.to_string())),
        }
    }

    /// Extension for a name in any letter case: `GEKKO` (off), `AMPL` or
    /// `AMPLPY`, and `PYOMO` or `NL`.
    pub fn from_name(name: &str) -> Result<SolverExtension> {
        match name.to_uppercase().as_str() {
            "GEKKO" => Ok(SolverExtension::Off),
            "AMPL" | "AMPLPY" => Ok(SolverExtension::Ampl),
            "PYOMO" | "NL" => Ok(SolverExtension::Nl),
            _ => Err(GekkoError::Model(NOT_RECOGNIZED.to_string())),
        }
    }
}

/// A declaration as a converter gets it (`GKConverter.get_data` in Python).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemData {
    /// Name in the model files.
    pub name: String,
    /// Position in the model's list of constants, parameters, variables
    /// or intermediates, from 0.
    pub index: usize,
    /// The value: one number, or the numbers of an array.
    pub values: Vec<f64>,
    /// The value as Python writes it into an AMPL statement: `40`, `2.5`
    /// or `[1, 2, 3]` for an array of more than one number.
    pub value_text: String,
    /// Lower bound.
    pub lower: Option<Num>,
    /// Upper bound.
    pub upper: Option<Num>,
    /// True when the name starts with `int_`: an integer variable.
    pub integer: bool,
}

impl ItemData {
    fn of_value(name: &str, index: usize, value: &Value, lower: Option<Num>, upper: Option<Num>) -> ItemData {
        let value_text = if value.is_scalar() {
            value.scalar_num().py()
        } else if value.len() == 1 {
            value.cell(0)
        } else {
            let cells: Vec<String> = (0..value.len()).map(|i| value.cell(i)).collect();
            format!("[{}]", cells.join(", "))
        };
        ItemData {
            name: name.to_string(),
            index,
            values: value.to_vec(),
            value_text,
            lower,
            upper,
            integer: name.starts_with("int_"),
        }
    }
}

/// One equation for a converter.
#[derive(Clone, Copy, Debug)]
pub enum Constraint<'a> {
    /// The definition of an intermediate: `name = expression`.
    Intermediate {
        /// Position in the model's list of intermediates, from 0.
        index: usize,
        /// Name of the intermediate.
        name: &'a str,
        /// What it is equal to.
        expr: &'a Expr,
    },
    /// An equation or inequality from `Gekko::equation`.
    Relation(&'a Relation),
    /// An equation given as text with `Gekko::equation_text`.
    Text(&'a str),
}

/// One objective term for a converter.
#[derive(Clone, Copy, Debug)]
pub struct Objective<'a> {
    /// True for a term to maximize.
    pub maximize: bool,
    /// The line of the model file: `minimize ...` or `maximize ...`.
    pub text: &'a str,
    /// The expression, when the term was given as one.
    pub expr: Option<&'a Expr>,
}

/// What is connected to one name of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectParameter {
    /// One variable: `v1 = abs2_1.x`.
    One(String),
    /// A list: `v1 = sum_1.x[1]`, `v2 = sum_1.x[2]`, ...
    Many(Vec<String>),
}

/// An object of the model with the variables that are connected to it
/// (`GKConverter.create_prebuilt_object` in Python).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrebuiltObject {
    /// Name of the object, such as `sum_1`.
    pub name: String,
    /// Kind of the object: `sum`, `abs`, `sign`, `max`, `min`, `pwl`, ...
    pub kind: String,
    /// The connections, as (name within the object, variables).
    pub parameters: Vec<(String, ObjectParameter)>,
}

impl PrebuiltObject {
    /// Read one line of the model's objects, such as `sum_1 = sum(3)`,
    /// and collect its connections.
    pub fn parse(object: &str, connections: &[String]) -> PrebuiltObject {
        let mut parts = object.split(" = ");
        let name = parts.next().unwrap_or("").to_string();
        let kind = parts.next().unwrap_or("").split('(').next().unwrap_or("").to_string();
        let prefix = format!("{name}.");
        let mut parameters: Vec<(String, ObjectParameter)> = Vec::new();
        for connection in connections {
            if !connection.contains(&prefix) {
                continue;
            }
            let mut sides = connection.split(" = ");
            let (Some(variable), Some(target)) = (sides.next(), sides.next()) else { continue };
            let Some(parameter) = target.split(&prefix).nth(1) else { continue };
            let key = parameter.split('[').next().unwrap_or("");
            match parameters.iter_mut().find(|(k, _)| k == key) {
                None => {
                    let entry = if parameter.contains('[') {
                        ObjectParameter::Many(vec![variable.to_string()])
                    } else {
                        ObjectParameter::One(variable.to_string())
                    };
                    parameters.push((key.to_string(), entry));
                }
                Some((_, ObjectParameter::Many(list))) => list.push(variable.to_string()),
                Some((_, entry)) => {
                    // Python fails here; the variables are kept as a list
                    let first = match entry {
                        ObjectParameter::One(first) => first.clone(),
                        ObjectParameter::Many(_) => unreachable!("handled above"),
                    };
                    *entry = ObjectParameter::Many(vec![first, variable.to_string()]);
                }
            }
        }
        PrebuiltObject { name, kind, parameters }
    }

    fn missing(&self, key: &str) -> GekkoError {
        GekkoError::Model(format!("The {} object {} has no connection to `{key}`.", self.kind, self.name))
    }

    /// The single variable connected to `key`.
    pub fn one(&self, key: &str) -> Result<&str> {
        match self.parameters.iter().find(|(k, _)| k == key) {
            Some((_, ObjectParameter::One(name))) => Ok(name),
            _ => Err(self.missing(key)),
        }
    }

    /// The list of variables connected to `key`.
    pub fn many(&self, key: &str) -> Result<&[String]> {
        match self.parameters.iter().find(|(k, _)| k == key) {
            Some((_, ObjectParameter::Many(names))) => Ok(names),
            _ => Err(self.missing(key)),
        }
    }
}

/// How a solver's result is treated (the values of Python's status tables).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusClass {
    /// Solved.
    Ok,
    /// A solution to store, with a message for the user.
    Warning,
    /// No solution: the solve returns an error.
    Error,
}

impl StatusClass {
    /// Class of an AMPL `solve_result`: `solved` is ok; `solved?`,
    /// `unbounded` and `limit` are warnings; `infeasible`, `failure` and
    /// anything else are errors.
    pub fn of_solve_result(solve_result: &str) -> StatusClass {
        match solve_result {
            "solved" => StatusClass::Ok,
            "solved?" | "unbounded" | "limit" => StatusClass::Warning,
            _ => StatusClass::Error,
        }
    }
}

/// The AMPL name of a `solve_result_num`: 0 to 99 `solved`, 100 to 199
/// `solved?`, 200 to 299 `infeasible`, 300 to 399 `unbounded`, 400 to 499
/// `limit`, 500 to 599 `failure`.
pub fn solve_result_name(solve_result_num: i64) -> &'static str {
    match solve_result_num {
        0..=99 => "solved",
        100..=199 => "solved?",
        200..=299 => "infeasible",
        300..=399 => "unbounded",
        400..=499 => "limit",
        500..=599 => "failure",
        _ => "unknown",
    }
}

/// Record the result of a solver in the model (`GKConverter.handle_status`
/// in Python): `SOLVESTATUS` and `APPSTATUS` are 1 for a solution, with a
/// warning in `Gekko::warnings` for a doubtful one; for an error both are
/// 0 and `@error: <status>` is returned.
pub fn handle_status(m: &mut Gekko, class: StatusClass, status: &str, disp: bool) -> Result<()> {
    m.options.solvestatus = 1;
    m.options.appstatus = 1;
    match class {
        StatusClass::Ok => Ok(()),
        StatusClass::Warning => {
            let message = format!("WARNING: {status}");
            if disp {
                println!("{message}");
            }
            m.warn(message);
            Ok(())
        }
        StatusClass::Error => {
            m.options.solvestatus = 0;
            m.options.appstatus = 0;
            Err(GekkoError::Apm(format!("@error: {status}")))
        }
    }
}

/// The checks every converter makes (`GKConverter.can_convert` in Python).
pub fn base_can_convert(m: &Gekko) -> Result<()> {
    if !m.raw.is_empty() {
        return Err(GekkoError::Model("Cannot convert a GEKKO model containing raw .apm syntax".to_string()));
    }
    if !m.compounds.is_empty() {
        return Err(GekkoError::Model("Cannot convert a GEKKO model using compounds".to_string()));
    }
    Ok(())
}

/// Hand every part of the model to a converter, in Python's order
/// (`GKConverter.convert`): constants, parameters, variables,
/// intermediates, the equations of the intermediates, equations, objects
/// and objectives.
pub fn convert_model<C: Converter + ?Sized>(converter: &mut C, m: &Gekko) -> Result<()> {
    converter.can_convert(m)?;
    for (index, c) in m.constants.iter().enumerate() {
        let data = ItemData {
            name: c.name.clone(),
            index,
            values: vec![c.value.as_f64()],
            value_text: c.value.py(),
            lower: None,
            upper: None,
            integer: c.name.starts_with("int_"),
        };
        converter.add_constant(m, &data)?;
    }
    for (index, p) in m.params.iter().enumerate() {
        let base = p.base();
        converter.add_parameter(m, &ItemData::of_value(&base.name, index, &base.value, base.lower, base.upper))?;
    }
    for (index, v) in m.vars.iter().enumerate() {
        let base = v.base();
        converter.add_variable(m, &ItemData::of_value(&base.name, index, &base.value, base.lower, base.upper))?;
    }
    for (index, i) in m.intermediates.iter().enumerate() {
        converter.add_intermediate(m, &ItemData::of_value(&i.name, index, &i.value, None, None))?;
    }
    for (index, i) in m.intermediates.iter().enumerate() {
        let Some(expr) = m.inter_exprs.get(index) else { continue };
        converter.add_constraint(m, Constraint::Intermediate { index, name: &i.name, expr })?;
    }
    for e in &m.equations {
        let constraint = match &e.relation {
            Some(relation) => Constraint::Relation(relation),
            None => Constraint::Text(&e.text),
        };
        converter.add_constraint(m, constraint)?;
    }
    for object in &m.objects {
        converter.add_prebuilt_object(m, &PrebuiltObject::parse(object, &m.connections))?;
    }
    for o in &m.objectives {
        converter.add_objective(m, Objective { maximize: o.maximize, text: &o.text, expr: o.expr.as_ref() })?;
    }
    Ok(())
}

/// Store the values a converter holds after a solve in the model
/// (`GKConverter.store` in Python): every variable, intermediate and
/// parameter gets its value, and `OBJFCNVAL` the sum of the objectives.
pub fn store_values<C: Converter + ?Sized>(converter: &C, m: &mut Gekko) -> Result<()> {
    let missing = |name: &str| GekkoError::Parse(format!("{name} not found in the solution of the solver extension"));
    for v in &mut m.vars {
        let base = v.base_mut();
        let value = converter.variable_value(&base.name).ok_or_else(|| missing(&base.name))?;
        base.value.load(vec![value]);
    }
    for i in &mut m.intermediates {
        let value = converter.intermediate_value(&i.name).ok_or_else(|| missing(&i.name))?;
        i.value.load(vec![value]);
    }
    for p in &mut m.params {
        let base = p.base_mut();
        let value = converter.parameter_value(&base.name).ok_or_else(|| missing(&base.name))?;
        base.value.load(vec![value]);
    }
    m.options.objfcnval = converter.objective_values().iter().sum();
    Ok(())
}

/// A converter of a model to the form of another solver: the Rust form of
/// Python's abstract class `GKConverter`.
///
/// [`Converter::convert`] hands the parts of the model to the `add_`
/// methods, [`Converter::solve`] runs the solver and
/// [`Converter::store`] puts the solution into the model.
/// [`solve_with_converter`] calls them in order.
pub trait Converter {
    /// Return an error when the model cannot be converted. An
    /// implementation calls [`base_can_convert`] and adds its own checks.
    fn can_convert(&mut self, m: &Gekko) -> Result<()>;

    /// Add a constant.
    fn add_constant(&mut self, m: &Gekko, data: &ItemData) -> Result<()>;

    /// Add a parameter of any type (`Param`, `Fv`, `Mv`).
    fn add_parameter(&mut self, m: &Gekko, data: &ItemData) -> Result<()>;

    /// Add a variable of any type (`Var`, `Sv`, `Cv`).
    fn add_variable(&mut self, m: &Gekko, data: &ItemData) -> Result<()>;

    /// Declare an intermediate. Its equation follows with `add_constraint`.
    fn add_intermediate(&mut self, m: &Gekko, data: &ItemData) -> Result<()>;

    /// Add an equation.
    fn add_constraint(&mut self, m: &Gekko, constraint: Constraint<'_>) -> Result<()>;

    /// Add an objective term.
    fn add_objective(&mut self, m: &Gekko, objective: Objective<'_>) -> Result<()>;

    /// Add an object, or return an error for a kind that has no counterpart.
    fn add_prebuilt_object(&mut self, m: &Gekko, object: &PrebuiltObject) -> Result<()>;

    /// Convert the whole model.
    fn convert(&mut self, m: &Gekko) -> Result<()> {
        convert_model(self, m)
    }

    /// Take the solver from `m.extension.solver`.
    fn set_solver(&mut self, m: &Gekko) -> Result<()>;

    /// Take the solver's options from `m.solver_options`.
    fn set_options(&mut self, m: &Gekko) -> Result<()>;

    /// Run the solver and record its status with [`handle_status`].
    fn solve(&mut self, m: &mut Gekko, disp: bool) -> Result<()>;

    /// Value of a parameter after the solve.
    fn parameter_value(&self, name: &str) -> Option<f64>;

    /// Value of a variable after the solve.
    fn variable_value(&self, name: &str) -> Option<f64>;

    /// Value of an intermediate after the solve.
    fn intermediate_value(&self, name: &str) -> Option<f64> {
        self.variable_value(name)
    }

    /// Values of the objectives after the solve. `OBJFCNVAL` is their sum.
    fn objective_values(&self) -> Vec<f64>;

    /// Store the solution in the model.
    fn store(&self, m: &mut Gekko) -> Result<()> {
        store_values(self, m)
    }
}

/// Convert, solve and store with one converter (`solve_with_converter` in
/// Python).
pub fn solve_with_converter<C: Converter + ?Sized>(m: &mut Gekko, converter: &mut C, disp: bool) -> Result<()> {
    converter.convert(m)?;
    if m.remote {
        let message = "WARNING: Remote solve not supported by solver extension; defaulted to local solve.";
        if disp {
            println!("{message}");
        }
        m.warn(message);
        m.remote = false;
    }
    converter.set_solver(m)?;
    converter.set_options(m)?;
    converter.solve(m, disp)?;
    converter.store(m)
}

/// The solver's options as `name=value`, from entries written `name value`.
pub(crate) fn option_pairs(m: &Gekko) -> Vec<String> {
    m.solver_options
        .iter()
        .map(|option| {
            let mut words = option.split(' ');
            let name = words.next().unwrap_or("");
            match words.next() {
                Some(value) => format!("{name}={value}"),
                None => name.to_string(),
            }
        })
        .collect()
}

/// The solver of the extension, or Python's error when none was named.
pub(crate) fn extension_solver(m: &Gekko) -> Result<String> {
    match m.extension.solver.as_deref().map(str::trim) {
        Some(solver) if !solver.is_empty() => Ok(solver.to_string()),
        _ => Err(GekkoError::Model(
            "Solver extension requires a string for m.options.SOLVER for the solver you want to use (in Rust: m.extension.solver = Some(\"ipopt\".to_string()))"
                .to_string(),
        )),
    }
}

/// Find a program by name in the folders of `PATH`, or check a path. On
/// Windows the endings `.exe`, `.cmd` and `.bat` are tried for a name
/// without one. Returns the full path.
pub fn find_executable(name: &str) -> Option<PathBuf> {
    let known = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_lowercase().as_str(), "exe" | "cmd" | "bat" | "com"))
        .unwrap_or(false);
    let candidates: Vec<String> = if cfg!(windows) && !known {
        vec![format!("{name}.exe"), format!("{name}.cmd"), format!("{name}.bat"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    let full = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
    if name.contains('/') || name.contains('\\') || Path::new(name).is_absolute() {
        return candidates.iter().map(PathBuf::from).find(|path| path.is_file()).map(full);
    }
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for candidate in &candidates {
            let path = dir.join(candidate);
            if path.is_file() {
                return Some(full(path));
            }
        }
    }
    None
}

/// What a program wrote and how it ended.
pub(crate) struct Finished {
    pub(crate) output: String,
    pub(crate) code: Option<i32>,
}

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

/// Run a solver or the AMPL program in the model's folder and collect
/// what it writes. `what` names the program in the error for one that is
/// not found.
pub(crate) fn run_program(m: &Gekko, what: &str, program: &str, args: &[String], disp: bool) -> Result<Finished> {
    let mut command = match m.extension.launcher.split_first() {
        Some((launcher, rest)) => {
            let mut command = Command::new(launcher);
            command.args(rest);
            // the folder changes for the run: a file is named in full
            if Path::new(program).is_file() {
                command.arg(std::path::absolute(program).unwrap_or_else(|_| PathBuf::from(program)));
            } else {
                command.arg(program);
            }
            command
        }
        None => Command::new(find_executable(program).unwrap_or_else(|| PathBuf::from(program))),
    };
    command.args(args).current_dir(&m.path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // no console window
    }
    let started = m.extension.launcher.first().map(String::as_str).unwrap_or(program);
    let mut child = command.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            GekkoError::Unsupported(format!(
                "{what} `{started}` not found. Install it and add its folder to PATH, or give the path of the program in m.extension."
            ))
        } else {
            GekkoError::Io(std::io::Error::new(err.kind(), format!("could not run {started}: {err}")))
        }
    })?;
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
    let max_time = m.options.max_time.min(1.0e6);
    let limit = if max_time.is_finite() && max_time > 0.0 { max_time } else { 1.0e6 };
    let timed_out = finished.recv_timeout(Duration::from_secs_f64(limit)).is_err()
        && !matches!(child.try_wait(), Ok(Some(_)));
    if timed_out {
        kill_tree(&mut child);
    }
    let status = child.wait();
    let mut output = out_thread.join().unwrap_or_default();
    let errors = err_thread.join().unwrap_or_default();
    if timed_out {
        return Err(GekkoError::Timeout(limit));
    }
    if !errors.trim().is_empty() {
        if disp {
            eprint!("{errors}");
        }
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&errors);
    }
    Ok(Finished { output, code: status.ok().and_then(|s| s.code()) })
}

/// The last lines of a program's output, for an error message.
pub(crate) fn tail(output: &str, lines: usize) -> String {
    let all: Vec<&str> = output.trim_end().lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

impl Gekko {
    /// Solve with the solver extension that `options.solver_extension`
    /// selects (`solver_extension` in Python).
    pub(crate) fn solve_with_extension(&mut self, args: SolveArgs) -> Result<()> {
        extension_solver(self)?;
        match self.options.solver_extension {
            SolverExtension::Ampl => solve_with_converter(self, &mut AmplConverter::new(), args.disp),
            SolverExtension::Nl => solve_with_converter(self, &mut NlConverter::new(), args.disp),
            SolverExtension::Off => Err(GekkoError::Model(NOT_RECOGNIZED.to_string())),
        }
    }

    /// The statements of the AMPL model, as Python's AMPLPY converter
    /// builds them (`converter._statements`). They are not checked: a
    /// statement that AMPL is known to refuse, such as one with `erf`, is
    /// returned too. [`Gekko::generate_ampl_file`] checks them.
    pub fn ampl_statements(&self) -> Result<Vec<String>> {
        let mut converter = AmplConverter::new();
        convert_model(&mut converter, self)?;
        Ok(converter.into_statements())
    }

    /// Write the model as an AMPL model file (`m.generate_ampl_file` in
    /// Python, where the file name is `model.mod` unless given). Lines end
    /// with a line feed.
    pub fn generate_ampl_file(&self, filename: impl AsRef<Path>) -> Result<()> {
        let mut converter = AmplConverter::new();
        converter.convert(self)?;
        std::fs::write(filename, converter.text())?;
        Ok(())
    }

    /// The model as the text of an `.nl` file.
    pub fn nl_text(&self) -> Result<String> {
        let mut converter = NlConverter::new();
        converter.convert(self)?;
        Ok(converter.nl_text(&self.name))
    }

    /// Write the model as an `.nl` file for an AMPL-interface solver.
    /// Next to it the names of the variables are written to a file with
    /// the ending `.col` and the names of the constraints to one with
    /// `.row`, in the order of the `.nl` file.
    pub fn generate_nl_file(&self, filename: impl AsRef<Path>) -> Result<()> {
        let mut converter = NlConverter::new();
        converter.convert(self)?;
        converter.write_files(filename.as_ref(), &self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compounds are declared by the chemical module; here the list is
    /// filled directly. The message is Python's.
    #[test]
    fn a_model_with_compounds_is_refused() {
        let mut m = Gekko::new();
        m.remove_files_on_drop(true);
        m.var(());
        m.compounds.push("water".to_string());
        let want = "Cannot convert a GEKKO model using compounds";
        assert_eq!(m.ampl_statements().unwrap_err().to_string(), want);
        assert_eq!(m.nl_text().unwrap_err().to_string(), want);
    }

    #[test]
    fn solver_options_are_written_as_pairs() {
        let mut m = Gekko::new();
        m.remove_files_on_drop(true);
        m.solver_options = vec!["max_iter 100".to_string(), "tol 1e-8".to_string(), "quiet".to_string()];
        assert_eq!(option_pairs(&m), ["max_iter=100", "tol=1e-8", "quiet"]);
    }

    #[test]
    fn the_last_lines_of_an_output() {
        assert_eq!(tail("a\nb\nc\n", 2), "b\nc");
        assert_eq!(tail("a\n", 5), "a");
    }
}
