// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The report of a review read back from the text of its agent, finding by finding.

use crate::contract::{FindingSeverity, FindingView};

/// Words looked at for the severity of a finding: past them, one belongs to what it says.
const SEVERITY_WORDS: usize = 4;

fn severity_of(word: &str) -> Option<FindingSeverity> {
    let word = word.trim_matches(|character: char| !character.is_alphabetic());
    Some(match word.to_lowercase().as_str() {
        "critical" | "critique" | "blocker" => FindingSeverity::Critical,
        "high" | "major" | "élevé" | "élevée" | "haute" | "majeur" | "majeure" => FindingSeverity::High,
        "medium" | "moderate" | "moyen" | "moyenne" => FindingSeverity::Medium,
        "low" | "minor" | "faible" | "mineur" | "mineure" => FindingSeverity::Low,
        "nitpick" | "nit" => FindingSeverity::Nitpick,
        _ => return None,
    })
}

/// `src/a.rs:14`, `src/a.rs:14-20` or `src/a.rs`, whatever quotes it.
fn location_of(word: &str) -> Option<(String, Option<u32>)> {
    let word = word.trim_matches(|character: char| "`*()[],;:.".contains(character));
    let (path, line) = match word.split_once(':') {
        Some((path, place)) => {
            let digits: String = place.chars().take_while(char::is_ascii_digit).collect();
            (path, Some(digits.parse().ok()?))
        }
        None => (word, None),
    };
    let name = path.rsplit('/').next()?;
    let is_file = name
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.starts_with(|c: char| c.is_ascii_alphabetic()));
    // Without a line, a word such as `item.price` is code, not a file.
    let is_path = !path.contains("//") && (is_file || line.is_some()) && (line.is_some() || path.contains('/'));
    is_path.then(|| (path.to_owned(), line))
}

fn trimmed(text: &str) -> String {
    let is_mark = |character: char| character.is_whitespace() || "|:,;*".contains(character);
    let text = text.trim_matches(is_mark);
    text.strip_prefix("- ")
        .unwrap_or(text)
        .trim_start_matches(is_mark)
        .to_owned()
}

/// The text of a list item or of a heading, none for any other line.
fn item_start(line: &str) -> Option<&str> {
    // Deeper, it details the item above.
    if line.starts_with("  ") || line.starts_with('\t') {
        return None;
    }
    let line = line.trim_start();
    if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|mark| line.strip_prefix(mark)) {
        return Some(rest);
    }
    let heading = line.trim_start_matches('#');
    if heading.len() < line.len() {
        return heading.strip_prefix(' ');
    }
    let rest = line.trim_start_matches(|character: char| character.is_ascii_digit());
    let is_numbered = rest.len() < line.len();
    is_numbered
        .then(|| rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")))
        .flatten()
}

fn read_finding(head: &str, body: &str, inherited: Option<FindingSeverity>) -> FindingView {
    let mut finding = FindingView {
        severity: None,
        category: None,
        path: None,
        line: None,
        title: String::new(),
        text: String::new(),
    };
    let parts: Vec<&str> = head.split(" | ").collect();
    let mut said = Vec::new();
    for part in &parts {
        let mut kept = Vec::new();
        let mut has_severity = false;
        for (index, word) in part.split_whitespace().enumerate() {
            if finding.severity.is_none()
                && index < SEVERITY_WORDS
                && let Some(severity) = severity_of(word)
            {
                finding.severity = Some(severity);
                has_severity = true;
            } else if finding.path.is_none()
                && let Some((path, line)) = location_of(word)
            {
                (finding.path, finding.line) = (Some(path), line);
            } else {
                kept.push(word);
            }
        }
        let rest = trimmed(&kept.join(" "));
        if rest.is_empty() {
            continue;
        }
        if has_severity && parts.len() > 1 {
            finding.category = Some(rest);
        } else {
            said.push(rest);
        }
    }
    finding.severity = finding.severity.or(inherited);
    let mut said = said.into_iter();
    let first = said.next().unwrap_or_default();
    let mut texts: Vec<String> = said.collect();
    if let (true, Some((title, rest))) = (texts.is_empty(), first.split_once(". ")) {
        finding.title = title.to_owned();
        texts.push(rest.to_owned());
    } else {
        finding.title = first;
    }
    texts.push(body.trim().to_owned());
    texts.retain(|text| !text.is_empty());
    finding.text = texts.join("\n\n");
    finding
}

/// Whether a field holds nothing: an agent asked to write `none` there often says it its own way.
pub fn says_nothing(text: &str) -> bool {
    let is_edge = |character: char| !character.is_alphanumeric();
    let said = text.trim_matches(is_edge).to_lowercase();
    let mut words = said.split_whitespace();
    let is_nothing = matches!(
        words.next(),
        None | Some("none" | "nothing" | "n/a" | "aucun" | "aucune" | "rien" | "néant")
    );
    // `None found` still says nothing, `none of the callers checks it` does.
    let rest: Vec<&str> = words.collect();
    is_nothing
        && matches!(
            rest[..],
            [] | ["found"] | ["to", "report"] | ["finding" | "findings" | "retour" | "problème"] | ["à", "signaler"]
        )
}

/// The findings a review wrote, none when its text is not a list of them.
pub fn read_findings(text: &str) -> Option<Vec<FindingView>> {
    if says_nothing(text) {
        return Some(Vec::new());
    }
    let mut items: Vec<(&str, String, Option<FindingSeverity>)> = Vec::new();
    // A review may group its findings under the name of their severity.
    let mut group = None;
    for line in text.lines() {
        if let Some(head) = item_start(line) {
            let is_heading = line.starts_with('#');
            let severity = head.split_whitespace().next().and_then(severity_of);
            if is_heading && severity.is_some() && head.split_whitespace().count() <= 2 {
                group = severity;
            } else {
                items.push((head, String::new(), group));
            }
        } else if let Some((_, body, _)) = items.last_mut() {
            body.push_str(line.trim());
            body.push('\n');
        }
    }
    let findings: Vec<_> = items
        .iter()
        .map(|(head, body, group)| read_finding(head, body, *group))
        .collect();
    // Any list has items: one is a finding when something tells how serious it is.
    let is_report = !findings.is_empty() && findings.iter().all(|finding| finding.severity.is_some());
    is_report.then_some(findings)
}

/// Why a review gave its level of risk, without the level: `Low: a single screen`.
pub fn risk_note(text: &str) -> Option<String> {
    let text = text.trim();
    let levels = ["very low", "very-low", "low", "medium", "high"];
    let start = text.trim_start_matches(|character: char| !character.is_alphabetic());
    let rest = levels
        .iter()
        .find_map(|level| {
            let is_level = start
                .get(..level.len())
                .is_some_and(|begin| begin.eq_ignore_ascii_case(level));
            is_level.then(|| &start[level.len()..])
        })
        .unwrap_or(text);
    let rest = rest.trim_start_matches(|character: char| !character.is_alphanumeric() && character != '`');
    let mut letters = rest.trim_end().chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_findings_the_way_the_bricks_ask_for_them() {
        let text = "- high, Data Integrity | src/orders/save.rs:42 | An order is saved twice | Two clicks on Pay \
                    send two requests.\n- low | web/cart.tsx:7-9 | The total flickers | The price loads late.";
        let findings = read_findings(text).expect("findings");
        assert_eq!(
            findings,
            [
                FindingView {
                    severity: Some(FindingSeverity::High),
                    category: Some("Data Integrity".to_owned()),
                    path: Some("src/orders/save.rs".to_owned()),
                    line: Some(42),
                    title: "An order is saved twice".to_owned(),
                    text: "Two clicks on Pay send two requests.".to_owned(),
                },
                FindingView {
                    severity: Some(FindingSeverity::Low),
                    category: None,
                    path: Some("web/cart.tsx".to_owned()),
                    line: Some(7),
                    title: "The total flickers".to_owned(),
                    text: "The price loads late.".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn reads_the_findings_an_agent_wrote_its_own_way() {
        let text = "Deux retours.\n\n1. **Moyen** - `src/invoices/list.tsx:14` : un filtre vide exporte tout. Vu avec \
                    zéro client.\n   Le bouton reste actif.\n\n## Low\n- `api/export.rs:3` Le nom est en dur";
        let findings = read_findings(text).expect("findings");
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].severity, Some(FindingSeverity::Medium));
        assert_eq!(
            (findings[0].path.as_deref(), findings[0].line),
            (Some("src/invoices/list.tsx"), Some(14))
        );
        assert_eq!(findings[0].title, "un filtre vide exporte tout");
        assert_eq!(findings[0].text, "Vu avec zéro client.\n\nLe bouton reste actif.");
        assert_eq!(findings[1].severity, Some(FindingSeverity::Low));
        assert_eq!(findings[1].title, "Le nom est en dur");
    }

    #[test]
    fn leaves_a_report_that_is_no_list_of_findings_as_it_is() {
        assert_eq!(read_findings("none"), Some(Vec::new()));
        assert_eq!(read_findings("Tout est bon, voir le commit."), None);
        assert_eq!(read_findings("- le parser\n- la vue"), None);
    }

    #[test]
    fn knows_a_field_that_says_nothing_however_it_is_written() {
        for text in [
            "",
            "none",
            "None.",
            "**None**",
            "- none",
            "Aucun retour.",
            "Rien à signaler",
            "N/A",
            "-",
        ] {
            assert!(says_nothing(text), "{text}");
            assert_eq!(read_findings(text), Some(Vec::new()), "{text}");
        }
        for text in [
            "None of the callers checks it",
            "Aucun test ne couvre l'export",
            "0",
            "ok",
        ] {
            assert!(!says_nothing(text), "{text}");
        }
    }

    #[test]
    fn takes_the_level_off_the_reason_of_a_risk() {
        assert_eq!(risk_note("Very low: a page only.").as_deref(), Some("A page only."));
        assert_eq!(
            risk_note("**medium** - l'écran change").as_deref(),
            Some("L'écran change")
        );
        assert_eq!(risk_note("Isolé et testé").as_deref(), Some("Isolé et testé"));
        assert_eq!(risk_note("low"), None);
    }
}
