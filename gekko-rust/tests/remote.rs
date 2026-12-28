//! Remote solves, against a stand-in for the APMonitor server that runs in
//! this process: the requests the model sends are compared with the
//! requests Python GEKKO sends, and the solution files the stand-in
//! returns are loaded as after a local solve.

mod common;
mod models;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use common::{assert_same_solution, fixture};
use gekko::prelude::*;

/// What the stand-in received: (method, path, value of `p`, value of `a`).
type Log = Arc<Mutex<Vec<(String, String, String, String)>>>;

fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
                i += 2;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

fn answer(mut stream: TcpStream, log: &Log, solve_output: &str) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut length = 0;
    let mut agent = String::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        if header.trim().is_empty() {
            break;
        }
        let lower = header.to_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if lower.starts_with("user-agent:") {
            agent = header["user-agent:".len()..].trim().to_string();
        }
    }
    assert_eq!(agent, "GEKKO", "Python sends this User-Agent");
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = String::from_utf8(body).unwrap();
    let field = |key: &str| {
        body.split('&').find_map(|pair| pair.strip_prefix(&format!("{key}="))).map(unquote).unwrap_or_default()
    };
    let (app, line) = (field("p"), field("a"));
    let reply: Option<String> = if path == "/online/apm_line.php" {
        Some(if line == "solve" { solve_output.to_string() } else { "ok".to_string() })
    } else if path == "/ip.php" {
        Some(" 10.1.2.3\n".to_string())
    } else if let Some(file) = path.strip_prefix("/online/10.1.2.3_hs71/") {
        match file {
            // the server's files have Windows line endings
            "results.json" | "options.json" => Some(fixture("hs71", file).replace('\n', "\r\n")),
            "results.csv" => Some("v1,1.0\r\n".to_string()),
            _ => None,
        }
    } else {
        None
    };
    log.lock().unwrap().push((method, path, app, line));
    let text = match reply {
        Some(body) => format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body),
        None => "HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string(),
    };
    stream.write_all(text.as_bytes()).unwrap();
}

/// Start the stand-in. Returns its address and the log of requests.
fn server(solve_output: &'static str) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            answer(stream, &seen, solve_output);
        }
    });
    (address, log)
}

fn remote_hs71(address: &str) -> models::Hs71 {
    let mut m = Gekko::builder().remote(true).server(address).name("hs71").build().unwrap();
    m.remove_files_on_drop(true);
    models::hs71_in(m)
}

#[test]
fn a_remote_solve_sends_what_python_sends_and_loads_the_solution() {
    let (address, log) = server(" APMonitor\n Successful solution\n");
    let models::Hs71 { mut m, x } = remote_hs71(&address);
    m.solver_options = vec!["max_iter 100".to_string(), "tol 1e-8".to_string()];
    m.solve(Disp::Off).unwrap();

    let shared = log;
    let log = shared.lock().unwrap().clone();
    assert!(log.iter().filter(|r| r.0 == "POST").all(|r| r.1 == "/online/apm_line.php" && r.2 == "hs71"));
    let lines: Vec<&str> = log.iter().filter(|r| r.0 == "POST").map(|r| r.3.as_str()).collect();
    let model = fixture("hs71", "hs71.apm");
    let dbs = std::fs::read_to_string(m.path().join("measurements.dbs")).unwrap();
    let want: Vec<String> = vec![
        "clear all".to_string(),
        "clear apm".to_string(),
        "clear csv".to_string(),
        "clear meas".to_string(),
        format!(" {model}"),
        format!("csv {}", fixture("hs71", "hs71.csv")),
        format!("info {}", fixture("hs71", "hs71.info")),
        format!("meas {dbs}"),
        " File ipopt.opt\nmax_iter 100\ntol 1e-8\n\nEnd File\n".to_string(),
        "solve".to_string(),
    ];
    assert_eq!(lines, want.iter().map(String::as_str).collect::<Vec<_>>());
    let gets: Vec<&str> = log.iter().filter(|r| r.0 == "GET").map(|r| r.1.as_str()).collect();
    assert_eq!(
        gets,
        [
            "/ip.php",
            "/online/10.1.2.3_hs71/results.json",
            "/ip.php",
            "/online/10.1.2.3_hs71/options.json",
            "/ip.php",
            "/online/10.1.2.3_hs71/results.csv"
        ]
    );
    // no solver option file is written for a remote solve
    assert!(!m.path().join("ipopt.opt").exists());
    assert_same_solution(&m, "hs71", &[("v1", &m[x[0]].value), ("v4", &m[x[3]].value)]);
    assert_eq!(m.options.appstatus, 1);

    // the second solve does not clear the whole application again
    m.solve(Disp::Off).unwrap();
    let clears = shared.lock().unwrap().iter().filter(|r| r.3 == "clear all").count();
    assert_eq!(clears, 1);
}

#[test]
fn an_error_from_the_server_is_returned() {
    let (address, _log) = server(" APMonitor\n @error: Equation Definition\n Equation without an equality (=) or inequality (>,<)\n STOPPING...\n");
    let models::Hs71 { mut m, .. } = remote_hs71(&address);
    let err = m.solve(Disp::Off).unwrap_err();
    match err {
        GekkoError::Apm(text) => {
            assert!(text.starts_with(" @error: Equation Definition\n"), "{text:?}");
            assert!(text.ends_with(" STOPPING...\n"));
        }
        other => panic!("expected an APM error, got {other:?}"),
    }
}

#[test]
fn cpopt_is_refused_for_a_remote_model() {
    let (address, log) = server("");
    let models::Hs71 { mut m, .. } = remote_hs71(&address);
    m.options.solver = Solver::Cpopt;
    let err = m.solve(Disp::Off).unwrap_err();
    assert_eq!(err.to_string(), "CPOPT (SOLVER=3) requires a local model. IPOPT is SOLVER=5 in GEKKO 2.0.0 and newer.");
    assert!(log.lock().unwrap().is_empty(), "nothing is sent");
}

#[test]
fn a_server_that_is_not_there_is_reported() {
    // a port that nothing listens on
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let address = format!("http://127.0.0.1:{port}");
    let models::Hs71 { mut m, .. } = remote_hs71(&address);
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Remote(_)), "{err:?}");
    assert!(err.to_string().contains(&format!("APMonitor command failed at {address}/online/apm_line.php")), "{err}");
}

#[cfg(not(feature = "remote"))]
#[test]
fn https_without_the_feature_says_how_to_get_it() {
    let mut m = Gekko::builder().remote(true).name("hs71").build().unwrap();
    m.remove_files_on_drop(true);
    assert_eq!(m.server(), "https://byu.apmonitor.com");
    let models::Hs71 { mut m, .. } = models::hs71_in(m);
    let err = m.solve(Disp::Off).unwrap_err();
    assert!(matches!(err, GekkoError::Unsupported(_)), "{err:?}");
    assert!(err.to_string().contains("features = [\"remote\"]"));
}

#[test]
fn the_apm_functions_work_on_their_own() {
    let (address, log) = server("line one\n @error: bad\nmore\n");
    assert_eq!(gekko::remote::get_ip(&address).unwrap(), "10.1.2.3");
    assert_eq!(gekko::remote::cmd(&address, "HS 71", "clear all", false, 1).unwrap(), "ok");
    assert_eq!(gekko::remote::cmd(&address, "hs71", "solve", false, 1).unwrap(), " @error: bad\nmore\n");
    assert_eq!(gekko::remote::cmd(&address, "hs71", "solve", false, 0).unwrap(), "");
    let file = gekko::remote::get_file(&address, "HS 71", "results.csv").unwrap();
    assert_eq!(file, b"v1,1.0\r\n");
    assert!(gekko::remote::get_file(&address, "hs71", "missing.txt").is_err());
    assert_eq!(log.lock().unwrap()[1].2, "hs71", "the application name is lower case without spaces");
}
