//! Web interface that shows a model's variables and options (`gekko.gk_gui` in Python).
//!
//! [`Gui`] is a small HTTP server on `127.0.0.1` with the endpoints of the
//! Python GUI (`/data`, `/get_options`, `/poll`) and the same JSON. It
//! serves the browser front end that ships with Python GEKKO (the folder
//! `gekko/static`), unchanged. The front end is not part of this crate:
//! see [`find_static`] for where it is looked for.
//!
//! ```no_run
//! use gekko::prelude::*;
//! use gekko::gui::{Gui, GuiOptions};
//!
//! fn main() -> Result<(), GekkoError> {
//!     let mut m = Gekko::new();
//!     m.set_time(linspace(0.0, 10.0, 11));
//!     let x = m.var(Init::value(1.0).named("x"));
//!     m.equation(x.dt().eq(-x));
//!     m.options.imode = 4;
//!     m.solve(Disp::Off)?;
//!     let gui = Gui::open(&m, GuiOptions::default())?;
//!     println!("{}", gui.url());
//!     gui.wait(); // until the browser tab is closed
//!     Ok(())
//! }
//! ```

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{GekkoError, Result};
use crate::json::{quote, Json};
use crate::model::Gekko;
use crate::vars::{ParamSlot, VarSlot};

/// Settings of [`Gui::open`].
#[derive(Clone, Debug)]
pub struct GuiOptions {
    /// Open the page in the default browser. Python always does; the
    /// default here is `true` as well.
    pub open_browser: bool,
    /// Port to listen on. `None`: 8050 when it is free, otherwise any free
    /// port, as Python.
    pub port: Option<u16>,
    /// Folder with the front end (`index.html` and `static/`). `None`:
    /// looked for with [`find_static`].
    pub static_dir: Option<PathBuf>,
    /// [`Gui::wait`] returns when the page has not asked for anything for
    /// this long. Python uses 4 seconds.
    pub idle: Duration,
}

impl Default for GuiOptions {
    fn default() -> GuiOptions {
        GuiOptions { open_browser: true, port: None, static_dir: None, idle: Duration::from_secs(4) }
    }
}

/// What kind of item a row of the display is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `Param`
    Param,
    /// `FV` or `MV`: also has a history row
    Adjustable,
    /// `Var`, `SV`, `CV`
    Variable,
    /// `Intermediate`
    Intermediate,
}

/// One row of a list in `/data`.
#[derive(Clone, Debug)]
struct Row {
    name: String,
    data: Json,
    x: Json,
    options: Json,
}

impl Row {
    fn json(&self) -> Json {
        Json::Object(vec![
            ("data".to_string(), self.data.clone()),
            ("name".to_string(), self.name.clone().into_json()),
            ("options".to_string(), self.options.clone()),
            ("x".to_string(), self.x.clone()),
        ])
    }
}

trait IntoJson {
    fn into_json(self) -> Json;
}

impl IntoJson for String {
    fn into_json(self) -> Json {
        Json::String(self)
    }
}

/// The data the endpoints serve (`FlaskThread` in Python).
#[derive(Debug)]
struct State {
    /// (kind, name in the model files) of every item, in model order
    items: Vec<(Kind, String)>,
    model: Json,
    info: Json,
    time: Vec<Json>,
    variables: Vec<Row>,
    parameters: Vec<Row>,
    intermediates: Vec<Row>,
    options_dict: Vec<(String, Json)>,
    has_new_update: bool,
    last_request: Option<Instant>,
}

fn empty_object() -> Json {
    Json::Object(Vec::new())
}

fn first(json: Option<&Json>) -> Option<Json> {
    json.and_then(Json::as_array).and_then(|a| a.first()).cloned()
}

fn number(json: &Json) -> f64 {
    json.as_f64().unwrap_or(f64::NAN)
}

/// `[first] + rest`
fn prepend(first: Json, rest: &Json) -> Json {
    let mut out = vec![first];
    out.extend(rest.as_array().unwrap_or(&[]).iter().cloned());
    Json::Array(out)
}

/// `list + [last]`
fn append(list: &Json, last: Json) -> Json {
    let mut out: Vec<Json> = list.as_array().unwrap_or(&[]).to_vec();
    out.push(last);
    Json::Array(out)
}

fn row<'a>(rows: &'a mut [Row], name: &str) -> Option<&'a mut Row> {
    rows.iter_mut().find(|r| r.name == name)
}

impl State {
    fn new(items: Vec<(Kind, String)>) -> State {
        State {
            items,
            model: empty_object(),
            info: empty_object(),
            time: Vec::new(),
            variables: Vec::new(),
            parameters: Vec::new(),
            intermediates: Vec::new(),
            options_dict: Vec::new(),
            has_new_update: false,
            last_request: None,
        }
    }

    /// The time step of the solution, 0 for one time point.
    fn timestep(results: &Json) -> f64 {
        match results.get("time").and_then(Json::as_array) {
            Some(time) if time.len() > 1 => number(&time[1]) - number(&time[0]),
            _ => 0.0,
        }
    }

    /// Add the rows of one item (the first load only).
    fn add_rows(&mut self, kind: Kind, name: &str, options: &Json, results: &Json) {
        let item_options = options.get(name).cloned().unwrap_or_else(empty_object);
        let start = match (first(results.get(name)), first(results.get("time"))) {
            (Some(value), Some(time)) => {
                Row { name: name.to_string(), data: Json::Array(vec![value]), x: Json::Array(vec![time]), options: item_options }
            }
            _ => Row { name: name.to_string(), data: Json::Array(vec![]), x: Json::Array(vec![]), options: item_options },
        };
        let named = |suffix: &str| Row { name: format!("{name}{suffix}"), ..start.clone() };
        let has = |suffix: &str| results.get(&format!("{name}{suffix}")).is_some();
        match kind {
            Kind::Variable => {
                self.variables.push(start.clone());
                for (key, label) in [(".tr_hi", "(Tr_hi)"), (".tr_lo", "(Tr_lo)"), (".tr", "(Tr)")] {
                    if has(key) {
                        self.variables.push(named(label));
                    }
                }
                if has(".bcv") {
                    for label in ["_hist(bias)", "_hist(nobias)", "(nobias)"] {
                        self.variables.push(named(label));
                    }
                }
            }
            Kind::Param | Kind::Adjustable => {
                self.parameters.push(start.clone());
                if kind == Kind::Adjustable {
                    self.parameters.push(named("_hist"));
                }
            }
            Kind::Intermediate => self.intermediates.push(start),
        }
    }

    /// Bring the rows of one item up to date with a solution.
    fn refresh(&mut self, kind: Kind, name: &str, options: &Json, results: &Json) {
        let timestep = State::timestep(results);
        let value = results.get(name);
        let time = results.get("time").cloned().unwrap_or(Json::Array(vec![]));
        let earlier = |x: &Json| -> Json {
            let start = x.as_array().and_then(|a| a.first()).map(number).unwrap_or(0.0);
            prepend(Json::Number(start - timestep, false), x)
        };
        match kind {
            Kind::Intermediate => {
                if let (Some(r), Some(v)) = (row(&mut self.intermediates, name), first(value)) {
                    r.data = append(&r.data, v);
                    if let Some(o) = options.get(name) {
                        r.options = o.clone();
                    }
                }
            }
            Kind::Param | Kind::Adjustable => {
                if let (Some(r), Some(v)) = (row(&mut self.parameters, name), value) {
                    r.data = v.clone();
                    r.x = time.clone();
                    if let Some(o) = options.get(name) {
                        r.options = o.clone();
                    }
                }
                if kind == Kind::Adjustable {
                    if let (Some(r), Some(v)) = (row(&mut self.parameters, &format!("{name}_hist")), first(value)) {
                        r.data = append(&r.data, v);
                        r.x = earlier(&r.x);
                    }
                }
            }
            Kind::Variable => {
                let biased = results.get(&format!("{name}.bcv"));
                if let Some(bcv) = biased {
                    if let (Some(r), Some(v)) = (row(&mut self.variables, &format!("{name}_hist(bias)")), first(Some(bcv))) {
                        r.data = append(&r.data, v);
                        r.x = earlier(&r.x);
                    }
                    if let (Some(r), Some(v)) = (row(&mut self.variables, &format!("{name}_hist(nobias)")), first(value)) {
                        r.data = append(&r.data, v);
                        r.x = earlier(&r.x);
                    }
                }
                if let (Some(r), Some(shown)) = (row(&mut self.variables, name), biased.or(value)) {
                    r.data = shown.clone();
                    r.x = time.clone();
                    if let Some(o) = options.get(name) {
                        r.options = o.clone();
                    }
                }
                if biased.is_some() && options.get(name).is_some() {
                    if let (Some(r), Some(v)) = (row(&mut self.variables, &format!("{name}(nobias)")), value) {
                        r.data = v.clone();
                        r.x = time.clone();
                    }
                }
                for (key, label) in [(".tr_hi", "(Tr_hi)"), (".tr_lo", "(Tr_lo)"), (".tr", "(Tr)")] {
                    if let Some(v) = results.get(&format!("{name}{key}")) {
                        if let Some(r) = row(&mut self.variables, &format!("{name}{label}")) {
                            r.data = v.clone();
                            r.x = time.clone();
                        }
                    }
                }
            }
        }
    }

    /// The options of every item, by name (`get_options` in Python).
    fn collect_options(&mut self, options: &Json) {
        for (_, name) in &self.items {
            if name == "time" {
                continue;
            }
            if let Some(o) = options.get(name) {
                match self.options_dict.iter_mut().find(|(key, _)| key == name) {
                    Some(entry) => entry.1 = o.clone(),
                    None => self.options_dict.push((name.clone(), o.clone())),
                }
            }
        }
    }

    /// The first load (`get_script_data` in Python).
    fn load(&mut self, options: &Json, results: &Json) -> Result<()> {
        let missing = |key: &str| GekkoError::Parse(format!("GUI: {key} is not in the solution files"));
        self.model = options.get("APM").cloned().ok_or_else(|| missing("APM"))?;
        self.info = options.get("INFO").cloned().ok_or_else(|| missing("INFO"))?;
        self.time = results.get("time").and_then(Json::as_array).ok_or_else(|| missing("time"))?.to_vec();
        for (kind, name) in self.items.clone() {
            if name == "time" {
                continue;
            }
            self.add_rows(kind, &name, options, results);
            self.refresh(kind, &name, options, results);
        }
        self.collect_options(options);
        Ok(())
    }

    /// A later solution (`update` in Python).
    fn update(&mut self, options: &Json, results: &Json) {
        self.collect_options(options);
        let imode = options.get("APM").and_then(|a| a.get("IMODE")).and_then(Json::as_f64).unwrap_or(0.0) as i64;
        if matches!(imode, 5 | 6 | 8 | 9) && self.time.len() > 1 {
            let interval = number(&self.time[1]) - number(&self.time[0]);
            let last = number(&self.time[self.time.len() - 1]);
            self.time.push(Json::Number(last + interval, false));
        }
        for (kind, name) in self.items.clone() {
            if name != "time" {
                self.refresh(kind, &name, options, results);
            }
        }
        self.has_new_update = true;
    }

    fn data_json(&self) -> Json {
        let rows = |list: &[Row]| Json::Array(list.iter().map(Row::json).collect());
        Json::Object(vec![
            ("info".to_string(), self.info.clone()),
            ("model".to_string(), self.model.clone()),
            ("time".to_string(), Json::Array(self.time.clone())),
            (
                "vars".to_string(),
                Json::Object(vec![
                    ("constants".to_string(), Json::Array(vec![])),
                    ("intermediates".to_string(), rows(&self.intermediates)),
                    ("parameters".to_string(), rows(&self.parameters)),
                    ("variables".to_string(), rows(&self.variables)),
                ]),
            ),
        ])
    }
}

/// Write JSON as Flask's `jsonify` does: keys in alphabetical order.
/// A number that is not finite is written as `null`.
pub fn to_json_text(json: &Json) -> String {
    let mut out = String::new();
    write_json(json, &mut out);
    out
}

fn write_json(json: &Json, out: &mut String) {
    match json {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Number(n, is_int) => {
            if !n.is_finite() {
                out.push_str("null");
            } else if *is_int && n.abs() < 9.0e15 {
                out.push_str(&format!("{}", *n as i64));
            } else {
                out.push_str(&crate::num::float_repr(*n));
            }
        }
        Json::String(s) => out.push_str(&quote(s)),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        Json::Object(members) => {
            let mut sorted: Vec<&(String, Json)> = members.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            out.push('{');
            for (i, (key, value)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&quote(key));
                out.push(':');
                write_json(value, out);
            }
            out.push('}');
        }
    }
}

/// Look for the folder with the browser front end (`index.html`):
///
/// 1. the environment variable `GEKKO_GUI_STATIC`
/// 2. `gekko/static` beside this crate, in a checkout of the GEKKO repository
/// 3. the `static` folder of an installed Python GEKKO
pub fn find_static() -> Option<PathBuf> {
    let is_front_end = |dir: &Path| dir.join("index.html").is_file();
    if let Ok(dir) = std::env::var("GEKKO_GUI_STATIC") {
        let dir = PathBuf::from(dir);
        if is_front_end(&dir) {
            return Some(dir);
        }
    }
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("gekko").join("static");
    if is_front_end(&checkout) {
        return Some(checkout);
    }
    let installed = crate::solve::python_gekko_bin()?.parent()?.join("static");
    is_front_end(&installed).then_some(installed)
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript",
        "css" => "text/css",
        "json" | "map" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

const NO_FRONT_END: &str = "<!DOCTYPE html><html><body><h3>GEKKO</h3><p>The browser front end was not found. \
It is the folder <code>gekko/static</code> of the Python package GEKKO. Set the environment variable \
<code>GEKKO_GUI_STATIC</code> to that folder, or give it as <code>GuiOptions::static_dir</code>.</p>\
<p>The data is served at <a href=\"/data\">/data</a> and <a href=\"/get_options\">/get_options</a>.</p></body></html>";

struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
    static_dir: Option<PathBuf>,
    port: u16,
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn serve(shared: &Shared, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).is_err() {
        return;
    }
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(n) if n > 0 && !header.trim().is_empty() => continue,
            _ => break,
        }
    }
    let target = first_line.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split(['?', '#']).next().unwrap_or("/");
    let json = |stream: &mut TcpStream, body: Json| {
        respond(stream, "200 OK", "application/json", "", to_json_text(&body).as_bytes());
    };
    let api = |make: &dyn Fn(&mut State) -> Json| -> Json {
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.last_request = Some(Instant::now());
        make(&mut state)
    };
    match path {
        "/data" => {
            let body = api(&|state| {
                state.has_new_update = false;
                state.data_json()
            });
            json(&mut stream, body);
        }
        "/get_options" => {
            let body = api(&|state| Json::Object(state.options_dict.clone()));
            json(&mut stream, body);
        }
        "/poll" => {
            let body = api(&|state| Json::Object(vec![("updates".to_string(), Json::Bool(state.has_new_update))]));
            json(&mut stream, body);
        }
        "/" => {
            let location = format!("Location: http://localhost:{}/index.html\r\n", shared.port);
            respond(&mut stream, "302 Found", "text/html; charset=utf-8", &location, b"");
        }
        _ => {
            let relative = path.trim_start_matches('/');
            let safe = !relative.is_empty()
                && !relative.contains('\\')
                && !relative.contains(':')
                && relative.split('/').all(|part| !part.is_empty() && part != ".." && part != ".");
            let file = match (&shared.static_dir, safe) {
                (Some(dir), true) => std::fs::read(dir.join(relative)).ok(),
                _ => None,
            };
            match file {
                Some(bytes) => respond(&mut stream, "200 OK", content_type(relative), "", &bytes),
                None if relative == "index.html" && shared.static_dir.is_none() => {
                    respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", NO_FRONT_END.as_bytes())
                }
                None => {
                    let body = Json::Object(vec![
                        ("error".to_string(), Json::Number(404.0, true)),
                        ("text".to_string(), Json::String("Endpoint not found".to_string())),
                    ]);
                    json(&mut stream, body);
                }
            }
        }
    }
}

/// The running web interface of one model (`GK_GUI` in Python).
///
/// The server stops when the value is dropped.
pub struct Gui {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    idle: Duration,
}

impl std::fmt::Debug for Gui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gui").field("url", &self.url()).finish()
    }
}

fn read_solution(m: &Gekko) -> Result<(Json, Json)> {
    let options = Json::parse(&std::fs::read_to_string(m.path().join("options.json"))?)?;
    let results = Json::parse(&std::fs::read_to_string(m.path().join("results.json"))?)?;
    Ok((options, results))
}

/// Open an address or a folder with the program the system uses for it.
fn open_with_system(target: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = if cfg!(target_os = "windows") {
        let mut c = Command::new("explorer");
        c.arg(target);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(target);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
}

fn open_in_browser(url: &str) {
    let _ = open_with_system(std::ffi::OsStr::new(url));
}

impl Gekko {
    /// Show the solved model in the browser (`m.GUI()` in Python). Keep
    /// the returned [`Gui`]: the page is served while it is alive. After a
    /// later solve call [`Gui::update`].
    pub fn gui(&self, options: GuiOptions) -> Result<Gui> {
        Gui::open(self, options)
    }

    /// Open the folder with the model's files in the file manager
    /// (`m.open_folder()` in Python).
    pub fn open_folder(&self) -> Result<()> {
        open_with_system(self.path().as_os_str())?;
        Ok(())
    }
}

impl Gui {
    /// Start the web interface for a model that has been solved
    /// (`m.GUI()` in Python). The solution is read from the model's
    /// `options.json` and `results.json`.
    ///
    /// Items are shown under the names they have in the model files
    /// (Python shows the names of the script's variables).
    pub fn open(m: &Gekko, options: GuiOptions) -> Result<Gui> {
        let mut items: Vec<(Kind, String)> = Vec::new();
        for p in &m.params {
            let kind = if matches!(p, ParamSlot::Param(_)) { Kind::Param } else { Kind::Adjustable };
            items.push((kind, p.base().name.clone()));
        }
        for v in &m.vars {
            let _: &VarSlot = v;
            items.push((Kind::Variable, v.base().name.clone()));
        }
        for i in &m.intermediates {
            items.push((Kind::Intermediate, i.name.clone()));
        }
        let (model_options, results) = read_solution(m)?;
        let mut state = State::new(items);
        state.load(&model_options, &results)?;

        let listener = match options.port {
            Some(port) => TcpListener::bind(("127.0.0.1", port))?,
            None => TcpListener::bind(("127.0.0.1", 8050)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?,
        };
        let port = listener.local_addr()?.port();
        let static_dir = options.static_dir.clone().or_else(find_static);
        let shared = Arc::new(Shared { state: Mutex::new(state), stop: AtomicBool::new(false), static_dir, port });
        let serving = shared.clone();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if serving.stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = stream {
                    let shared = serving.clone();
                    std::thread::spawn(move || serve(&shared, stream));
                }
            }
        });
        let gui = Gui { shared, thread: Some(thread), idle: options.idle };
        if options.open_browser {
            println!(
                "Opening display in default webbrowser at {}. \nClose display tab or type CTRL+C to exit.",
                gui.url()
            );
            open_in_browser(&gui.url());
        }
        Ok(gui)
    }

    /// Show the model's latest solution (`gui.update()` in Python). Call
    /// it after each solve of a model that is solved in cycles.
    pub fn update(&self, m: &Gekko) -> Result<()> {
        let (options, results) = read_solution(m)?;
        self.shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).update(&options, &results);
        Ok(())
    }

    /// The port the server listens on.
    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// The address of the page.
    pub fn url(&self) -> String {
        format!("http://localhost:{}/index.html", self.shared.port)
    }

    /// The folder the front end is served from, if it was found.
    pub fn static_dir(&self) -> Option<&Path> {
        self.shared.static_dir.as_deref()
    }

    /// Block until the page is closed: until the page has asked for data
    /// at least once and then not for the idle time of [`GuiOptions`].
    /// (Python ends the program at that point.)
    pub fn wait(&self) {
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let last = self.shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).last_request;
            if last.is_some_and(|at| at.elapsed() >= self.idle) {
                println!("Browser display closed. Exiting...");
                return;
            }
        }
    }

    /// Stop the server.
    pub fn stop(&mut self) {
        if self.shared.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        // wake the thread that waits for a connection
        let _ = TcpStream::connect(("127.0.0.1", self.shared.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Gui {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_written_with_sorted_keys() {
        let json = Json::parse(r#"{"b": [1, 2.5, NaN], "a": {"z": "q\"", "y": true, "x": null}}"#).unwrap();
        assert_eq!(to_json_text(&json), r#"{"a":{"x":null,"y":true,"z":"q\""},"b":[1,2.5,null]}"#);
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type("static/js/app.js"), "application/javascript");
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("x.unknown"), "application/octet-stream");
    }
}
