// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How risky a merge request is, from what it changes: a floor the reviewer can only raise.

use serde::{Deserialize, Serialize};

use crate::contract::{DeliveryKind, FileChange, RiskLevel};
use crate::language::tr;

/// Lines of code a merge request may change and still be read at a glance, be a small one, be a big one.
const VERY_LOW_LINES: u32 = 60;
const LOW_LINES: u32 = 400;
const MEDIUM_LINES: u32 = 1000;
const VERY_LOW_FILES: usize = 5;

const DATA_WORDS: [&str; 5] = ["migration", "migrations", "migrate", "schema", "sql"];
const ACCESS_WORDS: [&str; 18] = [
    "auth",
    "authentication",
    "authorization",
    "login",
    "logout",
    "oauth",
    "jwt",
    "password",
    "passwords",
    "permission",
    "permissions",
    "credential",
    "credentials",
    "secret",
    "secrets",
    "crypto",
    "security",
    "authentification",
];
const PAYMENT_WORDS: [&str; 9] = [
    "payment",
    "payments",
    "billing",
    "checkout",
    "invoice",
    "invoices",
    "stripe",
    "paiement",
    "paiements",
];
const CONFIG_FILES: [&str; 12] = [
    "dockerfile",
    "docker-compose.yml",
    "compose.yml",
    ".gitlab-ci.yml",
    "jenkinsfile",
    "makefile",
    "package.json",
    "cargo.toml",
    "pyproject.toml",
    "go.mod",
    "pom.xml",
    "composer.json",
];
const CONFIG_FOLDERS: [&str; 6] = [".github", ".gitlab", "terraform", "helm", "k8s", "ansible"];
const LOCK_FILES: [&str; 9] = [
    "cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "composer.lock",
    "poetry.lock",
    "uv.lock",
    "go.sum",
    "gemfile.lock",
];
const DOC_EXTENSIONS: [&str; 5] = ["md", "mdx", "txt", "rst", "adoc"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskReason {
    Data,
    Access,
    Payment,
    Config,
    Size,
    /// A file is too large, or there are too many: something was not read.
    Unread,
}

impl RiskReason {
    pub fn label(self) -> String {
        match self {
            Self::Data => tr!("touche à la structure des données", "changes the shape of the data"),
            Self::Access => tr!("touche aux accès", "changes who gets in"),
            Self::Payment => tr!("touche au paiement", "touches payments"),
            Self::Config => tr!("change la configuration", "changes the configuration"),
            Self::Size => tr!("beaucoup de lignes à relire", "many lines to read"),
            Self::Unread => tr!("n'a pas pu être lue en entier", "could not be read in full"),
        }
    }

    fn level(self) -> RiskLevel {
        match self {
            Self::Data | Self::Access | Self::Payment => RiskLevel::High,
            Self::Config | Self::Size | Self::Unread => RiskLevel::Medium,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assessment {
    pub level: RiskLevel,
    pub reasons: Vec<RiskReason>,
    pub added: u32,
    pub removed: u32,
}

/// The words of a path in lower case, `userAuth` counting for two.
fn words(path: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut was_lower = false;
    for character in path.chars() {
        let is_break = !character.is_alphanumeric() || (character.is_uppercase() && was_lower);
        if is_break {
            words.push(String::new());
        }
        if character.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(character.to_lowercase());
        }
        was_lower = character.is_lowercase() || character.is_numeric();
    }
    words
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

pub fn is_test(path: &str) -> bool {
    words(path)
        .iter()
        .any(|word| matches!(word.as_str(), "test" | "tests" | "spec" | "specs" | "fixtures" | "e2e"))
}

fn is_doc(path: &str) -> bool {
    let name = file_name(path);
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| DOC_EXTENSIONS.contains(&extension))
}

fn is_lock(path: &str) -> bool {
    LOCK_FILES.contains(&file_name(path).as_str())
}

fn is_config(path: &str) -> bool {
    CONFIG_FILES.contains(&file_name(path).as_str())
        || path.split('/').any(|folder| CONFIG_FOLDERS.contains(&folder))
        || file_name(path).starts_with(".env")
}

/// `is_whole` is false when the forge did not give every file.
pub fn assess(files: &[FileChange], is_whole: bool) -> Assessment {
    let mut reasons = Vec::new();
    // Neither tests nor pages change what runs: what they are about does not matter.
    let code: Vec<&FileChange> = files
        .iter()
        .filter(|file| !file.is_test && !is_doc(&file.path) && !is_lock(&file.path))
        .collect();
    let paths = || {
        code.iter()
            .flat_map(|file| [Some(&file.path), file.previous_path.as_ref()])
            .flatten()
    };
    let touches = |names: &[&str]| paths().any(|path| words(path).iter().any(|word| names.contains(&word.as_str())));
    if touches(&DATA_WORDS) {
        reasons.push(RiskReason::Data);
    }
    if touches(&ACCESS_WORDS) {
        reasons.push(RiskReason::Access);
    }
    if touches(&PAYMENT_WORDS) {
        reasons.push(RiskReason::Payment);
    }
    if paths().any(|path| is_config(path)) {
        reasons.push(RiskReason::Config);
    }
    let is_read =
        |file: &&FileChange| file.patch.is_some() || (file.added + file.removed == 0 && file.previous_path.is_some());
    if !is_whole || !code.iter().all(is_read) {
        reasons.push(RiskReason::Unread);
    }
    let lines: u32 = code.iter().map(|file| file.added + file.removed).sum();
    let size = if lines <= VERY_LOW_LINES && code.len() <= VERY_LOW_FILES {
        RiskLevel::VeryLow
    } else if lines <= LOW_LINES {
        RiskLevel::Low
    } else if lines <= MEDIUM_LINES {
        RiskLevel::Medium
    } else {
        RiskLevel::High
    };
    if size >= RiskLevel::Medium {
        reasons.push(RiskReason::Size);
    }
    Assessment {
        level: reasons.iter().map(|reason| reason.level()).fold(size, RiskLevel::max),
        reasons,
        added: files.iter().map(|file| file.added).sum(),
        removed: files.iter().map(|file| file.removed).sum(),
    }
}

/// What a merge request is, from its title when it follows the usual prefixes, else from its files.
pub fn kind_of(title: &str, files: &[FileChange]) -> DeliveryKind {
    let prefix = title.split([':', '(', '!']).next().unwrap_or_default().trim();
    match prefix.to_lowercase().as_str() {
        "feat" | "feature" => return DeliveryKind::Feature,
        "fix" | "hotfix" | "bugfix" => return DeliveryKind::Fix,
        "docs" | "doc" => return DeliveryKind::Docs,
        "test" | "tests" => return DeliveryKind::Tests,
        "ci" | "build" | "chore" => return DeliveryKind::Config,
        "refactor" | "perf" | "style" => return DeliveryKind::Other,
        _ => {}
    }
    let all = |is_kind: fn(&str) -> bool| !files.is_empty() && files.iter().all(|file| is_kind(&file.path));
    if all(is_doc) {
        DeliveryKind::Docs
    } else if all(is_test) {
        DeliveryKind::Tests
    } else if all(is_config) {
        DeliveryKind::Config
    } else {
        DeliveryKind::Other
    }
}

/// The level a reviewer wrote, when its answer starts with one.
pub fn read_level(text: &str) -> Option<RiskLevel> {
    let text = text
        .trim_start_matches(|character: char| !character.is_alphabetic())
        .to_lowercase()
        .replace('-', " ");
    [
        ("very low", RiskLevel::VeryLow),
        ("low", RiskLevel::Low),
        ("medium", RiskLevel::Medium),
        ("high", RiskLevel::High),
    ]
    .into_iter()
    .find_map(|(name, level)| text.starts_with(name).then_some(level))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::FileStatus;

    fn file(path: &str, added: u32) -> FileChange {
        FileChange {
            path: path.to_owned(),
            previous_path: None,
            status: FileStatus::Changed,
            added,
            removed: 0,
            patch: Some("@@ -1 +1 @@".to_owned()),
            is_test: is_test(path),
        }
    }

    fn level(files: &[FileChange]) -> RiskLevel {
        assess(files, true).level
    }

    #[test]
    fn grows_with_the_code_to_read_but_not_with_its_tests_nor_its_pages() {
        assert_eq!(level(&[file("src/export.rs", 17)]), RiskLevel::VeryLow);
        assert_eq!(level(&[file("src/export.rs", 61)]), RiskLevel::Low);
        assert_eq!(level(&[file("src/export.rs", 401)]), RiskLevel::Medium);
        assert_eq!(level(&[file("src/export.rs", 1001)]), RiskLevel::High);
        let around = [
            file("src/export.rs", 17),
            file("tests/export.rs", 900),
            file("docs/export.md", 900),
            file("Cargo.lock", 900),
        ];
        assert_eq!(level(&around), RiskLevel::VeryLow);
    }

    #[test]
    fn is_high_as_soon_as_data_access_or_payment_is_touched() {
        for (path, reason) in [
            ("db/migrations/0012_add_column.py", RiskReason::Data),
            ("src/userAuth.ts", RiskReason::Access),
            ("src/payment/retry.rs", RiskReason::Payment),
        ] {
            let assessment = assess(&[file(path, 1)], true);
            assert_eq!(
                (assessment.level, assessment.reasons),
                (RiskLevel::High, vec![reason]),
                "{path}"
            );
        }
        assert_eq!(
            level(&[file("src/author.rs", 1)]),
            RiskLevel::VeryLow,
            "a word, not a part of one"
        );
        assert_eq!(
            level(&[file("tests/payment.rs", 1)]),
            RiskLevel::VeryLow,
            "a test changes nothing that runs"
        );
        let moved = FileChange {
            previous_path: Some("src/auth/token.rs".to_owned()),
            ..file("src/shared/token.rs", 1)
        };
        assert_eq!(level(&[moved]), RiskLevel::High);
    }

    #[test]
    fn never_calls_safe_what_it_could_not_read() {
        let large = FileChange {
            patch: None,
            ..file("assets/data.json", 0)
        };
        assert_eq!(level(&[large]), RiskLevel::Medium);
        assert_eq!(assess(&[file("src/a.rs", 1)], false).level, RiskLevel::Medium);
        assert_eq!(level(&[file(".github/workflows/ci.yml", 1)]), RiskLevel::Medium);
    }

    #[test]
    fn tells_what_a_merge_request_is() {
        assert_eq!(kind_of("feat(shop): export, SHOP-12", &[]), DeliveryKind::Feature);
        assert_eq!(kind_of("Guide", &[file("docs/guide.md", 1)]), DeliveryKind::Docs);
        assert_eq!(kind_of("Export", &[file("src/a.rs", 1)]), DeliveryKind::Other);
        assert_eq!(read_level("**Very low**: isolated"), Some(RiskLevel::VeryLow));
        assert_eq!(read_level("High, it drops a column"), Some(RiskLevel::High));
        assert_eq!(read_level("I would merge it"), None);
    }
}
