// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures an agent hands in of the screens it changes, before and after, for the user to
//! see in the delivery.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::contract::{CaptureMoment, CaptureView, PictureView};
use crate::error::{Result, refuse};
use crate::store::CaptureRecord;

use super::{AgentService, Event, blocking};

pub(super) const DIR: &str = "captures";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CAPTURES: usize = 16;
const WORDS_MAX_CHARS: usize = 120;

/// A picture as an agent hands it in.
#[derive(Debug, Clone, Deserialize)]
pub struct CaptureInput {
    pub path: String,
    pub screen: String,
    pub moment: CaptureMoment,
    pub caption: String,
}

/// The extension of a picture, told by its first bytes: the name of a file proves nothing.
fn extension_of(content: &[u8]) -> Option<&'static str> {
    if content.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if content.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// The picture at `path`, with its extension.
fn read_picture(path: &Path) -> Result<(Vec<u8>, &'static str)> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => refuse!("path : {error}", "path: {error}"),
    };
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        refuse!(
            "path : un fichier de {} Mo au plus",
            "path: a file of {} MB at most",
            MAX_BYTES / (1024 * 1024)
        );
    }
    let content = std::fs::read(path)?;
    match extension_of(&content) {
        Some(extension) => Ok((content, extension)),
        None => refuse!(
            "path : une image PNG, JPEG ou WebP",
            "path: a PNG, JPEG or WebP picture"
        ),
    }
}

fn words(name: &str, text: &str) -> Result<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text.chars().count() > WORDS_MAX_CHARS {
        refuse!(
            "{name} : de 1 à {WORDS_MAX_CHARS} caractères",
            "{name}: from 1 to {WORDS_MAX_CHARS} characters"
        );
    }
    Ok(text)
}

impl AgentService {
    /// Keeps a copy of a picture an agent took: its own may go with its folder.
    pub async fn add_capture(&self, agent_id: &str, input: CaptureInput) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let (screen, caption) = (words("screen", &input.screen)?, words("caption", &input.caption)?);
        let path = Path::new(&agent.worktree_path).join(&input.path);
        let (content, extension) = blocking(move || read_picture(&path)).await??;
        let known = self.store().captures(agent_id)?;
        let replaced = known
            .iter()
            .find(|capture| capture.screen == screen && capture.moment == input.moment);
        if replaced.is_none() && known.len() >= MAX_CAPTURES {
            refuse!(
                "déjà {MAX_CAPTURES} captures : gardez les écrans qui montrent le changement",
                "{MAX_CAPTURES} captures already: keep the screens that show the change"
            );
        }
        let dir = self.captures_dir(agent_id)?;
        std::fs::create_dir_all(&dir)?;
        // A name of its own each time: the client keeps the pictures it drew by their path.
        let file = format!("{}.{extension}", uuid::Uuid::new_v4());
        std::fs::write(dir.join(&file), content)?;
        self.store().save_capture(
            agent_id,
            &CaptureRecord {
                screen,
                moment: input.moment,
                caption,
                file,
            },
        )?;
        if let Some(replaced) = replaced {
            let _ = std::fs::remove_file(dir.join(&replaced.file));
        }
        self.emit(Event::Deliveries);
        Ok("Capture kept: the user sees it with the merge request.".to_owned())
    }

    fn captures_dir(&self, agent_id: &str) -> Result<PathBuf> {
        Ok(self.agent_dir(agent_id)?.join(DIR))
    }

    /// The captures of an agent by screen, before and after side by side.
    pub(super) fn capture_views(&self, agent_id: &str) -> Result<Vec<CaptureView>> {
        let dir = self.captures_dir(agent_id)?;
        let mut views: Vec<CaptureView> = Vec::new();
        for capture in self.store().captures(agent_id)? {
            let picture = Some(PictureView {
                caption: capture.caption,
                path: dir.join(&capture.file).to_string_lossy().into_owned(),
            });
            let index = views.iter().position(|view| view.screen == capture.screen);
            let index = index.unwrap_or_else(|| {
                views.push(CaptureView {
                    screen: capture.screen,
                    before: None,
                    after: None,
                });
                views.len() - 1
            });
            match capture.moment {
                CaptureMoment::Before => views[index].before = picture,
                CaptureMoment::After => views[index].after = picture,
            }
        }
        Ok(views)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Env, refusal};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn input(path: &str, moment: CaptureMoment, caption: &str) -> CaptureInput {
        CaptureInput {
            path: path.to_owned(),
            screen: "Liste des factures".to_owned(),
            moment,
            caption: caption.to_owned(),
        }
    }

    #[tokio::test]
    async fn keeps_a_copy_of_each_picture_and_pairs_those_of_a_screen() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let taken = Path::new(&agent.worktree_path).join("shot.png");
        std::fs::write(&taken, PNG).expect("picture");
        let add = |moment, caption| env.service.add_capture(&agent.id, input("shot.png", moment, caption));
        add(CaptureMoment::Before, "Aucun export").await.expect("before");
        add(CaptureMoment::After, "Un bouton").await.expect("after");
        let first = env.service.capture_views(&agent.id).expect("views")[0].clone();
        add(CaptureMoment::After, "Un bouton visible").await.expect("again");
        std::fs::remove_file(&taken).expect("removed");

        let views = env.service.capture_views(&agent.id).expect("views");
        assert_eq!(views.len(), 1);
        let (before, after) = (
            views[0].before.clone().expect("before"),
            views[0].after.clone().expect("after"),
        );
        assert_eq!(
            (before.caption.as_str(), after.caption.as_str()),
            ("Aucun export", "Un bouton visible")
        );
        assert_eq!(std::fs::read(&after.path).expect("copy"), PNG);
        let replaced = first.after.expect("after").path;
        assert!(replaced != after.path && !Path::new(&replaced).exists());
    }

    #[tokio::test]
    async fn refuses_what_is_not_a_picture_whatever_its_name() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let folder = Path::new(&agent.worktree_path);
        std::fs::write(folder.join("secret.png"), "token").expect("file");
        for path in ["secret.png", "absent.png", "."] {
            let refused = env
                .service
                .add_capture(&agent.id, input(path, CaptureMoment::After, "Un écran"))
                .await;
            assert!(refusal(refused).starts_with("path"), "{path}");
        }
        assert!(env.service.capture_views(&agent.id).expect("views").is_empty());
    }
}
