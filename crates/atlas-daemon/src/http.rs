// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Calls to the servers the master connected with a token: Jira and the forges. Every call blocks.

use std::time::Duration;

use serde_json::Value;
use ureq::config::RedirectAuthHeaders;
use ureq::http::{Request, Uri};

use crate::error::{Result, refuse};

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ANSWER_BYTES: u64 = 10 * 1024 * 1024;

pub struct Answer {
    pub status: u16,
    pub body: String,
}

/// The address of a server, `https` when it does not say. None for one a token must not go to: it
/// never travels in the clear, but to this machine.
pub fn safe_address(address: &str) -> Option<String> {
    let address = address.trim().trim_end_matches('/');
    let address = if address.contains("://") {
        address.to_owned()
    } else {
        format!("https://{address}")
    };
    let uri: Uri = address.parse().ok()?;
    let host = uri.host()?;
    let is_safe = match uri.scheme_str()? {
        "https" => !host.is_empty(),
        "http" => matches!(host, "localhost" | "127.0.0.1"),
        _ => false,
    };
    (is_safe && !address.contains(['@', '?', '#'])).then_some(address)
}

/// A token as it was pasted, without what surrounds it.
pub fn clean_token(token: &str) -> Result<String> {
    let token = token.trim();
    if token.is_empty() || token.contains(|character: char| character.is_whitespace() || character.is_control()) {
        refuse!("le jeton est vide ou mal copié", "the token is empty or badly copied");
    }
    Ok(token.to_owned())
}

/// Calls `url` with the master's token. A redirection is followed `redirects` times at most, and
/// the token never leaves the host it was given for.
pub fn call(
    method: &str,
    url: &str,
    authorization: &str,
    body: Option<&Value>,
    redirects: u32,
) -> std::result::Result<Answer, String> {
    let agent = atlas_link::https::client()
        .timeout_global(Some(TIMEOUT))
        .max_redirects(redirects)
        .max_redirects_will_error(false)
        .redirect_auth_headers(RedirectAuthHeaders::SameHost)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let request = Request::builder()
        .method(method)
        .uri(url)
        .header("Authorization", authorization)
        .header("Accept", "application/json");
    let answer = match body {
        Some(body) => {
            let request = request
                .header("Content-Type", "application/json")
                .body(body.to_string());
            agent.run(request.map_err(|error| error.to_string())?)
        }
        None => agent.run(request.body(()).map_err(|error| error.to_string())?),
    };
    let mut answer = answer.map_err(|error| error.to_string())?;
    let status = answer.status().as_u16();
    let body = answer
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER_BYTES)
        .read_to_string()
        .map_err(|error| error.to_string())?;
    Ok(Answer { status, body })
}
