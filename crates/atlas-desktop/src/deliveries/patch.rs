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
use gpui_kit::component::input::Copy;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, FontWeight, HighlightStyle, ImageFormat,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, RenderImage,
    ScrollAnchor, SharedString, StatefulInteractiveElement, Styled, StyledText, TextLayout, Window, combine_highlights,
    div, point, prelude::FluentBuilder, px, relative,
};

use super::evidence::changed_picture;
use super::hunks::{Gap, Line, LineKind, Revealed, Row, STEP, rows};
use super::review::{chip, is_about, severity_colors};
use super::selection::{CONTEXT, Selection};
use super::tree::{MARGIN, status_color};
use super::{DeliveriesView, heading, picture};
use crate::lazy::Place;
use crate::model::{DeliveryDetail, DeliveryView, FileChange, FilePictures, FileText, FindingView, ReviewThreadView};
use crate::preferences::Preferences;
use crate::sticky::{StickyRoom, sticky_section};
use crate::syntax::{Reader, Spans};
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{KeyboardStop as _, Pill, disc, pill, skeleton, tip};

/// Lines drawn before it is known which files are on the screen.
const FIRST_LINES: u32 = 800;
/// What a file keeps around its lines, and the height of each of them unless it wraps.
const BODY_MARGIN: f32 = 16.0;
const LINE_HEIGHT: f32 = 22.0;
/// Past that many lines a file is read on its forge.
const MAX_FILE_LINES: usize = 600;
/// Narrower beside their tree, the files go under it.
const FILES_MIN_WIDTH: f32 = 460.0;
const FILE_RADIUS: f32 = 18.0;
const HEAD_HEIGHT: f32 = 44.0;

/// What the sheet keeps of the files it shows, for one commit.
#[derive(Default)]
pub(super) struct Files {
    /// What the user opened between the hunks, by file.
    revealed: HashMap<String, HashMap<usize, Revealed>>,
    /// The whole files, read to fill what the patches leave out.
    texts: HashMap<String, Whole>,
    /// The rows of the open files, drawn again and again.
    rows: HashMap<String, Arc<Vec<Row>>>,
    /// The colours of these rows, none while they are read or for a language nobody knows.
    colors: HashMap<String, Option<Arc<Vec<Spans>>>>,
    anchors: HashMap<String, ScrollAnchor>,
    /// Where the lines of each file stand in the sheet.
    places: HashMap<String, Place>,
    pictures: HashMap<String, Pictures>,
    selection: Option<Selection>,
}

const PICTURE_ROOM: f32 = 240.0;

/// Both sides of a picture.
enum Pictures {
    Reading,
    Read {
        before: Option<Arc<RenderImage>>,
        after: Option<Arc<RenderImage>>,
    },
    Failed(String),
}

enum Whole {
    Reading,
    Read(Vec<String>),
    Failed(String),
}

impl Files {
    /// Gives back the memory of the window its pictures took.
    pub(super) fn drop_pictures(&mut self, cx: &mut App) {
        for (_, pictures) in self.pictures.drain() {
            if let Pictures::Read { before, after } = pictures {
                for picture in [before, after].into_iter().flatten() {
                    cx.drop_image(picture, None);
                }
            }
        }
    }

    fn redraw(&mut self, path: &str) {
        self.rows.remove(path);
        self.colors.remove(path);
        // It names rows that are about to move.
        self.selection = self.selection.take().filter(|picked| picked.path != path);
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

/// What is drawn among the lines of a file.
#[derive(Clone, Copy)]
enum Note<'a> {
    Finding(Numbered<'a>),
    /// Written by people on the forge.
    Thread(&'a ReviewThreadView),
}

impl Note<'_> {
    fn line(&self) -> Option<u32> {
        match self {
            Self::Finding((_, finding)) => finding.line,
            Self::Thread(thread) => thread.line,
        }
    }
}

/// The notes to draw under each row, then those about the whole file or about a line left out.
fn placed<'a>(rows: &[Row], notes: &[Note<'a>]) -> (HashMap<usize, Vec<Note<'a>>>, Vec<Note<'a>>) {
    let mut under_rows: HashMap<usize, Vec<_>> = HashMap::new();
    let mut elsewhere = Vec::new();
    for found in notes {
        let line = found.line().and_then(|line| usize::try_from(line).ok());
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
            row.child(div().text_color(palette.added).child(format!("+{added}")))
        })
        .when(removed > 0, |row| {
            row.child(div().text_color(palette.removed).child(format!("-{removed}")))
        })
}

/// What the window can draw of a file, by its extension.
fn picture_format(path: &str) -> Option<ImageFormat> {
    let (_, extension) = path.rsplit_once('.')?;
    match extension.to_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        "svg" => Some(ImageFormat::Svg),
        "bmp" => Some(ImageFormat::Bmp),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        "ico" => Some(ImageFormat::Ico),
        _ => None,
    }
}

impl DeliveriesView {
    /// The files left by the search and the switch, each with whether its lines are shown.
    fn shown_files<'a>(&self, detail: &'a DeliveryDetail, cx: &App) -> Vec<(&'a FileChange, bool)> {
        let query = self.file_search.read(cx).text().trim().to_lowercase();
        detail
            .files
            .iter()
            .filter(|file| !(self.is_hiding_tests && file.is_test) && file.path.to_lowercase().contains(&query))
            .map(|file| (file, !self.folded_files.contains(&file.path)))
            .collect()
    }

    /// The room the lines of a file take, as long as they were never drawn.
    fn estimated_height(&self, path: &str) -> Pixels {
        let count = self
            .files
            .rows
            .get(path)
            .map_or(1, |rows| rows.len().min(MAX_FILE_LINES));
        px(BODY_MARGIN) + px(LINE_HEIGHT) * count
    }

    /// Reads the rows of the open files, and their colours away from the interface.
    pub(super) fn prepare_files(&mut self, detail: &DeliveryDetail, cx: &mut Context<Self>) {
        let is_colored = Preferences::of(cx).is_code_colored;
        for (file, is_open) in self.shown_files(detail, cx) {
            let path = &file.path;
            if !self.files.anchors.contains_key(path) {
                let anchor = ScrollAnchor::for_handle(self.scroll.clone());
                self.files.anchors.insert(path.clone(), anchor);
                self.files.places.insert(path.clone(), Place::default());
            }
            if is_open {
                self.read_pictures(file, cx);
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

    /// Brings a file to the top of the sheet, folded if the user folded it.
    pub(super) fn go_to_file(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.picked_file = Some(path.to_owned());
        if let Some(anchor) = self.files.anchors.get(path) {
            anchor.scroll_to(window, cx);
        }
        cx.notify();
    }

    fn toggle_file(&mut self, path: &str) {
        if self.folded_files.remove(path) {
            return;
        }
        self.folded_files.insert(path.to_owned());
        // Folded while its lines are read, its header is above them: the sheet goes back up to it.
        let lines = self.files.places.get(path).and_then(Place::top);
        let head = lines.map(|top| top - px(HEAD_HEIGHT + MARGIN));
        if let Some(head) = head.filter(|head| *head < -self.scroll.offset().y) {
            let offset = self.scroll.offset();
            self.scroll.set_offset(point(offset.x, -head));
        }
    }

    /// Folds the files `paths`, or opens them all when none is left to fold. The sheet goes back to
    /// their top: what was read is no longer where it was.
    pub(super) fn toggle_files(&mut self, paths: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let is_folding = paths.iter().any(|path| !self.folded_files.contains(path));
        for path in paths {
            if is_folding {
                self.folded_files.insert(path.clone());
            } else {
                self.folded_files.remove(path);
            }
        }
        let first = paths.first().and_then(|path| self.files.anchors.get(path));
        if let Some(anchor) = first.filter(|_| is_folding) {
            anchor.scroll_to(window, cx);
        }
        cx.notify();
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
        delivery: &DeliveryView,
        file: &FileChange,
        notes: &[Note],
        is_open: bool,
        is_first: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = &Palette::of(cx);
        let path = file.path.clone();
        let findings = notes.iter().filter_map(|note| match note {
            Note::Finding((_, finding)) => Some(finding),
            Note::Thread(_) => None,
        });
        let worst = findings.clone().filter_map(|finding| finding.severity).min();
        let finding_count = findings.count();
        let remarks = match finding_count {
            0 => None,
            1 => Some(tr!("1 remarque", "1 finding")),
            count => Some(tr!("{count} remarques", "{count} findings")),
        };
        let threads = match notes.len() - finding_count {
            0 => None,
            1 => Some(tr!("1 commentaire", "1 comment")),
            count => Some(tr!("{count} commentaires", "{count} comments")),
        };
        let hover = palette.bubble;
        // The hover of a control goes over the corners of what holds it unless it is as round.
        let radius = px(FILE_RADIUS - 1.0);
        let head = div()
            .id(SharedString::from(format!("file:{path}")))
            .flex()
            .items_center()
            .gap_3()
            .h(px(HEAD_HEIGHT))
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
                    .when_some(status_color(file.status, palette), gpui_kit::Styled::text_color)
                    .child(match &file.previous_path {
                        Some(previous) => format!("{previous} -> {}", file.path),
                        None => file.path.clone(),
                    }),
            )
            .children(threads.map(|label| chip(label, (palette.accent_text, palette.accent_wash))))
            .children(remarks.map(|label| chip(label, severity_colors(worst, palette))))
            .child(counts(file.added, file.removed, palette));
        // It passes over the lines once they scroll under it.
        let head = div()
            .block_mouse_except_scroll()
            .bg(palette.background)
            .border_1()
            .border_color(palette.line)
            .map(|ground| {
                if is_open {
                    ground.rounded_t(px(FILE_RADIUS))
                } else {
                    ground.rounded(px(FILE_RADIUS))
                }
            })
            .child(head);
        let place = self.files.places.get(&file.path).cloned().unwrap_or_default();
        let is_drawn = is_open && place.is_near(&self.scroll).unwrap_or(is_first);
        let body = is_drawn.then(|| {
            let note = |text: String| {
                div()
                    .px_4()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(text)
            };
            let body = div().py_2();
            let drawn = |found: &[Note]| -> Vec<Div> {
                let notes = found.iter().map(|note| match note {
                    Note::Finding((index, finding)) => self.finding_note(*index, finding, palette, cx),
                    Note::Thread(thread) => self.thread_note(thread, delivery, palette, cx),
                });
                notes.collect()
            };
            let pictures = self.files.pictures.get(&file.path).map(|pictures| match pictures {
                // About the room it will take, so that what is under it moves little.
                Pictures::Reading => div()
                    .px_4()
                    .py_2()
                    .child(skeleton(relative(1.0), PICTURE_ROOM, palette)),
                Pictures::Failed(reason) => note(reason.clone()),
                Pictures::Read {
                    before: None,
                    after: None,
                } => note(tr!(
                    "Image trop lourde pour être montrée ici",
                    "Picture too large to be shown here"
                )),
                Pictures::Read { before, after } => {
                    div()
                        .px_4()
                        .py_2()
                        .child(changed_picture(before.as_ref(), after.as_ref(), palette))
                }
            });
            let Some(rows) = self.files.rows.get(&file.path) else {
                let shown = pictures.unwrap_or_else(|| {
                    note(tr!(
                        "Fichier binaire, déplacé ou trop gros pour être montré ici",
                        "Binary file, moved or too large to be shown here"
                    ))
                });
                return body.children(drawn(notes)).child(shown);
            };
            let (under_rows, elsewhere) = placed(rows, notes);
            let colors = Preferences::of(cx)
                .is_code_colored
                .then(|| self.files.colors.get(&file.path)?.as_ref())
                .flatten();
            let shown = rows.iter().take(MAX_FILE_LINES).enumerate().flat_map(|(index, row)| {
                let shown = match row {
                    Row::Line(line) => {
                        let spans = colors.and_then(|colors| colors.get(index));
                        self.code_line(&file.path, (index, line), spans, palette, cx)
                    }
                    Row::Gap(gap) => self.gap(&file.path, gap, palette, cx),
                };
                let under = under_rows.get(&index).map_or_else(Vec::new, |found| drawn(found));
                std::iter::once(shown).chain(under)
            });
            let rest = rows.len().saturating_sub(MAX_FILE_LINES);
            body.children(drawn(&elsewhere))
                .children(pictures)
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(text::SMALL)
                        .line_height(px(LINE_HEIGHT))
                        .children(shown),
                )
                .when(rest > 0, |body| {
                    body.child(note(tr!(
                        "{rest} lignes de plus, à lire sur la forge",
                        "{rest} more lines, to read on the forge"
                    )))
                })
        });
        let body = is_open.then(|| {
            let body = body.map(IntoElement::into_any_element);
            div()
                .overflow_hidden()
                .rounded_b(px(FILE_RADIUS))
                .border_1()
                .border_t_0()
                .border_color(palette.line)
                .child(place.hold(&self.scroll, body, self.estimated_height(&file.path)))
        });
        let room = StickyRoom {
            margin: px(MARGIN),
            radius: px(FILE_RADIUS),
            ground: palette.background,
        };
        div()
            .id(SharedString::from(format!("changes:{}", file.path)))
            .anchor_scroll(self.files.anchors.get(&file.path).cloned())
            // Part of the anchor: brought to the top, a file keeps the room its header keeps there.
            .mt(px(-MARGIN))
            .pt(px(MARGIN))
            .child(sticky_section(head, body, room))
            .into_any_element()
    }

    /// Why no file is listed, and what brings them back.
    fn no_file(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Div {
        let query = self.file_search.read(cx).text().trim().to_owned();
        let count = detail.files.len();
        let is_all_tests = self.is_hiding_tests && detail.files.iter().all(|file| file.is_test);
        let (icon, title, act) = if detail.files.is_empty() {
            (IconName::File, tr!("Aucun fichier changé", "No file changed"), None)
        } else if is_all_tests {
            let title = match count {
                1 => tr!(
                    "Cette MR ne change qu'un test, et les tests sont cachés",
                    "This MR only changes a test, and the tests are hidden"
                ),
                _ => tr!(
                    "Cette MR ne change que des tests, et les {count} sont cachés",
                    "This MR only changes tests, and all {count} are hidden"
                ),
            };
            (IconName::Eye, title, Some(tr!("Afficher les tests", "Show the tests")))
        } else {
            let title = tr!("Aucun fichier pour \"{query}\"", "No file for \"{query}\"");
            (IconName::Search, title, Some(tr!("Tout afficher", "Show everything")))
        };
        let button = act.map(|label| {
            pill(
                "show-files",
                label,
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.is_hiding_tests = false;
                    this.file_search.update(cx, |field, cx| field.set_text("", cx));
                    cx.notify();
                }),
            )
        });
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .p_8()
            .rounded(px(FILE_RADIUS))
            .border_1()
            .border_color(palette.line)
            .child(disc(icon, 44.0, palette.bubble, palette.subtle))
            .child(
                div()
                    .text_center()
                    .text_size(text::BODY)
                    .text_color(palette.subtle)
                    .child(title),
            )
            .children(button)
    }

    pub(super) fn changes(
        &self,
        delivery: &DeliveryView,
        detail: &DeliveryDetail,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let threads = self.threads(delivery, cx);
        let shown = self.shown_files(detail, cx);
        let nothing = shown.is_empty().then(|| self.no_file(detail, palette, cx));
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
        let mut lines = 0;
        let files = shown.iter().map(|(file, is_open)| {
            let findings = detail.findings.iter().flatten().enumerate();
            let findings = findings.filter(|(_, finding)| is_about(finding, &file.path));
            let threads = threads.iter().flat_map(|threads| threads.iter());
            let threads = threads.filter(|thread| thread.path.as_ref() == Some(&file.path));
            let notes: Vec<_> = findings.map(Note::Finding).chain(threads.map(Note::Thread)).collect();
            let is_first = lines <= FIRST_LINES;
            lines += file.added + file.removed;
            self.file(delivery, file, &notes, *is_open, is_first, cx)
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
                    .children((added + removed > 0).then(|| {
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(13.0))
                            .bg(palette.bubble)
                            .child(counts(added, removed, palette))
                    }))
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
            .child(
                div().flex().flex_wrap().items_start().gap_4().children(tree).child(
                    div()
                        .track_focus(&self.code_focus)
                        .key_context(CONTEXT)
                        .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_code(cx)))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(FILES_MIN_WIDTH))
                        .gap_3()
                        .children(files)
                        .children(nothing),
                ),
            )
    }

    fn copy_code(&self, cx: &mut Context<Self>) {
        let Some(picked) = &self.files.selection else { return };
        let text = self.files.rows.get(&picked.path).map(|rows| picked.text(rows));
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Reads both sides of a picture, once.
    fn read_pictures(&mut self, file: &FileChange, cx: &mut Context<Self>) {
        let Some(format) = picture_format(&file.path).filter(|_| !self.files.pictures.contains_key(&file.path)) else {
            return;
        };
        let Some(delivery) = self.shown(cx) else { return };
        self.files.pictures.insert(file.path.clone(), Pictures::Reading);
        let mut route = format!(
            "{}?agentId={}&url={}&path={}",
            routes::DELIVERY_PICTURES,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&delivery.url),
            routes::encoded(&file.path)
        );
        if let Some(previous) = &file.previous_path {
            route = format!("{route}&previousPath={}", routes::encoded(previous));
        }
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.get::<FilePictures>(&route));
        let (path, commit) = (file.path.clone(), self.read_commit.clone());
        let renderer = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            let pictures = match answer.await {
                Ok(sides) => {
                    let making = cx.background_spawn(async move {
                        let image = |side: Option<String>| picture::ready(&side?, format, renderer.clone());
                        Pictures::Read {
                            before: image(sides.before),
                            after: image(sides.after),
                        }
                    });
                    making.await
                }
                Err(error) => Pictures::Failed(
                    error.message_or(tr!("L'image n'a pas pu être lue.", "The picture could not be read.")),
                ),
            };
            let _ = this.update(cx, |this, cx| {
                // Another commit may be on the sheet by now.
                if this.read_commit == commit {
                    this.files.pictures.insert(path, pictures);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A line of code, its text to pick with the pointer.
    fn code_line(
        &self,
        path: &str,
        (index, line): (usize, &Line),
        spans: Option<&Spans>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (sign, fill) = match line.kind {
            LineKind::Added => ("+", Some(palette.success.opacity(0.16))),
            LineKind::Removed => ("-", Some(palette.blocked.opacity(0.14))),
            LineKind::Same => ("", None),
        };
        let number = line.new.or(line.old).map(|number| number.to_string());
        let theme = cx.theme();
        let colors = spans.into_iter().flatten();
        let colors = colors.map(|(range, kind)| (range.clone(), kind.style(&theme.syntax)));
        let selection = self.files.selection.as_ref().filter(|picked| picked.path == path);
        let picked = selection.and_then(|picked| picked.in_row(index, line.text.len()));
        let ground = HighlightStyle {
            background_color: Some(palette.accent.opacity(0.3)),
            ..HighlightStyle::default()
        };
        let picked = picked.filter(|range| !range.is_empty()).map(|range| (range, ground));
        let code = StyledText::new(line.text.clone()).with_highlights(combine_highlights(colors, picked));
        // Past the end of the line, the nearest letter is what is meant.
        let nearest = |layout: &TextLayout, position| layout.index_for_position(position).unwrap_or_else(|index| index);
        let (pressed, dragged) = (code.layout().clone(), code.layout().clone());
        let (pressed_path, dragged_path) = (path.to_owned(), path.to_owned());
        let text = line.text.clone();
        div()
            .flex()
            .px_4()
            .gap_3()
            .cursor_text()
            .when_some(fill, gpui_kit::Styled::bg)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let place = nearest(&pressed, event.position);
                    let picked = Selection::starting(pressed_path.clone(), index, &text, place, event.click_count);
                    this.files.selection = Some(picked);
                    this.code_focus.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let Some(picked) = &mut this.files.selection else {
                    return;
                };
                let place = nearest(&dragged, event.position);
                if picked.drag(&dragged_path, index, place, event.dragging()) {
                    cx.notify();
                }
            }))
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
        let thread: ReviewThreadView =
            serde_json::from_value(json!({ "id": "t", "url": "", "path": "a.ts", "line": 5, "comments": [] }))
                .expect("a thread");
        let findings = [(0, &on_a_line), (1, &left_out), (2, &whole_file)].map(Note::Finding);
        let notes = [findings.as_slice(), &[Note::Thread(&thread)]].concat();
        let (under_rows, elsewhere) = placed(&rows, &notes);
        let ranks = |found: &[Note]| -> Vec<Option<usize>> {
            let ranks = found.iter().map(|note| match note {
                Note::Finding((rank, _)) => Some(*rank),
                Note::Thread(_) => None,
            });
            ranks.collect()
        };
        assert_eq!(ranks(&elsewhere), [Some(1), Some(2)]);
        assert_eq!(under_rows.len(), 1);
        let (row, found) = under_rows.iter().next().expect("a row");
        assert_eq!(ranks(found), [Some(0), None]);
        assert!(matches!(&rows[*row], Row::Line(line) if line.text == "new"));
    }
}
