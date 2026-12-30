// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The lines of code picked with the pointer in a changed file, to copy them.

use std::ops::Range;

use gpui_kit::component::input::Copy;
use gpui_kit::{App, KeyBinding};

use super::hunks::Row;

/// Where the keys below hold: the changed files.
pub(super) const CONTEXT: &str = "ChangedCode";

pub fn init(cx: &mut App) {
    let copy = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" };
    cx.bind_keys([KeyBinding::new(copy, Copy, Some(CONTEXT))]);
}

/// A row of the file, then a byte of its line.
type Place = (usize, usize);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub path: String,
    anchor: Place,
    head: Place,
    /// Whether the button that started it is still down.
    is_held: bool,
}

/// The word around a byte of a line, or the one character there when it is not in a word.
fn word_at(line: &str, index: usize) -> Range<usize> {
    let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let start = line[..index].rfind(|letter| !is_word(letter)).map_or(0, |found| {
        found + line[found..].chars().next().map_or(0, char::len_utf8)
    });
    let end = line[index..]
        .find(|letter| !is_word(letter))
        .map_or(line.len(), |found| index + found);
    if start < end {
        return start..end;
    }
    index..index + line[index..].chars().next().map_or(0, char::len_utf8)
}

impl Selection {
    /// One click starts a selection, two take a word, three the line.
    pub fn starting(path: String, row: usize, line: &str, index: usize, click_count: usize) -> Self {
        let taken = match click_count {
            0 | 1 => index..index,
            2 => word_at(line, index),
            _ => 0..line.len(),
        };
        Self {
            path,
            anchor: (row, taken.start),
            head: (row, taken.end),
            is_held: click_count < 2,
        }
    }

    /// Follows the pointer, and says whether that changed what is picked.
    pub fn drag(&mut self, path: &str, row: usize, index: usize, is_pressed: bool) -> bool {
        self.is_held &= is_pressed;
        let is_moving = self.is_held && self.path == path && self.head != (row, index);
        if is_moving {
            self.head = (row, index);
        }
        is_moving
    }

    /// What is picked in a line of that length.
    pub fn in_row(&self, row: usize, length: usize) -> Option<Range<usize>> {
        let (start, end) = (self.anchor.min(self.head), self.anchor.max(self.head));
        if row < start.0 || row > end.0 {
            return None;
        }
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 { end.1 } else { length };
        Some(from..to)
    }

    /// The code picked, without the signs, the numbers nor the lines left out.
    pub fn text(&self, rows: &[Row]) -> String {
        let lines = rows.iter().enumerate().filter_map(|(index, row)| match row {
            Row::Line(line) => line.text.get(self.in_row(index, line.text.len())?),
            Row::Gap(_) => None,
        });
        lines.collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::hunks::rows;
    use super::*;

    fn place_of(rows: &[Row], text: &str) -> usize {
        let is_there = |row: &Row| matches!(row, Row::Line(line) if line.text == text);
        rows.iter().position(is_there).expect("a line")
    }

    #[test]
    fn copies_the_code_alone_whichever_way_it_was_picked() {
        let rows = rows(
            "@@ -4,2 +4,2 @@\n first\n-old line\n+new line\n@@ -20,1 +20,1 @@\n last\n",
            &HashMap::new(),
            None,
        );
        let (first, last) = (place_of(&rows, "first"), place_of(&rows, "last"));
        let mut down = Selection::starting("a.ts".to_owned(), first, "first", 2, 1);
        assert!(down.drag("a.ts", last, 3, true));
        assert_eq!(down.text(&rows), "rst\nold line\nnew line\nlas");
        let mut up = Selection::starting("a.ts".to_owned(), last, "last", 3, 1);
        assert!(up.drag("a.ts", first, 2, true));
        assert_eq!(up.text(&rows), down.text(&rows));
    }

    #[test]
    fn follows_the_pointer_only_in_its_file_and_while_the_button_is_down() {
        let mut picked = Selection::starting("a.ts".to_owned(), 0, "let total = 1;", 0, 1);
        assert!(!picked.drag("b.ts", 0, 4, true));
        assert!(picked.drag("a.ts", 0, 4, true));
        assert!(!picked.drag("a.ts", 0, 9, false));
        assert!(!picked.drag("a.ts", 0, 9, true));
        assert_eq!(picked.in_row(0, 14), Some(0..4));
    }

    #[test]
    fn two_clicks_take_a_word_and_three_the_line() {
        let line = "let été_2 = 1;";
        let picked = |index, clicks| {
            let picked = Selection::starting("a.ts".to_owned(), 0, line, index, clicks);
            line[picked.in_row(0, line.len()).expect("a range")].to_owned()
        };
        assert_eq!(picked(6, 2), "été_2");
        assert_eq!(picked(12, 2), "=");
        assert_eq!(picked(6, 3), line);
    }
}
