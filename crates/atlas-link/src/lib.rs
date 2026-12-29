// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a local program finds and reaches the Atlas daemon of this machine: its folder, its port,
//! its shared secret, and plain HTTP requests on the loopback interface. The names both sides give
//! to its routes and settings are here too.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use atlas_i18n::tr;

pub mod https;
pub mod routes;
pub mod settings;

/// The release channel a build belongs to. Each has an application of its own, installed and running
/// next to the other, so nothing of what it writes or listens on is shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Beta,
}

impl Channel {
    /// The channel `ATLAS_CHANNEL` named at build time. Any other value panics, which stops the
    /// build: a typo must not hand a beta the folder and the port of the stable application.
    const fn parse(value: Option<&str>) -> Self {
        match value {
            None => Self::Stable,
            Some(name) => match name.as_bytes() {
                b"beta" => Self::Beta,
                _ => panic!("ATLAS_CHANNEL must be unset or `beta`"),
            },
        }
    }

    /// Folder of Atlas under the home of the user.
    pub const fn home_dir_name(self) -> &'static str {
        match self {
            Self::Stable => ".atlas",
            Self::Beta => ".atlas-beta",
        }
    }

    /// The folder as the texts of Atlas name it.
    pub fn home_path(self) -> String {
        format!("~/{}", self.home_dir_name())
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Self::Stable => 4317,
            Self::Beta => 4417,
        }
    }

    /// Name the master reads, on the window, the tray and the notifications.
    pub const fn app_name(self) -> &'static str {
        match self {
            Self::Stable => "Atlas",
            Self::Beta => "Atlas (Beta)",
        }
    }

    /// File name of the daemon installed next to the shell, without extension: both channels may
    /// install their binaries in one folder, `/usr/bin` for the Linux packages.
    pub const fn daemon_binary_stem(self) -> &'static str {
        match self {
            Self::Stable => "atlas-daemon",
            Self::Beta => "atlas-beta-daemon",
        }
    }
}

/// The channel of this build.
pub const CHANNEL: Channel = Channel::parse(option_env!("ATLAS_CHANNEL"));
/// Port the daemon listens on when `config.yml` sets none.
pub const DEFAULT_PORT: u16 = CHANNEL.default_port();
/// Name the daemon gives on `/api/health`: tells it from another program on the same port.
pub const DAEMON_NAME: &str = "atlas";

const CONFIG_FILE: &str = "config.yml";
const TOKEN_FILE: &str = "token";

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LinkError {
    #[error("{}", tr!("daemon injoignable : {}", "daemon unreachable: {}", .0))]
    Unreachable(#[from] io::Error),
    #[error("{}", tr!("adresse du daemon invalide : {}", "invalid daemon address: {}", .0))]
    InvalidUrl(String),
    #[error("{}", tr!("réponse HTTP illisible", "unreadable HTTP response"))]
    InvalidResponse,
    #[error("{}", tr!("le daemon a répondu {}", "the daemon answered {}", .0))]
    Status(u16),
    #[error("{}", tr!("port illisible dans {} : {}", "unreadable port in {}: {}", .0, .1))]
    InvalidPort(String, String),
}

/// Folder of Atlas on this machine: `ATLAS_HOME`, else the folder of the channel, `~/.atlas` for
/// the stable one.
pub fn atlas_home() -> PathBuf {
    std::env::var_os("ATLAS_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(CHANNEL.home_dir_name()))
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join(CONFIG_FILE)
}

pub fn token_path(home: &Path) -> PathBuf {
    home.join(TOKEN_FILE)
}

#[derive(serde::Deserialize)]
struct PortOnly {
    port: Option<u16>,
}

/// Port of `config.yml`, the default when the file is missing (first run) or does not set one.
/// A port it cannot read is an error: the default would reach another daemon, or none, and hide
/// why the configured one does not answer.
pub fn configured_port(home: &Path) -> Result<u16, LinkError> {
    let path = config_path(home);
    let Ok(source) = std::fs::read_to_string(&path) else {
        return Ok(DEFAULT_PORT);
    };
    serde_yaml_ng::from_str::<PortOnly>(&source)
        .map(|config| config.port.unwrap_or(DEFAULT_PORT))
        .map_err(|error| LinkError::InvalidPort(path.display().to_string(), error.to_string()))
}

pub fn daemon_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Port of a daemon address such as `http://127.0.0.1:4317`.
pub fn port_of(url: &str) -> Result<u16, LinkError> {
    url.trim_end_matches('/')
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok())
        .ok_or_else(|| LinkError::InvalidUrl(url.to_owned()))
}

#[derive(Debug, Clone, Default)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    /// Shared secret, sent as a bearer token.
    pub token: Option<&'a str>,
    pub headers: &'a [(&'a str, &'a str)],
    /// JSON body, none for a request without one.
    pub body: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// Sends one HTTP request to the daemon on the loopback interface and reads its whole answer.
pub fn send(port: u16, request: &Request<'_>, timeout: Duration) -> Result<Response, LinkError> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let body = request.body.unwrap_or_default();
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n",
        request.method, request.path
    );
    if let Some(token) = request.token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    for (name, value) in request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if request.body.is_some() {
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    parse_response(&raw)
}

/// The answer read back from raw bytes: a character cut between two chunks only holds once the
/// chunks are joined again.
fn parse_response(raw: &[u8]) -> Result<Response, LinkError> {
    let (head, body) = match raw.windows(4).position(|window| window == b"\r\n\r\n") {
        Some(end) => (&raw[..end], &raw[end + 4..]),
        None => (raw, &[][..]),
    };
    let head = String::from_utf8_lossy(head);
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .ok_or(LinkError::InvalidResponse)?;
    let is_chunked = head.lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding") && value.trim().eq_ignore_ascii_case("chunked")
        })
    });
    let body = if is_chunked {
        decode_chunked(body).ok_or(LinkError::InvalidResponse)?
    } else {
        body.to_vec()
    };
    Ok(Response {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// A chunked body put back together; none when it is cut short or malformed.
fn decode_chunked(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|window| window == b"\r\n")?;
        let size_line = std::str::from_utf8(&rest[..line_end]).ok()?;
        let after = &rest[line_end + 2..];
        let size = usize::from_str_radix(size_line.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(decoded);
        }
        decoded.extend_from_slice(after.get(..size)?);
        rest = after.get(size..)?.strip_prefix(b"\r\n")?;
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Version of the Atlas daemon that answers on `port`, none when nothing does or when it is another program.
pub fn running_version(port: u16) -> Option<String> {
    let request = Request {
        method: "GET",
        path: routes::HEALTH,
        ..Request::default()
    };
    let Ok(Response { status: 200, body }) = send(port, &request, PROBE_TIMEOUT) else {
        return None;
    };
    let health: serde_json::Value = serde_json::from_str(&body).ok()?;
    (health["name"] == DAEMON_NAME).then(|| health["version"].as_str().unwrap_or_default().to_owned())
}

pub fn is_running(port: u16) -> bool {
    running_version(port).is_some()
}

/// The shared secret the daemon wrote when it first started, which every call to it must carry.
pub fn read_token(home: &Path) -> Result<String, LinkError> {
    Ok(std::fs::read_to_string(token_path(home))?.trim().to_owned())
}

/// Asks the daemon to stop: it closes the sessions of its agents and its database.
pub fn stop(port: u16, home: &Path) -> Result<(), LinkError> {
    let token = read_token(home)?;
    let request = Request {
        method: "POST",
        path: routes::DAEMON_STOP,
        token: Some(&token),
        ..Request::default()
    };
    match send(port, &request, PROBE_TIMEOUT)?.status {
        202 => Ok(()),
        status => Err(LinkError::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// A server that answers one request with `response` and hands back what it received.
    fn serve_once(response: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = Vec::new();
            let mut buffer = [0_u8; 1024];
            // Answering before the body is read would reset the connection under the client.
            while !is_whole_request(&String::from_utf8_lossy(&received)) {
                let count = stream.read(&mut buffer).expect("read");
                if count == 0 {
                    break;
                }
                received.extend_from_slice(&buffer[..count]);
            }
            stream.write_all(response.as_bytes()).expect("write");
            String::from_utf8_lossy(&received).into_owned()
        });
        (port, handle)
    }

    /// Whether `received` holds the headers of a request and the body they announce.
    fn is_whole_request(received: &str) -> bool {
        let Some((head, body)) = received.split_once("\r\n\r\n") else {
            return false;
        };
        let announced = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .and_then(|length| length.parse::<usize>().ok())
            .unwrap_or(0);
        body.len() >= announced
    }

    #[test]
    fn a_build_given_no_channel_keeps_the_stable_folder_port_and_names() {
        let channel = Channel::parse(None);
        assert_eq!(channel, Channel::Stable);
        assert_eq!((channel.home_dir_name(), channel.default_port()), (".atlas", 4317));
        assert_eq!(
            (channel.app_name(), channel.daemon_binary_stem()),
            ("Atlas", "atlas-daemon")
        );
    }

    #[test]
    fn a_beta_build_shares_no_folder_port_or_name_with_the_stable_one() {
        let channel = Channel::parse(Some("beta"));
        assert_eq!(channel, Channel::Beta);
        assert_eq!((channel.home_dir_name(), channel.default_port()), (".atlas-beta", 4417));
        assert_eq!(
            (channel.app_name(), channel.daemon_binary_stem()),
            ("Atlas (Beta)", "atlas-beta-daemon")
        );
    }

    #[test]
    fn the_folder_and_the_default_port_are_those_of_the_channel_built() {
        assert_eq!(DEFAULT_PORT, CHANNEL.default_port());
        // The environment is only read: other tests run in this process.
        let expected = match std::env::var_os("ATLAS_HOME") {
            Some(home) => PathBuf::from(home),
            None => dirs::home_dir().unwrap_or_default().join(CHANNEL.home_dir_name()),
        };
        assert_eq!(atlas_home(), expected);
    }

    #[test]
    #[should_panic(expected = "ATLAS_CHANNEL")]
    fn an_unknown_channel_is_refused() {
        Channel::parse(Some("Beta"));
    }

    #[test]
    fn sends_the_token_headers_and_body_and_reads_the_answer() {
        let (port, server) = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"output\":{}}");
        let request = Request {
            method: "POST",
            path: "/hooks/stop",
            token: Some("secret"),
            headers: &[("X-Atlas-Agent", "agent-1")],
            body: Some("{}"),
        };
        let response = send(port, &request, PROBE_TIMEOUT).expect("response");
        assert_eq!(
            response,
            Response {
                status: 200,
                body: "{\"output\":{}}".into()
            }
        );
        let received = server.join().expect("server");
        assert!(received.starts_with("POST /hooks/stop HTTP/1.1\r\n"), "{received}");
        assert!(received.contains("Authorization: Bearer secret\r\n"));
        assert!(received.contains("X-Atlas-Agent: agent-1\r\n"));
        assert!(received.contains("Content-Length: 2\r\n"));
    }

    #[test]
    fn puts_a_chunked_answer_back_together() {
        let raw = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(parse_response(raw.as_bytes()).expect("response").body, "hello world");
        // "é" is two bytes, cut between two chunks.
        let split = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nd\xc3\r\n2\r\n\xa9t\r\n0\r\n\r\n";
        assert_eq!(parse_response(split).expect("split").body, "dét");
    }

    #[test]
    fn tells_an_atlas_daemon_from_another_program() {
        let (atlas, _) =
            serve_once("HTTP/1.1 200 OK\r\nContent-Length: 34\r\n\r\n{\"name\":\"atlas\",\"version\":\"0.1.0\"}");
        assert!(is_running(atlas));
        let (versioned, _) =
            serve_once("HTTP/1.1 200 OK\r\nContent-Length: 34\r\n\r\n{\"name\":\"atlas\",\"version\":\"0.1.0\"}");
        assert_eq!(running_version(versioned).as_deref(), Some("0.1.0"));
        let (other, _) = serve_once("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        assert!(!is_running(other));
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("bind")
            .local_addr()
            .expect("address")
            .port();
        assert!(!is_running(free));
    }

    #[test]
    fn reads_the_port_of_the_configuration_and_of_an_address() {
        let home = std::env::temp_dir().join(format!("atlas-link-{}", std::process::id()));
        std::fs::create_dir_all(&home).expect("home");
        assert_eq!(configured_port(&home).expect("default"), DEFAULT_PORT);
        std::fs::write(config_path(&home), "port: 4400\nrepos: []\n").expect("config");
        assert_eq!(configured_port(&home).expect("port"), 4400);
        std::fs::write(config_path(&home), "port: 70000\n").expect("config");
        assert!(configured_port(&home).is_err());
        std::fs::remove_dir_all(&home).expect("cleanup");
        assert_eq!(port_of("http://127.0.0.1:4317").expect("port"), 4317);
        assert!(port_of("nonsense").is_err());
    }
}
