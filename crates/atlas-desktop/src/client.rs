// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Calls to the daemon: its HTTP API, its stream of events and the terminals of the agents. Every call blocks.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, PercentEncode, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

use crate::model::{CardAnswer, CatalogueDecision, OnboardingStep, TerminalClientEvent};

/// The daemon runs the tools of the machine to answer some calls: it may take a few seconds.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// No usable answer: the daemon is gone, or its answer cannot be read.
    Unreachable,
    /// The daemon refused, with the reason it gave in words.
    Refused(String),
}

impl ApiError {
    /// The reason the daemon gave, or `fallback` when it gave none.
    pub fn message_or(self, fallback: String) -> String {
        match self {
            Self::Refused(reason) => reason,
            Self::Unreachable => fallback,
        }
    }
}

/// Where the daemon of this machine listens, and the secret every call to it must carry.
#[derive(Clone)]
pub struct DaemonClient {
    port: u16,
    token: Arc<str>,
}

impl DaemonClient {
    pub fn new(port: u16, token: &str) -> Self {
        Self {
            port,
            token: Arc::from(token),
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String, ApiError> {
        let body = body.map(Value::to_string);
        let response = atlas_link::send(
            self.port,
            &atlas_link::Request {
                method,
                path,
                token: Some(&self.token),
                headers: if body.is_some() {
                    &[("content-type", "application/json")]
                } else {
                    &[]
                },
                body: body.as_deref(),
            },
            CALL_TIMEOUT,
        )
        .map_err(|_| ApiError::Unreachable)?;
        if (200..300).contains(&response.status) {
            return Ok(response.body);
        }
        Err(refusal(&response.body).map_or(ApiError::Unreachable, ApiError::Refused))
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let body = self.call("GET", path, None)?;
        serde_json::from_str(&body).map_err(|_| ApiError::Unreachable)
    }

    pub fn post(&self, path: &str, body: Option<&Value>) -> Result<(), ApiError> {
        self.call("POST", path, body).map(drop)
    }

    /// Posts, and reads what the daemon made of it.
    pub fn post_for<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Result<T, ApiError> {
        let body = self.call("POST", path, Some(body))?;
        serde_json::from_str(&body).map_err(|_| ApiError::Unreachable)
    }

    pub fn delete(&self, path: &str) -> Result<(), ApiError> {
        self.call("DELETE", path, None).map(drop)
    }

    pub fn answer_card(&self, card_id: &str, answer: &CardAnswer) -> Result<(), ApiError> {
        self.post(
            &format!("/api/cards/{}/answer", path_segment(card_id)),
            Some(&json!(answer)),
        )
    }

    /// Changes a setting for everywhere.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), ApiError> {
        self.post(
            "/api/settings",
            Some(&json!({ "key": key, "value": value, "scope": { "type": "everywhere" } })),
        )
    }

    pub fn set_onboarding(&self, step: OnboardingStep) -> Result<(), ApiError> {
        self.post("/api/onboarding", Some(&json!({ "step": step })))
    }

    /// Runs one of the actions of an agent that take no argument: resume, close, skip-step, archive, restore.
    pub fn agent_action(&self, agent_id: &str, action: &str) -> Result<(), ApiError> {
        self.post(&format!("/api/agents/{}/{action}", path_segment(agent_id)), None)
    }

    pub fn decide_catalogue_change(&self, message_id: &str, decision: CatalogueDecision) -> Result<(), ApiError> {
        self.post(
            &format!("/api/messages/{}/catalogue-change", path_segment(message_id)),
            Some(&json!({ "decision": decision })),
        )
    }

    /// Keeps a note in the memory of a project, or of every project when `repo` is none.
    pub fn save_note(&self, repo: Option<&str>, note: &str) -> Result<(), ApiError> {
        let path = repo.map_or_else(
            || "/api/notes".to_owned(),
            |repo| format!("/api/repos/{}/notes", path_segment(repo)),
        );
        self.post(&path, Some(&json!({ "note": note })))
    }

    fn open_socket(&self, path: &str) -> Option<WebSocket<SharedStream>> {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).ok()?;
        stream.set_nodelay(true).ok()?;
        let request =
            tungstenite::ClientRequestBuilder::new(format!("ws://127.0.0.1:{}{path}", self.port).parse().ok()?)
                .with_header("Authorization", format!("Bearer {}", self.token));
        let stream = SharedStream {
            stream: Arc::new(stream),
            writing: Arc::default(),
        };
        tungstenite::client(request, stream).ok().map(|(socket, _)| socket)
    }

    /// Opens the stream of everything that happens in the factory.
    pub fn open_events(&self) -> Option<SocketReader> {
        self.open_socket("/ws").map(SocketReader)
    }

    /// Opens the terminal of an agent: what it prints, and where to type.
    pub fn open_terminal(&self, agent_id: &str) -> Option<(SocketReader, TerminalWriter)> {
        let socket = self.open_socket(&format!("/ws/terminal/{}", path_segment(agent_id)))?;
        let stream = socket.get_ref().clone();
        let writer = WebSocket::from_raw_socket(stream, Role::Client, None);
        Some((SocketReader(socket), TerminalWriter(writer)))
    }
}

/// A name as one part of a path, whatever the characters it holds.
pub fn path_segment(name: &str) -> PercentEncode<'_> {
    const KEPT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
    utf8_percent_encode(name, KEPT)
}

/// The reason in an error answer of the daemon, none when it gave none in words.
fn refusal(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_owned)
}

/// One connection read by a thread and written by another. The reader also writes, to answer pings:
/// each frame goes out under the lock, so that two of them never mix.
#[derive(Clone)]
struct SharedStream {
    stream: Arc<TcpStream>,
    writing: Arc<Mutex<()>>,
}

impl Read for SharedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self.stream).read(buffer)
    }
}

impl Write for SharedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        (&*self.stream).write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.stream).flush()
    }
}

/// Ends the connection from another thread: the blocked reader then returns.
#[derive(Clone)]
pub struct SocketCloser(Arc<TcpStream>);

impl SocketCloser {
    pub fn close(&self) {
        // Already closed by the daemon: nothing left to end.
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

pub struct SocketReader(WebSocket<SharedStream>);

impl SocketReader {
    pub fn closer(&self) -> SocketCloser {
        SocketCloser(Arc::clone(&self.0.get_ref().stream))
    }

    /// The next event, none once the connection is over. An event this version does not know is skipped.
    pub fn next_event<T: DeserializeOwned>(&mut self) -> Option<T> {
        loop {
            match self.0.read() {
                Ok(Message::Text(text)) => match serde_json::from_str(&text) {
                    Ok(event) => return Some(event),
                    Err(error) => eprintln!("[atlas] event of the daemon not understood: {error}"),
                },
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

pub struct TerminalWriter(WebSocket<SharedStream>);

impl TerminalWriter {
    /// False once the connection is over.
    pub fn send(&mut self, event: &TerminalClientEvent) -> bool {
        serde_json::to_string(event).is_ok_and(|text| self.0.send(Message::text(text)).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;
    use crate::model::ServerEvent;

    /// A daemon that answers one HTTP call with `response`.
    fn answering(response: &'static str) -> DaemonClient {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listen");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("connection");
            let _ = stream.read(&mut [0; 4096]);
            stream.write_all(response.as_bytes()).expect("answer");
        });
        DaemonClient::new(port, "secret")
    }

    #[test]
    fn a_name_stays_one_part_of_the_path() {
        assert_eq!(path_segment("my-app_1.0").to_string(), "my-app_1.0");
        assert_eq!(path_segment("../a b?").to_string(), "..%2Fa%20b%3F");
    }

    #[test]
    fn gives_the_reason_the_daemon_refused_with() {
        let client =
            answering("HTTP/1.1 409 Conflict\r\ncontent-length: 16\r\nconnection: close\r\n\r\n{\"error\":\"busy\"}");
        assert_eq!(
            client.agent_action("a-1", "resume"),
            Err(ApiError::Refused("busy".to_owned()))
        );
    }

    #[test]
    fn an_answer_without_a_reason_is_not_a_refusal() {
        let client =
            answering("HTTP/1.1 500 Internal Server Error\r\ncontent-length: 4\r\nconnection: close\r\n\r\noops");
        assert_eq!(client.agent_action("a-1", "resume"), Err(ApiError::Unreachable));
    }

    #[test]
    fn skips_an_event_it_does_not_know_and_ends_with_the_connection() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listen");
        let client = DaemonClient::new(listener.local_addr().expect("address").port(), "secret");
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("connection");
            let mut socket = tungstenite::accept(stream).expect("handshake");
            for text in [
                r#"{"type":"tomorrow"}"#,
                r#"{"type":"keepingAwake","isKeepingAwake":true}"#,
            ] {
                socket.send(Message::text(text)).expect("event");
            }
        });
        let mut reader = client.open_events().expect("stream");
        assert!(matches!(
            reader.next_event::<ServerEvent>(),
            Some(ServerEvent::KeepingAwake { is_keeping_awake: true })
        ));
        assert!(reader.next_event::<ServerEvent>().is_none());
    }
}
