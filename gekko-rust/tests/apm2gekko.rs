//! `gekko::apm2gekko`: model files are read into a model and written as
//! Rust source.
//!
//! Compared with Python:
//!
//! * every model file that Python GEKKO wrote for the fixtures is read
//!   and written back byte for byte;
//! * hand-written model files give the model text that GEKKO wrote when
//!   the script of Python's `convertAPM` ran (tools/freeze_apm2gekko.py),
//!   and the same solution;
//! * the Rust programs that `to_rust_source` writes are the examples
//!   `apm2gekko_*`: built by cargo, run here, and their model files
//!   compared with the same files of Python.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use common::{apm_available, assert_all_values_match, fixture, fixture_dir, like};
use gekko::apm2gekko::{self, to_rust_source};
use gekko::json::Json;
use gekko::mcp::{self, Program};
use gekko::prelude::*;

static FOLDERS: AtomicU32 = AtomicU32::new(0);

/// A new empty folder that is removed when the value is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(what: &str) -> TempDir {
        let n = FOLDERS.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("gekko_apm2gekko_{what}_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(text: &str) -> Gekko {
    let mut m = Gekko::from_apm_text(text).unwrap().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m
}

fn apm_files(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            apm_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "apm") {
            out.push(path);
        }
    }
    out.sort();
}

// ------------------------------------------------------------ from_apm

/// Every model file that Python GEKKO wrote for the fixtures of this
/// crate: read, and written back the same to the byte. Each equation is
/// read as an expression and written by the rules of GEKKO, except an
/// equation nested deeper than the reader follows, which is kept as text.
#[test]
fn model_files_written_by_gekko_are_read_and_written_back_the_same() {
    let mut files = Vec::new();
    apm_files(&fixture_dir("."), &mut files);
    let mut compared = 0;
    let mut names = Vec::new();
    let mut kept_as_text = Vec::new();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // written by hand, not by GEKKO: read in the tests below
        if name == "input.apm" || name == "model.apm" {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let mut m = Gekko::from_apm(&path).unwrap().with_solver(gekko::Solver::Ipopt);
        m.remove_files_on_drop(true);
        assert_eq!(m.model_text(), text, "{}", path.display());
        // a sum of about a thousand terms is nested deeper than the reader follows: that one
        // equation is kept as its text, which still writes back the same
        let unread: Vec<_> = m.warnings().iter().filter(|w| !w.contains("nested deeper than")).collect();
        assert!(unread.is_empty(), "{}: {:?}", path.display(), unread);
        if !m.warnings().is_empty() {
            kept_as_text.push(name.clone());
        }
        assert_eq!(m.name(), name.trim_end_matches(".apm"));
        compared += 1;
        names.push(name);
    }
    assert!(compared >= 38, "{compared} files");
    println!("{compared} files compared; kept in part as text: {kept_as_text:?}");
    assert!(kept_as_text.len() <= 3, "{kept_as_text:?}");
    for fixture in ["arx", "connections", "estimation", "expressions", "hs71", "integer", "linear", "logic2", "logic3"] {
        assert!(names.contains(&format!("{fixture}.apm")), "{fixture}");
    }
    for fixture in ["mpc", "simulation", "splines", "statespace", "sums", "vsum", "cycle", "regression"] {
        assert!(names.contains(&format!("{fixture}.apm")), "{fixture}");
    }
}

/// Model files written by hand give the model that Python's tool gives:
/// the text is what GEKKO wrote when the script of `convertAPM` ran.
#[test]
fn hand_written_files_give_the_model_of_python_s_tool() {
    for case in ["basic", "dynamic", "operators"] {
        let folder = format!("apm2gekko_{case}");
        let m = read(&fixture(&folder, "input.apm"));
        assert_eq!(m.model_text(), fixture(&folder, "python.apm"), "{case}");
        assert!(m.warnings().is_empty(), "{case}: {:?}", m.warnings());
        // from a file the model has the name of the file
        let mut named = Gekko::from_apm(fixture_dir(&folder).join("input.apm")).unwrap().with_solver(gekko::Solver::Ipopt);
        named.remove_files_on_drop(true);
        assert_eq!(named.name(), "input");
        assert_eq!(named.model_text(), fixture(&folder, "python.apm"), "{case}");
    }
}

/// hs71 is read from the model file that Python wrote, solved, and has
/// the solution that Python had.
#[test]
fn hs71_has_python_s_solution_after_the_round_trip() {
    let mut m = Gekko::from_apm(fixture_dir("hs71").join("hs71.apm")).unwrap().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    assert_eq!(m.name(), "hs71");
    assert_eq!(m.value_of("v2"), Some(&[5.0][..]));
    assert_eq!(m.value_of("p1"), Some(&[40.0][..]));
    assert_eq!(m.model_text(), fixture("hs71", "hs71.apm"));
    if !apm_available() {
        eprintln!("not solved: no apm executable");
        return;
    }
    m.solve(Disp::Off).unwrap();
    assert_all_values_match(&m, "hs71");
}

/// The solution of a hand-written file is the solution of Python's script.
fn assert_python_s_solution(m: &Gekko, case: &str, objective: bool) {
    let expected = Json::parse(&fixture(&format!("apm2gekko_{case}"), "expected.json")).unwrap();
    let variables = expected.get("variables").unwrap().members();
    assert!(!variables.is_empty());
    for (name, values) in variables {
        like(m.value_of(name).unwrap(), &values.as_f64_vec().unwrap(), &format!("{case} {name}"));
    }
    if objective {
        like(&[m.options.objfcnval], &[expected.get("objfcnval").unwrap().as_f64().unwrap()], case);
    }
    assert_eq!(m.options.appstatus, 1);
}

#[test]
fn hand_written_files_have_the_solution_of_python_s_script() {
    if !apm_available() {
        eprintln!("not solved: no apm executable");
        return;
    }
    let mut basic = read(&fixture("apm2gekko_basic", "input.apm"));
    basic.solve(Disp::Off).unwrap();
    assert_python_s_solution(&basic, "basic", true);

    // Python's tool writes `maximize x * y` as minimize -x*y and gives a variable
    // without a value the value 1: other text, the same model for APMonitor
    let mut maximize = read(&fixture("apm2gekko_maximize", "input.apm"));
    let text = maximize.model_text();
    // GEKKO writes no comma after a name without a value
    assert!(text.contains("\n\tx<= 4, >= 0\n\ty\n"), "{text}");
    assert!(text.contains("\n\tmaximize ((x)*(y))\n"), "{text}");
    assert!(fixture("apm2gekko_maximize", "python.apm").contains("\n\tminimize (((-x))*(y))\n"));
    maximize.solve(Disp::Off).unwrap();
    assert_python_s_solution(&maximize, "maximize", false);
    let python = Json::parse(&fixture("apm2gekko_maximize", "expected.json")).unwrap();
    let objective = python.get("objfcnval").unwrap().as_f64().unwrap();
    like(&[maximize.options.objfcnval.abs()], &[objective.abs()], "maximize objective");
}

#[test]
fn a_file_is_read_the_way_apmonitor_reads_it() {
    // no Model line, any case, comments, bounds without a value, an integer
    let m = read(
        "! a comment\n\
         CONSTANTS\n  Rate = 2   ! per hour\nEND CONSTANTS\n\
         parameters\n  Feed = 1.5, >= 0\n  int_mode = 1\n  later\nend parameters\n\
         Variables\n  x<=5\n  y = 2.0d0 , >-1, <1e3\n  int_n = 3\n  z\nEnd Variables\n\
         Intermediates\n  Flow = Rate*Feed   ! used below\nEnd Intermediates\n\
         Equations\n  $X = -x + Flow\n  y**2 >= SIN(z) + int_n + int_mode + later\nEnd Equations\n",
    );
    assert_eq!(
        m.model_text(),
        "Model\nConstants\n\trate = 2\nEnd Constants\nParameters\n\tfeed = 1.5, >= 0\n\tint_mode = 1\n\tlater\nEnd Parameters\n\
         Variables\n\tx<= 5\n\ty = 2.0, <= 1000.0, >= -1\n\tint_n = 3\n\tz\nEnd Variables\n\
         Intermediates\n\tflow=((rate)*(feed))\nEnd Intermediates\n\
         Equations\n\t$x=((-x)+flow)\n\t((y)^(2))>=(((sin(z)+int_n)+int_mode)+later)\nEnd Equations\n\nEnd Model"
    );
    assert!(m.warnings().is_empty(), "{:?}", m.warnings());
    assert_eq!(m.value_of("feed"), Some(&[1.5][..]));
    assert_eq!(m.value_of("int_n"), Some(&[3.0][..]));
}

#[test]
fn what_cannot_be_read_as_an_expression_is_kept_as_text() {
    let deep = format!("{}x{} = 1", "(".repeat(300), ")".repeat(300));
    let text = format!(
        "Variables\n x = 1\n y = 2\nEnd Variables\nIntermediates\n a = floor(x) + 1\n b = a * x\nEnd Intermediates\n\
         Equations\n x = sign(y) + b\n {deep}\n y + pipe.x[2] = obj.y\n minimize max(x, y)\n x:y\nEnd Equations\n\
         Connections\n x = y\nEnd Connections\nObjects\n pipe = table\nEnd Objects\nCompounds\n water\nEnd Compounds\n\
         End Model\n! after the model\nFile t.txt\nEnd File\n\n"
    );
    let m = read(&format!("Model m1\n{text}"));
    let written = m.model_text();
    let expected = format!(
        "Model\nVariables\n\tx = 1\n\ty = 2\nEnd Variables\nIntermediates\n\ta=floor(x) + 1\n\tb=((a)*(x))\nEnd Intermediates\n\
         Equations\n\tx = sign(y) + b\n\t{deep}\n\t(y+pipe.x[2])=obj.y\n\tx:y\n\tminimize max(x, y)\nEnd Equations\n\
         Connections\n\tx = y\nEnd Connections\nObjects\n\tpipe = table\nEnd Objects\nCompounds\n  water\nEnd Compounds\n"
    );
    assert!(written.starts_with(&expected), "{written}");
    assert!(written.ends_with("End Compounds\n\nEnd Model\n! after the model\nFile t.txt\nEnd File\n"), "{written}");
    let warnings = m.warnings().join("\n");
    assert_eq!(m.warnings().len(), 5, "{warnings}");
    assert!(warnings.contains("apm2gekko: line 7 is kept as text (unknown function floor)"), "{warnings}");
    assert!(warnings.contains("line 11 is kept as text (unknown function sign)"), "{warnings}");
    assert!(warnings.contains("line 12 is kept as text (nested deeper than 256 levels)"), "{warnings}");
    assert!(warnings.contains("line 14 is kept as text"), "{warnings}");
    assert!(warnings.contains("line 15 is kept as text"), "{warnings}");
    // what is kept as text is not Rust source that builds an expression
    let source = to_rust_source(&text.replace("Objects\n pipe = table\nEnd Objects\nCompounds\n water\nEnd Compounds\n", ""))
        .unwrap();
    assert!(source.contains("let a = m.intermediate_named(\"a\", Expr::text(\"floor(x) + 1\")); // kept as text"));
    assert!(source.contains("m.equation_text(\"x = sign(y) + b\"); // kept as text"), "{source}");
    assert!(source.contains("m.equation((y + Expr::text(\"pipe.x[2]\")).eq(Expr::text(\"obj.y\")));"), "{source}");
    assert!(source.contains("m.minimize(Expr::text(\"max(x, y)\")); // kept as text"), "{source}");
    assert!(source.contains("m.connection(Connection::new(\"x \").to(\" y\"))?;"), "{source}");
    assert!(source.contains("m.raw(\"! after the model\");\n    m.raw(\"File t.txt\");"), "{source}");
}

#[test]
fn what_is_not_a_model_file_is_an_error_with_its_line() {
    let error = |text: &str| match Gekko::from_apm_text(text) {
        Err(GekkoError::Parse(message)) => {
            assert!(matches!(to_rust_source(text), Err(GekkoError::Parse(m)) if m == message));
            message
        }
        Err(other) => panic!("{other:?}"),
        Ok(mut m) => {
            m.cleanup();
            panic!("read without an error: {text}")
        }
    };
    assert_eq!(error("Model\nx = 1\n"), "line 2: \"x = 1\" is outside the sections of a model");
    assert_eq!(error("Variables\n x = 2*k\n"), "line 2: \"2*k\" is not a number");
    assert_eq!(error("Variables\n x[1:3] = 1\n"), "line 2: \"x[1:3] = 1\" does not declare a name");
    assert_eq!(error("Variables\n x = 1, 5\n"), "line 2: \"5\" is not a value or a bound of x");
    assert_eq!(error("Constants\n\n k\n"), "line 3: the constant k has no value");
    assert_eq!(error("Intermediates\n x + 1\n"), "line 2: \"x + 1\" is not name = expression");
    assert_eq!(error("Intermediates\n 2x = 1\n"), "line 2: \"2x\" is not the name of an intermediate");
    assert!(matches!(Gekko::from_apm("no_such_file.apm"), Err(GekkoError::Io(_))));
    // objects and compounds are read into a model, and have no Rust source
    let objects = "Objects\n a = sum(2)\nEnd Objects\n";
    match to_rust_source(objects) {
        Err(GekkoError::Unsupported(message)) => assert_eq!(
            message,
            "line 1: the Objects section cannot be written as Rust source. Read the file with Gekko::from_apm."
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(to_rust_source("Compounds\n water\nEnd Compounds\n"), Err(GekkoError::Unsupported(_))));
    assert_eq!(read(objects).model_text(), "Model\nObjects\n\ta = sum(2)\nEnd Objects\n\nEnd Model");
    // nothing is added by a text with an error
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    assert!(m.load_apm_text("Variables\n x = 1\nEnd Variables\nEquations\n x = 1\nEnd Equations\noutside\n").is_err());
    assert_eq!(m.model_text(), "Model\n\nEnd Model");
}

#[test]
fn a_file_is_added_to_a_model_that_exists() {
    let mut m = Gekko::named("plant").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    let k = m.constant(Init::value(2).named("k"));
    let u = m.param(Init::value(1.5).named("u"));
    let first = m.intermediate(k * u);
    assert_eq!(m[first].name(), "i0");
    m.load_apm_text(
        "Variables\n x = 1\nEnd Variables\nIntermediates\n i4 = k * u + i0\nEnd Intermediates\n\
         Equations\n $x = i4 - x\nEnd Equations\n",
    )
    .unwrap();
    // names of the model are found, and a new name does not repeat one of the file
    let next = m.intermediate(k + 1);
    assert_eq!(m[next].name(), "i5");
    assert_eq!(m.value_of("x"), Some(&[1.0][..]));
    let text = m.model_text();
    assert!(text.contains("\ti0=((k)*(u))\n\ti4=(((k)*(u))+i0)\n\ti5=(k+1)\n"), "{text}");
    assert!(text.contains("\t$x=(i4-x)\n"), "{text}");
    assert_eq!(m.name(), "plant");
}

// ------------------------------------------------------ to_rust_source

/// The example programs: name, folder of the model file, model file, and
/// the file with the model text that Python wrote for the same model.
const EXAMPLES: [(&str, &str, &str, &str); 5] = [
    ("apm2gekko_hs71", "hs71", "hs71.apm", "hs71.apm"),
    ("apm2gekko_expressions", "expressions", "expressions.apm", "expressions.apm"),
    ("apm2gekko_connections", "connections", "connections.apm", "connections.apm"),
    ("apm2gekko_dynamic", "apm2gekko_dynamic", "input.apm", "python.apm"),
    ("apm2gekko_operators", "apm2gekko_operators", "input.apm", "python.apm"),
];

/// The examples `apm2gekko_*` are what `to_rust_source` writes, so building
/// the examples proves that the source compiles.
#[test]
fn the_examples_are_the_converted_sources() {
    for (example, folder, file, _) in EXAMPLES {
        let source = to_rust_source(&fixture(folder, file)).unwrap();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples").join(format!("{example}.rs"));
        if std::env::var_os("GEKKO_WRITE_EXAMPLES").is_some() {
            std::fs::write(&path, &source).unwrap();
        }
        let written = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
        assert_eq!(written, source, "{}: run the tests once with GEKKO_WRITE_EXAMPLES=1", path.display());
    }
}

/// An example of this crate that cargo built for this test run.
fn example_exe(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.parent()?.join("examples").join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// Run a built example and give its manifest. Without `solve` its apm
/// executable is a file that cannot run: the files of the model are
/// written and the solve fails.
fn run_example(root: &Path, name: &str, solve: bool) -> Option<Json> {
    let Some(exe) = example_exe(name) else {
        eprintln!("{name}: not run, the example is not built (cargo test builds it)");
        return None;
    };
    let mut program = Program::executable(exe.to_string_lossy());
    if !solve {
        let not_a_program = root.join("not_a_program.txt");
        std::fs::write(&not_a_program, "not a program").unwrap();
        program = program.env("GEKKO_APM_EXE", not_a_program.to_string_lossy());
    }
    let manifest = mcp::run_model_program(root, &program, 120).unwrap();
    let models = manifest.get("models").unwrap().as_array().unwrap();
    assert_eq!(models.len(), 1, "{}", mcp::dumps(&manifest, Some(1), false));
    let _ = std::fs::remove_dir_all(models[0].get("original_path").unwrap().as_str().unwrap());
    Some(manifest)
}

fn bundled_model(manifest: &Json) -> PathBuf {
    let model = &manifest.get("models").unwrap().as_array().unwrap()[0];
    let bundle_dir = PathBuf::from(manifest.get("bundle_dir").unwrap().as_str().unwrap());
    bundle_dir.join(model.get("bundle_subdir").unwrap().as_str().unwrap())
}

/// The converted programs are run, and the model file each one writes is
/// the model file that Python wrote for the same model.
#[test]
fn the_converted_programs_write_python_s_model_files() {
    let tmp = TempDir::new("programs");
    for (example, folder, _, python) in EXAMPLES {
        let Some(manifest) = run_example(tmp.path(), example, false) else {
            continue;
        };
        assert_eq!(manifest.get("status").unwrap().as_str(), Some("runtime_error"));
        let model = mcp::artifact_paths(&bundled_model(&manifest)).model.expect("a model file");
        assert_eq!(std::fs::read_to_string(model).unwrap(), fixture(folder, python), "{example}");
    }
}

/// The program converted from hs71 solves it and has Python's solution.
#[test]
fn the_converted_hs71_program_has_python_s_solution() {
    if !apm_available() {
        eprintln!("not solved: no apm executable");
        return;
    }
    let tmp = TempDir::new("solve");
    let Some(manifest) = run_example(tmp.path(), "apm2gekko_hs71", true) else {
        return;
    };
    assert_eq!(manifest.get("status").unwrap().as_str(), Some("success"), "{}", mcp::dumps(&manifest, Some(1), false));
    let results = mcp::artifact_paths(&bundled_model(&manifest)).results.expect("results.json");
    let results = Json::parse(&std::fs::read_to_string(results).unwrap()).unwrap();
    let expected = common::expected("hs71");
    let mut compared = 0;
    for group in ["variables", "parameters"] {
        for (name, values) in expected.get(group).unwrap().members() {
            like(&results.get(name).unwrap().as_f64_vec().unwrap(), &values.as_f64_vec().unwrap(), name);
            compared += 1;
        }
    }
    assert_eq!(compared, 5);
}

#[test]
fn the_source_follows_python_s_tool() {
    let source = to_rust_source(
        "! a model\nModel demo\nConstants\n  c = 3   ! a constant\nEnd Constants\nParameters\n  p\n  q = 2.5\nEnd Parameters\n\
         Variables\n  x\n  y , >= 0\n  m = 2 , <= 1e10\n  type = -1.5\n  int_k = 3000000000\nEnd Variables\n\
         Equations\n  x + y = c\n  maximize m * type - 2 * q\nEnd Equations\nEnd Model\n",
    )
    .unwrap();
    let expected = r#"// Converted from an APMonitor model by gekko::apm2gekko.
#![allow(unused_variables)]

use gekko::prelude::*;

fn main() -> Result<(), GekkoError> {
    let mut m = Gekko::new();
    // a model

    // Constants
    let c = m.constant(Init::value(3).named("c")); // a constant

    // Parameters
    let p = m.param(Init::new().named("p"));
    let q = m.param(Init::value(2.5).named("q"));

    // Variables
    let x = m.var(Init::value(1).named("x"));
    let y = m.var(Init::value(1).lb(0).named("y"));
    let m_ = m.var(Init::value(2).ub(10000000000.0).named("m"));
    let type_ = m.var(Init::value(-1.5).named("type"));
    let int_k = m.var(Init::value(3000000000i64).integer().named("k"));

    // Equations
    m.equation((x + y).eq(c));
    m.maximize(m_ * type_ - 2 * q);

    println!("run_directory = {}", m.path().display());
    m.solve(Disp::On)?;
    Ok(())
}
"#;
    assert_eq!(source, expected);
}

#[test]
fn a_model_file_is_converted_beside_itself() {
    let tmp = TempDir::new("convert");
    // a folder with a dot in its name: Python's tool cuts the path at the first dot
    let folder = tmp.path().join("v1.2");
    std::fs::create_dir_all(&folder).unwrap();
    let model = folder.join("tank.level.apm");
    std::fs::write(&model, fixture("hs71", "hs71.apm")).unwrap();
    let target = apm2gekko::convert_apm(&model).unwrap();
    assert_eq!(target, folder.join("tank.level_converted.rs"));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), to_rust_source(&fixture("hs71", "hs71.apm")).unwrap());
    // the command line
    std::fs::remove_file(&target).unwrap();
    assert_eq!(apm2gekko::main(&[model.to_str().unwrap()]), 0);
    assert!(target.is_file());
    assert_eq!(apm2gekko::main(&[folder.join("missing.apm").to_str().unwrap()]), 1);
    std::fs::write(folder.join("bad.apm"), "Variables\n x = y\n").unwrap();
    assert_eq!(apm2gekko::main(&[folder.join("bad.apm").to_str().unwrap()]), 1);
    assert!(!folder.join("bad_converted.rs").exists());
    assert_eq!(apm2gekko::main::<&str>(&[]), 2);
}
