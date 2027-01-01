// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A whole file at a commit: its text for the lines a change leaves out, its bytes for a picture.

use atlas_link::routes::encoded;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::contract::Forge;
use crate::language::tr;

use super::{Api, ChangedFile, FileSides, MergeRequestRef, github, gitlab, text_at};

/// The largest file Atlas hands to the window.
const MAX_BYTES: u64 = 15 * 1024 * 1024;

fn file_path(merge_request: &MergeRequestRef, sha: &str, path: &str) -> String {
    let sha = encoded(sha);
    match merge_request.forge {
        Forge::Github => {
            let path: Vec<_> = path.split('/').map(|part| encoded(part).to_string()).collect();
            format!("repos/{}/contents/{}?ref={sha}", merge_request.project, path.join("/"))
        }
        Forge::Gitlab => format!(
            "{}/repository/files/{}?ref={sha}",
            gitlab::project_path(&merge_request.project),
            encoded(path)
        ),
    }
}

pub(super) async fn read(api: &Api, merge_request: &MergeRequestRef, sha: &str, path: &str) -> Result<String, String> {
    let answer = api.get(&file_path(merge_request, sha, path)).await?;
    decode(&answer)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| {
            tr!(
                "ce fichier n'est pas du texte, ou il est trop gros",
                "this file is not text, or it is too large"
            )
        })
}

pub(super) async fn sides(
    api: &Api,
    merge_request: &MergeRequestRef,
    sha: &str,
    file: &ChangedFile,
) -> Result<FileSides, String> {
    let (request, base) = match merge_request.forge {
        Forge::Github => (github::pull_path(merge_request), "/base/sha"),
        Forge::Gitlab => (gitlab::merge_request_path(merge_request), "/diff_refs/base_sha"),
    };
    let base = text_at(&api.get(&request).await?, base).ok_or_else(|| api.unexpected_answer())?;
    let previous_path = file.previous_path.as_ref().unwrap_or(&file.path);
    let (before, after) = tokio::try_join!(
        bytes(api, merge_request, &base, previous_path),
        bytes(api, merge_request, sha, &file.path)
    )?;
    Ok(FileSides { before, after })
}

/// The content of a file at a commit, none when the commit does not have it.
async fn bytes(api: &Api, merge_request: &MergeRequestRef, sha: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
    let answer = match api.get(&file_path(merge_request, sha, path)).await {
        Err(error) if error.contains("(HTTP 404)") => return Ok(None),
        answer => answer?,
    };
    if answer["size"].as_u64().is_some_and(|size| size > MAX_BYTES) {
        return Err(tr!("ce fichier est trop gros", "this file is too large"));
    }
    if let Some(bytes) = decode(&answer) {
        return Ok(Some(bytes));
    }
    // Over one megabyte, GitHub only gives the content by its own id.
    let blob = match (merge_request.forge, text_at(&answer, "/sha")) {
        (Forge::Github, Some(blob)) => format!("{}/git/blobs/{blob}", github::repository_path(merge_request)),
        _ => return Err(api.unexpected_answer()),
    };
    decode(&api.get(&blob).await?)
        .map(Some)
        .ok_or_else(|| api.unexpected_answer())
}

/// Both forges give the content in base 64, GitHub cut into lines.
fn decode(answer: &Value) -> Option<Vec<u8>> {
    let content = text_at(answer, "/content")?.replace(['\n', '\r'], "");
    if content.is_empty() && answer["size"].as_u64() != Some(0) {
        return None;
    }
    STANDARD.decode(content).ok()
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

    #[tokio::test]
    async fn reads_both_sides_of_a_picture_and_none_where_it_is_not() {
        let server = FakeServer::start(|request| match request.path.as_str() {
            "/api/v4/user" => (200, json!({ "username": "jane" })),
            "/api/v4/projects/team%2Fshop/merge_requests/7" => (200, json!({ "diff_refs": { "base_sha": "old" } })),
            path if path.ends_with("logo.png?ref=old") => (404, json!({ "message": "404 File Not Found" })),
            path if path.ends_with("before.png?ref=old") => (200, json!({ "content": "/w==", "size": 1 })),
            _ => (200, json!({ "content": "iVA=", "size": 2 })),
        });
        let home = tempfile::tempdir().expect("home");
        let forge = connected(&server, home.path());
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let read = |previous_path: Option<&str>| {
            let file = ChangedFile {
                path: "logo.png".to_owned(),
                previous_path: previous_path.map(str::to_owned),
            };
            forge.sides(merge_request.clone(), "new".to_owned(), file)
        };
        let after = Some(vec![0x89, 0x50]);
        let added = read(None).await.expect("added");
        assert_eq!((added.before, added.after), (None, after.clone()));
        let moved = read(Some("before.png")).await.expect("moved");
        assert_eq!((moved.before, moved.after), (Some(vec![0xff]), after));
    }

    #[test]
    fn reads_the_content_in_lines_and_refuses_one_the_forge_left_out() {
        assert_eq!(
            decode(&json!({ "content": "YQ\npi\nCg==\n", "size": 4 })),
            Some(b"a\nb\n".to_vec())
        );
        // GitHub leaves the content of a large file out.
        assert_eq!(decode(&json!({ "content": "", "size": 2_000_000 })), None);
    }

    #[tokio::test]
    async fn refuses_to_read_as_text_what_is_not() {
        let server = FakeServer::start(|request| match request.path.as_str() {
            "/api/v4/user" => (200, json!({ "username": "jane" })),
            _ => (200, json!({ "content": "/w==", "size": 1 })),
        });
        let home = tempfile::tempdir().expect("home");
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let read = connected(&server, home.path()).file(merge_request, "abc".to_owned(), "a.bin".to_owned());
        assert!(read.await.is_err());
    }
}
