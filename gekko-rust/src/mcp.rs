//! Helpers for agents that build, run and analyse models (`gekko.gk_mcp` in Python).
//!
//! The functions return [`Json`] values with the keys, the key order and
//! the values of the dictionaries that Python returns, so that a tool
//! server can pass them on unchanged. [`dumps`] writes them as text the way
//! Python's `json.dumps` does.
//!
//! * **Artifacts**: [`parse_dbs_text`], [`parse_info_text`],
//!   [`extract_model_sections`], [`artifact_paths`],
//!   [`resolve_analysis_target`], [`list_runs`].
//! * **Models**: [`create_model`], [`materialize_model`], [`bundle_model`],
//!   [`get_options`], [`summarize_results`], [`get_degrees_of_freedom`],
//!   [`diagnose_model`], [`suggest_tuning_changes`], [`attach_model`].
//! * **Programs**: Python runs model scripts. Here a model is a Rust
//!   program: [`scaffold_model_script`] writes its source,
//!   [`check_rust_source`] runs `cargo check` on it and
//!   [`run_model_program`] runs it and bundles what it wrote.
//!
//! ```no_run
//! use gekko::mcp::{self, Source};
//! use gekko::prelude::*;
//!
//! let mut m = Gekko::new();
//! let x = m.var(Init::value(1).lb(0));
//! m.equation((x * 2).eq(4));
//! let dof = mcp::get_degrees_of_freedom(Source::model(&mut m))?;
//! println!("{}", mcp::dumps(&dof, Some(2), false));
//! # Ok::<(), GekkoError>(())
//! ```

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf, MAIN_SEPARATOR};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::error::{GekkoError, Result};
use crate::json::Json;
use crate::model::Gekko;
use crate::num::float_repr;

/// Folder of the bundled runs, below the workspace root.
pub const RUNS_DIRNAME: &str = ".mcp/runs";

/// Sections of a model file, in the order they are written.
pub const MODEL_SECTION_HEADERS: [&str; 8] =
    ["Constants", "Parameters", "Variables", "Intermediates", "Equations", "Connections", "Objects", "Compounds"];

/// Problem types of [`scaffold_model_script`].
pub const PROBLEM_TYPES: [&str; 4] = ["dynamic_optimization", "mhe", "mpc", "steady_state"];

// ---------------------------------------------------------------- JSON

fn jstr(text: impl Into<String>) -> Json {
    Json::String(text.into())
}

fn jint(value: i64) -> Json {
    Json::Number(value as f64, true)
}

fn jobj(items: Vec<(&str, Json)>) -> Json {
    Json::Object(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn jstrings<S: AsRef<str>>(items: &[S]) -> Json {
    Json::Array(items.iter().map(|s| jstr(s.as_ref())).collect())
}

fn jpath(path: &Path) -> Json {
    jstr(path_str(path))
}

/// `d[key] = value` of a Python dictionary: a key that is there keeps its place.
fn dict_set(items: &mut Vec<(String, Json)>, key: &str, value: Json) {
    match items.iter_mut().find(|(k, _)| k == key) {
        Some(item) => item.1 = value,
        None => items.push((key.to_string(), value)),
    }
}

fn dict_get<'a>(items: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// A document as Python holds it after `json.loads`: of two members with
/// the same key the last value is kept, at the place of the first.
fn py_dict(value: Json) -> Json {
    match value {
        Json::Object(items) => {
            let mut out: Vec<(String, Json)> = Vec::with_capacity(items.len());
            for (key, value) in items {
                dict_set(&mut out, &key, py_dict(value));
            }
            Json::Object(out)
        }
        Json::Array(items) => Json::Array(items.into_iter().map(py_dict).collect()),
        other => other,
    }
}

/// The value with the keys of every object sorted.
fn sorted_keys(value: Json) -> Json {
    match value {
        Json::Object(mut items) => {
            items.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Object(items.into_iter().map(|(k, v)| (k, sorted_keys(v))).collect())
        }
        Json::Array(items) => Json::Array(items.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

/// Python's truth value.
fn truthy(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(b) => *b,
        Json::Number(v, _) => *v != 0.0,
        Json::String(s) => !s.is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(items) => !items.is_empty(),
    }
}

/// The number of a value that Python compares as a number (`True == 1`).
fn py_number(value: &Json) -> Option<f64> {
    match value {
        Json::Number(v, _) => Some(*v),
        Json::Bool(b) => Some(*b as i64 as f64),
        _ => None,
    }
}

fn py_equals(value: Option<&Json>, number: f64) -> bool {
    value.and_then(py_number) == Some(number)
}

/// `isinstance(value, (int, float)) and value > limit`
fn number_above(value: Option<&Json>, limit: f64) -> bool {
    value.and_then(py_number).is_some_and(|v| v > limit)
}

fn write_json_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
}

fn write_json_number(value: f64, integer: bool, out: &mut String) {
    if value.is_nan() {
        out.push_str("NaN");
    } else if value.is_infinite() {
        out.push_str(if value > 0.0 { "Infinity" } else { "-Infinity" });
    } else if integer && value.fract() == 0.0 && value.abs() < 9.2e18 {
        out.push_str(&(value as i64).to_string());
    } else if integer && value.fract() == 0.0 {
        // a whole number past the 64-bit range, such as MAX_TIME 100000000000000000000
        out.push_str(&format!("{value:.0}"));
    } else {
        out.push_str(&float_repr(value));
    }
}

fn write_json(value: &Json, indent: Option<usize>, sort_keys: bool, level: usize, out: &mut String) {
    let line = |out: &mut String, level: usize| {
        if let Some(width) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(width * level));
        }
    };
    let comma = if indent.is_some() { "," } else { ", " };
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(v, integer) => write_json_number(*v, *integer, out),
        Json::String(s) => write_json_string(s, out),
        Json::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(comma);
                }
                line(out, level + 1);
                write_json(item, indent, sort_keys, level + 1, out);
            }
            line(out, level);
            out.push(']');
        }
        Json::Object(items) => {
            if items.is_empty() {
                out.push_str("{}");
                return;
            }
            let mut members: Vec<&(String, Json)> = items.iter().collect();
            if sort_keys {
                members.sort_by(|a, b| a.0.cmp(&b.0));
            }
            out.push('{');
            for (i, (key, item)) in members.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(comma);
                }
                line(out, level + 1);
                write_json_string(key, out);
                out.push_str(": ");
                write_json(item, indent, sort_keys, level + 1, out);
            }
            line(out, level);
            out.push('}');
        }
    }
}

/// The text of a JSON value as Python's `json.dumps(value, indent=indent,
/// sort_keys=sort_keys)` writes it: characters outside ASCII are escaped,
/// a real number is written with Python's `repr`, and values that are not
/// finite are written `NaN`, `Infinity` and `-Infinity`.
///
/// ```
/// use gekko::json::Json;
/// use gekko::mcp::dumps;
/// let value = Json::parse(r#"{"b": [1, 2.5], "a": "x"}"#).unwrap();
/// assert_eq!(dumps(&value, None, false), r#"{"b": [1, 2.5], "a": "x"}"#);
/// assert_eq!(dumps(&value, Some(2), true), "{\n  \"a\": \"x\",\n  \"b\": [\n    1,\n    2.5\n  ]\n}");
/// ```
pub fn dumps(value: &Json, indent: Option<usize>, sort_keys: bool) -> String {
    let mut out = String::new();
    write_json(value, indent, sort_keys, 0, &mut out);
    out
}

/// Write a JSON file as Python's `write_json` does: two spaces of indent,
/// keys sorted. The folder is created when it is missing.
pub fn write_json_file(path: &Path, payload: &Json) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, dumps(payload, Some(2), true))?;
    Ok(())
}

// ------------------------------------------------------- text as Python reads it

fn py_is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python's `str.strip()`.
fn py_strip(text: &str) -> &str {
    text.trim_matches(py_is_space)
}

/// Python's `str.splitlines()`.
fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let is_break = matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !is_break {
            continue;
        }
        lines.push(&text[start..i]);
        let mut end = i + c.len_utf8();
        if c == '\r' {
            if let Some(&(j, '\n')) = chars.peek() {
                chars.next();
                end = j + 1;
            }
        }
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Python's `float(text)` for text without spaces around it.
fn py_float(text: &str) -> Option<f64> {
    let mut cleaned = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c == '_' {
            // an underscore is allowed between two digits only
            let digit_before = i > 0 && chars[i - 1].is_ascii_digit();
            let digit_after = chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
            if !(digit_before && digit_after) {
                return None;
            }
        } else {
            cleaned.push(*c);
        }
    }
    let unsigned = cleaned.trim_start_matches(['+', '-']);
    let lower = unsigned.to_ascii_lowercase();
    let word = lower == "inf" || lower == "infinity" || lower == "nan";
    if !word && !unsigned.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if cleaned.len() - unsigned.len() > 1 {
        return None; // more than one sign
    }
    cleaned.parse::<f64>().ok()
}

/// A value of the options file: text in quotes, TRUE or FALSE, an
/// integer, a real number, or the text as it is.
fn parse_scalar(value: &str) -> Json {
    let stripped = py_strip(value);
    let quote = |c: Option<char>| matches!(c, Some('\'') | Some('"'));
    if stripped.chars().count() >= 2 && quote(stripped.chars().next()) && quote(stripped.chars().last()) {
        return jstr(&stripped[1..stripped.len() - 1]);
    }
    let upper = stripped.to_uppercase();
    if upper == "TRUE" {
        return Json::Bool(true);
    }
    if upper == "FALSE" {
        return Json::Bool(false);
    }
    let digits = stripped.strip_prefix(['+', '-']).unwrap_or(stripped);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return match stripped.parse::<i64>() {
            Ok(v) => jint(v),
            // Python has integers of any size
            Err(_) => Json::Number(stripped.parse::<f64>().unwrap_or(f64::NAN), true),
        };
    }
    match py_float(stripped) {
        Some(v) => Json::Number(v, false),
        None => jstr(stripped),
    }
}

/// Read the text of an options file (`measurements.dbs`).
///
/// Gives `{"global": {OPTION: value}, "local": {name: {OPTION: value}}}`:
/// the options of `APM` are the global ones, every other owner is a
/// parameter or variable.
///
/// ```
/// let dbs = gekko::mcp::parse_dbs_text("APM.IMODE = 6\nu.STATUS = 1\n");
/// assert_eq!(gekko::mcp::dumps(&dbs, None, false), r#"{"global": {"IMODE": 6}, "local": {"u": {"STATUS": 1}}}"#);
/// ```
pub fn parse_dbs_text(text: &str) -> Json {
    let mut global: Vec<(String, Json)> = Vec::new();
    let mut local: Vec<(String, Json)> = Vec::new();
    for raw_line in py_splitlines(text) {
        let line = py_strip(raw_line);
        if line.is_empty() || line.starts_with('!') || line.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('=') else {
            continue;
        };
        let lhs = py_strip(lhs);
        let value = parse_scalar(rhs);
        let Some((owner, option)) = lhs.split_once('.') else {
            continue;
        };
        let owner = py_strip(owner);
        let option = py_strip(option).to_uppercase();
        if owner.to_uppercase() == "APM" {
            dict_set(&mut global, &option, value);
        } else {
            if dict_get(&local, owner).is_none() {
                local.push((owner.to_string(), Json::Object(Vec::new())));
            }
            if let Some((_, Json::Object(options))) = local.iter_mut().find(|(k, _)| k == owner) {
                dict_set(options, &option, value);
            }
        }
    }
    jobj(vec![("global", Json::Object(global)), ("local", Json::Object(local))])
}

/// Read the text of the file that names the FV, MV, SV and CV (`.info`).
///
/// Gives `{"by_name": {name: type}, "by_type": {type: [names, sorted]}}`.
pub fn parse_info_text(text: &str) -> Json {
    let mut by_name: Vec<(String, Json)> = Vec::new();
    let mut by_type: Vec<(String, Vec<String>)> = Vec::new();
    for raw_line in py_splitlines(text) {
        let line = py_strip(raw_line);
        let Some((var_type, name)) = line.split_once(',') else {
            continue;
        };
        let (var_type, name) = (py_strip(var_type), py_strip(name));
        if var_type.is_empty() || name.is_empty() {
            continue;
        }
        dict_set(&mut by_name, name, jstr(var_type));
        match by_type.iter_mut().find(|(k, _)| k == var_type) {
            Some((_, names)) => names.push(name.to_string()),
            None => by_type.push((var_type.to_string(), vec![name.to_string()])),
        }
    }
    let by_type = by_type
        .into_iter()
        .map(|(kind, mut names)| {
            names.sort();
            (kind, jstrings(&names))
        })
        .collect();
    jobj(vec![("by_name", Json::Object(by_name)), ("by_type", Json::Object(by_type))])
}

/// The lines of each section of a model file (`.apm`), without comments
/// and empty lines. Every section of [`MODEL_SECTION_HEADERS`] is a key,
/// in that order (Python gives them in no fixed order).
pub fn extract_model_sections(text: &str) -> Json {
    let mut sections: Vec<Vec<String>> = vec![Vec::new(); MODEL_SECTION_HEADERS.len()];
    let mut current: Option<usize> = None;
    for raw_line in py_splitlines(text) {
        let line = py_strip(raw_line);
        if line.is_empty() || line.starts_with('!') {
            continue;
        }
        if line == "Model" || line == "End Model" {
            continue;
        }
        if let Some(index) = MODEL_SECTION_HEADERS.iter().position(|header| *header == line) {
            current = Some(index);
            continue;
        }
        if line.starts_with("End ") {
            current = None;
            continue;
        }
        if let Some(index) = current {
            sections[index].push(line.to_string());
        }
    }
    Json::Object(
        MODEL_SECTION_HEADERS.iter().zip(sections).map(|(header, lines)| (header.to_string(), jstrings(&lines))).collect(),
    )
}

fn section_len(sections: &Json, name: &str) -> i64 {
    sections.get(name).and_then(Json::as_array).map_or(0, |lines| lines.len() as i64)
}

// --------------------------------------------------------------- paths

/// The text of a path as Python's `str(Path)` gives it.
fn path_str(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('/', "\\")
    } else {
        text.into_owned()
    }
}

/// `\\?\C:\folder` as `C:\folder`, which is how Python shows a resolved path.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    if !cfg!(windows) {
        return path;
    }
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(rest);
        }
    }
    path
}

/// Python's `Path.resolve()`: absolute, without `.` and `..`, with links
/// followed for the part of the path that exists.
fn resolve_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut lexical = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other.as_os_str()),
        }
    }
    let mut existing = lexical.clone();
    let mut rest: Vec<OsString> = Vec::new();
    loop {
        if let Ok(found) = fs::canonicalize(&existing) {
            let mut out = strip_verbatim(found);
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            _ => return lexical,
        }
    }
}

/// Python's `Path.expanduser()` for `~` and `~/...`.
fn expand_user(text: &str) -> PathBuf {
    let home = || std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if text == "~" {
        if let Some(home) = home() {
            return home;
        }
    } else if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Some(home) = home() {
            return home.join(rest);
        }
    }
    PathBuf::from(text)
}

fn current_dir() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn not_found(path: &Path) -> GekkoError {
    GekkoError::Io(io::Error::new(io::ErrorKind::NotFound, path_str(path)))
}

fn value_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Model(text.into())
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The names in a folder, sorted. Empty when the folder is not there.
fn sorted_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(folder) {
        Ok(entries) => entries.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

/// Files of a folder whose name ends with `suffix`, in the order Python
/// sorts paths: without regard to case on Windows.
fn glob_suffix(folder: &Path, suffix: &str) -> Vec<PathBuf> {
    let fold = |name: &str| if cfg!(windows) { name.to_lowercase() } else { name.to_string() };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(folder) {
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if fold(&name).ends_with(suffix) {
                found.push((fold(&name), entry.path()));
            }
        }
    }
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// The folder of the bundled runs of a workspace, `<root>/.mcp/runs`. It
/// is created when it is missing.
pub fn runs_root(workspace_root: &Path) -> Result<PathBuf> {
    let root = resolve_path(workspace_root).join(".mcp").join("runs");
    fs::create_dir_all(&root)?;
    Ok(root)
}

/// A path of the workspace: relative paths start at the workspace root.
///
/// Unless `allow_outside_workspace` is set, a path that leaves the
/// workspace is an error. With `must_exist` a path that is not there is an
/// error that names it.
pub fn resolve_workspace_path(
    workspace_root: &Path,
    candidate: &str,
    must_exist: bool,
    allow_outside_workspace: bool,
) -> Result<PathBuf> {
    let root = resolve_path(workspace_root);
    let mut path = expand_user(candidate);
    if !path.is_absolute() {
        path = root.join(path);
    }
    let path = resolve_path(&path);
    if !allow_outside_workspace && !path.starts_with(&root) {
        return Err(value_error(format!("Path must stay inside the workspace root: {}", path_str(&root))));
    }
    if must_exist && !path.exists() {
        return Err(not_found(&path));
    }
    Ok(path)
}

fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    fs::copy(source, target)?;
    // the time of the last change is kept, as shutil.copy2 keeps it
    if let Ok(modified) = fs::metadata(source).and_then(|meta| meta.modified()) {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(target) {
            let _ = file.set_modified(modified);
        }
    }
    Ok(())
}

/// Copy everything in `source` into `destination`, folders included.
/// Nothing is copied when `source` is not there.
pub fn copy_directory_contents(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    if !source.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(source)? {
        let item = entry?.path();
        let target = destination.join(item.file_name().unwrap_or_default());
        if item.is_dir() {
            copy_directory_contents(&item, &target)?;
        } else {
            copy_file(&item, &target)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- time

/// Year, month, day, hour, minute and second of a time in UTC.
fn utc_fields(seconds: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let of_day = (seconds % 86_400) as u32;
    // days since 1970-01-01 to a date of the Gregorian calendar
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

fn unix_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The time now in UTC, to the second: `2026-01-31T12:00:00+00:00`.
pub fn utc_now_iso() -> String {
    let (y, mo, d, h, mi, s) = utc_fields(unix_seconds());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}+00:00")
}

/// A new name for a run: `<prefix>-<UTC time>-<8 random hex digits>`, such
/// as `run-20260131T120000Z-1a2b3c4d`. Python's default prefix is `run`.
pub fn new_run_id(prefix: &str) -> String {
    let (y, mo, d, h, mi, s) = utc_fields(unix_seconds());
    let random = RandomState::new().build_hasher().finish() as u32;
    format!("{prefix}-{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z-{random:08x}")
}

// ------------------------------------------------------------ artifacts

/// What an analysis reads: the folder of one model, and the bundle it is
/// part of when there is one.
#[derive(Clone, Debug)]
pub struct AnalysisTarget {
    /// The workspace root, resolved.
    pub workspace_root: PathBuf,
    /// The folder of the bundled run, or `None` for a plain model folder.
    pub bundle_dir: Option<PathBuf>,
    /// The folder with the files of the model.
    pub model_dir: PathBuf,
    /// `metadata.json` of the bundle, or `{}`.
    pub metadata: Json,
    /// The entry of this model in the metadata.
    pub model_metadata: Json,
}

/// The files of one model folder that the analysis functions read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactPaths {
    /// The model file: the first `*.apm`.
    pub model: Option<PathBuf>,
    /// The first `*.info`.
    pub info: Option<PathBuf>,
    /// `measurements.dbs`
    pub measurements: Option<PathBuf>,
    /// `options.json`
    pub options: Option<PathBuf>,
    /// `results.json`
    pub results: Option<PathBuf>,
}

impl ArtifactPaths {
    /// Kind and path of the files that are there, in Python's order.
    pub fn present(&self) -> Vec<(&'static str, &Path)> {
        [
            ("model", &self.model),
            ("info", &self.info),
            ("measurements", &self.measurements),
            ("options", &self.options),
            ("results", &self.results),
        ]
        .into_iter()
        .filter_map(|(kind, path)| path.as_deref().map(|p| (kind, p)))
        .collect()
    }
}

/// The files that describe a bundled run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleIoPaths {
    /// `metadata.json`
    pub metadata: PathBuf,
    /// `stdout.txt`
    pub stdout: PathBuf,
    /// `stderr.txt`
    pub stderr: PathBuf,
    /// The source of the program that was run: `script.rs` (`script.py` in Python).
    pub script: PathBuf,
}

/// One file of a model folder. `kind` is `model` (the first `*.apm`),
/// `info` (the first `*.info`), `measurements`, `options` or `results`.
pub fn find_artifact_file(model_dir: &Path, kind: &str) -> Option<PathBuf> {
    if !model_dir.exists() {
        return None;
    }
    let fixed = |name: &str| {
        let path = model_dir.join(name);
        path.exists().then_some(path)
    };
    match kind {
        "model" => glob_suffix(model_dir, ".apm").into_iter().next(),
        "info" => glob_suffix(model_dir, ".info").into_iter().next(),
        "measurements" => fixed("measurements.dbs"),
        "options" => fixed("options.json"),
        "results" => fixed("results.json"),
        _ => None,
    }
}

/// The files of a model folder.
pub fn artifact_paths(model_dir: &Path) -> ArtifactPaths {
    ArtifactPaths {
        model: find_artifact_file(model_dir, "model"),
        info: find_artifact_file(model_dir, "info"),
        measurements: find_artifact_file(model_dir, "measurements"),
        options: find_artifact_file(model_dir, "options"),
        results: find_artifact_file(model_dir, "results"),
    }
}

/// The files that describe a bundled run.
pub fn bundle_io_paths(bundle_dir: &Path) -> BundleIoPaths {
    BundleIoPaths {
        metadata: bundle_dir.join("metadata.json"),
        stdout: bundle_dir.join("stdout.txt"),
        stderr: bundle_dir.join("stderr.txt"),
        script: bundle_dir.join("script.rs"),
    }
}

/// The text of a file as Python reads it: bytes that are not UTF-8 are
/// replaced and every line ending is a line feed.
fn read_text_if_exists(path: Option<&Path>) -> Option<String> {
    let bytes = fs::read(path?).ok()?;
    Some(String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

fn load_json_if_exists(path: Option<&Path>) -> Result<Option<Json>> {
    match read_text_if_exists(path) {
        Some(text) => Ok(Some(py_dict(Json::parse(&text)?))),
        None => Ok(None),
    }
}

/// `load_json_if_exists(path) or {}`, which must be an object.
fn load_dict(path: Option<&Path>) -> Result<Json> {
    match load_json_if_exists(path)? {
        Some(value) if truthy(&value) => match value {
            Json::Object(_) => Ok(value),
            _ => Err(GekkoError::Parse(format!(
                "{}: expected a JSON object",
                path.map(path_str).unwrap_or_default()
            ))),
        },
        _ => Ok(Json::Object(Vec::new())),
    }
}

/// `metadata.get("models") or []`
fn metadata_models(metadata: &Json) -> &[Json] {
    metadata.get("models").and_then(Json::as_array).unwrap_or(&[])
}

fn resolve_bundle_model(bundle_dir: &Path, metadata: &Json, model_index: i64) -> Result<(PathBuf, Json)> {
    let models = metadata_models(metadata);
    if !models.is_empty() {
        if model_index < 0 || model_index >= models.len() as i64 {
            return Err(value_error(format!(
                "Model index {model_index} is out of range for run {}",
                file_name(bundle_dir)
            )));
        }
        let model_metadata = &models[model_index as usize];
        if let Some(subdir) = model_metadata.get("bundle_subdir").and_then(Json::as_str).filter(|s| !s.is_empty()) {
            return Ok((bundle_dir.join(subdir), model_metadata.clone()));
        }
    }
    let fallback = bundle_dir.join("models").join(model_index.to_string());
    if fallback.exists() {
        let subdir = format!("models{MAIN_SEPARATOR}{model_index}");
        return Ok((fallback, jobj(vec![("index", jint(model_index)), ("bundle_subdir", jstr(subdir))])));
    }
    Ok((bundle_dir.to_path_buf(), jobj(vec![("index", jint(model_index))])))
}

/// Find the model folder to analyse: a bundled run by its `run_id`, or a
/// `path` to a bundle, a model folder or a file in one. `model_index`
/// selects one model of a bundle with several.
///
/// # Errors
/// `Either run_id or path is required` when both are missing, the path of
/// the bundle when the run is not there, and
/// `Model index N is out of range for run ID`.
pub fn resolve_analysis_target(
    workspace_root: &Path,
    run_id: Option<&str>,
    path: Option<&str>,
    model_index: i64,
) -> Result<AnalysisTarget> {
    let run_id = run_id.filter(|s| !s.is_empty());
    let path = path.filter(|s| !s.is_empty());
    if let Some(run_id) = run_id {
        let bundle_dir = runs_root(workspace_root)?.join(run_id);
        if !bundle_dir.exists() {
            return Err(not_found(&bundle_dir));
        }
        let metadata = load_dict(Some(&bundle_dir.join("metadata.json")))?;
        let (model_dir, model_metadata) = resolve_bundle_model(&bundle_dir, &metadata, model_index)?;
        return Ok(AnalysisTarget {
            workspace_root: resolve_path(workspace_root),
            bundle_dir: Some(bundle_dir),
            model_dir,
            metadata,
            model_metadata,
        });
    }
    let Some(path) = path else {
        return Err(value_error("Either run_id or path is required"));
    };
    let mut resolved = expand_user(path);
    if !resolved.is_absolute() {
        resolved = resolve_path(workspace_root).join(resolved);
    }
    let mut resolved = resolve_path(&resolved);
    if resolved.is_file() {
        resolved.pop();
    }
    let metadata_path = resolved.join("metadata.json");
    if metadata_path.exists() || resolved.join("models").exists() {
        let metadata = load_dict(Some(&metadata_path))?;
        let (model_dir, model_metadata) = resolve_bundle_model(&resolved, &metadata, model_index)?;
        return Ok(AnalysisTarget {
            workspace_root: resolve_path(workspace_root),
            bundle_dir: Some(resolved),
            model_dir,
            metadata,
            model_metadata,
        });
    }
    Ok(AnalysisTarget {
        workspace_root: resolve_path(workspace_root),
        bundle_dir: None,
        model_dir: resolved,
        metadata: Json::Object(Vec::new()),
        model_metadata: jobj(vec![("index", jint(model_index))]),
    })
}

/// Every log of a target, in the order they are searched: the texts given
/// with a model, `stdout.txt` and `stderr.txt` of the bundle, then the
/// `*.lst`, `*.out`, `*.log` and `*.txt` files of the model folder.
pub fn iter_log_texts(target: &AnalysisTarget) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    if let Some(inline) = target.metadata.get("_inline_logs").and_then(Json::as_array) {
        texts.extend(inline.iter().filter_map(Json::as_str).filter(|t| !t.is_empty()).map(str::to_string));
    }
    if let Some(bundle_dir) = &target.bundle_dir {
        for name in ["stdout.txt", "stderr.txt"] {
            texts.extend(read_text_if_exists(Some(&bundle_dir.join(name))).filter(|t| !t.is_empty()));
        }
    }
    if target.model_dir.exists() {
        for suffix in [".lst", ".out", ".log", ".txt"] {
            for path in glob_suffix(&target.model_dir, suffix) {
                let name = file_name(&path);
                let in_bundle = target.bundle_dir.as_deref() == path.parent();
                if in_bundle && (name == "stdout.txt" || name == "stderr.txt") {
                    continue;
                }
                if path.is_file() {
                    texts.extend(read_text_if_exists(Some(&path)).filter(|t| !t.is_empty()));
                }
            }
        }
    }
    texts
}

/// One entry for each bundled run of the workspace, the newest first, at
/// most `limit` of them.
pub fn list_run_summaries(workspace_root: &Path, limit: Option<usize>) -> Result<Vec<Json>> {
    let root = runs_root(workspace_root)?;
    let mut bundle_dirs: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&root)? {
        let path = entry?.path();
        if path.is_dir() {
            let modified = fs::metadata(&path).and_then(|meta| meta.modified()).unwrap_or(UNIX_EPOCH);
            bundle_dirs.push((modified, path));
        }
    }
    bundle_dirs.sort_by(|a, b| b.0.cmp(&a.0));
    if let Some(limit) = limit {
        bundle_dirs.truncate(limit);
    }
    let mut summaries = Vec::new();
    for (_, bundle_dir) in bundle_dirs {
        let metadata = load_dict(Some(&bundle_dir.join("metadata.json")))?;
        let field = |key: &str| metadata.get(key).cloned().unwrap_or(Json::Null);
        let models = metadata_models(&metadata);
        summaries.push(jobj(vec![
            ("run_id", jstr(file_name(&bundle_dir))),
            ("status", field("status")),
            ("script_path", field("script_path")),
            ("duration_seconds", field("duration_seconds")),
            ("started_at", field("started_at")),
            ("bundle_dir", jpath(&bundle_dir)),
            ("model_count", jint(models.len() as i64)),
            ("models", Json::Array(models.to_vec())),
        ]));
    }
    Ok(summaries)
}

/// `{"runs": [...]}` with the entries of [`list_run_summaries`].
pub fn list_runs(workspace_root: &Path, limit: Option<usize>) -> Result<Json> {
    Ok(jobj(vec![("runs", Json::Array(list_run_summaries(workspace_root, limit)?))]))
}

// --------------------------------------------------------------- models

/// A new model (`create_model` in Python). Without a server the default
/// server of this crate is used; without a name the model is named as
/// `Gekko::new` names it.
pub fn create_model(remote: bool, server: Option<&str>, name: Option<&str>) -> Result<Gekko> {
    let mut builder = Gekko::builder().remote(remote);
    if let Some(server) = server {
        builder = builder.server(server);
    }
    if let Some(name) = name {
        builder = builder.name(name);
    }
    builder.build()
}

struct Materialized {
    success: bool,
    notes: Vec<String>,
    model_dir: PathBuf,
    model_name: String,
    files: Vec<String>,
}

fn materialize(model: &mut Gekko) -> Materialized {
    let mut notes = Vec::new();
    let mut success = true;
    if let Err(err) = model.write_files() {
        success = false;
        notes.push(err.to_string());
    }
    let model_dir = resolve_path(model.path());
    let files = sorted_names(&model_dir);
    Materialized { success, notes, model_dir, model_name: model.name().to_string(), files }
}

/// Write the input files of a model without solving it.
///
/// Gives `{"success", "notes", "model_dir", "model_name", "files"}`. An
/// error of the writers is not returned: it is in `notes` and `success`
/// is false.
pub fn materialize_model(model: &mut Gekko) -> Json {
    let m = materialize(model);
    jobj(vec![
        ("success", Json::Bool(m.success)),
        ("notes", jstrings(&m.notes)),
        ("model_dir", jpath(&m.model_dir)),
        ("model_name", jstr(m.model_name)),
        ("files", jstrings(&m.files)),
    ])
}

fn target_from_model(
    model: &mut Gekko,
    workspace_root: &Path,
    stdout_text: Option<&str>,
    stderr_text: Option<&str>,
) -> AnalysisTarget {
    let m = materialize(model);
    let inline: Vec<&str> = [stdout_text, stderr_text].into_iter().flatten().filter(|t| !t.is_empty()).collect();
    let metadata = jobj(vec![
        ("source", jstr("model_instance")),
        ("model_name", jstr(m.model_name.clone())),
        ("_inline_logs", jstrings(&inline)),
    ]);
    let model_metadata =
        jobj(vec![("index", jint(0)), ("model_name", jstr(m.model_name)), ("files", jstrings(&m.files))]);
    AnalysisTarget {
        workspace_root: resolve_path(workspace_root),
        bundle_dir: None,
        model_dir: m.model_dir,
        metadata,
        model_metadata,
    }
}

/// Write the files of a model and copy its folder into a new bundle
/// `<workspace>/.mcp/runs/<run_id>/models/0`, with `metadata.json`,
/// `stdout.txt` and `stderr.txt` beside it.
///
/// Without a workspace root the current folder is used, and without a
/// `run_id` a new one that starts with `model`. Gives the metadata that
/// was written, and `bundle_dir`.
pub fn bundle_model(
    model: &mut Gekko,
    workspace_root: Option<&Path>,
    run_id: Option<&str>,
    stdout_text: Option<&str>,
    stderr_text: Option<&str>,
) -> Result<Json> {
    let root = resolve_path(&workspace_root.map(Path::to_path_buf).unwrap_or_else(current_dir));
    let m = materialize(model);
    let run_id = match run_id.filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => new_run_id("model"),
    };
    let bundle_dir = runs_root(&root)?.join(&run_id);
    fs::create_dir_all(&bundle_dir)?;
    let io_paths = bundle_io_paths(&bundle_dir);
    fs::write(&io_paths.stdout, stdout_text.unwrap_or(""))?;
    fs::write(&io_paths.stderr, stderr_text.unwrap_or(""))?;
    let model_destination = bundle_dir.join("models").join("0");
    fs::create_dir_all(&model_destination)?;
    if m.model_dir.exists() {
        copy_directory_contents(&m.model_dir, &model_destination)?;
    }
    let files = sorted_names(&model_destination);
    let mut metadata = vec![
        ("run_id", jstr(run_id)),
        ("status", jstr("bundled_model")),
        ("created_at", jstr(utc_now_iso())),
        ("model_name", jstr(m.model_name.clone())),
        (
            "models",
            Json::Array(vec![jobj(vec![
                ("index", jint(0)),
                ("model_name", jstr(m.model_name)),
                ("original_path", jpath(&m.model_dir)),
                ("bundle_subdir", jstr("models/0")),
                (
                    "materialization",
                    jobj(vec![("success", Json::Bool(m.success)), ("notes", jstrings(&m.notes))]),
                ),
                ("files", jstrings(&files)),
            ])]),
        ),
    ];
    write_json_file(&io_paths.metadata, &jobj(metadata.clone()))?;
    metadata.push(("bundle_dir", jpath(&bundle_dir)));
    Ok(jobj(metadata))
}

/// What an analysis function looks at: a model, a bundled run of a
/// workspace, or a path.
///
/// These are the arguments `model`, `workspace_root`, `run_id`, `path`,
/// `model_index`, `stdout_text` and `stderr_text` of the Python functions.
///
/// ```no_run
/// use gekko::mcp::{self, Source};
/// # use gekko::prelude::*;
/// # let mut m = Gekko::new();
/// let options = mcp::get_options(Source::model(&mut m))?;
/// let results = mcp::summarize_results(Source::run("workspace", "run-20260131T120000Z-1a2b3c4d"))?;
/// let advice = mcp::diagnose_model(Source::path("workspace", "runs/failed").model_index(1))?;
/// # Ok::<(), GekkoError>(())
/// ```
#[derive(Debug)]
pub struct Source<'a> {
    model: Option<&'a mut Gekko>,
    workspace_root: Option<PathBuf>,
    run_id: Option<String>,
    path: Option<String>,
    model_index: i64,
    stdout_text: Option<String>,
    stderr_text: Option<String>,
}

impl<'a> Source<'a> {
    fn empty() -> Source<'a> {
        Source {
            model: None,
            workspace_root: None,
            run_id: None,
            path: None,
            model_index: 0,
            stdout_text: None,
            stderr_text: None,
        }
    }

    /// A model. Its input files are written before they are read.
    pub fn model(model: &'a mut Gekko) -> Source<'a> {
        Source { model: Some(model), ..Source::empty() }
    }

    /// A bundled run of a workspace.
    pub fn run(workspace_root: impl Into<PathBuf>, run_id: impl Into<String>) -> Source<'static> {
        Source { workspace_root: Some(workspace_root.into()), run_id: Some(run_id.into()), ..Source::empty() }
    }

    /// A bundle, a model folder or a file in one. A relative path starts
    /// at the workspace root.
    pub fn path(workspace_root: impl Into<PathBuf>, path: impl Into<String>) -> Source<'static> {
        Source { workspace_root: Some(workspace_root.into()), path: Some(path.into()), ..Source::empty() }
    }

    /// The workspace root. The current folder unless set.
    pub fn workspace_root(mut self, workspace_root: impl Into<PathBuf>) -> Source<'a> {
        self.workspace_root = Some(workspace_root.into());
        self
    }

    /// Which model of a bundle with several, from 0.
    pub fn model_index(mut self, model_index: i64) -> Source<'a> {
        self.model_index = model_index;
        self
    }

    /// Output of a solve of the model, searched like a log file. Used with
    /// a model only.
    pub fn stdout_text(mut self, text: impl Into<String>) -> Source<'a> {
        self.stdout_text = Some(text.into());
        self
    }

    /// Error output of a solve of the model, searched like a log file.
    /// Used with a model only.
    pub fn stderr_text(mut self, text: impl Into<String>) -> Source<'a> {
        self.stderr_text = Some(text.into());
        self
    }

    /// The folder and metadata this source stands for. For a model its
    /// input files are written first.
    pub fn resolve(self) -> Result<AnalysisTarget> {
        let root = resolve_path(&self.workspace_root.unwrap_or_else(current_dir));
        match self.model {
            Some(model) => {
                Ok(target_from_model(model, &root, self.stdout_text.as_deref(), self.stderr_text.as_deref()))
            }
            None => resolve_analysis_target(&root, self.run_id.as_deref(), self.path.as_deref(), self.model_index),
        }
    }
}

/// The options of a model: `measurements.dbs` grouped with the types of
/// the `.info` file, and `options.json` as APMonitor wrote it.
///
/// Gives `{"model_dir", "global", "variables": {type: {name: {OPTION:
/// value}}}, "variable_types": {type: [names]}, "options_json"}`. A name
/// that the `.info` file does not list is grouped under `UNKNOWN`.
pub fn get_options(source: Source<'_>) -> Result<Json> {
    options_of(&source.resolve()?)
}

fn options_of(target: &AnalysisTarget) -> Result<Json> {
    let paths = artifact_paths(&target.model_dir);
    let dbs = parse_dbs_text(&read_text_if_exists(paths.measurements.as_deref()).unwrap_or_default());
    let info = parse_info_text(&read_text_if_exists(paths.info.as_deref()).unwrap_or_default());
    let options_json = load_dict(paths.options.as_deref())?;
    let mut local: Vec<&(String, Json)> = dbs.get("local").map(Json::members).unwrap_or(&[]).iter().collect();
    local.sort_by(|a, b| a.0.cmp(&b.0));
    let mut grouped: Vec<(String, Vec<(String, Json)>)> = Vec::new();
    for (name, options) in local {
        let var_type = info.get("by_name").and_then(|names| names.get(name)).and_then(Json::as_str).unwrap_or("UNKNOWN");
        match grouped.iter_mut().find(|(k, _)| k == var_type) {
            Some((_, group)) => dict_set(group, name, options.clone()),
            None => grouped.push((var_type.to_string(), vec![(name.clone(), options.clone())])),
        }
    }
    Ok(jobj(vec![
        ("model_dir", jpath(&target.model_dir)),
        ("global", dbs.get("global").cloned().unwrap_or(Json::Object(Vec::new()))),
        ("variables", Json::Object(grouped.into_iter().map(|(k, v)| (k, Json::Object(v))).collect())),
        ("variable_types", info.get("by_type").cloned().unwrap_or(Json::Object(Vec::new()))),
        ("options_json", options_json),
    ]))
}

/// A short view of a solution: the solver's summary from `options.json`,
/// and for each entry of `results.json` its length, first and last value.
///
/// Gives `{"available": true, "model_dir", "solver_summary", "scalars",
/// "series_preview"}`, or `{"available": false, "message", "model_dir"}`
/// when there is no `results.json`.
pub fn summarize_results(source: Source<'_>) -> Result<Json> {
    let target = source.resolve()?;
    let paths = artifact_paths(&target.model_dir);
    let results = load_json_if_exists(paths.results.as_deref())?;
    let options = load_json_if_exists(paths.options.as_deref())?.unwrap_or(Json::Null);
    let Some(results) = results else {
        return Ok(jobj(vec![
            ("available", Json::Bool(false)),
            ("message", jstr("results.json was not found for this run")),
            ("model_dir", jpath(&target.model_dir)),
        ]));
    };
    let Json::Object(entries) = &results else {
        return Err(GekkoError::Parse(format!(
            "{}: expected a JSON object",
            paths.results.as_deref().map(path_str).unwrap_or_default()
        )));
    };
    let mut scalars: Vec<(String, Json)> = Vec::new();
    let mut series_preview: Vec<(String, Json)> = Vec::new();
    for (key, value) in entries {
        match value {
            Json::Array(items) => series_preview.push((
                key.clone(),
                jobj(vec![
                    ("length", jint(items.len() as i64)),
                    ("first", items.first().cloned().unwrap_or(Json::Null)),
                    ("last", items.last().cloned().unwrap_or(Json::Null)),
                ]),
            )),
            other => scalars.push((key.clone(), other.clone())),
        }
    }
    let mut solver_summary: Vec<(String, Json)> = Vec::new();
    if let Some(apm @ Json::Object(_)) = options.get("APM") {
        for key in ["APPINFO", "APPSTATUS", "ITERATIONS", "IMODE", "OBJFCNVAL", "SOLVER", "SOLVESTATUS", "SOLVETIME"] {
            if let Some(value) = apm.get(key) {
                solver_summary.push((key.to_string(), value.clone()));
            }
        }
    }
    Ok(jobj(vec![
        ("available", Json::Bool(true)),
        ("model_dir", jpath(&target.model_dir)),
        ("solver_summary", Json::Object(solver_summary)),
        ("scalars", Json::Object(scalars)),
        ("series_preview", Json::Object(series_preview)),
    ]))
}

/// The number after `degrees of freedom` in a log, as the pattern
/// `degrees of freedom[^-\d]*(-?\d+)` finds it without regard to case.
fn reported_degrees_of_freedom(text: &str) -> Option<i64> {
    const PHRASE: &str = "degrees of freedom";
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(PHRASE) {
        let start = from + found;
        let rest = &text[start + PHRASE.len()..];
        let number = rest.trim_start_matches(|c: char| c != '-' && !c.is_ascii_digit());
        let digits = number.strip_prefix('-').unwrap_or(number);
        let count = digits.bytes().take_while(u8::is_ascii_digit).count();
        if count > 0 {
            let end = number.len() - digits.len() + count;
            return Some(number[..end].parse::<i64>().unwrap_or(if number.starts_with('-') { i64::MIN } else { i64::MAX }));
        }
        from = start + 1;
    }
    None
}

/// The degrees of freedom of a model: variables plus the FV and MV with
/// STATUS 1, minus the lines of the Equations section, and the number the
/// solver reported when a log holds one.
///
/// Gives `{"model_dir", "counts", "active_decision_variables",
/// "estimated_degrees_of_freedom", "estimate_note"}` and, when found in a
/// log, `"solver_reported_degrees_of_freedom"`.
///
/// The estimate is Python's: every line of the Equations section counts,
/// so each objective lowers it by one. Prefer the solver's number.
pub fn get_degrees_of_freedom(source: Source<'_>) -> Result<Json> {
    Ok(degrees_of_freedom_of(&source.resolve()?))
}

fn degrees_of_freedom_of(target: &AnalysisTarget) -> Json {
    let exact = iter_log_texts(target).iter().find_map(|text| reported_degrees_of_freedom(text));
    let paths = artifact_paths(&target.model_dir);
    let sections = extract_model_sections(&read_text_if_exists(paths.model.as_deref()).unwrap_or_default());
    let dbs = parse_dbs_text(&read_text_if_exists(paths.measurements.as_deref()).unwrap_or_default());
    let info = parse_info_text(&read_text_if_exists(paths.info.as_deref()).unwrap_or_default());
    let mut active_fv = 0;
    let mut active_mv = 0;
    for (name, options) in dbs.get("local").map(Json::members).unwrap_or(&[]) {
        let var_type = info.get("by_name").and_then(|names| names.get(name)).and_then(Json::as_str);
        let on = py_equals(options.get("STATUS"), 1.0);
        if var_type == Some("FV") && on {
            active_fv += 1;
        }
        if var_type == Some("MV") && on {
            active_mv += 1;
        }
    }
    let variable_count = section_len(&sections, "Variables");
    let equation_count = section_len(&sections, "Equations");
    let estimated = variable_count + active_fv + active_mv - equation_count;
    let mut response = vec![
        ("model_dir", jpath(&target.model_dir)),
        (
            "counts",
            jobj(vec![
                ("parameters", jint(section_len(&sections, "Parameters"))),
                ("variables", jint(variable_count)),
                ("intermediates", jint(section_len(&sections, "Intermediates"))),
                ("equations", jint(equation_count)),
                ("objects", jint(section_len(&sections, "Objects"))),
                ("connections", jint(section_len(&sections, "Connections"))),
            ]),
        ),
        (
            "active_decision_variables",
            jobj(vec![("fv_status_on", jint(active_fv)), ("mv_status_on", jint(active_mv))]),
        ),
        ("estimated_degrees_of_freedom", jint(estimated)),
        (
            "estimate_note",
            jstr(
                "Estimated from the compiled .apm model plus FV/MV STATUS flags in measurements.dbs. \
                 Use the solver-reported DOF when it is available.",
            ),
        ),
    ];
    if let Some(exact) = exact {
        response.push(("solver_reported_degrees_of_freedom", jint(exact)));
    }
    jobj(response)
}

/// The lines around the first line that holds `needle`, or the first
/// lines of the text when none does.
fn extract_relevant_snippet(text: &str, needle: &str, window: usize) -> String {
    let lines = py_splitlines(text);
    let needle = needle.to_lowercase();
    for (index, line) in lines.iter().enumerate() {
        if line.to_lowercase().contains(&needle) {
            let start = index.saturating_sub(window);
            let end = lines.len().min(index + window + 1);
            return lines[start..end].join("\n");
        }
    }
    lines[..lines.len().min(window * 2)].join("\n")
}

/// Look for the reason a run failed in its logs and its degrees of
/// freedom.
///
/// Gives `{"category", "model_dir", "findings", "suggestions",
/// "degrees_of_freedom", "snippet", "supporting_files"}`. The categories
/// are `python_syntax_error`, `apmonitor_error`, `infeasible_model`,
/// `convergence_or_timeout`, `overspecified_model` and `missing_results`.
///
/// As in Python there is no category for a run that succeeded: it is
/// reported as `missing_results`, also when `results.json` is there.
pub fn diagnose_model(source: Source<'_>) -> Result<Json> {
    let target = source.resolve()?;
    let combined = iter_log_texts(&target).join("\n");
    let lower = combined.to_lowercase();
    let dof = degrees_of_freedom_of(&target);
    let category;
    let mut snippet = String::new();
    let finding;
    let suggestions: [&str; 2];
    if lower.contains("syntaxerror") || lower.contains("indentationerror") {
        category = "python_syntax_error";
        snippet = extract_relevant_snippet(&combined, "error", 6);
        finding = "Python failed before GEKKO could solve the model.";
        suggestions = [
            "Fix the reported file and line first, then rerun the script.",
            "Use `check_python_syntax` before execution to catch parser errors early.",
        ];
    } else if lower.contains("@error") {
        category = "apmonitor_error";
        snippet = extract_relevant_snippet(&combined, "@error", 6);
        finding = "APMonitor reported an @error block while processing the model.";
        suggestions = [
            "Inspect the compiled model file to see how Python expressions were translated.",
            "Check array indexing, intermediate definitions, and equation syntax near the error block.",
        ];
    } else if lower.contains("infeasible") || lower.contains("no feasible solution") {
        category = "infeasible_model";
        snippet = extract_relevant_snippet(&combined, "infeasible", 6);
        finding = "The solver reported that the model is infeasible.";
        suggestions = [
            "Relax bounds or conflicting equations and provide better initial guesses.",
            "Inspect the compiled model and local tuning options for contradictory constraints.",
        ];
    } else if lower.contains("time limit exceeded") || lower.contains("maximum iterations") {
        category = "convergence_or_timeout";
        snippet = extract_relevant_snippet(&combined, "time limit", 6);
        finding = "The solve ended before convergence.";
        suggestions = [
            "Reduce horizon complexity or collocation density, then rerun.",
            "Improve scaling and initial guesses before increasing iteration limits.",
        ];
    } else if dof
        .get("solver_reported_degrees_of_freedom")
        .or_else(|| dof.get("estimated_degrees_of_freedom"))
        .and_then(Json::as_f64)
        .is_some_and(|n| n < 0.0)
    {
        category = "overspecified_model";
        finding = "The model appears to be overspecified with negative degrees of freedom.";
        suggestions = [
            "Remove duplicate equations or disable extra FV/MV STATUS flags.",
            "Check whether variables were fixed twice through equations and bounds.",
        ];
    } else {
        category = "missing_results";
        finding = "No definitive solve failure pattern was found, but the expected result artifacts are missing.";
        suggestions = [
            "Run with `disp=True` so the solver log is captured in stdout.",
            "Inspect the available stdout, stderr, and compiled model files together.",
        ];
    }
    let paths = artifact_paths(&target.model_dir);
    let mut support: Vec<(&str, Json)> = paths.present().into_iter().map(|(kind, path)| (kind, jpath(path))).collect();
    if let Some(bundle_dir) = &target.bundle_dir {
        for (kind, name) in [("stdout", "stdout.txt"), ("stderr", "stderr.txt")] {
            let path = bundle_dir.join(name);
            if path.exists() {
                support.push((kind, jpath(&path)));
            }
        }
    }
    Ok(jobj(vec![
        ("category", jstr(category)),
        ("model_dir", jpath(&target.model_dir)),
        ("findings", jstrings(&[finding])),
        ("suggestions", jstrings(&suggestions)),
        ("degrees_of_freedom", dof),
        ("snippet", jstr(snippet)),
        ("supporting_files", jobj(support)),
    ]))
}

fn suggestion(parameter: String, current: Json, direction: &str, reason: &str) -> Json {
    jobj(vec![
        ("parameter", jstr(parameter)),
        ("current", current),
        ("direction", jstr(direction)),
        ("reason", jstr(reason)),
    ])
}

/// `value in (None, 0, 0.0)`
fn none_or_zero(value: Option<&Json>) -> bool {
    matches!(value, None | Some(Json::Null)) || py_equals(value, 0.0)
}

/// Rule-based tuning advice for a goal, from the options in
/// `measurements.dbs`. Python's default goal is `improve performance`.
///
/// The goal is searched for words: `faster`, `speed`, `performance` or
/// `converge` (NODES, SCALING); `smooth`, `oscillation` or `aggressive`
/// (DCOST and DMAX of each MV); `track`, `response` or `sluggish` (TAU and
/// TR_INIT of each CV); `estimate`, `mhe` or `measurement` (FSTATUS and
/// WMEAS of each CV and FV).
///
/// Gives `{"goal", "model_dir", "global_options", "suggestions":
/// [{"parameter", "current", "direction", "reason"}], "note"}`.
pub fn suggest_tuning_changes(source: Source<'_>, goal: &str) -> Result<Json> {
    let options = options_of(&source.resolve()?)?;
    let empty = Json::Object(Vec::new());
    let global = options.get("global").unwrap_or(&empty);
    let groups = options.get("variables").unwrap_or(&empty);
    let group = |name: &str| groups.get(name).map(Json::members).unwrap_or(&[]);
    let normalized = goal.to_lowercase();
    let wants = |tokens: &[&str]| tokens.iter().any(|token| normalized.contains(token));
    let current = |value: Option<&Json>| value.cloned().unwrap_or(Json::Null);
    let mut suggestions: Vec<Json> = Vec::new();

    if wants(&["faster", "speed", "performance", "converge"]) {
        let nodes = global.get("NODES");
        if matches!(nodes, Some(Json::Number(..))) && number_above(nodes, 2.0) {
            suggestions.push(suggestion(
                "NODES".to_string(),
                current(nodes),
                "decrease",
                "Lower collocation density reduces solve size and often improves iteration time.",
            ));
        }
        if py_equals(global.get("SCALING"), 0.0) {
            suggestions.push(suggestion(
                "SCALING".to_string(),
                jint(0),
                "set to 1",
                "Automatic scaling usually improves solver robustness on poorly scaled models.",
            ));
        }
    }

    if wants(&["smooth", "oscillation", "aggressive"]) {
        for (name, settings) in group("MV") {
            let dcost = settings.get("DCOST");
            if none_or_zero(dcost) {
                suggestions.push(suggestion(
                    format!("{name}.DCOST"),
                    current(dcost),
                    "increase",
                    "Adding MV movement penalty typically reduces aggressive control moves.",
                ));
            }
            let dmax = settings.get("DMAX");
            if matches!(dmax, None | Some(Json::Null)) || py_equals(dmax, 1.0e20) {
                suggestions.push(suggestion(
                    format!("{name}.DMAX"),
                    current(dmax),
                    "set a finite bound",
                    "A finite DMAX limits one-step MV movement and smooths actuator behavior.",
                ));
            }
        }
    }

    if wants(&["track", "tracking", "response", "sluggish"]) {
        for (name, settings) in group("CV") {
            let tau = settings.get("TAU");
            if number_above(tau, 1.0) {
                suggestions.push(suggestion(
                    format!("{name}.TAU"),
                    current(tau),
                    "decrease",
                    "Smaller TAU makes the desired CV trajectory more responsive.",
                ));
            }
            if py_equals(settings.get("TR_INIT"), 0.0) {
                suggestions.push(suggestion(
                    format!("{name}.TR_INIT"),
                    jint(0),
                    "consider enabling",
                    "Trajectory initialization can improve CV tracking on setpoint changes.",
                ));
            }
        }
    }

    if wants(&["estimate", "mhe", "measurement"]) {
        for group_name in ["CV", "FV"] {
            for (name, settings) in group(group_name) {
                if py_equals(settings.get("FSTATUS"), 0.0) {
                    suggestions.push(suggestion(
                        format!("{name}.FSTATUS"),
                        jint(0),
                        "increase toward 1",
                        "Measurements are ignored when FSTATUS is 0.",
                    ));
                }
                let wmeas = settings.get("WMEAS");
                if none_or_zero(wmeas) {
                    suggestions.push(suggestion(
                        format!("{name}.WMEAS"),
                        current(wmeas),
                        "increase",
                        "Higher WMEAS emphasizes measurement tracking in estimation mode.",
                    ));
                }
            }
        }
    }

    Ok(jobj(vec![
        ("goal", jstr(goal)),
        ("model_dir", options.get("model_dir").cloned().unwrap_or(Json::Null)),
        ("global_options", global.clone()),
        ("suggestions", Json::Array(suggestions)),
        (
            "note",
            jstr(
                "These are rule-based tuning suggestions derived from measurements.dbs and the GEKKO tuning \
                 parameter reference. They should be validated with another run.",
            ),
        ),
    ]))
}

/// A model with the workspace its bundles go to (`ModelMCP` in Python).
/// Made by [`attach_model`].
///
/// ```no_run
/// use gekko::mcp;
/// use gekko::prelude::*;
///
/// let mut m = Gekko::new();
/// let x = m.var(1);
/// m.equation(x.eq(2));
/// let mut agent = mcp::attach_model(&mut m, None);
/// let files = agent.materialize();
/// agent.model.solve(Disp::Off)?;
/// let log = agent.model.output().to_string();
/// let bundle = agent.bundle(None, Some(&log), None)?;
/// # let _ = (files, bundle);
/// # Ok::<(), GekkoError>(())
/// ```
#[derive(Debug)]
pub struct ModelMcp<'a> {
    /// The model.
    pub model: &'a mut Gekko,
    /// The workspace root, resolved.
    pub workspace_root: PathBuf,
}

/// Python's name of [`ModelMcp`].
pub type ModelMCP<'a> = ModelMcp<'a>;

impl<'a> ModelMcp<'a> {
    /// A model with a workspace root: the current folder unless given.
    pub fn new(model: &'a mut Gekko, workspace_root: Option<&Path>) -> ModelMcp<'a> {
        let root = workspace_root.map(Path::to_path_buf).unwrap_or_else(current_dir);
        ModelMcp { model, workspace_root: resolve_path(&root) }
    }

    fn source(&mut self, stdout_text: Option<&str>, stderr_text: Option<&str>) -> Source<'_> {
        let mut source = Source::model(self.model).workspace_root(self.workspace_root.clone());
        if let Some(text) = stdout_text {
            source = source.stdout_text(text);
        }
        if let Some(text) = stderr_text {
            source = source.stderr_text(text);
        }
        source
    }

    /// [`materialize_model`] of the model.
    pub fn materialize(&mut self) -> Json {
        materialize_model(self.model)
    }

    /// [`bundle_model`] of the model in the workspace.
    pub fn bundle(
        &mut self,
        run_id: Option<&str>,
        stdout_text: Option<&str>,
        stderr_text: Option<&str>,
    ) -> Result<Json> {
        bundle_model(self.model, Some(&self.workspace_root), run_id, stdout_text, stderr_text)
    }

    /// [`get_degrees_of_freedom`] of the model.
    pub fn get_degrees_of_freedom(&mut self, stdout_text: Option<&str>, stderr_text: Option<&str>) -> Result<Json> {
        get_degrees_of_freedom(self.source(stdout_text, stderr_text))
    }

    /// [`get_options`] of the model.
    pub fn get_options(&mut self) -> Result<Json> {
        get_options(self.source(None, None))
    }

    /// [`summarize_results`] of the model.
    pub fn summarize_results(&mut self) -> Result<Json> {
        summarize_results(self.source(None, None))
    }

    /// [`diagnose_model`] of the model.
    pub fn diagnose(&mut self, stdout_text: Option<&str>, stderr_text: Option<&str>) -> Result<Json> {
        diagnose_model(self.source(stdout_text, stderr_text))
    }

    /// [`suggest_tuning_changes`] of the model.
    pub fn suggest_tuning_changes(&mut self, goal: &str) -> Result<Json> {
        suggest_tuning_changes(self.source(None, None), goal)
    }
}

/// A model with the workspace its bundles go to.
pub fn attach_model<'a>(model: &'a mut Gekko, workspace_root: Option<&Path>) -> ModelMcp<'a> {
    ModelMcp::new(model, workspace_root)
}

// ------------------------------------------------------------- programs

/// Write a source file into the workspace.
///
/// Gives `{"path", "line_count", "overwrote_existing"}`.
///
/// # Errors
/// `Refusing to overwrite existing file: PATH` unless `overwrite` is set,
/// and `Path must stay inside the workspace root: ROOT`.
pub fn save_model_script(workspace_root: &Path, path: &str, source: &str, overwrite: bool) -> Result<Json> {
    let target = resolve_workspace_path(workspace_root, path, false, false)?;
    let existed_before = target.exists();
    if existed_before && !overwrite {
        return Err(GekkoError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Refusing to overwrite existing file: {}", path_str(&target)),
        )));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&target, source)?;
    Ok(jobj(vec![
        ("path", jpath(&target)),
        ("line_count", jint(py_splitlines(source).len() as i64)),
        ("overwrote_existing", Json::Bool(existed_before && overwrite)),
    ]))
}

fn template_for(problem_type: &str, model_name: &str) -> Result<String> {
    let key = problem_type.to_lowercase().replace('-', "_");
    let name = format!("{model_name:?}");
    let body = match key.as_str() {
        "steady_state" => format!(
            r#"    let mut m = Gekko::named({name});

    let x = m.var(Init::value(1).lb(0));
    let y = m.var(Init::value(2).lb(0));

    m.equations([
        (x + y).eq(5),
        (x - y).eq(1),
    ]);
    m.minimize((x - 3).pow(2) + (y - 2).pow(2));

    println!("run_directory = {{}}", m.path().display());
    m.solve(Disp::On)?;

    println!("x = {{}}", m[x].value[0]);
    println!("y = {{}}", m[y].value[0]);
"#
        ),
        "dynamic_optimization" => format!(
            r#"    let mut m = Gekko::named({name});
    m.set_time([0, 1, 2, 3, 4, 5]);

    let u = m.mv(Init::value(0).lb(-2).ub(2));
    m[u].status = Some(1);
    let x = m.var(0);

    m.equation(x.dt().eq(-x + u));
    m.minimize((x - 1).pow(2));

    m.options.imode = 6;
    println!("run_directory = {{}}", m.path().display());
    m.solve(Disp::On)?;

    println!("final_x = {{}}", m[x].value[m[x].value.len() - 1]);
"#
        ),
        "mhe" => format!(
            r#"    let mut m = Gekko::named({name});
    m.set_time([0, 1, 2, 3, 4]);

    let k = m.fv(Init::value(0.8).lb(0.1).ub(2.0));
    m[k].status = Some(1);
    let y = m.cv([0.0, 0.2, 0.35, 0.5, 0.62]);
    m[y].fstatus = Some(1.0);
    m[y].status = Some(1);
    m[y].meas_gap = Some(0.01);
    let u = m.param([1, 1, 1, 1, 1]);

    m.equation(y.dt().eq(-k * y + u));

    m.options.imode = 5;
    m.options.ev_type = 1;
    println!("run_directory = {{}}", m.path().display());
    m.solve(Disp::On)?;

    println!("estimated_k = {{}}", m[k].value[0]);
"#
        ),
        "mpc" => format!(
            r#"    let mut m = Gekko::named({name});
    m.set_time([0, 1, 2, 3, 4, 5]);

    let mv = m.mv(Init::value(0).lb(-2).ub(2));
    m[mv].status = Some(1);
    m[mv].dcost = Some(0.1);
    m[mv].dmax = Some(0.5);

    let cv = m.cv(0);
    m[cv].status = Some(1);
    m[cv].fstatus = Some(1.0);
    m[cv].tau = Some(2.0);
    m[cv].tr_init = Some(1);
    m[cv].sp = Some(1.0);

    m.equation(cv.dt().eq(-cv + mv));

    m.options.imode = 6;
    m.options.cv_type = 2;
    println!("run_directory = {{}}", m.path().display());
    m.solve(Disp::On)?;

    println!("predicted_cv = {{:?}}", m[cv].value.to_vec());
    println!("planned_mv = {{:?}}", m[mv].value.to_vec());
"#
        ),
        _ => {
            return Err(value_error(format!(
                "Unsupported problem_type '{problem_type}'. Supported values: {}",
                PROBLEM_TYPES.join(", ")
            )))
        }
    };
    Ok(format!("use gekko::prelude::*;\n\nfn main() -> Result<(), GekkoError> {{\n{body}    Ok(())\n}}\n"))
}

/// The source of a small model program for one problem type:
/// `steady_state`, `dynamic_optimization`, `mhe` or `mpc` (the models of
/// Python's templates, written in Rust). With `path` the source is also
/// saved in the workspace by [`save_model_script`].
///
/// The program prints `run_directory = <folder>` before it solves, which
/// is how [`run_model_program`] finds the files of the model. Python's
/// default model name is `gekko_model`.
///
/// Gives `{"problem_type", "model_name", "source"}` and, when saved, `"file"`.
///
/// # Errors
/// `Unsupported problem_type 'X'. Supported values: dynamic_optimization, mhe, mpc, steady_state`
pub fn scaffold_model_script(
    workspace_root: &Path,
    problem_type: &str,
    model_name: &str,
    path: Option<&str>,
    overwrite: bool,
) -> Result<Json> {
    let template = template_for(problem_type, model_name)?;
    let mut response =
        vec![("problem_type", jstr(problem_type)), ("model_name", jstr(model_name)), ("source", jstr(template.clone()))];
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        response.push(("file", save_model_script(workspace_root, path, &template, overwrite)?));
    }
    Ok(jobj(response))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProgramKind {
    Executable(String),
    CargoExample(String),
}

/// A model program to run: an executable that is already built, or an
/// example of the cargo package in the workspace.
///
/// The program tells where its model files are by printing a line
/// `run_directory = <folder>` for each model, as the programs of
/// [`scaffold_model_script`] do.
///
/// ```
/// use gekko::mcp::Program;
/// let built = Program::executable("target/release/examples/reactor").arg("--fast");
/// let example = Program::cargo_example("reactor").cargo_arg("--release");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    kind: ProgramKind,
    args: Vec<String>,
    cargo_args: Vec<String>,
    current_dir: Option<PathBuf>,
    env: Vec<(String, String)>,
}

impl Program {
    /// An executable. A relative path starts at the workspace root.
    pub fn executable(path: impl Into<String>) -> Program {
        Program {
            kind: ProgramKind::Executable(path.into()),
            args: Vec::new(),
            cargo_args: Vec::new(),
            current_dir: None,
            env: Vec::new(),
        }
    }

    /// The example `name` of the cargo package in the workspace root, run
    /// with `cargo run --quiet --example <name>`. Its source,
    /// `examples/<name>.rs` or `examples/<name>/main.rs`, is copied into
    /// the bundle as `script.rs`.
    pub fn cargo_example(name: impl Into<String>) -> Program {
        Program {
            kind: ProgramKind::CargoExample(name.into()),
            args: Vec::new(),
            cargo_args: Vec::new(),
            current_dir: None,
            env: Vec::new(),
        }
    }

    /// An argument for the program.
    pub fn arg(mut self, arg: impl Into<String>) -> Program {
        self.args.push(arg.into());
        self
    }

    /// An argument for cargo, such as `--release`. Used with an example only.
    pub fn cargo_arg(mut self, arg: impl Into<String>) -> Program {
        self.cargo_args.push(arg.into());
        self
    }

    /// The folder the program runs in. The workspace root unless set.
    pub fn current_dir(mut self, dir: impl Into<PathBuf>) -> Program {
        self.current_dir = Some(dir.into());
        self
    }

    /// An environment variable for the program, such as `GEKKO_APM_EXE`.
    /// The program has the environment of this process besides.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Program {
        self.env.push((key.into(), value.into()));
        self
    }

    /// The path that the metadata names as `script_path`: the executable,
    /// or the source of the example.
    fn script_path(&self, workspace_root: &Path) -> Result<PathBuf> {
        match &self.kind {
            ProgramKind::Executable(path) => resolve_workspace_path(workspace_root, path, true, true),
            ProgramKind::CargoExample(name) => {
                let examples = resolve_path(workspace_root).join("examples");
                let single = examples.join(format!("{name}.rs"));
                let folder = examples.join(name).join("main.rs");
                if single.exists() {
                    Ok(single)
                } else if folder.exists() {
                    Ok(folder)
                } else {
                    Err(not_found(&single))
                }
            }
        }
    }

    fn command(&self, workspace_root: &Path, script_path: &Path) -> Command {
        let mut command = match &self.kind {
            ProgramKind::Executable(_) => Command::new(script_path),
            ProgramKind::CargoExample(name) => {
                let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
                cargo.args(["run", "--quiet", "--example", name]);
                cargo.args(&self.cargo_args);
                if !self.args.is_empty() {
                    cargo.arg("--");
                }
                cargo
            }
        };
        command.args(&self.args);
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        command.current_dir(self.current_dir.clone().unwrap_or_else(|| resolve_path(workspace_root)));
        command
    }
}

struct Captured {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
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
    #[cfg(unix)]
    {
        // the child leads its own process group
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Run a command to its end or to the time limit and keep what it printed.
fn run_captured(command: &mut Command, timeout: Option<Duration>) -> io::Result<Captured> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let read_all = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let _ = pipe.read_to_end(&mut raw);
            // every line ending is a line feed, as Python's text mode reads
            String::from_utf8_lossy(&raw).replace("\r\n", "\n").replace('\r', "\n")
        })
    };
    let out_thread = read_all(Box::new(child.stdout.take().expect("piped output")));
    let err_thread = read_all(Box::new(child.stderr.take().expect("piped errors")));
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break Some(status),
            None if timeout.is_some_and(|limit| started.elapsed() >= limit) => {
                timed_out = true;
                kill_tree(&mut child);
                break child.wait().ok();
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    Ok(Captured { code: status.and_then(|s| s.code()), stdout, stderr, timed_out })
}

/// The folders that a program named with `run_directory = <folder>`
/// lines, each once, in the order printed.
fn run_directories(stdout: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for line in stdout.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "run_directory" || value.trim().is_empty() {
            continue;
        }
        let path = PathBuf::from(value.trim());
        if !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// Copy one model folder into the bundle and describe it.
fn snapshot_model(source: &Path, destination: &Path, index: usize) -> Result<Json> {
    fs::create_dir_all(destination)?;
    let mut notes: Vec<String> = Vec::new();
    let success = source.is_dir();
    if success {
        copy_directory_contents(source, destination)?;
    } else {
        notes.push(format!("Artifact materialization failed: {} is not a folder", path_str(source)));
    }
    let model_name = find_artifact_file(destination, "model")
        .and_then(|path| path.file_stem().map(|stem| stem.to_string_lossy().into_owned()))
        .unwrap_or_else(|| format!("model_{index}"));
    Ok(jobj(vec![
        ("index", jint(index as i64)),
        ("model_name", jstr(model_name)),
        ("remote", Json::Bool(false)),
        ("original_path", jpath(source)),
        ("bundle_subdir", jstr(format!("models{MAIN_SEPARATOR}{index}"))),
        ("materialization", jobj(vec![("success", Json::Bool(success)), ("notes", jstrings(&notes))])),
        ("files", jstrings(&sorted_names(destination))),
    ]))
}

enum Execution {
    /// The program ended: the metadata that was written.
    Finished(Json),
    /// The time limit passed: what the program had printed.
    TimedOut(String, String),
    /// The program could not be started.
    NotStarted(String),
}

fn execute(
    program: &Program,
    workspace_root: &Path,
    script_path: &Path,
    run_dir: &Path,
    run_id: &str,
    timeout: Option<Duration>,
) -> Result<Execution> {
    let io_paths = bundle_io_paths(run_dir);
    let started_at = utc_now_iso();
    let start = Instant::now();
    let mut command = program.command(workspace_root, script_path);
    command.env("GEKKO_MCP_RUN_ID", run_id).env("GEKKO_MCP_RUN_DIR", run_dir);
    let captured = match run_captured(&mut command, timeout) {
        Ok(captured) => captured,
        Err(err) => return Ok(Execution::NotStarted(format!("could not run {}: {err}", path_str(script_path)))),
    };
    if captured.timed_out {
        return Ok(Execution::TimedOut(captured.stdout, captured.stderr));
    }
    fs::create_dir_all(run_dir)?;
    fs::write(&io_paths.stdout, &captured.stdout)?;
    fs::write(&io_paths.stderr, &captured.stderr)?;
    let mut model_records = Vec::new();
    for (index, source) in run_directories(&captured.stdout).iter().enumerate() {
        let destination = run_dir.join("models").join(index.to_string());
        model_records.push(snapshot_model(source, &destination, index)?);
    }
    let failure = match captured.code {
        Some(0) => None,
        Some(code) => Some((format!("the program ended with exit code {code}"), code)),
        None => Some(("the program was stopped by a signal".to_string(), 1)),
    };
    let duration = (start.elapsed().as_secs_f64() * 1e6).round() / 1e6;
    let mut metadata = vec![
        ("run_id", jstr(run_id)),
        ("status", jstr(if failure.is_none() { "success" } else { "runtime_error" })),
        ("script_path", jpath(script_path)),
        ("started_at", jstr(started_at)),
        ("completed_at", jstr(utc_now_iso())),
        ("duration_seconds", Json::Number(duration, false)),
        ("models", Json::Array(model_records)),
    ];
    if let Some((message, code)) = failure {
        metadata.push((
            "exception",
            jobj(vec![("type", jstr("ExitStatus")), ("message", jstr(message)), ("exit_code", jint(code as i64))]),
        ));
    }
    let metadata = jobj(metadata);
    write_json_file(&io_paths.metadata, &metadata)?;
    Ok(Execution::Finished(metadata))
}

/// Run a program and bundle what it wrote into `run_dir` (`execute_script`
/// in Python): `stdout.txt`, `stderr.txt`, a copy of each model folder the
/// program named in `models/<n>`, and `metadata.json`.
///
/// Gives the metadata: `{"run_id", "status", "script_path", "started_at",
/// "completed_at", "duration_seconds", "models"}` and `"exception"` when
/// the program did not end with exit code 0. The status is `success` or
/// `runtime_error`.
///
/// # Errors
/// When the program cannot be started or the bundle cannot be written.
pub fn execute_program(program: &Program, workspace_root: &Path, run_dir: &Path, run_id: &str) -> Result<Json> {
    let script_path = program.script_path(workspace_root)?;
    match execute(program, workspace_root, &script_path, run_dir, run_id, None)? {
        Execution::Finished(metadata) => Ok(metadata),
        Execution::TimedOut(..) => unreachable!("no time limit was given"),
        Execution::NotStarted(message) => Err(GekkoError::Io(io::Error::new(io::ErrorKind::NotFound, message))),
    }
}

/// Python's `repr` of a string.
fn py_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// What the runner prints at its end: Python's `str` of a dictionary.
fn runner_summary(run_id: &str, status: &str) -> String {
    format!("{{'run_id': {}, 'status': {}}}", py_repr(run_id), py_repr(status))
}

/// Run a model program of the workspace and bundle the run into
/// `<workspace>/.mcp/runs/<run_id>` (`run_python_script` in Python).
///
/// The manifest has Python's shape: the metadata of [`execute_program`],
/// with its keys sorted as they are in `metadata.json`, then `bundle_dir`,
/// `runner_exit_code`, `runner_stdout` and `runner_stderr`. Python runs the script in a second interpreter, the
/// runner. Here the program is run directly and the three runner fields
/// hold what Python's runner reports for the same outcome: exit code 0 for
/// status `success` and 1 otherwise, and the line it prints.
///
/// When the time limit passes the program is stopped and the manifest is
/// `{"run_id", "status": "timeout", "script_path", "started_at": null,
/// "completed_at": null, "duration_seconds", "models": [],
/// "runner_stdout", "runner_stderr"}`. A program that cannot be started
/// gives status `runner_error`. Python's default limit is 60 seconds.
///
/// # Errors
/// The path of the program when it is not there.
pub fn run_model_program(workspace_root: &Path, program: &Program, timeout_seconds: u64) -> Result<Json> {
    let script_path = program.script_path(workspace_root)?;
    let run_id = new_run_id("run");
    let bundle_dir = runs_root(workspace_root)?.join(&run_id);
    fs::create_dir_all(&bundle_dir)?;
    let io_paths = bundle_io_paths(&bundle_dir);
    if matches!(program.kind, ProgramKind::CargoExample(_)) {
        copy_file(&script_path, &io_paths.script)?;
    }
    let timeout = Some(Duration::from_secs(timeout_seconds));
    let mut metadata = match execute(program, workspace_root, &script_path, &bundle_dir, &run_id, timeout)? {
        Execution::TimedOut(stdout, stderr) => {
            fs::write(&io_paths.stdout, &stdout)?;
            fs::write(&io_paths.stderr, &stderr)?;
            let metadata = jobj(vec![
                ("run_id", jstr(run_id)),
                ("status", jstr("timeout")),
                ("script_path", jpath(&script_path)),
                ("started_at", Json::Null),
                ("completed_at", Json::Null),
                ("duration_seconds", jint(timeout_seconds as i64)),
                ("models", Json::Array(Vec::new())),
                ("runner_stdout", jstr(stdout)),
                ("runner_stderr", jstr(stderr)),
            ]);
            write_json_file(&io_paths.metadata, &metadata)?;
            return Ok(metadata);
        }
        Execution::NotStarted(message) => {
            let mut metadata = vec![
                ("run_id".to_string(), jstr(run_id)),
                ("status".to_string(), jstr("runner_error")),
                ("script_path".to_string(), jpath(&script_path)),
                ("models".to_string(), Json::Array(Vec::new())),
            ];
            dict_set(&mut metadata, "bundle_dir", jpath(&bundle_dir));
            dict_set(&mut metadata, "runner_exit_code", jint(1));
            dict_set(&mut metadata, "runner_stdout", jstr(""));
            dict_set(&mut metadata, "runner_stderr", jstr(message));
            let metadata = Json::Object(metadata);
            write_json_file(&io_paths.metadata, &metadata)?;
            return Ok(metadata);
        }
        // Python reads the metadata back from the file, where the keys are sorted
        Execution::Finished(metadata) => match sorted_keys(metadata) {
            Json::Object(metadata) => metadata,
            _ => unreachable!("the metadata is an object"),
        },
    };
    let status = dict_get(&metadata, "status").and_then(Json::as_str).unwrap_or("").to_string();
    dict_set(&mut metadata, "bundle_dir", jpath(&bundle_dir));
    dict_set(&mut metadata, "runner_exit_code", jint(if status == "success" { 0 } else { 1 }));
    dict_set(&mut metadata, "runner_stdout", jstr(runner_summary(&run_id, &status)));
    dict_set(&mut metadata, "runner_stderr", jstr(""));
    let metadata = Json::Object(metadata);
    write_json_file(&io_paths.metadata, &metadata)?;
    Ok(metadata)
}

/// The first error of `cargo check --message-format=short`:
/// `file:line:column: error[code]: message`.
fn first_cargo_error(output: &str) -> Option<(String, i64, i64, String, String)> {
    for line in output.lines() {
        let Some(at) = line.find(": error") else {
            continue;
        };
        let (place, rest) = line.split_at(at);
        let rest = &rest[2..];
        let Some((kind, message)) = rest.split_once(": ") else {
            continue;
        };
        let mut parts = place.rsplitn(3, ':');
        let (Some(column), Some(row), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(column), Ok(row)) = (column.parse::<i64>(), row.parse::<i64>()) else {
            continue;
        };
        return Some((file.to_string(), row, column, kind.to_string(), message.to_string()));
    }
    None
}

/// Check a model program with `cargo check` in the cargo package of the
/// workspace root: the example `example`, or the whole package with
/// `None`. This stands in for Python's `check_python_syntax`. It is
/// slower, because it builds the dependencies, and it finds more: every
/// error of the compiler and not only those of the parser.
///
/// Gives `{"valid": true, "filename", "line_count"}`, or `{"valid":
/// false, "filename", "error": {"type", "message", "line", "column",
/// "text", "file"}, "formatted", "output"}` with the first error and the
/// whole output of cargo. `filename` is the source of the example, or
/// `Cargo.toml` for the package.
///
/// # Errors
/// When the source is not there or cargo cannot be run.
pub fn check_rust_source(workspace_root: &Path, example: Option<&str>) -> Result<Json> {
    let root = resolve_path(workspace_root);
    let filename = match example {
        Some(name) => Program::cargo_example(name).script_path(&root)?,
        None => {
            let manifest = root.join("Cargo.toml");
            if !manifest.exists() {
                return Err(not_found(&manifest));
            }
            manifest
        }
    };
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.args(["check", "--quiet", "--message-format=short"]);
    if let Some(name) = example {
        command.args(["--example", name]);
    }
    command.current_dir(&root);
    let captured = run_captured(&mut command, None)
        .map_err(|err| GekkoError::Io(io::Error::new(err.kind(), format!("could not run cargo: {err}"))))?;
    if captured.code == Some(0) {
        let source = read_text_if_exists(Some(&filename)).unwrap_or_default();
        return Ok(jobj(vec![
            ("valid", Json::Bool(true)),
            ("filename", jpath(&filename)),
            ("line_count", jint(py_splitlines(&source).len() as i64)),
        ]));
    }
    let (error, formatted) = match first_cargo_error(&captured.stderr) {
        Some((file, row, column, kind, message)) => {
            let text = read_text_if_exists(Some(&root.join(&file)))
                .and_then(|source| py_splitlines(&source).get((row - 1).max(0) as usize).map(|line| line.to_string()));
            let formatted = format!("{kind}: {message} (line {row}, column {column})");
            let error = jobj(vec![
                ("type", jstr(kind)),
                ("message", jstr(message)),
                ("line", jint(row)),
                ("column", jint(column)),
                ("text", text.map(jstr).unwrap_or(Json::Null)),
                ("file", jstr(file)),
            ]);
            (error, formatted)
        }
        None => {
            let message = captured.stderr.lines().find(|line| !line.trim().is_empty()).unwrap_or("cargo check failed");
            let error = jobj(vec![
                ("type", jstr("error")),
                ("message", jstr(message)),
                ("line", Json::Null),
                ("column", Json::Null),
                ("text", Json::Null),
                ("file", Json::Null),
            ]);
            (error, message.to_string())
        }
    };
    Ok(jobj(vec![
        ("valid", Json::Bool(false)),
        ("filename", jpath(&filename)),
        ("error", error),
        ("formatted", jstr(formatted)),
        ("output", jstr(captured.stderr)),
    ]))
}

const USAGE: &str = "usage: gekko-mcp [-h] (--program PROGRAM | --example NAME) --run-dir RUN_DIR --run-id RUN_ID [ARG ...]";

/// The command line of the runner (`python -m gekko.gk_mcp` in Python):
/// run a model program and bundle its artifacts.
///
/// ```text
/// gekko-mcp (--program PROGRAM | --example NAME) --run-dir RUN_DIR --run-id RUN_ID [ARG ...]
///
///   --program PROGRAM  executable to run (--script is accepted as well)
///   --example NAME     example of the cargo package in the current folder
///   --run-dir RUN_DIR  folder where the bundled run artifacts are written
///   --run-id RUN_ID    stable run identifier
///   ARG ...            arguments for the program
/// ```
///
/// `args` are the arguments without the name of the program. Prints
/// `{'run_id': '...', 'status': '...'}` and returns 0 for status
/// `success`, 1 for another status, and 2 for arguments that are not
/// understood. To make the tool, call it from a small binary:
///
/// ```no_run
/// fn main() {
///     let args: Vec<String> = std::env::args().skip(1).collect();
///     std::process::exit(gekko::mcp::main(&args));
/// }
/// ```
pub fn main<S: AsRef<str>>(args: &[S]) -> i32 {
    let mut program: Option<Program> = None;
    let mut run_dir: Option<String> = None;
    let mut run_id: Option<String> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut iter = args.iter().map(|a| a.as_ref().to_string());
    let usage_error = |message: &str| {
        eprintln!("{USAGE}\ngekko-mcp: error: {message}");
        2
    };
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag.to_string(), Some(value.to_string())),
            _ => (arg.clone(), None),
        };
        match flag.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}\n\nRun a GEKKO model program and bundle its artifacts.");
                return 0;
            }
            "--" => {
                rest.extend(iter.by_ref());
                break;
            }
            "--program" | "--script" | "--example" | "--run-dir" | "--run-id" => {
                let Some(value) = inline.or_else(|| iter.next()) else {
                    return usage_error(&format!("argument {flag}: expected one argument"));
                };
                match flag.as_str() {
                    "--program" | "--script" => program = Some(Program::executable(value)),
                    "--example" => program = Some(Program::cargo_example(value)),
                    "--run-dir" => run_dir = Some(value),
                    _ => run_id = Some(value),
                }
            }
            _ if arg.starts_with('-') && rest.is_empty() => {
                return usage_error(&format!("unrecognized arguments: {arg}"));
            }
            _ => rest.push(arg),
        }
    }
    let mut missing: Vec<&str> = Vec::new();
    if program.is_none() {
        missing.push("--program");
    }
    if run_dir.is_none() {
        missing.push("--run-dir");
    }
    if run_id.is_none() {
        missing.push("--run-id");
    }
    let (Some(mut program), Some(run_dir), Some(run_id)) = (program, run_dir, run_id) else {
        return usage_error(&format!("the following arguments are required: {}", missing.join(", ")));
    };
    program.args = rest;
    let workspace_root = current_dir();
    let run_dir = resolve_path(Path::new(&run_dir));
    let result = fs::create_dir_all(&run_dir)
        .map_err(GekkoError::Io)
        .and_then(|()| execute_program(&program, &workspace_root, &run_dir, &run_id));
    match result {
        Ok(metadata) => {
            let status = metadata.get("status").and_then(Json::as_str).unwrap_or("");
            print!("{}", runner_summary(&run_id, status));
            let _ = io::Write::flush(&mut io::stdout());
            if status == "success" {
                0
            } else {
                1
            }
        }
        Err(err) => {
            eprintln!("gekko-mcp: error: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(utc_fields(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc_fields(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(utc_fields(1_798_761_599), (2026, 12, 31, 23, 59, 59));
        assert_eq!(utc_fields(4_102_444_800), (2100, 1, 1, 0, 0, 0));
    }

    #[test]
    fn lines_split_as_python_splits_them() {
        assert_eq!(py_splitlines("a\nb\r\nc\rd\u{c}e\u{2028}f\n"), vec!["a", "b", "c", "d", "e", "f"]);
        assert_eq!(py_splitlines("\n\nx"), vec!["", "", "x"]);
        assert!(py_splitlines("").is_empty());
    }

    #[test]
    fn scalars_read_as_python_reads_them() {
        let text = |v: &str| dumps(&parse_scalar(v), None, false);
        assert_eq!(text(" 3 "), "3");
        assert_eq!(text("+3"), "3");
        assert_eq!(text("3.0"), "3.0");
        assert_eq!(text("1e+20"), "1e+20");
        assert_eq!(text("1_000.5"), "1000.5");
        assert_eq!(text("_1"), "\"_1\"");
        assert_eq!(text("true"), "true");
        assert_eq!(text("False"), "false");
        assert_eq!(text("'a b'"), "\"a b\"");
        assert_eq!(text("5.0, 1, none"), "\"5.0, 1, none\"");
        assert_eq!(text("inf"), "Infinity");
        assert_eq!(text("-Infinity"), "-Infinity");
        assert_eq!(text("nan"), "NaN");
        assert_eq!(text("--1"), "\"--1\"");
        assert_eq!(text("infinite"), "\"infinite\"");
    }

    #[test]
    fn the_solver_s_degrees_of_freedom_are_found() {
        assert_eq!(reported_degrees_of_freedom(" Degrees of freedom       :    2\n"), Some(2));
        assert_eq!(reported_degrees_of_freedom("DEGREES OF FREEDOM: -1"), Some(-1));
        assert_eq!(reported_degrees_of_freedom("degrees of freedom - none\nDegrees of freedom = 7"), Some(7));
        assert_eq!(reported_degrees_of_freedom("degrees of freedom"), None);
        assert_eq!(reported_degrees_of_freedom("no number here"), None);
    }

    #[test]
    fn strings_are_written_as_python_writes_them() {
        let value = jstr("a\"b\\c\n\u{1}\u{e9}\u{1f600}");
        assert_eq!(dumps(&value, None, false), "\"a\\\"b\\\\c\\n\\u0001\\u00e9\\ud83d\\ude00\"");
        assert_eq!(py_repr("it's"), "\"it's\"");
        assert_eq!(py_repr("a\\b"), "'a\\\\b'");
        assert_eq!(runner_summary("run-1", "success"), "{'run_id': 'run-1', 'status': 'success'}");
    }

    #[test]
    fn the_first_error_of_cargo_is_read() {
        let output = "warning: unused\nsrc\\main.rs:2:13: error[E0425]: cannot find value `y` in this scope\nerror: could not compile `x`\n";
        let (file, row, column, kind, message) = first_cargo_error(output).unwrap();
        assert_eq!((file.as_str(), row, column), ("src\\main.rs", 2, 13));
        assert_eq!(kind, "error[E0425]");
        assert_eq!(message, "cannot find value `y` in this scope");
        assert!(first_cargo_error("error: could not compile `x`").is_none());
    }
}
