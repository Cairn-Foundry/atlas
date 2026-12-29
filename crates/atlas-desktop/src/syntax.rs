// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The colours of the languages: what each piece of a line of code is.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use adret::theme::SyntaxColors;
use gpui_kit::{FontWeight, HighlightStyle};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// Read once, by the first file that is coloured.
static LANGUAGES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
/// Past that, a line was written by a tool: reading it costs more than its colours bring.
const MAX_LINE_BYTES: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Comment,
    String,
    Value,
    Keyword,
    Type,
    Call,
}

/// The pieces of a line that have a colour, in order.
pub type Spans = Vec<(Range<usize>, Kind)>;

impl Kind {
    pub fn style(self, colors: &SyntaxColors) -> HighlightStyle {
        let color = match self {
            Self::Comment => colors.comment,
            Self::String => colors.string,
            Self::Value => colors.value,
            Self::Keyword => colors.keyword,
            Self::Type => colors.r#type,
            Self::Call => colors.call,
        };
        HighlightStyle {
            color: Some(color),
            font_weight: (self == Self::Keyword).then_some(FontWeight::BOLD),
            ..HighlightStyle::default()
        }
    }

    /// None lets the scope around it decide: the quotes of a string are of the string.
    fn of(scope: Scope) -> Option<Self> {
        let scope = scope.build_string();
        let is = |names: &[&str]| names.iter().any(|name| scope.starts_with(name));
        Some(if is(&["comment"]) {
            Self::Comment
        } else if is(&["string"]) {
            Self::String
        } else if is(&["constant", "support.constant"]) {
            Self::Value
        } else if is(&["entity.name.function", "support.function", "variable.function"]) {
            Self::Call
        } else if is(&[
            "entity.name",
            "support.type",
            "support.class",
            "entity.other.inherited-class",
        ]) {
            Self::Type
        } else if is(&["keyword.operator"]) {
            return None;
        } else if is(&["keyword", "storage"]) {
            Self::Keyword
        } else {
            return None;
        })
    }
}

fn language_of(path: &str) -> Option<&'static SyntaxReference> {
    let name = path.rsplit('/').next()?;
    let extension = name.rsplit('.').next()?;
    // `Dockerfile` and `Makefile` are known by their whole name.
    [name, extension]
        .into_iter()
        .find_map(|token| LANGUAGES.find_syntax_by_extension(token))
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Reads one side of a file line after line, since a string or a comment may span several.
pub struct Reader {
    state: ParseState,
    scopes: ScopeStack,
    language: &'static SyntaxReference,
    kinds: HashMap<Scope, Option<Kind>>,
}

impl Reader {
    /// None for a file whose language is not known.
    pub fn new(path: &str) -> Option<Self> {
        let language = language_of(path)?;
        Some(Self {
            state: ParseState::new(language),
            scopes: ScopeStack::new(),
            language,
            kinds: HashMap::new(),
        })
    }

    /// The next line does not follow the last one.
    pub fn skip(&mut self) {
        self.state = ParseState::new(self.language);
        self.scopes = ScopeStack::new();
    }

    fn kind(&mut self) -> Option<Kind> {
        let kinds = &mut self.kinds;
        self.scopes
            .as_slice()
            .iter()
            .rev()
            .find_map(|scope| *kinds.entry(*scope).or_insert_with(|| Kind::of(*scope)))
    }

    pub fn read(&mut self, line: &str) -> Spans {
        let mut spans = Spans::new();
        if line.len() > MAX_LINE_BYTES {
            return spans;
        }
        let Ok(operations) = self.state.parse_line(&format!("{line}\n"), &LANGUAGES) else {
            return spans;
        };
        let mut start = 0;
        let mut push = |range: Range<usize>, kind: Option<Kind>| {
            // The end of the line is not in the text that is drawn.
            let range = range.start..range.end.min(line.len());
            let Some(kind) = kind.filter(|_| !range.is_empty()) else {
                return;
            };
            match spans.last_mut() {
                Some((last, last_kind)) if last.end == range.start && *last_kind == kind => last.end = range.end,
                _ => spans.push((range, kind)),
            }
        };
        for (index, operation) in operations {
            push(start..index, self.kind());
            // A scope that does not nest only costs a colour.
            let _ = self.scopes.apply(&operation);
            start = index;
        }
        push(start..line.len(), self.kind());
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces<'a>(spans: &Spans, line: &'a str) -> Vec<(&'a str, Kind)> {
        spans
            .iter()
            .map(|(range, kind)| (&line[range.clone()], *kind))
            .collect()
    }

    #[test]
    fn tells_what_the_pieces_of_a_line_are() {
        let line = "fn total() -> u32 { 12 } // l'été";
        let spans = Reader::new("src/main.rs").expect("rust").read(line);
        let pieces = pieces(&spans, line);
        assert!(pieces.contains(&("total", Kind::Call)), "{pieces:?}");
        assert!(pieces.contains(&("12", Kind::Value)), "{pieces:?}");
        assert_eq!(pieces.last(), Some(&("// l'été", Kind::Comment)));
    }

    #[test]
    fn remembers_a_comment_from_one_line_to_the_next_until_lines_are_skipped() {
        let mut reader = Reader::new("web/cart.ts").expect("typescript");
        reader.read("/* a note");
        assert_eq!(reader.read("on two lines"), [(0..12, Kind::Comment)]);
        reader.skip();
        assert_ne!(reader.read("on two lines"), [(0..12, Kind::Comment)]);
    }

    #[test]
    fn knows_the_usual_files_and_leaves_the_others_alone() {
        for path in [
            "a.py",
            "a.tsx",
            "a.vue",
            "a.toml",
            "Dockerfile",
            "a.kt",
            "a.php",
            "a.yml",
        ] {
            assert!(Reader::new(path).is_some(), "{path}");
        }
        assert!(Reader::new("notes.unknown").is_none());
        assert!(Reader::new("LICENSE").is_none());
    }
}
