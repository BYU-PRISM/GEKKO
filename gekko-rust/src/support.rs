//! Client of the GEKKO support agent (`gekko.support` in Python).
//!
//! An [`Agent`] sends a question to the support server over a WebSocket
//! and puts the streamed answer together. It keeps the questions and
//! answers of the conversation and sends the last few along with each new
//! question, as Python does.
//!
//! ```no_run
//! use gekko::support::Agent;
//!
//! let mut agent = Agent::new();
//! // the answer is printed while it arrives, and returned
//! let answer = agent.ask("How do I set an upper bound on a variable?")?;
//! let more = agent.ask("And on its rate of change?")?;
//! assert_eq!(agent.history().len(), 2);
//! # Ok::<(), gekko::GekkoError>(())
//! ```
//!
//! The question leaves this computer: it is sent to [`SUPPORT_URI`], with
//! a short reference of GEKKO ([`support_reference`]) and up to
//! [`Agent::context_size`] earlier questions and answers.
//!
//! # Differences from Python
//!
//! * A notebook has no counterpart. [`Agent::ask`] prints each part of
//!   the answer as it arrives and returns the whole answer;
//!   [`Agent::ask_streaming`] gives each part to a function instead.
//! * When the server's certificate cannot be verified, Python connects a
//!   second time with the verification turned off. This crate does not: a
//!   connection that cannot be made or verified is an error.
//! * The connection is behind the trait [`Transport`], so that an agent
//!   can be used and tested without a network ([`Agent::ask_with`]).
//! * With `context_size` 0 nothing of the conversation is sent. Python
//!   sends all of it then.

use std::io::Write as _;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, Message, WebSocket};

use crate::error::{GekkoError, Result};

/// Address of the GEKKO support agent (the `uri` in Python's `ask`).
/// It is the chat service of <https://apmonitor.com/clara>.
pub const SUPPORT_URI: &str = "wss://hedengren.net/apmchat";

/// What the service is told about GEKKO with each question
/// (`SUPPORT_REFERENCE` in Python). It knows nothing about the program
/// that asks.
const REFERENCE: &str = include_str!("support_reference.md");

/// The text that is sent before the conversation and the new question.
pub fn support_reference() -> &'static str {
    REFERENCE.trim_end()
}

/// An open connection to the support server.
pub trait Connection {
    /// Send one text message.
    fn send(&mut self, text: &str) -> Result<()>;

    /// The next part of the answer, or `None` when the server has closed
    /// the connection in the regular way: the answer is complete.
    fn recv(&mut self) -> Result<Option<String>>;
}

/// A way to reach the support server. [`WebSocketTransport`] is the one
/// that [`Agent::ask`] uses; a test supplies its own.
pub trait Transport {
    /// Open a connection to `uri`.
    fn connect(&mut self, uri: &str) -> Result<Box<dyn Connection>>;
}

/// The support agent (`gekko.support.agent` in Python): asks questions
/// and keeps the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// The questions asked so far, each with its answer, oldest first.
    pub context: Vec<(String, String)>,
    /// How many of the latest questions and answers are sent along with a
    /// new question. Reduce it if the server times out.
    pub context_size: usize,
    uri: String,
}

impl Default for Agent {
    fn default() -> Agent {
        Agent::new()
    }
}

impl Agent {
    /// An agent that sends the last 3 questions and answers along with a
    /// new question (`agent()` in Python).
    pub fn new() -> Agent {
        Agent::with_context_size(3)
    }

    /// An agent that sends the last `context_size` questions and answers
    /// along (`agent(context_size=...)` in Python).
    pub fn with_context_size(context_size: usize) -> Agent {
        Agent { context: Vec::new(), context_size, uri: SUPPORT_URI.to_string() }
    }

    /// Ask another server: for a support agent of your own, and for tests.
    /// Python always asks [`SUPPORT_URI`].
    pub fn with_uri(mut self, uri: impl Into<String>) -> Agent {
        self.uri = uri.into();
        self
    }

    /// The address that questions are sent to.
    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// The message for a new question (`_build_context` in Python): the
    /// latest `context_size` questions and answers, then the question.
    ///
    /// ```
    /// let mut agent = gekko::support::Agent::new();
    /// agent.context.push(("What is IMODE?".to_string(), "The mode of the solve.".to_string()));
    /// assert_eq!(
    ///     agent.build_context("Which is MPC?"),
    ///     "### Prior Question for Context: What is IMODE? ### Prior Answer for Context: \
    ///      The mode of the solve.\n\n### New Question: Which is MPC?"
    /// );
    /// ```
    pub fn build_context(&self, new_q: &str) -> String {
        let skip = self.context.len().saturating_sub(self.context_size);
        let mut text = String::new();
        for (q, a) in &self.context[skip..] {
            text.push_str(&format!("### Prior Question for Context: {q} ### Prior Answer for Context: {a}\n\n"));
        }
        text.push_str(&format!("### New Question: {new_q}"));
        text
    }

    /// Ask a question (`ask` in Python). Each part of the answer is
    /// printed as it arrives, without a line end after the last one, and
    /// the whole answer is returned and added to the conversation.
    ///
    /// # Errors
    /// When the server cannot be reached, its certificate is not valid,
    /// or the connection breaks before the answer is complete. The
    /// conversation is not changed then.
    pub fn ask(&mut self, q: &str) -> Result<String> {
        self.ask_streaming(q, |chunk| {
            let mut out = std::io::stdout();
            let _ = out.write_all(chunk.as_bytes());
            let _ = out.flush();
        })
    }

    /// Ask a question and give each part of the answer to `on_chunk` as
    /// it arrives, in place of printing it: what a notebook is for in
    /// Python. The whole answer is returned and added to the conversation.
    ///
    /// # Errors
    /// As [`ask`](Agent::ask).
    pub fn ask_streaming(&mut self, q: &str, on_chunk: impl FnMut(&str)) -> Result<String> {
        self.ask_with(&mut WebSocketTransport::default(), q, on_chunk)
    }

    /// Ask a question over a transport of your own. The text of
    /// [`support_reference`] and the message of
    /// [`build_context`](Agent::build_context) are sent, the parts of the
    /// answer are given to `on_chunk` and joined, and the question with
    /// its answer is added to the conversation.
    ///
    /// # Errors
    /// The error of the transport. The conversation is not changed then.
    pub fn ask_with(&mut self, transport: &mut dyn Transport, q: &str, mut on_chunk: impl FnMut(&str)) -> Result<String> {
        let message = self.build_context(q);
        let mut connection = transport.connect(&self.uri)?;
        connection.send(&format!("{}\n\n{message}", support_reference()))?;
        let mut answer = String::new();
        while let Some(chunk) = connection.recv()? {
            if chunk.trim() == "[DONE]" {
                break;
            }
            answer.push_str(&chunk);
            on_chunk(&chunk);
        }
        self.context.push((q.to_string(), answer.clone()));
        Ok(answer)
    }

    /// The conversation so far (`history` in Python): each question with
    /// its answer, oldest first.
    pub fn history(&self) -> &[(String, String)] {
        &self.context
    }
}

fn remote(what: &str, err: impl std::fmt::Display) -> GekkoError {
    GekkoError::Remote(format!("{what}: {err}"))
}

/// WebSocket connection to the support server, with TLS for a `wss`
/// address. The certificate of the server is always verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSocketTransport {
    /// Longest wait for the connection and its handshake. 10 seconds
    /// unless changed, as in Python.
    pub connect_timeout: Duration,
    /// Longest wait for the start of an answer. `None` waits without
    /// end. 120 seconds unless changed, as in Python.
    pub read_timeout: Option<Duration>,
    /// Silence that ends an answer that has started. The server keeps the
    /// connection open after the last part. 3 seconds unless changed, as
    /// in Python.
    pub idle_timeout: Duration,
}

impl Default for WebSocketTransport {
    fn default() -> WebSocketTransport {
        WebSocketTransport {
            connect_timeout: Duration::from_secs(10),
            read_timeout: Some(Duration::from_secs(120)),
            idle_timeout: Duration::from_secs(3),
        }
    }
}

struct WebSocketConnection {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    read_timeout: Option<Duration>,
    idle_timeout: Duration,
    /// Text of the answer has arrived.
    started: bool,
}

fn set_read_timeout(socket: &WebSocket<MaybeTlsStream<TcpStream>>, timeout: Option<Duration>) -> std::io::Result<()> {
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(timeout),
        MaybeTlsStream::Rustls(stream) => stream.get_ref().set_read_timeout(timeout),
        _ => Ok(()),
    }
}

impl Transport for WebSocketTransport {
    fn connect(&mut self, uri: &str) -> Result<Box<dyn Connection>> {
        let what = format!("Could not connect to the support server {uri}");
        let request = uri.into_client_request().map_err(|err| remote(&what, err))?;
        let port = match (request.uri().port_u16(), request.uri().scheme_str()) {
            (Some(port), Some("ws" | "wss")) => port,
            (None, Some("wss")) => 443,
            (None, Some("ws")) => 80,
            _ => return Err(remote(&what, "the address must start with ws:// or wss://")),
        };
        let host = request.uri().host().unwrap_or_default();
        let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
        let mut stream = None;
        let mut failure = "the name of the server has no address".to_string();
        for address in (host.as_str(), port).to_socket_addrs().map_err(|err| remote(&what, err))? {
            match TcpStream::connect_timeout(&address, self.connect_timeout) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(err) => failure = err.to_string(),
            }
        }
        let Some(stream) = stream else {
            return Err(remote(&what, failure));
        };
        stream.set_read_timeout(Some(self.connect_timeout)).map_err(|err| remote(&what, err))?;
        stream.set_write_timeout(Some(self.connect_timeout)).map_err(|err| remote(&what, err))?;
        let _ = stream.set_nodelay(true);
        // TLS for wss, with the certificate verified. A failure is returned: there is no second try without it.
        let socket = match tungstenite::client_tls(request, stream) {
            Ok((socket, _response)) => socket,
            Err(HandshakeError::Failure(err)) => return Err(remote(&what, err)),
            Err(HandshakeError::Interrupted(_)) => return Err(remote(&what, "the server did not answer in time")),
        };
        // the handshake is done: from here the wait is for the parts of an answer
        set_read_timeout(&socket, self.read_timeout).map_err(|err| remote(&what, err))?;
        Ok(Box::new(WebSocketConnection {
            socket,
            read_timeout: self.read_timeout,
            idle_timeout: self.idle_timeout,
            started: false,
        }))
    }
}

impl Connection for WebSocketConnection {
    fn send(&mut self, text: &str) -> Result<()> {
        self.socket.send(Message::text(text)).map_err(|err| remote("The question could not be sent", err))
    }

    fn recv(&mut self) -> Result<Option<String>> {
        let broken = "The connection to the support server broke";
        loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    if !self.started && !text.as_str().trim().is_empty() {
                        self.started = true;
                        set_read_timeout(&self.socket, Some(self.idle_timeout)).map_err(|err| remote(broken, err))?;
                    }
                    return Ok(Some(text.as_str().to_string()));
                }
                // Python adds each message to a str: bytes are an error there too
                Ok(Message::Binary(_)) => return Err(remote(broken, "the server sent a binary message")),
                Ok(Message::Close(frame)) => {
                    let _ = self.socket.flush();
                    // the codes that end Python's loop over the messages without an error
                    return match frame {
                        None => Ok(None),
                        Some(frame) if matches!(frame.code, CloseCode::Normal | CloseCode::Away | CloseCode::Status) => {
                            Ok(None)
                        }
                        Some(frame) => {
                            Err(remote(broken, format!("closed with code {} {}", u16::from(frame.code), frame.reason)))
                        }
                    };
                }
                // pings are answered by the socket
                Ok(_) => continue,
                Err(tungstenite::Error::Io(err))
                    if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    if self.started {
                        return Ok(None); // the answer is complete
                    }
                    let seconds = self.read_timeout.map_or(0.0, |timeout| timeout.as_secs_f64());
                    return Err(remote(broken, format!("no answer within {seconds} seconds")));
                }
                Err(err) => return Err(remote(broken, err)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_pairs_are_sent_along() {
        let mut agent = Agent::new();
        assert_eq!(agent.context_size, 3);
        assert_eq!(agent.uri(), "wss://hedengren.net/apmchat");
        assert_eq!(agent.build_context("q0"), "### New Question: q0");
        for i in 1..=5 {
            agent.context.push((format!("q{i}"), format!("a{i}")));
        }
        assert_eq!(
            agent.build_context("new"),
            "### Prior Question for Context: q3 ### Prior Answer for Context: a3\n\n\
             ### Prior Question for Context: q4 ### Prior Answer for Context: a4\n\n\
             ### Prior Question for Context: q5 ### Prior Answer for Context: a5\n\n\
             ### New Question: new"
        );
        agent.context_size = 0;
        assert_eq!(agent.build_context("new"), "### New Question: new");
        agent.context_size = 9;
        assert_eq!(agent.build_context("new").matches("Prior Question").count(), 5);
        // the conversation itself is kept whole
        assert_eq!(agent.history().len(), 5);
    }
}
