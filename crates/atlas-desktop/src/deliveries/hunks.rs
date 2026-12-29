// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The lines of a patch, and those the patch leaves out between them.

use std::collections::HashMap;

/// Lines one click brings.
pub const STEP: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Added,
    Removed,
    Same,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// Its place in the file as it was, then as it is.
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

/// Lines left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// Its rank in the file, what is shown of it being kept under that.
    pub index: usize,
    /// How many are left, none at the end of a file that was not read.
    pub hidden: Option<usize>,
    /// The function or the section the next lines are in.
    pub place: String,
    pub has_lines_above: bool,
    pub has_lines_below: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line(Line),
    Gap(Gap),
}

/// What the master opened of a gap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Revealed {
    /// Lines following those above.
    pub from_top: usize,
    /// Lines leading to those below.
    pub from_bottom: usize,
}

struct Hunk {
    /// The lines right before it, in the file as it was and as it is.
    before: (usize, usize),
    /// Its last lines.
    end: (usize, usize),
    /// Whether the file has lines on both sides: a new or a removed file is whole in its patch.
    is_partial: bool,
    place: String,
    lines: Vec<Line>,
}

/// `12,3` or `12`: where a hunk starts and how many lines it has.
fn range(text: &str) -> Option<(usize, usize)> {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn open(header: &str) -> Option<Hunk> {
    let (ranges, place) = header.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let (old, new) = (range(old)?, range(new)?);
    // A side without a line names the one before the hunk, the other its first one.
    let before = |(start, count): (usize, usize)| if count == 0 { start } else { start.saturating_sub(1) };
    let before = (before(old), before(new));
    Some(Hunk {
        before,
        end: before,
        is_partial: old != (0, 0) && new != (0, 0),
        place: place.trim().to_owned(),
        lines: Vec::new(),
    })
}

/// A tab as wide as the four spaces it is drawn with.
fn drawn(text: &str) -> String {
    text.replace('\t', "    ")
}

fn hunks(patch: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    for line in patch.lines() {
        if line.starts_with("@@") {
            hunks.extend(open(line));
            continue;
        }
        let Some(hunk) = hunks.last_mut() else { continue };
        let kind = match line.chars().next() {
            Some('+') => LineKind::Added,
            Some('-') => LineKind::Removed,
            // "\ No newline at end of file"
            Some('\\') => continue,
            _ => LineKind::Same,
        };
        let old = (kind != LineKind::Added).then(|| {
            hunk.end.0 += 1;
            hunk.end.0
        });
        let new = (kind != LineKind::Removed).then(|| {
            hunk.end.1 += 1;
            hunk.end.1
        });
        hunk.lines.push(Line {
            kind,
            old,
            new,
            text: drawn(line.get(1..).unwrap_or_default()),
        });
    }
    hunks
}

/// The rows of a file: its patch, and between its hunks what `revealed` opened of `file`, the lines
/// of the file as the merge request leaves it, once they are read.
pub fn rows(patch: &str, revealed: &HashMap<usize, Revealed>, file: Option<&[String]>) -> Vec<Row> {
    let hunks = hunks(patch);
    let count = hunks.len();
    let mut rows = Vec::new();
    let mut last = (0, 0);
    let fill = |index: usize, last: (usize, usize), next: Option<(usize, String)>, rows: &mut Vec<Row>| {
        let end = next.as_ref().map(|(before, _)| *before).or(file.map(<[String]>::len));
        let size = end.map(|end| end.saturating_sub(last.1));
        let opened = revealed.get(&index).copied().unwrap_or_default();
        let (from_top, from_bottom) = match (file, size) {
            (Some(_), Some(size)) => {
                let from_top = opened.from_top.min(size);
                (from_top, opened.from_bottom.min(size - from_top))
            }
            _ => (0, 0),
        };
        let same = |offset: usize| {
            let text = file.and_then(|file| file.get(last.1 + offset - 1));
            Row::Line(Line {
                kind: LineKind::Same,
                old: Some(last.0 + offset),
                new: Some(last.1 + offset),
                text: drawn(text.map_or("", String::as_str)),
            })
        };
        rows.extend((1..=from_top).map(same));
        let hidden = size.map(|size| size - from_top - from_bottom);
        if hidden != Some(0) {
            rows.push(Row::Gap(Gap {
                index,
                hidden,
                has_lines_above: last.1 > 0,
                has_lines_below: next.is_some(),
                place: next.map(|(_, place)| place).unwrap_or_default(),
            }));
        }
        if let Some(size) = size {
            rows.extend((size - from_bottom + 1..=size).map(same));
        }
    };
    for (index, hunk) in hunks.into_iter().enumerate() {
        if hunk.is_partial {
            fill(index, last, Some((hunk.before.1, hunk.place)), &mut rows);
        }
        last = hunk.end;
        rows.extend(hunk.lines.into_iter().map(Row::Line));
        if index + 1 == count && hunk.is_partial {
            fill(count, last, None, &mut rows);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "@@ -3,2 +3,3 @@ fn main() {\n same\n-old\n+\tnew\n+more\n@@ -8 +9 @@\n-a\n+b\n\\ No newline";

    fn file(count: usize) -> Vec<String> {
        (1..=count).map(|line| format!("line {line}")).collect()
    }

    /// Each row in one word: the lines by the numbers they have, the gaps by what they hide.
    fn told(rows: &[Row]) -> Vec<String> {
        let number = |line: Option<usize>| line.map_or_else(|| "-".to_owned(), |line| line.to_string());
        rows.iter()
            .map(|row| match row {
                Row::Line(line) => format!("{}:{}", number(line.old), number(line.new)),
                Row::Gap(gap) => format!("gap {} hides {:?}", gap.index, gap.hidden),
            })
            .collect()
    }

    #[test]
    fn numbers_the_lines_of_a_patch_and_tells_what_it_leaves_out() {
        let rows = rows(PATCH, &HashMap::new(), None);
        assert_eq!(
            told(&rows),
            [
                "gap 0 hides Some(2)",
                "3:3",
                "4:-",
                "-:4",
                "-:5",
                "gap 1 hides Some(3)",
                "8:-",
                "-:9",
                "gap 2 hides None"
            ]
        );
        let Row::Gap(first) = &rows[0] else { panic!("a gap") };
        assert_eq!(first.place, "fn main() {");
        assert!(!first.has_lines_above && first.has_lines_below);
        let Row::Line(added) = &rows[3] else { panic!("a line") };
        assert_eq!((added.kind, added.text.as_str()), (LineKind::Added, "    new"));
    }

    #[test]
    fn opens_a_gap_from_both_ends_until_nothing_is_hidden() {
        let file = file(11);
        let open = |from_top, from_bottom| HashMap::from([(1, Revealed { from_top, from_bottom })]);
        let around = |rows: Vec<Row>| told(&rows)[5..9].join(", ");
        assert_eq!(
            around(rows(PATCH, &open(1, 0), Some(&file))),
            "5:6, gap 1 hides Some(2), 8:-, -:9"
        );
        assert_eq!(
            around(rows(PATCH, &open(1, 1), Some(&file))),
            "5:6, gap 1 hides Some(1), 7:8, 8:-"
        );
        let all = rows(PATCH, &open(STEP, STEP), Some(&file));
        assert_eq!(told(&all)[5..8].join(", "), "5:6, 6:7, 7:8");
        let Row::Line(shown) = &all[5] else { panic!("a line") };
        assert_eq!(shown.text, "line 6");
        // The end of the file is known once it is read.
        assert_eq!(told(&all).last().expect("a row"), "gap 2 hides Some(2)");
    }

    #[test]
    fn hides_nothing_of_a_file_that_is_new_or_gone() {
        for patch in ["@@ -0,0 +1,2 @@\n+a\n+b", "@@ -1,2 +0,0 @@\n-a\n-b"] {
            let rows = rows(patch, &HashMap::new(), None);
            assert!(rows.iter().all(|row| matches!(row, Row::Line(_))), "{patch}");
        }
    }
}
