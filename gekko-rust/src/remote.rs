//! Solving on an APMonitor server (`GEKKO(remote=True)` in Python).
//!
//! The model files are sent line by line to `<server>/online/apm_line.php`
//! and the solution files are fetched from the application's folder on the
//! server. Addresses that start with `http://` work in every build. For
//! `https://`, which the public server uses, build with the feature
//! `remote`:
//!
//! ```toml
//! gekko-rust = { version = "0.1", features = ["remote"] }
//! ```

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

use crate::error::{GekkoError, Result};
use crate::model::Gekko;
use crate::options::Solver;
use crate::solve::SolveArgs;

fn remote_error(text: impl Into<String>) -> GekkoError {
    GekkoError::Remote(text.into())
}

/// Percent-encode as Python's `urllib.parse.quote_plus`.
pub fn quote_plus(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3 / 2);
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

struct Url {
    host: String,
    port: u16,
    path: String,
}

fn parse_http(url: &str) -> Result<Url> {
    let rest = url.strip_prefix("http://").ok_or_else(|| remote_error(format!("not an http address: {url}")))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| remote_error(format!("bad port in {url}")))?),
        None => (authority, 80),
    };
    Ok(Url { host: host.to_string(), port, path: path.to_string() })
}

/// Send a request over plain HTTP and return a reader of the answer's body.
fn plain_http(url: &str, body: Option<&[u8]>) -> Result<Box<dyn Read>> {
    let target = parse_http(url)?;
    let mut stream = TcpStream::connect((target.host.as_str(), target.port))?;
    // HTTP/1.0: the answer is not chunked and ends when the server closes
    let mut request = format!(
        "{} {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: GEKKO\r\nAccept: */*\r\nConnection: close\r\n",
        if body.is_some() { "POST" } else { "GET" },
        target.path,
        target.host
    );
    if let Some(body) = body {
        request.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes())?;
    if let Some(body) = body {
        stream.write_all(body)?;
    }
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader.read_line(&mut status)?;
    let code: u16 = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
    }
    if !(200..300).contains(&code) {
        return Err(remote_error(format!("HTTP status {} from {url}", status.trim())));
    }
    Ok(Box::new(reader))
}

#[cfg(feature = "remote")]
fn https(url: &str, body: Option<&[u8]>) -> Result<Box<dyn Read>> {
    let answer = match body {
        Some(body) => ureq::post(url)
            .header("User-Agent", "GEKKO")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body),
        None => ureq::get(url).header("User-Agent", "GEKKO").call(),
    };
    let answer = answer.map_err(|err| remote_error(err.to_string()))?;
    Ok(Box::new(answer.into_body().into_reader()))
}

#[cfg(not(feature = "remote"))]
fn https(url: &str, _body: Option<&[u8]>) -> Result<Box<dyn Read>> {
    Err(GekkoError::Unsupported(format!(
        "{url}: https needs the feature `remote` of gekko-rust (features = [\"remote\"]). Addresses that start with http:// work without it."
    )))
}

fn request(url: &str, body: Option<&[u8]>) -> Result<Box<dyn Read>> {
    if url.starts_with("https://") {
        https(url, body)
    } else {
        plain_http(url, body)
    }
}

fn app_name(app: &str) -> String {
    app.to_lowercase().replace(' ', "")
}

/// Send one line to the server (`cmd` in Python's `apm` module).
///
/// For the line `solve` the server's output is read line by line, shown
/// when `disp` is true, and the text from `@error` on is returned when
/// `debug` is 1 or more. For any other line the server's answer is returned.
pub fn cmd(server: &str, app: &str, line: &str, disp: bool, debug: u8) -> Result<String> {
    let url = format!("{}/online/apm_line.php", server.trim());
    let run = || -> Result<String> {
        let params = format!("p={}&a={}", quote_plus(&app_name(app)), quote_plus(line));
        let reader = request(&url, Some(params.as_bytes()))?;
        if line != "solve" {
            let mut bytes = Vec::new();
            let mut reader = reader;
            reader.read_to_end(&mut bytes)?;
            return Ok(String::from_utf8_lossy(&bytes).into_owned());
        }
        let mut apm_error = String::new();
        let mut record_error = false;
        let mut reader = BufReader::new(reader);
        let mut raw: Vec<u8> = Vec::new();
        loop {
            raw.clear();
            if reader.read_until(b'\n', &mut raw)? == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&raw);
            let text = text.trim_end_matches('\n');
            if disp {
                println!("{text}");
            }
            if debug >= 1 {
                if text.contains("@error") {
                    record_error = true;
                }
                if record_error {
                    apm_error.push_str(text);
                    apm_error.push('\n');
                }
            }
        }
        Ok(apm_error)
    };
    run().map_err(|err| match err {
        GekkoError::Unsupported(text) => GekkoError::Unsupported(text),
        other => remote_error(format!("APMonitor command failed at {url}: {other}")),
    })
}

/// The address the server sees for this client (`get_ip` in Python).
pub fn get_ip(server: &str) -> Result<String> {
    let url = format!("{}/ip.php", server.trim());
    let mut text = String::new();
    request(&url, None)?.read_to_string(&mut text)?;
    Ok(text.trim().to_string())
}

/// Fetch a file of an application from the server (`get_file` in Python).
pub fn get_file(server: &str, app: &str, filename: &str) -> Result<Vec<u8>> {
    let ip = get_ip(server)?;
    let url = format!("{}/online/{}_{}/{}", server.trim(), ip, app_name(app), filename);
    let mut bytes = Vec::new();
    request(&url, None)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Gekko {
    fn remote_cmd(&self, line: &str) -> Result<String> {
        cmd(&self.server, &self.name, line, false, 1)
    }

    fn fetch(&self, file: &str) -> Result<()> {
        let bytes = get_file(&self.server, &self.name, file)?;
        let text = String::from_utf8_lossy(&bytes).replace('\r', "");
        std::fs::write(self.path.join(file), text)?;
        Ok(())
    }

    /// Send the files to the server, solve there and fetch the solution.
    pub(crate) fn solve_remote(&mut self, args: SolveArgs) -> Result<()> {
        if self.options.solver == Solver::Cpopt {
            return Err(GekkoError::Model(
                "CPOPT (SOLVER=3) requires a local model. IPOPT is SOLVER=5 in GEKKO 2.0.0 and newer.".to_string(),
            ));
        }
        if !self.remote_cleared {
            // anything an earlier application of this name left on the server
            self.remote_cmd("clear all")?;
            self.remote_cleared = true;
        }
        let read = |m: &Gekko, file: String| std::fs::read_to_string(m.path.join(file));
        self.remote_cmd("clear apm")?;
        self.remote_cmd("clear csv")?;
        self.remote_cmd("clear meas")?;
        let model = read(self, format!("{}.apm", self.name))?;
        self.remote_cmd(&format!(" {model}"))?;
        for extension in ["csv", "info"] {
            if let Ok(text) = read(self, format!("{}.{extension}", self.name)) {
                self.remote_cmd(&format!("{extension} {text}"))?;
            }
        }
        let dbs = read(self, "measurements.dbs".to_string())?;
        self.remote_cmd(&format!("meas {dbs}"))?;
        if let Some((file, text)) = self.solver_options_file()? {
            self.remote_cmd(&format!(" File {file}\n{text}\nEnd File\n"))?;
        }
        for file in self.extra_files.clone() {
            let data = read(self, file.clone())?;
            self.remote_cmd(&format!(" File {file}\n{data}End File \n"))?;
        }
        let response = cmd(&self.server, &self.name, "solve", args.disp, args.debug)?;
        self.output = response.clone();
        if args.debug >= 1 && response.contains("@error") {
            return Err(GekkoError::Apm(response));
        }
        let fetch_all = |m: &Gekko| -> Result<()> {
            m.fetch("results.json")?;
            m.fetch("options.json")?;
            if m.options.csv_write >= 1 {
                m.fetch("results.csv")?;
                if m.options.csv_write > 1 {
                    m.fetch("results_all.csv")?;
                }
            }
            Ok(())
        };
        fetch_all(self).map_err(|err| {
            remote_error(format!(
                "No solution or server unreachable.\n  Show errors with m.solve(Disp::On).\n  Try a local solve with Gekko::new().\n  Server: {}\n  Error: {}",
                self.server, err
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding_is_pythons() {
        assert_eq!(quote_plus("clear all"), "clear+all");
        assert_eq!(quote_plus("a=b&c\n\t(x)^2*y/z+1"), "a%3Db%26c%0A%09%28x%29%5E2%2Ay%2Fz%2B1");
        assert_eq!(quote_plus("gk_model0-1.~"), "gk_model0-1.~");
        assert_eq!(quote_plus("é"), "%C3%A9");
    }

    #[test]
    fn addresses_are_parsed() {
        let url = parse_http("http://127.0.0.1:8080/online/apm_line.php").unwrap();
        assert_eq!((url.host.as_str(), url.port, url.path.as_str()), ("127.0.0.1", 8080, "/online/apm_line.php"));
        let url = parse_http("http://example.test").unwrap();
        assert_eq!((url.host.as_str(), url.port, url.path.as_str()), ("example.test", 80, "/"));
        assert!(parse_http("ftp://x").is_err());
    }
}
