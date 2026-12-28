//! The web interface serves what the Python GUI serves. The expected JSON
//! was recorded from Python's `gk_gui.FlaskThread` over three solves
//! (`tools/freeze_gui.py`); the solution files of each solve are fixtures,
//! so no solver is needed here.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;

use common::fixture;
use gekko::gui::{Gui, GuiOptions};
use gekko::json::Json;
use gekko::prelude::*;

/// The model of `tools/freeze_gui.py`.
fn model() -> Gekko {
    let mut m = Gekko::named("gui").with_solver(gekko::Solver::Ipopt);
    m.remove_files_on_drop(true);
    m.set_time(linspace(0.0, 5.0, 6));
    let k = m.param(Init::value(2.0).named("k"));
    let gain = m.fv(Init::value(0.8).lb(0.1).ub(2.0).named("gain"));
    let u = m.mv(Init::value(0.0).lb(-5.0).ub(5.0).named("u"));
    let s = m.sv(Init::value(0.0).named("s"));
    let y = m.cv(Init::value(0.0).named("y"));
    let x = m.var(Init::value(0.5).named("x"));
    let rate = m.intermediate_named("rate", gain * u);
    m.equation((k * y.dt()).eq(-y + rate));
    m.equation(s.dt().eq(y - s));
    m.equation(x.dt().eq(-x));
    m.options.imode = 6;
    m
}

fn put_solution(m: &Gekko, step: &str) {
    for file in ["options.json", "results.json"] {
        std::fs::write(m.path().join(file), fixture("gui", &format!("{step}/{file}"))).unwrap();
    }
}

/// GET a path; returns (status line, headers, body).
fn get(port: u16, path: &str) -> (String, String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let split = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&bytes[..split]).into_owned();
    let (status, headers) = head.split_once("\r\n").unwrap_or((&head, ""));
    (status.to_string(), headers.to_string(), bytes[split + 4..].to_vec())
}

fn get_json(port: u16, path: &str) -> Json {
    let (status, headers, body) = get(port, path);
    assert_eq!(status, "HTTP/1.1 200 OK", "{path}");
    assert!(headers.contains("Access-Control-Allow-Origin: *"));
    assert!(headers.contains("Content-Type: application/json"));
    Json::parse(&String::from_utf8(body).unwrap()).unwrap()
}

/// Same JSON: same keys in any order, same lengths, numbers within 1e-12.
fn same(got: &Json, want: &Json, at: &str) {
    match (got, want) {
        (Json::Object(a), Json::Object(b)) => {
            let keys = |o: &[(String, Json)]| {
                let mut k: Vec<String> = o.iter().map(|(k, _)| k.clone()).collect();
                k.sort();
                k
            };
            assert_eq!(keys(a), keys(b), "keys at {at}");
            for (key, value) in b {
                same(got.get(key).unwrap(), value, &format!("{at}.{key}"));
            }
        }
        (Json::Array(a), Json::Array(b)) => {
            assert_eq!(a.len(), b.len(), "length at {at}");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                same(x, y, &format!("{at}[{i}]"));
            }
        }
        (Json::Number(a, _), Json::Number(b, _)) => {
            assert!((a - b).abs() <= 1e-12 * (1.0 + b.abs()), "{at}: {a} is not {b}");
        }
        (a, b) => assert_eq!(a, b, "{at}"),
    }
}

fn quiet() -> GuiOptions {
    GuiOptions { open_browser: false, port: Some(0), ..GuiOptions::default() }
}

#[test]
fn the_endpoints_serve_what_python_serves() {
    let m = model();
    put_solution(&m, "step1");
    let gui = Gui::open(&m, quiet()).unwrap();
    let port = gui.port();
    let expect = |step: &str, file: &str| Json::parse(&fixture("gui", &format!("{step}/{file}"))).unwrap();

    same(&get_json(port, "/poll"), &Json::parse(r#"{"updates": false}"#).unwrap(), "poll");
    same(&get_json(port, "/data"), &expect("step1", "data.json"), "step1 data");
    same(&get_json(port, "/get_options"), &expect("step1", "get_options.json"), "step1 options");

    for step in ["step2", "step3"] {
        put_solution(&m, step);
        gui.update(&m).unwrap();
        same(&get_json(port, "/poll"), &Json::parse(r#"{"updates": true}"#).unwrap(), "poll");
        same(&get_json(port, "/data"), &expect(step, "data.json"), &format!("{step} data"));
        // reading the data marks the update as seen
        same(&get_json(port, "/poll"), &Json::parse(r#"{"updates": false}"#).unwrap(), "poll");
        same(&get_json(port, "/get_options"), &expect(step, "get_options.json"), &format!("{step} options"));
    }
}

#[test]
fn pages_and_files_are_served() {
    let m = model();
    put_solution(&m, "step1");
    let folder = m.path().join("front");
    std::fs::create_dir_all(folder.join("static/js")).unwrap();
    std::fs::write(folder.join("index.html"), "<html>front</html>").unwrap();
    std::fs::write(folder.join("static/js/app.js"), "var a = 1;").unwrap();
    std::fs::write(m.path().join("secret.txt"), "not served").unwrap();
    let gui = Gui::open(&m, GuiOptions { static_dir: Some(folder.clone()), ..quiet() }).unwrap();
    let port = gui.port();
    assert_eq!(gui.url(), format!("http://localhost:{port}/index.html"));
    assert_eq!(gui.static_dir(), Some(folder.as_path()));

    let (status, headers, _) = get(port, "/");
    assert_eq!(status, "HTTP/1.1 302 Found");
    assert!(headers.contains(&format!("Location: http://localhost:{port}/index.html")));

    let (status, headers, body) = get(port, "/index.html");
    assert_eq!((status.as_str(), body.as_slice()), ("HTTP/1.1 200 OK", b"<html>front</html>".as_slice()));
    assert!(headers.contains("Content-Type: text/html"));
    let (_, headers, body) = get(port, "/static/js/app.js?v=1");
    assert_eq!(body, b"var a = 1;");
    assert!(headers.contains("Content-Type: application/javascript"));

    // nothing outside the folder, and Python's answer for an unknown path
    for path in ["/../secret.txt", "/static/../../secret.txt", "/missing.js", "/C:/Windows/win.ini"] {
        let reply = get_json(port, path);
        same(&reply, &Json::parse(r#"{"error": 404, "text": "Endpoint not found"}"#).unwrap(), path);
    }
}

#[test]
fn the_server_stops() {
    let m = model();
    put_solution(&m, "step1");
    let mut gui = Gui::open(&m, quiet()).unwrap();
    let port = gui.port();
    get_json(port, "/poll");
    gui.stop();
    gui.stop();
    drop(gui);
    // the port is free again
    std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
}

#[test]
fn wait_returns_when_the_page_stops_asking() {
    let m = model();
    put_solution(&m, "step1");
    let gui = Gui::open(&m, GuiOptions { idle: std::time::Duration::from_millis(300), ..quiet() }).unwrap();
    get_json(gui.port(), "/poll");
    let started = std::time::Instant::now();
    gui.wait();
    assert!(started.elapsed() >= std::time::Duration::from_millis(250));
}

#[test]
fn a_model_without_a_solution_is_an_error() {
    let m = model();
    assert!(Gui::open(&m, quiet()).is_err());
}
