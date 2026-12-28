//! `gekko::support`: the support agent.
//!
//! Nothing here reaches the support server. The agent is driven
//!
//! * through a transport that lives in this file, replaying the
//!   conversations that tools/freeze_support.py recorded from Python's
//!   agent (with Python's `websockets` module replaced by a stand-in), and
//! * through the WebSocket transport against servers that this file
//!   starts on 127.0.0.1.
#![cfg(feature = "support")]

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gekko::json::Json;
use gekko::support::{support_reference, Agent, Connection, Transport, WebSocketTransport, SUPPORT_URI};
use gekko::GekkoError;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::Message;

// ------------------------------------------------- a transport in memory

/// What a transport was asked to do.
#[derive(Default)]
struct Log {
    connects: Vec<String>,
    sent: Vec<String>,
}

/// Plays back the parts of an answer, or fails.
struct Replay {
    log: std::rc::Rc<std::cell::RefCell<Log>>,
    chunks: Vec<String>,
    fail_connect: bool,
    fail_send: bool,
    /// Fail after this many parts.
    fail_after: Option<usize>,
}

impl Replay {
    fn new(chunks: &[&str]) -> Replay {
        Replay {
            log: Default::default(),
            chunks: chunks.iter().map(|c| c.to_string()).collect(),
            fail_connect: false,
            fail_send: false,
            fail_after: None,
        }
    }
}

struct ReplayConnection {
    log: std::rc::Rc<std::cell::RefCell<Log>>,
    chunks: std::collections::VecDeque<String>,
    fail_send: bool,
    fail_after: Option<usize>,
    given: usize,
}

impl Transport for Replay {
    fn connect(&mut self, uri: &str) -> Result<Box<dyn Connection>, GekkoError> {
        self.log.borrow_mut().connects.push(uri.to_string());
        if self.fail_connect {
            return Err(GekkoError::Remote("certificate verify failed (played back)".to_string()));
        }
        Ok(Box::new(ReplayConnection {
            log: self.log.clone(),
            chunks: self.chunks.iter().cloned().collect(),
            fail_send: self.fail_send,
            fail_after: self.fail_after,
            given: 0,
        }))
    }
}

impl Connection for ReplayConnection {
    fn send(&mut self, text: &str) -> Result<(), GekkoError> {
        if self.fail_send {
            return Err(GekkoError::Remote("not sent".to_string()));
        }
        self.log.borrow_mut().sent.push(text.to_string());
        Ok(())
    }

    fn recv(&mut self) -> Result<Option<String>, GekkoError> {
        if self.fail_after == Some(self.given) {
            return Err(GekkoError::Remote("the connection broke".to_string()));
        }
        self.given += 1;
        Ok(self.chunks.pop_front())
    }
}

fn strings(value: &Json) -> Vec<String> {
    value.as_array().unwrap().iter().map(|item| item.as_str().unwrap().to_string()).collect()
}

fn pairs(value: &Json) -> Vec<(String, String)> {
    (value.as_array().unwrap().iter())
        .map(|pair| {
            let pair = strings(pair);
            (pair[0].clone(), pair[1].clone())
        })
        .collect()
}

fn with_reference(message: &str) -> String {
    format!("{}\n\n{message}", support_reference())
}

fn cases() -> Json {
    Json::parse(&common::fixture("support_conversation", "cases.json")).unwrap()
}

/// Each conversation that Python's agent held is held again: the message
/// sent for each question, the parts given out, the answer returned and
/// the conversation kept are Python's.
#[test]
fn conversations_are_held_as_python_holds_them() {
    let cases = cases();
    // the fixture holds the reference once, and a mark for it in each message
    assert_eq!(support_reference(), cases.get("reference").unwrap().as_str().unwrap());
    let mut steps_compared = 0;
    for conversation in cases.get("conversations").unwrap().as_array().unwrap() {
        let context_size = conversation.get("context_size").unwrap().as_f64().map(|n| n as usize);
        if context_size == Some(0) {
            continue; // Python sends the whole conversation then: see the next test
        }
        let mut agent = match context_size {
            Some(size) => Agent::with_context_size(size),
            None => Agent::new(),
        };
        for step in conversation.get("steps").unwrap().as_array().unwrap() {
            let question = step.get("question").unwrap().as_str().unwrap();
            let chunks = strings(step.get("chunks").unwrap());
            let mut transport = Replay::new(&chunks.iter().map(String::as_str).collect::<Vec<_>>());
            let log = transport.log.clone();
            let mut given = Vec::new();
            let answer = agent.ask_with(&mut transport, question, |chunk| given.push(chunk.to_string())).unwrap();
            let at = format!("context_size {context_size:?}, question {question:?}");
            // one connection to the address of Python, one message
            let connects = step.get("connects").unwrap().as_array().unwrap();
            assert_eq!(connects.len(), 1);
            assert_eq!(log.borrow().connects, [connects[0].get("uri").unwrap().as_str().unwrap()], "{at}");
            let sent: Vec<String> =
                log.borrow().sent.iter().map(|text| text.replace(support_reference(), "<REFERENCE>")).collect();
            assert_eq!(sent, strings(step.get("sent").unwrap()), "{at}");
            // every part is given out as it arrives: together they are what Python printed
            assert_eq!(given, chunks, "{at}");
            assert_eq!(given.concat(), step.get("printed").unwrap().as_str().unwrap(), "{at}");
            assert_eq!(answer, step.get("answer").unwrap().as_str().unwrap(), "{at}");
            assert_eq!(agent.history(), pairs(step.get("context").unwrap()), "{at}");
            assert_eq!(agent.context, agent.history());
            assert_eq!(agent.build_context("next"), step.get("built").unwrap().as_str().unwrap(), "{at}");
            steps_compared += 1;
        }
    }
    assert_eq!(steps_compared, 36);
}

/// With `context_size` 0 Python sends the whole conversation
/// (`context[-0:]`). This crate sends the question alone.
#[test]
fn context_size_zero_sends_the_question_alone() {
    let cases = cases();
    let conversation = (cases.get("conversations").unwrap().as_array().unwrap().iter())
        .find(|c| c.get("context_size").unwrap().as_f64() == Some(0.0))
        .unwrap();
    let mut agent = Agent::with_context_size(0);
    for (i, step) in conversation.get("steps").unwrap().as_array().unwrap().iter().enumerate() {
        let question = step.get("question").unwrap().as_str().unwrap();
        let mut transport = Replay::new(&["an answer"]);
        let log = transport.log.clone();
        agent.ask_with(&mut transport, question, |_| {}).unwrap();
        assert_eq!(log.borrow().sent, [with_reference(&format!("### New Question: {question}"))]);
        // what Python sent holds every earlier question
        let python = &strings(step.get("sent").unwrap())[0];
        assert_eq!(python.matches("### Prior Question for Context: ").count(), i);
        assert_eq!(agent.history().len(), i + 1);
    }
}

/// A connection that fails is an error, and is not tried a second time.
/// Python connects again without verifying the certificate: the record of
/// that is in the fixture, and is not what this crate does.
#[test]
fn a_failed_connection_is_an_error_and_is_not_tried_again() {
    let cases = cases();
    // Python: the second connection does not verify, and the question goes out over it
    let retried = &cases.get("python_retry_without_verification").unwrap().get("steps").unwrap().as_array().unwrap()[1];
    let connects = retried.get("connects").unwrap().as_array().unwrap();
    assert_eq!(connects.len(), 2);
    assert_eq!(connects[1].get("unverified"), Some(&Json::Bool(true)));
    assert_eq!(strings(retried.get("sent").unwrap()).len(), 1);
    let both = cases.get("python_both_connections_fail").unwrap();
    assert_eq!(both.get("connects").unwrap().as_array().unwrap().len(), 2);

    // here: one connection, the error, nothing sent, the conversation as it was
    let mut agent = Agent::new();
    agent.context.push(("before".to_string(), "kept".to_string()));
    let mut transport = Replay::new(&["never sent"]);
    transport.fail_connect = true;
    let log = transport.log.clone();
    let mut given = Vec::new();
    let error = agent.ask_with(&mut transport, "a question", |chunk| given.push(chunk.to_string())).unwrap_err();
    assert_eq!(error.to_string(), both.get("error").unwrap().get("message").unwrap().as_str().unwrap());
    assert_eq!(log.borrow().connects, [SUPPORT_URI]);
    assert!(log.borrow().sent.is_empty());
    assert!(given.is_empty());
    assert_eq!(agent.history(), [("before".to_string(), "kept".to_string())]);

    // a question that cannot be sent
    let mut transport = Replay::new(&["never sent"]);
    transport.fail_send = true;
    let log = transport.log.clone();
    assert!(agent.ask_with(&mut transport, "a question", |_| {}).is_err());
    assert_eq!(log.borrow().connects.len(), 1);
    assert_eq!(agent.history().len(), 1);

    // a connection that breaks in the middle of the answer: the parts so far
    // were given out, the answer is not kept, and the question is not sent again
    let mut transport = Replay::new(&["one ", "two ", "three"]);
    transport.fail_after = Some(2);
    let log = transport.log.clone();
    let mut given = Vec::new();
    let error = agent.ask_with(&mut transport, "a question", |chunk| given.push(chunk.to_string())).unwrap_err();
    assert!(matches!(error, GekkoError::Remote(_)));
    assert_eq!(given, ["one ", "two "]);
    assert_eq!(log.borrow().connects.len(), 1);
    assert_eq!(log.borrow().sent.len(), 1);
    assert_eq!(agent.history().len(), 1);

    // and the agent works afterwards
    let mut transport = Replay::new(&["fine"]);
    assert_eq!(agent.ask_with(&mut transport, "again", |_| {}).unwrap(), "fine");
    assert_eq!(agent.history().len(), 2);
}

#[test]
fn an_agent_starts_as_python_s_does() {
    let agent = Agent::new();
    assert_eq!(agent, Agent::default());
    assert_eq!(agent.context_size, 3);
    assert!(agent.context.is_empty());
    assert!(agent.history().is_empty());
    assert_eq!(agent.uri(), "wss://hedengren.net/apmchat");
    assert_eq!(Agent::with_context_size(7).context_size, 7);
    assert_eq!(Agent::new().with_uri("ws://127.0.0.1:1/x").uri(), "ws://127.0.0.1:1/x");
    let transport = WebSocketTransport::default();
    assert_eq!(transport.connect_timeout, Duration::from_secs(10));
    assert_eq!(transport.read_timeout, Some(Duration::from_secs(120)));
    assert_eq!(transport.idle_timeout, Duration::from_secs(3));
}

// ------------------------------------------- WebSocket servers on 127.0.0.1

/// What a server of this file does with the one connection it accepts.
#[derive(Clone)]
enum Play {
    /// Send the parts, then close the regular way.
    Parts(Vec<&'static str>),
    /// Send a part, a ping and a part, then close without a code.
    PingBetween,
    /// Send a binary message.
    Binary,
    /// Send a part, then close with the code of a server error.
    ServerError,
    /// Send a part, then drop the connection without closing it.
    Drop,
    /// Send the parts, then nothing: what the support server does.
    Stall(Vec<&'static str>),
}

/// Start a WebSocket server on a free port of 127.0.0.1. Gives its
/// address and a channel with the first message of each connection.
fn server(play: Play) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("ws://{}/gekko", listener.local_addr().unwrap());
    let (questions, received) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let Ok(mut socket) = tungstenite::accept(stream) else { continue };
            let Ok(question) = socket.read() else { continue };
            if questions.send(question.to_text().unwrap_or("").to_string()).is_err() {
                break;
            }
            let close = |socket: &mut tungstenite::WebSocket<TcpStream>, frame: Option<CloseFrame>| {
                let _ = socket.close(frame);
                // read until the other side has closed too
                while socket.read().is_ok() {}
            };
            match play.clone() {
                Play::Parts(parts) => {
                    for part in parts {
                        socket.send(Message::text(part)).unwrap();
                    }
                    close(&mut socket, Some(CloseFrame { code: CloseCode::Normal, reason: "".into() }));
                }
                Play::PingBetween => {
                    socket.send(Message::text("before ")).unwrap();
                    socket.send(Message::Ping(vec![1, 2, 3].into())).unwrap();
                    socket.send(Message::text("after")).unwrap();
                    close(&mut socket, None);
                }
                Play::Binary => {
                    socket.send(Message::text("text ")).unwrap();
                    socket.send(Message::binary(vec![0u8, 159, 146, 150])).unwrap();
                    close(&mut socket, None);
                }
                Play::ServerError => {
                    socket.send(Message::text("partial ")).unwrap();
                    close(&mut socket, Some(CloseFrame { code: CloseCode::Error, reason: "overloaded".into() }));
                }
                Play::Drop => {
                    socket.send(Message::text("partial ")).unwrap();
                    drop(socket);
                }
                Play::Stall(parts) => {
                    for part in parts {
                        socket.send(Message::text(part)).unwrap();
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        }
    });
    (address, received)
}

fn fast() -> WebSocketTransport {
    WebSocketTransport {
        connect_timeout: Duration::from_secs(10),
        read_timeout: Some(Duration::from_secs(20)),
        idle_timeout: Duration::from_secs(1),
    }
}

#[test]
fn an_answer_is_put_together_from_a_websocket() {
    let (address, received) = server(Play::Parts(vec!["Use ", "the `ub` ", "", "argument \u{2603}", "\n"]));
    let mut agent = Agent::with_context_size(1).with_uri(address);
    let mut given = Vec::new();
    let answer = agent.ask_with(&mut fast(), "How do I set a bound?", |chunk| given.push(chunk.to_string())).unwrap();
    assert_eq!(answer, "Use the `ub` argument \u{2603}\n");
    assert_eq!(given, ["Use ", "the `ub` ", "", "argument \u{2603}", "\n"]);
    assert_eq!(received.recv().unwrap(), with_reference("### New Question: How do I set a bound?"));
    // the next question takes the answer along, on a new connection
    let answer = agent.ask_with(&mut fast(), "And \u{00b0}C?", |_| {}).unwrap();
    assert_eq!(answer, "Use the `ub` argument \u{2603}\n");
    assert_eq!(
        received.recv().unwrap(),
        with_reference(
            "### Prior Question for Context: How do I set a bound? ### Prior Answer for Context: \
             Use the `ub` argument \u{2603}\n\n\n### New Question: And \u{00b0}C?"
        )
    );
    assert_eq!(agent.history().len(), 2);

    // a ping between two parts is not a part, and a close without a code ends the answer
    let (address, _received) = server(Play::PingBetween);
    let mut agent = Agent::new().with_uri(address);
    assert_eq!(agent.ask_with(&mut fast(), "q", |_| {}).unwrap(), "before after");

    // a server that answers with nothing
    let (address, _received) = server(Play::Parts(vec![]));
    let mut agent = Agent::new().with_uri(address);
    assert_eq!(agent.ask_with(&mut fast(), "q", |_| {}).unwrap(), "");
    assert_eq!(agent.history(), [("q".to_string(), String::new())]);
}

#[test]
fn a_broken_websocket_is_an_error() {
    let failure = |play: Play, read_timeout: u64| {
        let (address, received) = server(play);
        let mut agent = Agent::new().with_uri(address);
        let mut transport = fast();
        transport.read_timeout = Some(Duration::from_secs(read_timeout));
        let mut given = Vec::new();
        let error = agent.ask_with(&mut transport, "q", |chunk| given.push(chunk.to_string())).unwrap_err();
        assert!(agent.history().is_empty());
        assert_eq!(received.recv().unwrap(), with_reference("### New Question: q"));
        // the question was sent once
        assert!(received.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(matches!(error, GekkoError::Remote(_)), "{error:?}");
        (error.to_string(), given)
    };
    let (message, given) = failure(Play::Binary, 20);
    assert_eq!(message, "The connection to the support server broke: the server sent a binary message");
    assert_eq!(given, ["text "]);
    let (message, given) = failure(Play::ServerError, 20);
    assert_eq!(message, "The connection to the support server broke: closed with code 1011 overloaded");
    assert_eq!(given, ["partial "]);
    let (message, given) = failure(Play::Drop, 20);
    assert!(message.starts_with("The connection to the support server broke: "), "{message}");
    assert_eq!(given, ["partial "]);
    let started = Instant::now();
    // white space is not yet an answer
    let (message, given) = failure(Play::Stall(vec!["\n"]), 1);
    assert_eq!(message, "The connection to the support server broke: no answer within 1 seconds");
    assert_eq!(given, ["\n"]);
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// The support server keeps the connection open after an answer.
#[test]
fn an_answer_ends_with_silence_or_a_mark() {
    let started = Instant::now();
    let (address, _received) = server(Play::Stall(vec!["\n\nUse ", "CPOPT."]));
    let mut agent = Agent::new().with_uri(address);
    assert_eq!(agent.ask_with(&mut fast(), "q", |_| {}).unwrap(), "\n\nUse CPOPT.");
    assert_eq!(agent.history().len(), 1);
    assert!(started.elapsed() < Duration::from_secs(4));

    let mut transport = Replay::new(&["one", "[DONE]", "not part of the answer"]);
    let mut given = Vec::new();
    let answer = Agent::new().ask_with(&mut transport, "q", |chunk| given.push(chunk.to_string())).unwrap();
    assert_eq!(answer, "one");
    assert_eq!(given, ["one"]);
}

#[test]
fn a_server_that_cannot_be_reached_is_an_error() {
    // a port of this computer that nothing listens on
    let free = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut agent = Agent::new().with_uri(format!("ws://127.0.0.1:{free}/gekko"));
    let mut transport = WebSocketTransport { connect_timeout: Duration::from_secs(3), read_timeout: None, ..WebSocketTransport::default() };
    let error = agent.ask_with(&mut transport, "q", |_| {}).unwrap_err();
    let message = error.to_string();
    assert!(message.starts_with(&format!("Could not connect to the support server ws://127.0.0.1:{free}/gekko: ")), "{message}");
    assert!(agent.history().is_empty());
    // an address that is no WebSocket address
    for uri in ["http://127.0.0.1/gekko", "127.0.0.1", ""] {
        let mut agent = Agent::new().with_uri(uri);
        let error = agent.ask_with(&mut transport, "q", |_| {}).unwrap_err();
        assert!(error.to_string().starts_with("Could not connect to the support server"), "{uri}: {error}");
    }
    // a server that is not a WebSocket server
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let mut agent = Agent::new().with_uri(format!("ws://127.0.0.1:{port}/gekko"));
    let error = agent.ask_with(&mut transport, "q", |_| {}).unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
}

/// A `wss` address whose server does not prove who it is: the error is
/// returned. The connection is made once: there is no second try without
/// the verification, which is what Python does.
#[test]
fn a_tls_failure_is_an_error_and_is_not_tried_without_verification() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (connections, connected) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            // the first bytes of the client: a TLS record of type handshake
            let mut hello = [0u8; 16];
            let read = stream.read(&mut hello).unwrap_or(0);
            if connections.send(hello[..read].to_vec()).is_err() {
                break;
            }
            // answer with something that is not TLS
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        }
    });
    let mut agent = Agent::new().with_uri(format!("wss://127.0.0.1:{port}/gekko"));
    let mut transport = WebSocketTransport { connect_timeout: Duration::from_secs(5), read_timeout: None, ..WebSocketTransport::default() };
    let mut given = Vec::new();
    let error = agent.ask_with(&mut transport, "a private question", |chunk| given.push(chunk.to_string())).unwrap_err();
    assert!(matches!(error, GekkoError::Remote(_)), "{error:?}");
    assert!(error.to_string().starts_with("Could not connect to the support server wss://127.0.0.1:"), "{error}");
    assert!(given.is_empty());
    assert!(agent.history().is_empty());
    // the client did start TLS (record type 22), and nothing of the question was sent in the clear
    let hello = connected.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(hello[0], 22, "{hello:?}");
    // and it did not come back
    assert!(connected.recv_timeout(Duration::from_millis(500)).is_err());
}

/// By hand, with a TLS server on this computer whose certificate no
/// authority signed (tools/freeze_support.py --untrusted-tls-server):
/// the certificate is refused, and the question is not sent. Not run
/// unless GEKKO_TEST_UNTRUSTED_WSS_PORT names the port of that server.
#[test]
fn a_certificate_that_is_not_trusted_is_refused() {
    let Some(port) = std::env::var("GEKKO_TEST_UNTRUSTED_WSS_PORT").ok().and_then(|port| port.parse::<u16>().ok()) else {
        eprintln!("not run: GEKKO_TEST_UNTRUSTED_WSS_PORT is not set");
        return;
    };
    let mut agent = Agent::new().with_uri(format!("wss://127.0.0.1:{port}/gekko"));
    let mut transport = WebSocketTransport { connect_timeout: Duration::from_secs(5), read_timeout: None, ..WebSocketTransport::default() };
    let error = agent.ask_with(&mut transport, "a private question", |_| {}).unwrap_err();
    let message = error.to_string();
    eprintln!("{message}");
    assert!(message.starts_with("Could not connect to the support server wss://127.0.0.1:"), "{message}");
    assert!(message.to_lowercase().contains("certificate"), "{message}");
    assert!(agent.history().is_empty());
}
