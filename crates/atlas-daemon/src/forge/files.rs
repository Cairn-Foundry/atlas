// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A whole file at a commit, for the lines a change leaves out.

use atlas_link::routes::encoded;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::contract::Forge;
use crate::language::tr;

use super::{Api, MergeRequestRef, gitlab, text_at};

pub(super) async fn read(api: &Api, merge_request: &MergeRequestRef, sha: &str, path: &str) -> Result<String, String> {
    let sha = encoded(sha);
    let path = match merge_request.forge {
        Forge::Github => {
            let path: Vec<_> = path.split('/').map(|part| encoded(part).to_string()).collect();
            format!("repos/{}/contents/{}?ref={sha}", merge_request.project, path.join("/"))
        }
        Forge::Gitlab => format!(
            "{}/repository/files/{}?ref={sha}",
            gitlab::project_path(&merge_request.project),
            encoded(path)
        ),
    };
    decode(&api.get(&path).await?).ok_or_else(|| {
        tr!(
            "ce fichier n'est pas du texte, ou il est trop gros",
            "this file is not text, or it is too large"
        )
    })
}

/// Both forges give the content in base 64, GitHub cut into lines.
fn decode(answer: &Value) -> Option<String> {
    let content = text_at(answer, "/content")?.replace(['\n', '\r'], "");
    if content.is_empty() && answer["size"].as_u64() != Some(0) {
        return None;
    }
    String::from_utf8(STANDARD.decode(content).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::connected;
    use super::super::{ForgeClient as _, parse_merge_request_url};
    use super::*;
    use crate::testing::FakeServer;

    #[tokio::test]
    async fn reads_a_file_at_the_commit_of_the_merge_request() {
        let server = FakeServer::start(|request| match request.path.as_str() {
            "/api/v4/user" => (200, json!({ "username": "jane" })),
            _ => (200, json!({ "content": "YQpiCg==", "size": 4 })),
        });
        let home = tempfile::tempdir().expect("home");
        let forge = connected(&server, home.path());
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let text = forge
            .file(merge_request, "abc".to_owned(), "src/a b.rs".to_owned())
            .await;
        assert_eq!(text, Ok("a\nb\n".to_owned()));
        let asked = server.requests().pop().expect("request").path;
        assert_eq!(
            asked,
            "/api/v4/projects/team%2Fshop/repository/files/src%2Fa%20b.rs?ref=abc"
        );
    }

    #[test]
    fn reads_the_content_in_lines_and_refuses_what_is_no_text() {
        assert_eq!(
            decode(&json!({ "content": "YQ\npi\nCg==\n", "size": 4 })).as_deref(),
            Some("a\nb\n")
        );
        // GitHub leaves the content of a large file out.
        assert_eq!(decode(&json!({ "content": "", "size": 2_000_000 })), None);
        assert_eq!(decode(&json!({ "content": "/w==", "size": 1 })), None);
    }
}
