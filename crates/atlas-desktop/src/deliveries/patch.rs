// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The changes of a delivery: its patches read line by line and drawn file by file.

use adret::components::choice::Switch;
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::{DeliveriesView, heading};
use crate::model::{DeliveryDetail, FileChange};
use crate::navigation::search_field;
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::KeyboardStop as _;

/// Lines the files show on their own before the next ones wait for a click.
const OPEN_LINES: u32 = 800;
/// Past that many lines a file is read on its forge.
const MAX_FILE_LINES: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineKind {
    Added,
    Removed,
    Same,
    /// Where the next lines are in the file.
    Place,
}

/// The lines of a patch, without the signs that open them.
pub(super) fn patch_lines(patch: &str) -> impl Iterator<Item = (LineKind, String)> + '_ {
    patch.lines().filter_map(|line| {
        let kind = match line.chars().next() {
            Some('+') => LineKind::Added,
            Some('-') => LineKind::Removed,
            Some('@') => LineKind::Place,
            // "\ No newline at end of file"
            Some('\\') => return None,
            _ => LineKind::Same,
        };
        let text = match kind {
            LineKind::Place => line.rsplit("@@").next().unwrap_or_default().trim(),
            _ => line.get(1..).unwrap_or_default(),
        };
        Some((kind, text.replace('\t', "    ")))
    })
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

impl DeliveriesView {
    fn file(&self, file: &FileChange, is_open: bool, palette: &Palette, cx: &Context<Self>) -> Div {
        let path = file.path.clone();
        let hover = palette.bubble;
        let head = div()
            .id(SharedString::from(format!("file:{path}")))
            .flex()
            .items_center()
            .gap_3()
            .h(px(44.0))
            .px_4()
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(path.clone())
            .aria_expanded(is_open)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.toggled.remove(&path) {
                    this.toggled.insert(path.clone());
                }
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
            .child(counts(file.added, file.removed, palette));
        let body = is_open.then(|| {
            let note = |text: String| {
                div()
                    .px_4()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(text)
            };
            let body = div().border_t_1().border_color(palette.line).py_2();
            let Some(patch) = &file.patch else {
                return body.child(note(tr!(
                    "Fichier binaire, déplacé ou trop gros pour être montré ici",
                    "Binary file, moved or too large to be shown here"
                )));
            };
            let mut lines = patch_lines(patch);
            let shown: Vec<_> = lines.by_ref().take(MAX_FILE_LINES).collect();
            let rest = lines.count();
            let shown = shown.into_iter().map(|(kind, text)| {
                let (sign, fill) = match kind {
                    LineKind::Added => ("+", Some(palette.success.opacity(0.16))),
                    LineKind::Removed => ("-", Some(palette.blocked.opacity(0.14))),
                    LineKind::Same | LineKind::Place => ("", None),
                };
                div()
                    .flex()
                    .px_4()
                    .gap_3()
                    .when_some(fill, gpui_kit::Styled::bg)
                    .when(kind == LineKind::Place, |line| line.text_color(palette.subtle).py_1())
                    .child(div().flex_none().w(px(10.0)).child(sign))
                    .child(div().flex_1().min_w_0().child(match kind {
                        LineKind::Place => format!("... {text}"),
                        _ => text,
                    }))
            });
            body.child(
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
            .overflow_hidden()
            .rounded(px(18.0))
            .border_1()
            .border_color(palette.line)
            .child(head)
            .children(body)
    }

    pub(super) fn changes(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Div {
        let query = self.file_search.read(cx).text().trim().to_lowercase();
        let mut open_lines = 0;
        let files: Vec<_> = detail
            .files
            .iter()
            .filter(|file| !(self.is_hiding_tests && file.is_test) && file.path.to_lowercase().contains(&query))
            .map(|file| {
                open_lines += file.added + file.removed;
                let is_open = (open_lines <= OPEN_LINES) != self.toggled.contains(&file.path);
                self.file(file, is_open, palette, cx)
            })
            .collect();
        let count = files.len();
        let added = detail.files.iter().map(|file| file.added).sum();
        let removed = detail.files.iter().map(|file| file.removed).sum();
        let view = cx.entity();
        let tests = tr!("Cacher les tests", "Hide the tests");
        let has_tests = detail.files.iter().any(|file| file.is_test);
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
            .when(detail.files.len() > 1, |column| {
                column.child(search_field(&self.file_search, palette).bg(palette.bubble))
            })
            .children(files)
    }
}
