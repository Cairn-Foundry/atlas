// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The changes of a delivery: its files drawn one by one, beside their tree.

use std::collections::HashMap;
use std::sync::Arc;

use adret::components::choice::Switch;
use adret::icon::{Icon, IconName};
use adret::theme::ActiveTheme as _;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    ScrollAnchor, SharedString, StatefulInteractiveElement, Styled, StyledText, Window, div, prelude::FluentBuilder,
    px,
};

use super::hunks::{Gap, Line, LineKind, Revealed, Row, STEP, rows};
use super::review::{chip, is_about, severity_colors};
use super::{DeliveriesView, heading};
use crate::model::{DeliveryDetail, FileChange, FileText, FindingView};
use crate::navigation::search_field;
use crate::preferences::Preferences;
use crate::sticky::sticky_section;
use crate::syntax::{Reader, Spans};
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{KeyboardStop as _, tip};

/// Lines the files show on their own before the next ones wait for a click.
const OPEN_LINES: u32 = 800;
/// Past that many lines a file is read on its forge.
const MAX_FILE_LINES: usize = 600;
/// Narrower beside their tree, the files go under it.
const FILES_MIN_WIDTH: f32 = 460.0;
const FILE_RADIUS: f32 = 18.0;

/// What the sheet keeps of the files it shows, for one commit.
#[derive(Default)]
pub(super) struct Files {
    /// What the master opened between the hunks, by file.
    revealed: HashMap<String, HashMap<usize, Revealed>>,
    /// The whole files, read to fill what the patches leave out.
    texts: HashMap<String, Whole>,
    /// The rows of the open files, drawn again and again.
    rows: HashMap<String, Arc<Vec<Row>>>,
    /// The colours of these rows, none while they are read or for a language nobody knows.
    colors: HashMap<String, Option<Arc<Vec<Spans>>>>,
    anchors: HashMap<String, ScrollAnchor>,
}

enum Whole {
    Reading,
    Read(Vec<String>),
    Failed(String),
}

impl Files {
    fn redraw(&mut self, path: &str) {
        self.rows.remove(path);
        self.colors.remove(path);
    }
}

fn colored(path: &str, rows: &[Row]) -> Option<Vec<Spans>> {
    let (mut old, mut new) = (Reader::new(path)?, Reader::new(path)?);
    let spans = rows.iter().take(MAX_FILE_LINES).map(|row| match row {
        Row::Gap(_) => {
            old.skip();
            new.skip();
            Spans::new()
        }
        Row::Line(line) => match line.kind {
            LineKind::Removed => old.read(&line.text),
            LineKind::Added => new.read(&line.text),
            LineKind::Same => {
                old.read(&line.text);
                new.read(&line.text)
            }
        },
    });
    Some(spans.collect())
}

/// A finding, and its rank in the report.
type Numbered<'a> = (usize, &'a FindingView);

/// The findings to draw under each row, then those about the whole file or about a line left out.
fn placed<'a>(rows: &[Row], findings: &[Numbered<'a>]) -> (HashMap<usize, Vec<Numbered<'a>>>, Vec<Numbered<'a>>) {
    let mut under_rows: HashMap<usize, Vec<_>> = HashMap::new();
    let mut elsewhere = Vec::new();
    for found in findings {
        let line = found.1.line.and_then(|line| usize::try_from(line).ok());
        let row = line.and_then(|wanted| {
            rows.iter()
                .take(MAX_FILE_LINES)
                .position(|row| matches!(row, Row::Line(line) if line.new == Some(wanted)))
        });
        match row {
            Some(row) => under_rows.entry(row).or_default().push(*found),
            None => elsewhere.push(*found),
        }
    }
    (under_rows, elsewhere)
}

fn counts(added: u32, removed: u32, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .gap_2()
        .text_size(text::LABEL)
        .font_weight(FontWeight::SEMIBOLD)
        .when(added > 0, |row| {
            row.child(div().text_color(palette.success_text).child(format!("+{added}")))
        })
        .when(removed > 0, |row| {
            row.child(div().text_color(palette.blocked_text).child(format!("-{removed}")))
        })
}

fn code_line(line: &Line, spans: Option<&Spans>, palette: &Palette, cx: &App) -> Div {
    let (sign, fill) = match line.kind {
        LineKind::Added => ("+", Some(palette.success.opacity(0.16))),
        LineKind::Removed => ("-", Some(palette.blocked.opacity(0.14))),
        LineKind::Same => ("", None),
    };
    let number = line.new.or(line.old).map(|number| number.to_string());
    let code = StyledText::new(line.text.clone());
    let code = match spans {
        Some(spans) => {
            let colors = &cx.theme().syntax;
            code.with_highlights(spans.iter().map(|(range, kind)| (range.clone(), kind.style(colors))))
        }
        None => code,
    };
    div()
        .flex()
        .px_4()
        .gap_3()
        .when_some(fill, gpui_kit::Styled::bg)
        .child(
            div()
                .flex_none()
                .w(px(36.0))
                .text_right()
                .text_color(palette.subtle)
                .children(number),
        )
        .child(div().flex_none().w(px(10.0)).child(sign))
        .child(div().flex_1().min_w_0().child(code))
}

impl DeliveriesView {
    /// The files left by the search and the switch, each with whether its lines are shown.
    fn shown_files<'a>(&self, detail: &'a DeliveryDetail, cx: &App) -> Vec<(&'a FileChange, bool)> {
        let query = self.file_search.read(cx).text().trim().to_lowercase();
        let mut open_lines = 0;
        detail
            .files
            .iter()
            .filter(|file| !(self.is_hiding_tests && file.is_test) && file.path.to_lowercase().contains(&query))
            .map(|file| {
                open_lines += file.added + file.removed;
                (file, (open_lines <= OPEN_LINES) != self.toggled.contains(&file.path))
            })
            .collect()
    }

    /// Reads the rows of the open files, and their colours away from the interface.
    pub(super) fn prepare_files(&mut self, detail: &DeliveryDetail, cx: &mut Context<Self>) {
        let is_colored = Preferences::of(cx).is_code_highlighted;
        for (file, is_open) in self.shown_files(detail, cx) {
            let path = &file.path;
            if !self.files.anchors.contains_key(path) {
                let anchor = ScrollAnchor::for_handle(self.scroll.clone());
                self.files.anchors.insert(path.clone(), anchor);
            }
            let Some(patch) = file.patch.as_ref().filter(|_| is_open) else {
                continue;
            };
            let known = self.files.rows.get(path).cloned();
            let file_rows = known.unwrap_or_else(|| {
                let whole = match self.files.texts.get(path) {
                    Some(Whole::Read(lines)) => Some(lines.as_slice()),
                    _ => None,
                };
                let revealed = self.files.revealed.get(path).cloned().unwrap_or_default();
                let read = Arc::new(rows(patch, &revealed, whole));
                self.files.rows.insert(path.clone(), read.clone());
                read
            });
            if !is_colored || self.files.colors.contains_key(path) {
                continue;
            }
            self.files.colors.insert(path.clone(), None);
            let (path, read_rows) = (path.clone(), file_rows.clone());
            let reading = cx.background_spawn(async move { colored(&path, &read_rows) });
            let path = file.path.clone();
            cx.spawn(async move |this, cx| {
                let Some(spans) = reading.await else { return };
                let _ = this.update(cx, |this, cx| {
                    let is_same = this.files.rows.get(&path);
                    if is_same.is_some_and(|rows| Arc::ptr_eq(rows, &file_rows)) {
                        this.files.colors.insert(path, Some(Arc::new(spans)));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Opens a file and brings it to the top of the sheet.
    pub(super) fn go_to_file(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.picked_file = Some(path.to_owned());
        let Some(detail) = self.detail(cx) else { return };
        let is_open = self
            .shown_files(&detail, cx)
            .iter()
            .find_map(|(file, is_open)| (file.path == path).then_some(*is_open));
        if is_open == Some(false) {
            self.toggle_file(path);
        }
        if let Some(anchor) = self.files.anchors.get(path) {
            anchor.scroll_to(window, cx);
        }
        cx.notify();
    }

    fn toggle_file(&mut self, path: &str) {
        if !self.toggled.remove(path) {
            self.toggled.insert(path.to_owned());
        }
    }

    /// Shows more lines of a gap, from the hunk above it or from the one below.
    fn reveal(&mut self, path: &str, gap: usize, is_from_top: bool, cx: &mut Context<Self>) {
        let opened = self.files.revealed.entry(path.to_owned()).or_default();
        let opened = opened.entry(gap).or_default();
        if is_from_top {
            opened.from_top += STEP;
        } else {
            opened.from_bottom += STEP;
        }
        self.files.redraw(path);
        cx.notify();
        if matches!(self.files.texts.get(path), Some(Whole::Reading | Whole::Read(_))) {
            return;
        }
        let Some(delivery) = self.shown(cx) else { return };
        self.files.texts.insert(path.to_owned(), Whole::Reading);
        let route = format!(
            "{}?agentId={}&url={}&path={}",
            routes::DELIVERY_FILE,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&delivery.url),
            routes::encoded(path)
        );
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.get::<FileText>(&route));
        let (path, commit) = (path.to_owned(), self.read_commit.clone());
        cx.spawn(async move |this, cx| {
            let whole = match answer.await {
                Ok(file) => Whole::Read(file.text.lines().map(str::to_owned).collect()),
                Err(error) => Whole::Failed(
                    error.message_or(tr!("Le fichier n'a pas pu être lu.", "The file could not be read.")),
                ),
            };
            let _ = this.update(cx, |this, cx| {
                // Another commit may be on the sheet by now.
                if this.read_commit == commit {
                    this.files.redraw(&path);
                    this.files.texts.insert(path, whole);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn gap(&self, path: &str, gap: &Gap, palette: &Palette, cx: &Context<Self>) -> Div {
        let index = gap.index;
        let more = |is_from_top: bool| {
            let (icon, label) = if is_from_top {
                (
                    IconName::ArrowDown,
                    tr!("Voir les lignes du dessous", "Show the lines below"),
                )
            } else {
                (
                    IconName::ArrowUp,
                    tr!("Voir les lignes du dessus", "Show the lines above"),
                )
            };
            let (path, hover) = (path.to_owned(), palette.selected);
            div()
                .id(SharedString::from(format!("gap:{path}:{index}:{is_from_top}")))
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(22.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(label.clone())
                .tooltip(tip(label))
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.reveal(&path, index, is_from_top, cx)))
                .child(Icon::new(icon).color(palette.subtle))
        };
        let note = match (self.files.texts.get(path), gap.hidden) {
            (Some(Whole::Reading), _) => tr!("Lecture du fichier...", "Reading the file..."),
            (Some(Whole::Failed(reason)), _) => reason.clone(),
            (_, Some(1)) => tr!("1 ligne inchangée", "1 unchanged line"),
            (_, Some(hidden)) => tr!("{hidden} lignes inchangées", "{hidden} unchanged lines"),
            (_, None) => tr!("Suite du fichier", "Rest of the file"),
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_1()
            .bg(palette.bubble)
            .text_color(palette.subtle)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .when(gap.has_lines_above, |row| row.child(more(true)))
                    .when(gap.has_lines_below, |row| row.child(more(false))),
            )
            .child(div().flex_none().child(note))
            .child(div().flex_1().min_w_0().truncate().child(gap.place.clone()))
    }

    fn file(
        &self,
        file: &FileChange,
        findings: &[Numbered],
        is_open: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let path = file.path.clone();
        let worst = findings.iter().filter_map(|(_, finding)| finding.severity).min();
        let remarks = match findings.len() {
            0 => None,
            1 => Some(tr!("1 remarque", "1 finding")),
            count => Some(tr!("{count} remarques", "{count} findings")),
        };
        let hover = palette.bubble;
        // The hover of a control goes over the corners of what holds it unless it is as round.
        let radius = px(FILE_RADIUS - 1.0);
        let head = div()
            .id(SharedString::from(format!("file:{path}")))
            .flex()
            .items_center()
            .gap_3()
            .h(px(44.0))
            .px_4()
            .map(|head| {
                if is_open {
                    head.rounded_t(radius)
                } else {
                    head.rounded(radius)
                }
            })
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(path.clone())
            .aria_expanded(is_open)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_file(&path);
                cx.notify();
            }))
            .child(
                Icon::new(if is_open {
                    IconName::CaretDown
                } else {
                    IconName::CaretRight
                })
                .color(palette.subtle),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::LABEL)
                    .child(match &file.previous_path {
                        Some(previous) => format!("{previous} -> {}", file.path),
                        None => file.path.clone(),
                    }),
            )
            .children(remarks.map(|label| chip(label, severity_colors(worst, palette))))
            .child(counts(file.added, file.removed, palette));
        // It passes over the lines once they scroll under it.
        let head = div()
            .block_mouse_except_scroll()
            .bg(palette.background)
            .when(is_open, |ground| ground.border_b_1().border_color(palette.line))
            .child(head);
        let body = is_open.then(|| {
            let note = |text: String| {
                div()
                    .px_4()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(text)
            };
            let body = div().py_2();
            let notes = |found: &[Numbered]| -> Vec<Div> {
                let notes = found.iter();
                notes
                    .map(|(index, finding)| self.finding_note(*index, finding, palette, cx))
                    .collect()
            };
            let Some(rows) = self.files.rows.get(&file.path) else {
                return body.children(notes(findings)).child(note(tr!(
                    "Fichier binaire, déplacé ou trop gros pour être montré ici",
                    "Binary file, moved or too large to be shown here"
                )));
            };
            let (under_rows, elsewhere) = placed(rows, findings);
            let colors = Preferences::of(cx)
                .is_code_highlighted
                .then(|| self.files.colors.get(&file.path)?.as_ref())
                .flatten();
            let shown = rows.iter().take(MAX_FILE_LINES).enumerate().flat_map(|(index, row)| {
                let drawn = match row {
                    Row::Line(line) => code_line(line, colors.and_then(|colors| colors.get(index)), palette, cx),
                    Row::Gap(gap) => self.gap(&file.path, gap, palette, cx),
                };
                let under = under_rows.get(&index).map_or_else(Vec::new, |found| notes(found));
                std::iter::once(drawn).chain(under)
            });
            let rest = rows.len().saturating_sub(MAX_FILE_LINES);
            body.children(notes(&elsewhere))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(text::SMALL)
                        .line_height(px(22.0))
                        .children(shown),
                )
                .when(rest > 0, |body| {
                    body.child(note(tr!(
                        "{rest} lignes de plus, à lire sur la forge",
                        "{rest} more lines, to read on the forge"
                    )))
                })
        });
        div()
            .id(SharedString::from(format!("changes:{}", file.path)))
            .anchor_scroll(self.files.anchors.get(&file.path).cloned())
            .overflow_hidden()
            .rounded(px(FILE_RADIUS))
            .border_1()
            .border_color(palette.line)
            .child(sticky_section(head, body))
            .into_any_element()
    }

    pub(super) fn changes(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Div {
        let shown = self.shown_files(detail, cx);
        let count = shown.len();
        let added = shown.iter().map(|(file, _)| file.added).sum();
        let removed = shown.iter().map(|(file, _)| file.removed).sum();
        let view = cx.entity();
        let tests = tr!("Cacher les tests", "Hide the tests");
        let has_tests = detail.files.iter().any(|file| file.is_test);
        let is_several = detail.files.len() > 1;
        let tree = is_several.then(|| {
            let files: Vec<_> = shown.iter().map(|(file, _)| *file).collect();
            self.tree(&files, palette, cx)
        });
        let files = shown.iter().map(|(file, is_open)| {
            let findings = detail.findings.iter().flatten().enumerate();
            let findings: Vec<_> = findings.filter(|(_, finding)| is_about(finding, &file.path)).collect();
            self.file(file, &findings, *is_open, palette, cx)
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(heading(tr!("Changements", "Changes")))
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(13.0))
                            .bg(palette.bubble)
                            .child(counts(added, removed, palette)),
                    )
                    .child(div().flex_1())
                    .when(has_tests, |row| {
                        row.child(div().text_size(text::LABEL).child(tests.clone())).child(
                            Switch::new("hide-tests", tests, self.is_hiding_tests)
                                .without_label()
                                .on_change(move |is_on, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.is_hiding_tests = is_on;
                                        cx.notify();
                                    });
                                }),
                        )
                    })
                    .child(
                        div()
                            .text_size(text::LABEL)
                            .text_color(palette.subtle)
                            .child(match count {
                                1 => tr!("1 fichier", "1 file"),
                                _ => tr!("{count} fichiers", "{count} files"),
                            }),
                    ),
            )
            .when(is_several, |column| {
                column.child(search_field(&self.file_search, palette).bg(palette.bubble))
            })
            .child(
                div().flex().flex_wrap().items_start().gap_4().children(tree).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(FILES_MIN_WIDTH))
                        .gap_3()
                        .children(files),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_finding_goes_under_its_line_and_never_gets_lost() {
        let finding = |line: Option<u32>| -> FindingView {
            serde_json::from_value(
                json!({ "severity": "high", "category": null, "path": "a.ts", "line": line,
                "title": "t", "text": "" }),
            )
            .expect("a finding")
        };
        let rows = rows("@@ -4,2 +4,3 @@\n same\n-old\n+new\n+more\n", &HashMap::new(), None);
        let (on_a_line, left_out, whole_file) = (finding(Some(5)), finding(Some(90)), finding(None));
        let (under_rows, elsewhere) = placed(&rows, &[(0, &on_a_line), (1, &left_out), (2, &whole_file)]);
        let ranks = |found: &[Numbered]| found.iter().map(|(rank, _)| *rank).collect::<Vec<_>>();
        assert_eq!(ranks(&elsewhere), [1, 2]);
        assert_eq!(under_rows.len(), 1);
        let (row, found) = under_rows.iter().next().expect("a row");
        assert_eq!(ranks(found), [0]);
        assert!(matches!(&rows[*row], Row::Line(line) if line.text == "new"));
    }
}
