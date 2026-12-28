//! `gekko::mcp`: every call that tools/freeze_mcp.py made in Python is made
//! here with the same arguments, and the JSON is compared with what Python
//! returned: the same keys in the same order, the same values, integers
//! and real numbers kept apart.
//!
//! The model programs (scaffold templates, `run_model_program`,
//! `check_rust_source`) have no Python output to compare with as text.
//! They are run, and the files of their models are compared with the files
//! that Python's templates wrote.

mod common;
mod models;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use common::{apm_available, fixture, fixture_dir, like};
use gekko::json::Json;
use gekko::mcp::{self, Program, Source};
use gekko::prelude::*;

// ------------------------------------------------------------- helpers

static FOLDERS: AtomicU32 = AtomicU32::new(0);

/// A new empty folder that is removed when the value is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(what: &str) -> TempDir {
        let n = FOLDERS.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("gekko_mcp_{what}_{}_{n}", std::process::id()));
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

/// A path as the crate resolves it, which is how Python's `Path.resolve` shows it.
fn resolved(path: &Path) -> String {
    mcp::resolve_workspace_path(path, ".", false, true).unwrap().to_string_lossy().into_owned()
}

fn set_modified(folder: &Path, seconds: u64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    let mut options = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.write(true).custom_flags(0x0200_0000); // a folder is opened with backup semantics
    }
    #[cfg(not(windows))]
    options.read(true);
    options.open(folder).unwrap().set_modified(time).unwrap();
}

/// A workspace with the frozen runs in `.mcp/runs`, and the times of the
/// runs in the order of their names, as tools/freeze_mcp.py sets them.
fn workspace() -> TempDir {
    let tmp = TempDir::new("ws");
    let runs = tmp.path().join("workspace").join(".mcp").join("runs");
    mcp::copy_directory_contents(&fixture_dir("mcp_runs"), &runs).unwrap();
    let mut names: Vec<String> =
        std::fs::read_dir(&runs).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for (i, name) in names.iter().enumerate() {
        set_modified(&runs.join(name), 1_700_000_000 + 100 * i as u64);
    }
    tmp
}

/// The folders that differ between two machines, and their placeholders.
#[derive(Default)]
struct Places(Vec<(String, &'static str)>);

impl Places {
    fn add(&mut self, path: &Path, name: &'static str) {
        self.0.push((resolved(path), name));
        self.0.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
    }

    fn text(&self, value: &str) -> String {
        let mut out = value.to_string();
        for (path, name) in &self.0 {
            out = out.replace(path, name);
        }
        if self.0.iter().any(|(_, name)| out.contains(name)) {
            out = out.replace('\\', "/");
        }
        out
    }

    /// The value with placeholders, as tools/freeze_mcp.py stores it.
    fn norm(&self, value: &Json, key: Option<&str>) -> Json {
        match value {
            Json::String(s) => {
                if key == Some("bundle_subdir") {
                    return Json::String(s.replace('\\', "/"));
                }
                let is_time = matches!(key, Some("created_at") | Some("started_at") | Some("completed_at"));
                if is_time && s != "2026-01-31T12:00:00+00:00" {
                    return Json::String("<TIME>".to_string());
                }
                Json::String(self.text(s))
            }
            Json::Array(items) => Json::Array(items.iter().map(|item| self.norm(item, None)).collect()),
            Json::Object(items) => {
                Json::Object(items.iter().map(|(k, v)| (self.text(k), self.norm(v, Some(k)))).collect())
            }
            other => other.clone(),
        }
    }
}

/// How two JSON values are compared.
#[derive(Clone, Copy, Default)]
struct Rules {
    /// Objects may hold their keys in another order.
    any_order: bool,
    /// Keys whose numbers may be an integer on one side and a real number on the other.
    numeric_only: &'static [&'static str],
    /// Keys that are not compared.
    skip: &'static [&'static str],
    /// Relative tolerance for real numbers. 0 compares them exactly.
    tolerance: f64,
}

fn same(rust: &Json, python: &Json, at: &str, key: &str, rules: Rules) {
    match (rust, python) {
        (Json::Number(a, a_int), Json::Number(b, b_int)) => {
            if b.is_nan() {
                // the reader of this crate gives NaN for Infinity
                assert!(!a.is_finite(), "{at}: got {a}, Python a value that is not finite");
                return;
            }
            if !rules.numeric_only.contains(&key) {
                assert_eq!(a_int, b_int, "{at}: integer or real number (rust {a}, python {b})");
            }
            if rules.tolerance > 0.0 && !*b_int {
                assert!((a - b).abs() <= rules.tolerance * (1.0 + b.abs()), "{at}: got {a}, Python {b}");
            } else {
                assert_eq!(a, b, "{at}");
            }
        }
        (Json::Array(a), Json::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{at}: length\n rust   {}\n python {}", mcp::dumps(rust, None, false), mcp::dumps(python, None, false));
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                same(x, y, &format!("{at}[{i}]"), key, rules);
            }
        }
        (Json::Object(a), Json::Object(b)) => {
            let keys = |items: &[(String, Json)]| {
                let mut keys: Vec<String> =
                    items.iter().map(|(k, _)| k.clone()).filter(|k| !rules.skip.contains(&k.as_str())).collect();
                if rules.any_order {
                    keys.sort();
                }
                keys
            };
            assert_eq!(keys(a), keys(b), "{at}: keys");
            for (k, y) in b {
                if rules.skip.contains(&k.as_str()) {
                    continue;
                }
                same(rust.get(k).unwrap(), y, &format!("{at}.{k}"), k, rules);
            }
        }
        _ => assert_eq!(rust, python, "{at}"),
    }
}

fn cases() -> Vec<Json> {
    match Json::parse(&fixture("mcp_expected", "cases.json")).unwrap() {
        Json::Array(items) => items,
        _ => panic!("cases.json is a list"),
    }
}

fn arg<'a>(case: &'a Json, key: &str) -> Option<&'a Json> {
    case.get("args").and_then(|args| args.get(key))
}

fn arg_str<'a>(case: &'a Json, key: &str) -> Option<&'a str> {
    arg(case, key).and_then(Json::as_str)
}

fn arg_true(case: &Json, key: &str) -> bool {
    matches!(arg(case, key), Some(Json::Bool(true)))
}

/// Compare the outcome of one call with what Python gave: the result, or
/// the text of the error.
fn check(case: &Json, outcome: Result<Json, GekkoError>, places: &Places, rules: Rules) {
    let at = format!("{} {}", case.get("fn").unwrap().as_str().unwrap(), mcp::dumps(case.get("args").unwrap(), None, false));
    let at: String = at.chars().take(300).collect();
    match (outcome, case.get("result"), case.get("error")) {
        (Ok(value), Some(expected), _) => same(&places.norm(&value, None), expected, &at, "", rules),
        (Err(err), _, Some(expected)) => {
            assert_eq!(places.text(&err.to_string()), expected.get("message").unwrap().as_str().unwrap(), "{at}");
            let kind = expected.get("type").unwrap().as_str().unwrap();
            match (&err, kind) {
                (GekkoError::Model(_), "ValueError" | "IndexError") => {}
                (GekkoError::Io(io), "FileNotFoundError") => assert_eq!(io.kind(), std::io::ErrorKind::NotFound),
                (GekkoError::Io(io), "FileExistsError") => assert_eq!(io.kind(), std::io::ErrorKind::AlreadyExists),
                _ => panic!("{at}: {err:?} for Python's {kind}"),
            }
        }
        (Ok(value), None, _) => panic!("{at}: Python raised, got {}", mcp::dumps(&value, None, false)),
        (Err(err), _, None) => panic!("{at}: Python returned a result, got the error {err}"),
    }
}

fn paths_json(pairs: Vec<(&str, Option<&Path>)>) -> Json {
    Json::Object(
        pairs
            .into_iter()
            .map(|(k, p)| (k.to_string(), p.map_or(Json::Null, |p| Json::String(p.to_string_lossy().into_owned()))))
            .collect(),
    )
}

fn strings(items: &[String]) -> Json {
    Json::Array(items.iter().map(|s| Json::String(s.clone())).collect())
}

// ------------------------------------------- the text readers and dumps

#[test]
fn the_text_readers_give_what_python_gives() {
    let places = Places::default();
    let mut compared = 0;
    for case in cases() {
        let name = case.get("fn").unwrap().as_str().unwrap();
        if !matches!(name, "parse_dbs_text" | "parse_info_text" | "extract_model_sections") {
            continue;
        }
        let text = match arg_str(&case, "file") {
            Some(file) => {
                let (folder, file) = file.split_once('/').unwrap();
                fixture(folder, file)
            }
            None => arg_str(&case, "text").unwrap().to_string(),
        };
        let (value, rules) = match name {
            "parse_dbs_text" => (mcp::parse_dbs_text(&text), Rules::default()),
            "parse_info_text" => (mcp::parse_info_text(&text), Rules::default()),
            // Python builds the sections from a set: their order changes from run to run
            _ => (mcp::extract_model_sections(&text), Rules { any_order: true, ..Rules::default() }),
        };
        check(&case, Ok(value), &places, rules);
        compared += 1;
    }
    assert!(compared >= 49, "{compared} cases");
}

#[test]
fn json_is_written_as_python_writes_it() {
    let mut compared = 0;
    for case in cases() {
        if case.get("fn").unwrap().as_str() != Some("dumps") {
            continue;
        }
        let value = arg(&case, "value").unwrap();
        let expected = case.get("result").unwrap();
        assert_eq!(mcp::dumps(value, None, false), expected.get("compact").unwrap().as_str().unwrap());
        assert_eq!(mcp::dumps(value, Some(2), true), expected.get("pretty").unwrap().as_str().unwrap());
        compared += 1;
    }
    assert_eq!(compared, 3);
}

// ------------------------------------------------- bundles and folders

fn source_of(case: &Json, root: &Path) -> Source<'static> {
    let fixtures = resolved(&fixture_dir("."));
    let mut source = match (arg_str(case, "run_id"), arg_str(case, "path")) {
        (Some(run_id), _) => Source::run(root, run_id),
        (None, Some(path)) => Source::path(root, path.replace("<FIXTURES>", &fixtures)),
        // neither: the error is Python's
        (None, None) => Source::path(root, ""),
    };
    if let Some(index) = arg(case, "model_index").and_then(Json::as_f64) {
        source = source.model_index(index as i64);
    }
    source
}

#[test]
fn bundles_and_folders_are_analysed_as_python_analyses_them() {
    let tmp = workspace();
    let root = tmp.path().join("workspace");
    let mut places = Places::default();
    places.add(&root, "<ROOT>");
    places.add(tmp.path(), "<TMP>");
    places.add(&fixture_dir("."), "<FIXTURES>");
    let mut compared = std::collections::BTreeMap::new();
    for case in cases() {
        if arg(&case, "model").is_some() {
            continue;
        }
        let name = case.get("fn").unwrap().as_str().unwrap();
        let rules = Rules::default();
        let run = |id: &str| mcp::resolve_analysis_target(&root, Some(id), None, 0);
        let outcome = match name {
            "get_options" => mcp::get_options(source_of(&case, &root)),
            "summarize_results" => mcp::summarize_results(source_of(&case, &root)),
            "get_degrees_of_freedom" => mcp::get_degrees_of_freedom(source_of(&case, &root)),
            "diagnose_model" => mcp::diagnose_model(source_of(&case, &root)),
            "suggest_tuning_changes" => {
                mcp::suggest_tuning_changes(source_of(&case, &root), arg_str(&case, "goal").unwrap())
            }
            "list_runs" => mcp::list_runs(&root, arg(&case, "limit").and_then(Json::as_f64).map(|n| n as usize)),
            "iter_log_texts" => run(arg_str(&case, "run_id").unwrap()).map(|t| strings(&mcp::iter_log_texts(&t))),
            "artifact_paths" => run(arg_str(&case, "run_id").unwrap()).map(|t| {
                let paths = mcp::artifact_paths(&t.model_dir);
                paths_json(vec![
                    ("model", paths.model.as_deref()),
                    ("info", paths.info.as_deref()),
                    ("measurements", paths.measurements.as_deref()),
                    ("options", paths.options.as_deref()),
                    ("results", paths.results.as_deref()),
                ])
            }),
            "resolve_analysis_target" => run(arg_str(&case, "run_id").unwrap()).map(|t| {
                let mut value = paths_json(vec![
                    ("workspace_root", Some(&t.workspace_root)),
                    ("bundle_dir", t.bundle_dir.as_deref()),
                    ("model_dir", Some(&t.model_dir)),
                ]);
                if let Json::Object(items) = &mut value {
                    items.push(("metadata".to_string(), t.metadata.clone()));
                    items.push(("model_metadata".to_string(), t.model_metadata.clone()));
                }
                value
            }),
            "bundle_io_paths" => mcp::runs_root(&root).map(|runs| {
                let io = mcp::bundle_io_paths(&runs.join(arg_str(&case, "run_id").unwrap()));
                // the source of a model is Rust here
                assert_eq!(io.script.file_name().unwrap(), "script.rs");
                let script = io.script.with_extension("py");
                paths_json(vec![
                    ("metadata", Some(&io.metadata)),
                    ("stdout", Some(&io.stdout)),
                    ("stderr", Some(&io.stderr)),
                    ("script", Some(&script)),
                ])
            }),
            "runs_root" => mcp::runs_root(&root).map(|p| Json::String(p.to_string_lossy().into_owned())),
            "resolve_workspace_path" => mcp::resolve_workspace_path(
                &root,
                arg_str(&case, "candidate").unwrap(),
                arg_true(&case, "must_exist"),
                arg_true(&case, "allow_outside_workspace"),
            )
            .map(|p| Json::String(p.to_string_lossy().into_owned())),
            _ => continue,
        };
        check(&case, outcome, &places, rules);
        *compared.entry(name.to_string()).or_insert(0) += 1;
    }
    let count = |name: &str| compared.get(name).copied().unwrap_or(0);
    assert_eq!(count("get_options"), 38);
    assert_eq!(count("summarize_results"), 38);
    assert_eq!(count("get_degrees_of_freedom"), 38);
    assert_eq!(count("diagnose_model"), 38);
    assert_eq!(count("suggest_tuning_changes"), 56);
    assert_eq!(count("list_runs"), 3);
    assert_eq!(count("iter_log_texts"), 4);
    assert_eq!(count("resolve_workspace_path"), 6);
    assert_eq!(compared.values().sum::<i32>(), 229);
}

// ------------------------------------------------------- with a model

fn build(name: &str) -> Gekko {
    let mut m = match name {
        "hs71" => models::hs71().m,
        "mpc" => models::mpc().m,
        "estimation" => models::estimation().m,
        "expressions" => models::expressions(),
        _ => panic!("no model {name}"),
    };
    m.remove_files_on_drop(true);
    m
}

fn model_source<'a>(m: &'a mut Gekko, case: &Json, root: &Path) -> Source<'a> {
    let mut source = Source::model(m).workspace_root(root);
    if let Some(text) = arg_str(case, "stdout_text") {
        source = source.stdout_text(text);
    }
    if let Some(text) = arg_str(case, "stderr_text") {
        source = source.stderr_text(text);
    }
    source
}

/// Options whose Python default is an integer for a real option or the
/// reverse, as in `common::assert_same_dbs`. Read from the options file
/// they are a number of the other kind.
const NUMERIC_ONLY: &[&str] = &["CTRL_TIME", "PRED_HOR", "FILTER"];

fn files_below(folder: &Path, prefix: &str, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{prefix}{}", path.file_name().unwrap().to_string_lossy());
        if path.is_dir() {
            files_below(&path, &format!("{name}/"), out);
        } else {
            out.push(name);
        }
    }
    out.sort();
}

#[test]
fn a_model_is_analysed_as_python_analyses_it() {
    let tmp = workspace();
    let root = tmp.path().join("workspace");
    let mut places = Places::default();
    places.add(&root, "<ROOT>");
    let rules = Rules { numeric_only: NUMERIC_ONLY, ..Rules::default() };
    let mut current: Option<(String, Gekko)> = None;
    let mut compared = 0;
    for case in cases() {
        let Some(name) = arg_str(&case, "model") else {
            continue;
        };
        if arg_true(&case, "solved") {
            continue; // in the next test
        }
        if current.as_ref().map(|(n, _)| n.as_str()) != Some(name) {
            let m = build(name);
            places.0.retain(|(_, place)| *place != "<MODEL>");
            places.add(m.path(), "<MODEL>");
            current = Some((name.to_string(), m));
        }
        let m = &mut current.as_mut().unwrap().1;
        let outcome = match case.get("fn").unwrap().as_str().unwrap() {
            "materialize_model" => Ok(mcp::materialize_model(m)),
            "get_options" => mcp::get_options(model_source(m, &case, &root)),
            "summarize_results" => mcp::summarize_results(model_source(m, &case, &root)),
            "get_degrees_of_freedom" => mcp::get_degrees_of_freedom(model_source(m, &case, &root)),
            "diagnose_model" => mcp::diagnose_model(model_source(m, &case, &root)),
            "suggest_tuning_changes" => {
                mcp::suggest_tuning_changes(model_source(m, &case, &root), arg_str(&case, "goal").unwrap())
            }
            "bundle_model" => {
                let run_id = arg_str(&case, "run_id").unwrap();
                let bundled = mcp::bundle_model(m, Some(&root), Some(run_id), arg_str(&case, "stdout_text"), None);
                // what was written is what Python wrote
                let bundle = root.join(".mcp").join("runs").join(run_id);
                let written = Json::parse(&std::fs::read_to_string(bundle.join("metadata.json")).unwrap()).unwrap();
                same(&places.norm(&written, None), case.get("metadata_json").unwrap(), "metadata.json", "", rules);
                let mut files = Vec::new();
                files_below(&bundle, "", &mut files);
                same(&strings(&files), case.get("bundle_files").unwrap(), "files of the bundle", "", rules);
                assert_eq!(std::fs::read_to_string(bundle.join("stdout.txt")).unwrap(), "the log\n");
                assert_eq!(std::fs::read_to_string(bundle.join("stderr.txt")).unwrap(), "");
                bundled
            }
            other => panic!("no call for {other}"),
        };
        check(&case, outcome, &places, rules);
        compared += 1;
    }
    assert_eq!(compared, 44);
}

#[test]
fn a_solved_model_is_summarized_as_python_summarizes_it() {
    if !apm_available() {
        eprintln!("not run: no apm executable");
        return;
    }
    let tmp = TempDir::new("solved");
    let root = tmp.path().join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let mut m = build("hs71");
    m.solve(Disp::Off).unwrap();
    let mut places = Places::default();
    places.add(&root, "<ROOT>");
    places.add(m.path(), "<MODEL>");
    // the time of the solve is not the same twice
    let rules = Rules { numeric_only: NUMERIC_ONLY, skip: &["SOLVETIME"], tolerance: 1e-6, ..Rules::default() };
    let mut compared = 0;
    for case in cases() {
        if !arg_true(&case, "solved") {
            continue;
        }
        let outcome = match case.get("fn").unwrap().as_str().unwrap() {
            "summarize_results" => mcp::summarize_results(Source::model(&mut m).workspace_root(&root)),
            // Python has no category for a run that succeeded
            "diagnose_model" => mcp::diagnose_model(Source::model(&mut m).workspace_root(&root)),
            "attach_model" => {
                let mut agent = mcp::attach_model(&mut m, Some(&root));
                let dof = agent.get_degrees_of_freedom(Some("Degrees of freedom: 9"), None).unwrap();
                let tuning = agent.suggest_tuning_changes("speed").unwrap();
                Ok(Json::Object(vec![
                    ("workspace_root".to_string(), Json::String(agent.workspace_root.to_string_lossy().into_owned())),
                    ("get_degrees_of_freedom".to_string(), dof),
                    ("suggest_tuning_changes".to_string(), tuning),
                ]))
            }
            other => panic!("no call for {other}"),
        };
        check(&case, outcome, &places, rules);
        compared += 1;
    }
    assert_eq!(compared, 3);
}

#[test]
fn the_wrapper_calls_the_functions() {
    let tmp = TempDir::new("wrapper");
    let mut m = build("mpc");
    let mut direct = build("mpc");
    let mut agent = mcp::attach_model(&mut m, Some(tmp.path()));
    assert_eq!(agent.workspace_root.to_string_lossy(), resolved(tmp.path()));
    let files = agent.materialize();
    assert_eq!(mcp::dumps(files.get("files").unwrap(), None, false), r#"["measurements.dbs", "mpc.apm", "mpc.csv", "mpc.info"]"#);
    let strip = |value: Json| match value {
        Json::Object(items) => Json::Object(items.into_iter().filter(|(k, _)| k != "model_dir").collect()),
        other => other,
    };
    assert_eq!(strip(agent.get_options().unwrap()), strip(mcp::get_options(Source::model(&mut direct)).unwrap()));
    assert_eq!(
        strip(agent.suggest_tuning_changes("smooth tracking").unwrap()),
        strip(mcp::suggest_tuning_changes(Source::model(&mut direct), "smooth tracking").unwrap())
    );
    assert_eq!(agent.summarize_results().unwrap().get("available"), Some(&Json::Bool(false)));
    let diagnosis = agent.diagnose(Some("@error: Model Expression"), None).unwrap();
    assert_eq!(diagnosis.get("category").unwrap().as_str(), Some("apmonitor_error"));
    // a bundle without a run id gets one that starts with `model`
    let bundle = agent.bundle(None, None, Some("an error")).unwrap();
    let run_id = bundle.get("run_id").unwrap().as_str().unwrap();
    let parts: Vec<&str> = run_id.split('-').collect();
    assert_eq!(parts.len(), 3, "{run_id}");
    assert_eq!(parts[0], "model");
    assert!(parts[1].len() == 16 && parts[1].ends_with('Z') && parts[1].as_bytes()[8] == b'T', "{run_id}");
    assert!(parts[2].len() == 8 && parts[2].chars().all(|c| c.is_ascii_hexdigit()), "{run_id}");
    let bundle_dir = PathBuf::from(bundle.get("bundle_dir").unwrap().as_str().unwrap());
    assert_eq!(std::fs::read_to_string(bundle_dir.join("stderr.txt")).unwrap(), "an error");
    assert!(bundle_dir.join("models").join("0").join("mpc.apm").is_file());
    let runs = mcp::list_runs(tmp.path(), None).unwrap();
    let listed = &runs.get("runs").unwrap().as_array().unwrap()[0];
    assert_eq!(listed.get("run_id").unwrap().as_str(), Some(run_id));
    assert_eq!(listed.get("status").unwrap().as_str(), Some("bundled_model"));
    assert_eq!(listed.get("model_count"), Some(&Json::Number(1.0, true)));
    // the bundle is analysed like the model
    let from_bundle = mcp::get_degrees_of_freedom(Source::run(tmp.path(), run_id)).unwrap();
    let from_model = agent.get_degrees_of_freedom(None, None).unwrap();
    assert_eq!(from_bundle.get("counts"), from_model.get("counts"));
    assert_eq!(from_bundle.get("estimated_degrees_of_freedom"), from_model.get("estimated_degrees_of_freedom"));
}

#[test]
fn a_model_that_cannot_be_written_is_reported_in_the_notes() {
    let mut m = Gekko::new().with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.var(1.0);
    m.options.imode = 6; // a dynamic mode without time points
    let result = mcp::materialize_model(&mut m);
    assert_eq!(result.get("success"), Some(&Json::Bool(false)));
    let notes = result.get("notes").unwrap().as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].as_str().unwrap().contains("time"), "{notes:?}");
}

#[test]
fn create_model_makes_a_model() {
    let mut m = mcp::create_model(false, None, Some("Agent Model")).unwrap();
    m.remove_files_on_drop(true);
    assert_eq!(m.name(), "agentmodel");
    assert!(!m.is_remote());
    assert_eq!(m.server(), gekko::DEFAULT_SERVER);
    let mut remote = mcp::create_model(true, Some("http://127.0.0.1:9/"), None).unwrap();
    remote.remove_files_on_drop(true);
    assert!(remote.is_remote());
    assert_eq!(remote.server(), "http://127.0.0.1:9");
}

// ------------------------------------------------------ model programs

#[test]
fn sources_are_saved_as_python_saves_scripts() {
    let tmp = TempDir::new("save");
    let root = tmp.path().join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let mut places = Places::default();
    places.add(&root, "<ROOT>");
    let mut compared = 0;
    for case in cases() {
        let overwrite = arg_true(&case, "overwrite");
        match case.get("fn").unwrap().as_str().unwrap() {
            "save_model_script" => {
                let outcome = mcp::save_model_script(
                    &root,
                    arg_str(&case, "path").unwrap(),
                    arg_str(&case, "source").unwrap(),
                    overwrite,
                );
                check(&case, outcome, &places, Rules::default());
            }
            "scaffold_model_script" => {
                let outcome = mcp::scaffold_model_script(
                    &root,
                    arg_str(&case, "problem_type").unwrap(),
                    arg_str(&case, "model_name").unwrap_or("gekko_model"),
                    arg_str(&case, "path"),
                    overwrite,
                );
                // the source is Rust here: its text and its number of lines are not Python's
                check(&case, outcome, &places, Rules { skip: &["source", "line_count"], ..Rules::default() });
            }
            _ => continue,
        }
        compared += 1;
    }
    assert_eq!(compared, 13);
    let saved = std::fs::read_to_string(root.join("scripts").join("tank.py")).unwrap();
    assert!(saved.contains("Gekko::named(\"tank\")"), "{saved}");
}

const PROBLEM_TYPES: [&str; 4] = ["steady_state", "dynamic_optimization", "mhe", "mpc"];

fn template(problem_type: &str) -> String {
    let scaffold = mcp::scaffold_model_script(Path::new("."), problem_type, "gekko_model", None, false).unwrap();
    scaffold.get("source").unwrap().as_str().unwrap().to_string()
}

/// The programs in `examples/mcp_<type>.rs` are the templates, so building
/// the examples proves that the templates compile.
#[test]
fn the_examples_are_the_scaffold_templates() {
    for problem_type in PROBLEM_TYPES {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples").join(format!("mcp_{problem_type}.rs"));
        let source = template(problem_type);
        if std::env::var_os("GEKKO_WRITE_EXAMPLES").is_some() {
            std::fs::write(&path, &source).unwrap();
        }
        let example = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
        assert_eq!(example, source, "{}: run the tests once with GEKKO_WRITE_EXAMPLES=1", path.display());
    }
    // a name is written as a Rust string
    let odd = mcp::scaffold_model_script(Path::new("."), "MPC", "a \"b\" \\ c", None, false).unwrap();
    assert!(odd.get("source").unwrap().as_str().unwrap().contains(r#"Gekko::named("a \"b\" \\ c")"#));
    assert_eq!(mcp::PROBLEM_TYPES.len(), PROBLEM_TYPES.len());
}

/// An example of this crate that cargo built for this test run.
fn example_exe(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.parent()?.join("examples").join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

fn dbs_values(text: &str) -> Vec<(String, f64)> {
    text.lines()
        .map(|line| {
            let (name, value) = line.split_once(" = ").unwrap();
            (name.to_string(), value.parse::<f64>().unwrap())
        })
        .collect()
}

/// Run a built example and give its manifest. The folder of its model is
/// removed. Without `solve` the program is given an apm executable that
/// cannot run: the files of the model are written and the solve fails.
/// (APMonitor empties measurements.dbs after a solve.)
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
    for model in manifest.get("models").unwrap().as_array().unwrap() {
        let _ = std::fs::remove_dir_all(model.get("original_path").unwrap().as_str().unwrap());
    }
    Some(manifest)
}

/// The folder of the only model of a run in its bundle.
fn bundled_model(manifest: &Json) -> PathBuf {
    let models = manifest.get("models").unwrap().as_array().unwrap();
    assert_eq!(models.len(), 1, "{}", mcp::dumps(manifest, Some(1), false));
    assert_eq!(models[0].get("model_name").unwrap().as_str(), Some("gekko_model"));
    let bundle_dir = PathBuf::from(manifest.get("bundle_dir").unwrap().as_str().unwrap());
    bundle_dir.join(models[0].get("bundle_subdir").unwrap().as_str().unwrap())
}

/// Each template is run as a program. The files of its model are the
/// files that Python's template of the same name wrote, and with an apm
/// executable its solution is Python's.
#[test]
fn the_templates_write_and_solve_what_python_s_templates_do() {
    let tmp = TempDir::new("templates");
    for problem_type in PROBLEM_TYPES {
        let folder = format!("mcp_scaffold_{problem_type}");
        // the files, from a run whose solve fails
        let Some(manifest) = run_example(tmp.path(), &format!("mcp_{problem_type}"), false) else {
            continue;
        };
        let text = mcp::dumps(&manifest, Some(1), false);
        assert_eq!(manifest.get("status").unwrap().as_str(), Some("runtime_error"), "{text}");
        assert_eq!(manifest.get("exception").unwrap().get("type").unwrap().as_str(), Some("ExitStatus"), "{text}");
        let model_dir = bundled_model(&manifest);
        let written = |file: &str| std::fs::read_to_string(model_dir.join(file)).unwrap();
        for file in ["gekko_model.apm", "gekko_model.csv", "gekko_model.info"] {
            assert_eq!(written(file), fixture(&folder, file), "{problem_type}: {file}");
        }
        // Python's templates give whole numbers to real options (TAU = 2): the values are compared
        assert_eq!(
            dbs_values(&written("measurements.dbs")),
            dbs_values(&fixture(&folder, "measurements.dbs")),
            "{problem_type}: measurements.dbs"
        );
        if !apm_available() {
            continue;
        }
        // the solution
        let manifest = run_example(tmp.path(), &format!("mcp_{problem_type}"), true).unwrap();
        let text = mcp::dumps(&manifest, Some(1), false);
        assert_eq!(manifest.get("status").unwrap().as_str(), Some("success"), "{text}");
        assert_eq!(manifest.get("runner_exit_code"), Some(&Json::Number(0.0, true)));
        let model_dir = bundled_model(&manifest);
        assert_eq!(std::fs::read_to_string(model_dir.join("gekko_model.apm")).unwrap(), fixture(&folder, "gekko_model.apm"));
        // read back from the bundle, and from the folder that Python's template left
        let run_id = manifest.get("run_id").unwrap().as_str().unwrap();
        let summary = mcp::summarize_results(Source::run(tmp.path(), run_id)).unwrap();
        let python = mcp::summarize_results(Source::path(fixture_dir("."), folder.as_str())).unwrap();
        let rules = Rules { skip: &["SOLVETIME", "model_dir"], tolerance: 1e-5, ..Rules::default() };
        same(&summary, &python, problem_type, "", rules);
        // what the program printed
        let expected = Json::parse(&fixture(&folder, "expected.json")).unwrap();
        let bundle_dir = PathBuf::from(manifest.get("bundle_dir").unwrap().as_str().unwrap());
        let stdout = std::fs::read_to_string(bundle_dir.join("stdout.txt")).unwrap();
        for line in expected.get("printed").unwrap().as_array().unwrap() {
            let (name, value) = line.as_str().unwrap().split_once(" = ").unwrap();
            let printed = stdout
                .lines()
                .find_map(|l| l.strip_prefix(&format!("{name} = ")))
                .unwrap_or_else(|| panic!("{problem_type}: no line for {name} in\n{stdout}"));
            let numbers = |text: &str| -> Vec<f64> {
                text.trim_matches(['[', ']']).split(',').map(|v| v.trim().parse::<f64>().unwrap()).collect()
            };
            like(&numbers(printed), &numbers(value), &format!("{problem_type} {name}"));
        }
        // a run that succeeded has no category in Python's diagnosis
        let diagnosis = mcp::diagnose_model(Source::run(tmp.path(), run_id)).unwrap();
        assert_eq!(diagnosis.get("category").unwrap().as_str(), Some("missing_results"));
        assert!(diagnosis.get("degrees_of_freedom").unwrap().get("solver_reported_degrees_of_freedom").is_some());
    }
}

fn keys(value: &Json) -> Vec<String> {
    value.members().iter().map(|(k, _)| k.clone()).collect()
}

fn cargo() -> std::process::Command {
    std::process::Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

/// A cargo package without dependencies whose examples stand for model programs.
fn program_package(root: &Path) {
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("Cargo.toml", "[package]\nname = \"programs\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n");
    write("src/lib.rs", "");
    // writes the files of a model and names their folder, as a model program does
    write(
        "examples/ok.rs",
        r#"fn main() {
    let dir = std::env::temp_dir().join(format!("gekko_mcp_fake_model_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fake.apm"), "Model\nVariables\n\tx = 1\nEnd Variables\nEquations\n\tx=2\nEnd Equations\nEnd Model\n").unwrap();
    std::fs::write(dir.join("measurements.dbs"), "APM.IMODE = 3\n").unwrap();
    println!("arguments = {:?}", std::env::args().skip(1).collect::<Vec<_>>());
    println!("run_directory = {}", dir.display());
    println!("run_directory = {}", dir.display());
    println!(" Degrees of freedom       :              0");
    eprintln!("a warning");
}
"#,
    );
    write("examples/fail.rs", "fn main() {\n    println!(\"before\");\n    std::process::exit(3);\n}\n");
    write(
        "examples/slow.rs",
        "fn main() {\n    println!(\"waiting\");\n    std::thread::sleep(std::time::Duration::from_secs(60));\n}\n",
    );
}

/// Programs are run and bundled, and the manifest has the keys of the
/// manifest that Python's `run_python_script` wrote for the same outcome.
#[test]
fn programs_are_run_and_bundled_with_python_s_manifest() {
    let python = Json::parse(&fixture("mcp_expected", "manifests.json")).unwrap();
    let manifest_of = |name: &str| python.get(name).unwrap().get("manifest").unwrap().clone();
    if !cargo().arg("--version").output().is_ok_and(|output| output.status.success()) {
        eprintln!("not run: cargo is not available to build the programs");
        return;
    }
    let tmp = TempDir::new("programs");
    let root = tmp.path().join("package");
    program_package(&root);
    let built = cargo().args(["build", "--quiet", "--examples"]).current_dir(&root).output().unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut places = Places::default();
    places.add(&root, "<ROOT>");

    // an example run through cargo: success
    let ok = mcp::run_model_program(&root, &Program::cargo_example("ok").arg("--fast").arg("two words"), 300).unwrap();
    let text = mcp::dumps(&ok, Some(1), false);
    let expected = manifest_of("success");
    assert_eq!(keys(&ok), keys(&expected), "{text}");
    let model = &ok.get("models").unwrap().as_array().unwrap()[0];
    assert_eq!(keys(model), keys(&expected.get("models").unwrap().as_array().unwrap()[0]), "{text}");
    assert_eq!(ok.get("models").unwrap().as_array().unwrap().len(), 1, "a folder named twice is one model");
    assert_eq!(keys(model.get("materialization").unwrap()), ["notes", "success"]);
    let run_id = ok.get("run_id").unwrap().as_str().unwrap().to_string();
    assert!(run_id.starts_with("run-"));
    assert_eq!(ok.get("status").unwrap().as_str(), Some("success"));
    assert_eq!(ok.get("runner_exit_code"), Some(&Json::Number(0.0, true)));
    assert_eq!(
        ok.get("runner_stdout").unwrap().as_str().unwrap().replace(&run_id, "<RUN>"),
        expected.get("runner_stdout").unwrap().as_str().unwrap()
    );
    assert_eq!(ok.get("runner_stderr").unwrap().as_str(), Some(""));
    assert_eq!(places.text(ok.get("script_path").unwrap().as_str().unwrap()), "<ROOT>/examples/ok.rs");
    assert_eq!(places.text(ok.get("bundle_dir").unwrap().as_str().unwrap()), format!("<ROOT>/.mcp/runs/{run_id}"));
    assert_eq!(model.get("model_name").unwrap().as_str(), Some("fake"));
    assert_eq!(model.get("bundle_subdir").unwrap().as_str().unwrap().replace('\\', "/"), "models/0");
    assert_eq!(mcp::dumps(model.get("files").unwrap(), None, false), r#"["fake.apm", "measurements.dbs"]"#);
    let original = PathBuf::from(model.get("original_path").unwrap().as_str().unwrap());
    let _ = std::fs::remove_dir_all(original);
    // what is in the bundle
    let bundle = root.join(".mcp").join("runs").join(&run_id);
    let mut files = Vec::new();
    files_below(&bundle, "", &mut files);
    assert_eq!(
        files,
        ["metadata.json", "models/0/fake.apm", "models/0/measurements.dbs", "script.rs", "stderr.txt", "stdout.txt"]
    );
    let stdout = std::fs::read_to_string(bundle.join("stdout.txt")).unwrap();
    assert!(stdout.starts_with("arguments = [\"--fast\", \"two words\"]\nrun_directory = "), "{stdout}");
    assert_eq!(std::fs::read_to_string(bundle.join("stderr.txt")).unwrap(), "a warning\n");
    assert_eq!(
        std::fs::read_to_string(bundle.join("script.rs")).unwrap(),
        std::fs::read_to_string(root.join("examples").join("ok.rs")).unwrap()
    );
    // metadata.json is the manifest, with sorted keys
    let written = std::fs::read_to_string(bundle.join("metadata.json")).unwrap();
    assert_eq!(written, mcp::dumps(&ok, Some(2), true));
    // the bundle is found and analysed
    let listed = mcp::list_runs(&root, Some(1)).unwrap();
    assert_eq!(listed.get("runs").unwrap().as_array().unwrap()[0].get("run_id").unwrap().as_str(), Some(run_id.as_str()));
    let dof = mcp::get_degrees_of_freedom(Source::run(&root, run_id.as_str())).unwrap();
    assert_eq!(dof.get("solver_reported_degrees_of_freedom"), Some(&Json::Number(0.0, true)));
    assert_eq!(dof.get("estimated_degrees_of_freedom"), Some(&Json::Number(0.0, true)));

    // a program that ends with an exit code: runtime_error
    let examples = root.join("target").join("debug").join("examples");
    let exe = |name: &str| format!("target/debug/examples/{name}{}", std::env::consts::EXE_SUFFIX);
    assert!(examples.join(format!("fail{}", std::env::consts::EXE_SUFFIX)).is_file());
    let fail = mcp::run_model_program(&root, &Program::executable(exe("fail")), 60).unwrap();
    let text = mcp::dumps(&fail, Some(1), false);
    let expected = manifest_of("runtime_error");
    assert_eq!(keys(&fail), keys(&expected), "{text}");
    assert_eq!(keys(fail.get("exception").unwrap()), keys(expected.get("exception").unwrap()), "{text}");
    assert_eq!(fail.get("status"), expected.get("status"));
    assert_eq!(fail.get("runner_exit_code"), expected.get("runner_exit_code"));
    assert_eq!(fail.get("exception").unwrap().get("exit_code"), expected.get("exception").unwrap().get("exit_code"));
    assert_eq!(fail.get("models"), expected.get("models"));
    let fail_id = fail.get("run_id").unwrap().as_str().unwrap();
    assert_eq!(
        fail.get("runner_stdout").unwrap().as_str().unwrap().replace(fail_id, "<RUN>"),
        expected.get("runner_stdout").unwrap().as_str().unwrap()
    );
    let fail_bundle = PathBuf::from(fail.get("bundle_dir").unwrap().as_str().unwrap());
    assert_eq!(std::fs::read_to_string(fail_bundle.join("stdout.txt")).unwrap(), "before\n");
    assert!(!fail_bundle.join("script.rs").exists(), "an executable has no source to copy");

    // a program that takes too long: timeout, with Python's keys and values
    let started = std::time::Instant::now();
    let slow = mcp::run_model_program(&root, &Program::executable(exe("slow")), 1).unwrap();
    assert!(started.elapsed().as_secs() < 30, "the program was stopped");
    let expected = manifest_of("timeout");
    assert_eq!(keys(&slow), keys(&expected), "{}", mcp::dumps(&slow, Some(1), false));
    for key in ["status", "started_at", "completed_at", "models"] {
        assert_eq!(slow.get(key), expected.get(key), "{key}");
    }
    assert_eq!(slow.get("duration_seconds"), Some(&Json::Number(1.0, true)));
    assert_eq!(slow.get("runner_stdout").unwrap().as_str(), Some("waiting\n"));
    let slow_bundle = root.join(".mcp").join("runs").join(slow.get("run_id").unwrap().as_str().unwrap());
    assert_eq!(std::fs::read_to_string(slow_bundle.join("stdout.txt")).unwrap(), "waiting\n");
    assert_eq!(std::fs::read_to_string(slow_bundle.join("metadata.json")).unwrap(), mcp::dumps(&slow, Some(2), true));

    // a program that is not there, and a file that is no program
    let missing = mcp::run_model_program(&root, &Program::executable("target/not_there"), 5).unwrap_err();
    assert_eq!(places.text(&missing.to_string()), "<ROOT>/target/not_there");
    assert!(mcp::run_model_program(&root, &Program::cargo_example("not_there"), 5).is_err());
    let not_a_program = mcp::run_model_program(&root, &Program::executable("Cargo.toml"), 5).unwrap();
    assert_eq!(not_a_program.get("status").unwrap().as_str(), Some("runner_error"));
    assert_eq!(not_a_program.get("runner_exit_code"), Some(&Json::Number(1.0, true)));
    assert!(not_a_program.get("runner_stderr").unwrap().as_str().unwrap().contains("could not run"));

    // the command line of the runner
    let cli_dir = root.join("cli").join("bundle");
    let fail_exe = examples.join(format!("fail{}", std::env::consts::EXE_SUFFIX));
    let code = mcp::main(&[
        "--program",
        fail_exe.to_str().unwrap(),
        "--run-dir",
        cli_dir.to_str().unwrap(),
        "--run-id=cli-1",
    ]);
    assert_eq!(code, 1);
    let metadata = Json::parse(&std::fs::read_to_string(cli_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(metadata.get("run_id").unwrap().as_str(), Some("cli-1"));
    assert_eq!(metadata.get("status").unwrap().as_str(), Some("runtime_error"));
    // execute_script's keys, as Python writes them for a script that exits
    let mut expected_keys = keys(&manifest_of("runtime_error"));
    expected_keys.retain(|k| !k.starts_with("runner_") && k != "bundle_dir");
    assert_eq!(keys(&metadata), expected_keys);
    assert_eq!(mcp::main(&["--run-dir", "x"]), 2);
    assert_eq!(mcp::main(&["--program", "x", "--run-dir", "y", "--run-id"]), 2);
    assert_eq!(mcp::main(&["--unknown"]), 2);
    assert_eq!(mcp::main(&["--help"]), 0);

    // cargo check in place of Python's syntax check
    let valid = mcp::check_rust_source(&root, Some("ok")).unwrap();
    assert_eq!(keys(&valid), ["valid", "filename", "line_count"]);
    assert_eq!(valid.get("valid"), Some(&Json::Bool(true)));
    assert_eq!(places.text(valid.get("filename").unwrap().as_str().unwrap()), "<ROOT>/examples/ok.rs");
    assert_eq!(valid.get("line_count"), Some(&Json::Number(11.0, true)));
    std::fs::write(root.join("examples").join("broken.rs"), "fn main() {\n    let x = 1;\n    println!(\"{}\", x + y);\n}\n")
        .unwrap();
    let broken = mcp::check_rust_source(&root, Some("broken")).unwrap();
    let text = mcp::dumps(&broken, Some(1), false);
    assert_eq!(keys(&broken), ["valid", "filename", "error", "formatted", "output"], "{text}");
    assert_eq!(broken.get("valid"), Some(&Json::Bool(false)));
    let error = broken.get("error").unwrap();
    assert_eq!(keys(error), ["type", "message", "line", "column", "text", "file"]);
    assert_eq!(error.get("type").unwrap().as_str(), Some("error[E0425]"), "{text}");
    assert_eq!(error.get("line"), Some(&Json::Number(3.0, true)), "{text}");
    assert_eq!(error.get("column"), Some(&Json::Number(24.0, true)), "{text}");
    assert_eq!(error.get("text").unwrap().as_str(), Some("    println!(\"{}\", x + y);"), "{text}");
    assert!(error.get("message").unwrap().as_str().unwrap().contains("cannot find value `y`"), "{text}");
    assert!(broken.get("formatted").unwrap().as_str().unwrap().ends_with("(line 3, column 24)"), "{text}");
    assert!(mcp::check_rust_source(&root, Some("not_there")).is_err());
    std::fs::remove_file(root.join("examples").join("broken.rs")).unwrap();
    let package = mcp::check_rust_source(&root, None).unwrap();
    assert_eq!(package.get("valid"), Some(&Json::Bool(true)));
    assert_eq!(places.text(package.get("filename").unwrap().as_str().unwrap()), "<ROOT>/Cargo.toml");
}
