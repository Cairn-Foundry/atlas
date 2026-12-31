// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the master answers, on its forge, to the author of a merge request he was given to review.

use std::collections::{HashMap, HashSet};

use crate::contract::{FileChange, FindingSeverity, FindingView, ReviewProgress, Verdict, VerdictInput};
use crate::error::{Result, refuse};
use crate::forge::{ForgeVerdict, LineRemark};
use crate::language::tr;
use crate::report::read_findings;

use super::deliveries::last_written;
use super::reviews::assigned_view;
use super::{AgentService, Event};

/// The lines a patch adds, as they are numbered after it: the only ones both forges take a remark
/// on without being told of the other side.
fn added_lines(patch: &str) -> HashSet<u32> {
    let mut added = HashSet::new();
    let mut line = 0;
    for text in patch.lines() {
        if let Some(header) = text.strip_prefix("@@ ") {
            let start = header.split('+').nth(1).unwrap_or_default();
            let digits: String = start.chars().take_while(char::is_ascii_digit).collect();
            line = digits.parse().unwrap_or_default();
        } else if text.starts_with('+') {
            added.insert(line);
            line += 1;
        } else if !text.starts_with('-') && !text.starts_with('\\') {
            line += 1;
        }
    }
    added
}

fn severity_name(severity: FindingSeverity) -> String {
    match severity {
        FindingSeverity::Critical => tr!("Critique", "Critical"),
        FindingSeverity::High => tr!("Élevé", "High"),
        FindingSeverity::Medium => tr!("Moyen", "Medium"),
        FindingSeverity::Low => tr!("Faible", "Low"),
        FindingSeverity::Nitpick => tr!("Détail", "Nitpick"),
    }
}

fn head_of(finding: &FindingView) -> String {
    match finding.severity.map(severity_name) {
        Some(severity) => tr!("**{severity}** : {}", "**{severity}**: {}", finding.title),
        None => finding.title.clone(),
    }
}

/// Each finding on its line when the merge request adds it, the others in the text.
fn compose(verdict: Verdict, text: &str, findings: &[FindingView], files: &[FileChange]) -> ForgeVerdict {
    let added: HashMap<&str, (HashSet<u32>, &FileChange)> = files
        .iter()
        .filter_map(|file| Some((file.path.as_str(), (added_lines(file.patch.as_deref()?), file))))
        .collect();
    let mut remarks = Vec::new();
    let mut others = Vec::new();
    for finding in findings {
        let body = [head_of(finding), finding.text.clone()];
        let body: Vec<_> = body.into_iter().filter(|part| !part.is_empty()).collect();
        let place = finding.path.as_deref().zip(finding.line);
        let file = place.and_then(|(path, line)| added.get(path).filter(|(lines, _)| lines.contains(&line)));
        match (place, file) {
            (Some((path, line)), Some((_, file))) => remarks.push(LineRemark {
                path: path.to_owned(),
                previous_path: file.previous_path.clone(),
                line,
                text: body.join("\n\n"),
            }),
            _ => {
                let place = match (&finding.path, finding.line) {
                    (Some(path), Some(line)) => format!(" (`{path}:{line}`)"),
                    (Some(path), None) => format!(" (`{path}`)"),
                    _ => String::new(),
                };
                others.push(format!(
                    "- {}{place}\n  {}",
                    head_of(finding),
                    finding.text.replace('\n', "\n  ")
                ));
            }
        }
    }
    let mut parts: Vec<String> = Some(text.to_owned())
        .filter(|text| !text.is_empty())
        .into_iter()
        .collect();
    parts.extend((!others.is_empty()).then(|| others.join("\n")));
    if parts.is_empty() {
        parts.push(match remarks.len() {
            1 => tr!("Un retour sur le code.", "One remark on the code."),
            count => tr!("{count} retours sur le code.", "{count} remarks on the code."),
        });
    }
    ForgeVerdict {
        verdict,
        text: parts.join("\n\n"),
        remarks,
    }
}

impl AgentService {
    /// Posts the words of the master on the forge, with the findings of the report when he wants
    /// them. It then waits for its author, until something is pushed.
    pub async fn give_verdict(&self, input: VerdictInput) -> Result<()> {
        let VerdictInput {
            delivery,
            verdict,
            text,
            has_findings,
        } = input;
        let (agent, merge_request, reference) = self.require_delivery(&delivery)?;
        let content = self.store().delivery(&agent.id, &merge_request.url)?;
        let Some(assigned) = assigned_view(&agent, &merge_request, &content) else {
            refuse!(
                "c'est votre MR : demandez le changement à son agent",
                "this MR is yours: ask its agent for the change"
            );
        };
        let Some(head) = merge_request
            .head_sha
            .clone()
            .filter(|_| delivery.head_sha == merge_request.head_sha)
        else {
            refuse!(
                "cette MR vient de changer : relisez-la d'abord",
                "this MR has just changed: read it again first"
            );
        };
        let findings = if has_findings {
            if assigned.is_published {
                refuse!(
                    "ces retours sont déjà publiés sur la MR",
                    "these findings are already published on the MR"
                );
            }
            if assigned.review != ReviewProgress::UpToDate {
                refuse!(
                    "la review ne porte pas sur le dernier commit",
                    "the review is not about the last commit"
                );
            }
            last_written(&agent, "findings")
                .and_then(read_findings)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let text = text.trim();
        if text.is_empty() && findings.is_empty() {
            refuse!(
                "rien à publier : écrivez un message",
                "nothing to publish: write a message"
            );
        }
        let forge = &self.0.deps.forge;
        let files = if findings.is_empty() {
            Vec::new()
        } else {
            match forge.changes(reference.clone()).await {
                Ok(changes) => changes.files,
                Err(error) => refuse!("la forge a refusé : {error}", "the forge refused: {error}"),
            }
        };
        let said = compose(verdict, text, &findings, &files);
        if let Err(error) = forge.post_verdict(reference, head.clone(), said).await {
            refuse!("rien n'est publié : {error}", "nothing is published: {error}");
        }
        let mut content = self.store().delivery(&agent.id, &merge_request.url)?;
        content.answered = Some((head.clone(), verdict));
        if has_findings {
            content.published_sha = Some(head);
        }
        self.store().save_delivery(&agent.id, &merge_request.url, &content)?;
        self.emit(Event::Deliveries);
        self.emit_channel(agent.channel.as_ref().map(|channel| channel.id.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(path: Option<&str>, line: Option<u32>, title: &str) -> FindingView {
        FindingView {
            severity: Some(FindingSeverity::High),
            category: None,
            path: path.map(str::to_owned),
            line,
            title: title.to_owned(),
            text: "Vu deux fois.".to_owned(),
        }
    }

    #[test]
    fn puts_a_finding_on_its_line_only_when_the_merge_request_adds_it() {
        let patch = "@@ -1,3 +1,4 @@ fn a()\n un\n-deux\n+deux bis\n+trois\n quatre\n\\ No newline at end of file\n@@ -20 \
                     +21,2 @@\n vingt\n+vingt et un";
        assert_eq!(added_lines(patch), HashSet::from([2, 3, 22]));
        let file = FileChange {
            path: "src/a.rs".to_owned(),
            previous_path: Some("src/old.rs".to_owned()),
            status: crate::contract::FileStatus::Changed,
            added: 3,
            removed: 1,
            patch: Some(patch.to_owned()),
            is_test: false,
        };
        let findings = [
            finding(Some("src/a.rs"), Some(3), "Double envoi"),
            finding(Some("src/a.rs"), Some(1), "Nom trompeur"),
            finding(None, None, "Pas de test"),
        ];
        let said = compose(Verdict::RequestChanges, "Merci !", &findings, &[file]);
        assert_eq!(
            said.remarks,
            [LineRemark {
                path: "src/a.rs".to_owned(),
                previous_path: Some("src/old.rs".to_owned()),
                line: 3,
                text: "**Élevé** : Double envoi\n\nVu deux fois.".to_owned(),
            }]
        );
        assert_eq!(
            said.text,
            "Merci !\n\n- **Élevé** : Nom trompeur (`src/a.rs:1`)\n  Vu deux fois.\n- **Élevé** : Pas de test\n  Vu deux \
             fois."
        );
    }
}
