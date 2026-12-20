// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The terminal of an agent: the screen kept by an emulator, drawn cell by cell, and the keys sent back.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use async_channel::Sender;
use atlas_i18n::tr;
use gpui_kit::component::input::{Copy, Paste, SelectAll};
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::{
    App, BorderStyle, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Font, FontFeatures, FontStyle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoAction, ParentElement, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, ShapedLine, Size, StrikethroughStyle, Styled, Task, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, canvas, div, fill, font, outline, point, px, size,
};

use crate::client::{DaemonClient, SocketCloser, TerminalWriter};
use crate::model::{TerminalClientEvent, TerminalServerEvent};
use crate::store::{Store, retry_delay};
use crate::terminal_keys::{MouseReport, key_sequence, mouse_sequence, pasted};
use crate::theme::{MONO_FONT, Palette};

const FONT_SIZE: Pixels = px(13.0);
const LINE_HEIGHT: Pixels = px(20.0);
const SCROLLBACK_LINES: usize = 5000;
const BLINK: Duration = Duration::from_millis(600);
/// Events waiting to be drawn: past it the daemon is made to wait rather than the memory to grow.
const PENDING_EVENTS: usize = 256;
/// What a flood of output leaves the window between two batches, to draw and to read the keys.
const BATCH_PAUSE: Duration = Duration::from_millis(4);
const KEY_CONTEXT: &str = "AtlasTerminal";
/// The sixteen colours of xterm.js, which the agents were shown in so far.
const ANSI_COLORS: [u32; 16] = [
    0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753, 0xef2929, 0x8ae234,
    0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
];

pub fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    let (copy, paste, select_all) = if cfg!(target_os = "macos") {
        ("cmd-c", "cmd-v", "cmd-a")
    } else {
        ("ctrl-shift-c", "ctrl-shift-v", "ctrl-shift-a")
    };
    cx.bind_keys([
        KeyBinding::new(copy, Copy, context),
        KeyBinding::new(paste, Paste, context),
        KeyBinding::new(select_all, SelectAll, context),
        // The window moves its focus with these: here they belong to the program of the terminal.
        KeyBinding::new("tab", NoAction {}, context),
        KeyBinding::new("shift-tab", NoAction {}, context),
    ]);
}

/// A live connection to the terminal; it ends when dropped.
struct Link {
    events: mpsc::Sender<TerminalClientEvent>,
    closer: SocketCloser,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.closer.close();
    }
}

enum LinkUpdate {
    Opened(Link),
    Output(String),
    Exited,
    Lost,
}

fn write_events(mut writer: TerminalWriter, events: &mpsc::Receiver<TerminalClientEvent>) {
    for event in events {
        if !writer.send(&event) {
            return;
        }
    }
}

/// Follows the terminal until its session ends or nobody looks at it. Blocking: it has its own thread.
fn follow_terminal(client: &DaemonClient, agent_id: &str, updates: &Sender<LinkUpdate>) {
    let mut attempt = 0;
    loop {
        if let Some((mut reader, writer)) = client.open_terminal(agent_id) {
            let (events, typed) = mpsc::channel();
            std::thread::spawn(move || write_events(writer, &typed));
            let link = Link {
                events,
                closer: reader.closer(),
            };
            if updates.send_blocking(LinkUpdate::Opened(link)).is_err() {
                return;
            }
            while let Some(event) = reader.next_event() {
                attempt = 0;
                let (update, is_over) = match event {
                    TerminalServerEvent::Output { data } => (LinkUpdate::Output(data), false),
                    TerminalServerEvent::Exit { .. } => (LinkUpdate::Exited, true),
                };
                if updates.send_blocking(update).is_err() || is_over {
                    return;
                }
            }
        }
        if updates.send_blocking(LinkUpdate::Lost).is_err() {
            return;
        }
        std::thread::sleep(retry_delay(attempt));
        attempt += 1;
    }
}

/// Keeps what the emulator asks for while it reads: it is answered right after.
#[derive(Clone, Default)]
struct Requests(Rc<RefCell<Vec<Event>>>);

impl EventListener for Requests {
    fn send_event(&self, event: Event) {
        self.0.borrow_mut().push(event);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GridSize {
    columns: usize,
    lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

fn hex(value: u32) -> Rgb {
    let [_, r, g, b] = value.to_be_bytes();
    Rgb { r, g, b }
}

/// One of the 256 colours: the sixteen of the theme, a cube of 216, then a ramp of greys.
fn indexed_color(index: u8) -> Rgb {
    match index {
        0..16 => hex(ANSI_COLORS[usize::from(index)]),
        16..232 => {
            let step = |value: u8| if value == 0 { 0 } else { 55 + 40 * value };
            let index = index - 16;
            Rgb {
                r: step(index / 36),
                g: step(index / 6 % 6),
                b: step(index % 6),
            }
        }
        232.. => {
            let grey = 8 + 10 * (index - 232);
            Rgb {
                r: grey,
                g: grey,
                b: grey,
            }
        }
    }
}

fn to_hsla(color: Rgb) -> Hsla {
    gpui_kit::rgb(u32::from_be_bytes([0, color.r, color.g, color.b])).into()
}

fn to_rgb(color: Hsla) -> Rgb {
    let color = color.to_rgb();
    let byte = |part: f32| (part * 255.0).round() as u8;
    Rgb {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

/// The colour of a cell; a bold text in one of the first eight takes its bright twin, as in xterm.
fn cell_color(color: Color, is_bold: bool, colors: &Colors, palette: &Palette) -> Hsla {
    let index = match color {
        Color::Spec(color) => return to_hsla(color),
        Color::Indexed(index) => usize::from(index),
        Color::Named(name) => name as usize,
    };
    let index = if is_bold && index < 8 { index + 8 } else { index };
    if let Some(color) = colors[index] {
        return to_hsla(color);
    }
    match u8::try_from(index) {
        Ok(index) => to_hsla(indexed_color(index)),
        Err(_) if index == NamedColor::Background as usize => palette.terminal,
        Err(_) => palette.terminal_foreground,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CellLook {
    color: Hsla,
    is_bold: bool,
    is_italic: bool,
    is_underlined: bool,
    is_struck: bool,
}

/// Cells of one look that follow each other: shaped together, one character a cell.
struct TextSpan {
    line: usize,
    column: usize,
    cells: usize,
    text: String,
    look: CellLook,
}

/// Cells of one ground that follow each other.
struct Ground {
    line: usize,
    column: usize,
    cells: usize,
    color: Hsla,
}

/// What a frame of the terminal paints, in the order it is painted.
#[derive(Default)]
struct Frame {
    grounds: Vec<(Bounds<Pixels>, Hsla)>,
    texts: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Option<(Bounds<Pixels>, Hsla, bool)>,
}

pub struct TerminalView {
    term: Term<Requests>,
    requests: Requests,
    parser: Processor,
    link: Option<Link>,
    /// None until the terminal is laid out: the daemon waits for this first size to draw the screen.
    grid: Option<GridSize>,
    cell: Size<Pixels>,
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
    /// Set between a lost connection and the next one, so that the notice is written once.
    is_lost: bool,
    is_cursor_lit: bool,
    is_selecting: bool,
    /// What an input method is composing, shown at the cursor until it is settled.
    composing: Option<String>,
    /// The part of a line scrolled so far.
    scrolled: Pixels,
    _updates: Task<()>,
    _blink: Task<()>,
}

/// Whether the master is typing in a field: a terminal that opens then must not take the keys.
fn is_typing(window: &Window) -> bool {
    window.context_stack().iter().any(|context| context.contains("Input"))
}

impl TerminalView {
    pub fn new(store: &Entity<Store>, agent_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (sender, receiver) = async_channel::bounded(PENDING_EVENTS);
        if let Some(client) = store.read(cx).client() {
            let agent_id = agent_id.to_owned();
            std::thread::spawn(move || follow_terminal(&client, &agent_id, &sender));
        }
        let updates = cx.spawn(async move |this, cx| {
            while let Ok(first) = receiver.recv().await {
                let received = this.update(cx, |this, cx| {
                    this.receive(first, cx);
                    for _ in 0..PENDING_EVENTS {
                        let Ok(update) = receiver.try_recv() else { break };
                        this.receive(update, cx);
                    }
                    cx.notify();
                });
                if received.is_err() {
                    return;
                }
                cx.background_executor().timer(BATCH_PAUSE).await;
            }
        });
        let blink = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let blinked = this.update_in(cx, |this, window, cx| {
                    let is_shown = this.term.mode().contains(TermMode::SHOW_CURSOR);
                    if is_shown && this.focus.is_focused(window) && window.is_window_active() {
                        this.is_cursor_lit = !this.is_cursor_lit;
                        cx.notify();
                    }
                });
                if blinked.is_err() {
                    return;
                }
            }
        });
        let focus = cx.focus_handle();
        if !is_typing(window) {
            window.focus(&focus, cx);
        }
        cx.on_focus(&focus, window, |_, _, cx| cx.notify()).detach();
        cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |_, _, cx| cx.notify()).detach();
        let requests = Requests::default();
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            ..Config::default()
        };
        let first_size = GridSize { columns: 80, lines: 24 };
        Self {
            term: Term::new(config, &first_size, requests.clone()),
            requests,
            parser: Processor::new(),
            link: None,
            grid: None,
            cell: size(px(8.0), LINE_HEIGHT),
            bounds: Bounds::default(),
            focus,
            is_lost: false,
            is_cursor_lit: true,
            is_selecting: false,
            composing: None,
            scrolled: px(0.0),
            _updates: updates,
            _blink: blink,
        }
    }

    fn send(&self, event: TerminalClientEvent) {
        if let Some(link) = &self.link {
            // A link that just ended: the notice of the lost connection says it.
            let _ = link.events.send(event);
        }
    }

    fn send_size(&self) {
        if let Some(grid) = self.grid {
            self.send(TerminalClientEvent::Resize {
                cols: u16::try_from(grid.columns).unwrap_or(u16::MAX),
                rows: u16::try_from(grid.lines).unwrap_or(u16::MAX),
            });
        }
    }

    fn type_text(&mut self, data: String, cx: &mut Context<Self>) {
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        self.is_cursor_lit = true;
        self.send(TerminalClientEvent::Input { data });
        cx.notify();
    }

    fn print(&mut self, text: &str, cx: &App) {
        self.parser.advance(&mut self.term, text.as_bytes());
        let requests = std::mem::take(&mut *self.requests.0.borrow_mut());
        for request in requests {
            match request {
                Event::PtyWrite(data) => self.send(TerminalClientEvent::Input { data }),
                Event::ColorRequest(index, answer) => {
                    let palette = Palette::of(cx);
                    let color = match u8::try_from(index) {
                        Ok(index) => indexed_color(index),
                        Err(_) if index == NamedColor::Background as usize => to_rgb(palette.terminal),
                        Err(_) => to_rgb(palette.terminal_foreground),
                    };
                    let color = self.term.colors()[index].unwrap_or(color);
                    self.send(TerminalClientEvent::Input { data: answer(color) });
                }
                // The clipboard stays out of the reach of what runs in the session.
                _ => {}
            }
        }
    }

    fn print_notice(&mut self, notice: &str, cx: &App) {
        self.print(&format!("\r\n\u{1b}[2m{notice}\u{1b}[0m\r\n"), cx);
    }

    fn receive(&mut self, update: LinkUpdate, cx: &App) {
        match update {
            LinkUpdate::Opened(link) => {
                if std::mem::take(&mut self.is_lost) {
                    // The daemon draws the whole screen again: over the old one it would repeat.
                    self.print("\u{1b}c\u{1b}[3J", cx);
                }
                self.link = Some(link);
                self.send_size();
            }
            LinkUpdate::Output(data) => self.print(&data, cx),
            LinkUpdate::Exited => {
                self.link = None;
                self.print_notice(&tr!("Session terminée.", "Session ended."), cx);
            }
            LinkUpdate::Lost => {
                self.link = None;
                if !std::mem::replace(&mut self.is_lost, true) {
                    let notice = tr!(
                        "Connexion au terminal perdue, reconnexion...",
                        "Terminal connection lost, reconnecting..."
                    );
                    self.print_notice(&notice, cx);
                }
            }
        }
    }

    fn fit(&mut self, bounds: Bounds<Pixels>, window: &Window) {
        self.bounds = bounds;
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&font(MONO_FONT));
        if let Ok(width) = text_system.ch_advance(font_id, FONT_SIZE) {
            self.cell = size(width, LINE_HEIGHT);
        }
        let grid = GridSize {
            columns: ((bounds.size.width / self.cell.width) as usize).max(2),
            lines: ((bounds.size.height / self.cell.height) as usize).max(1),
        };
        if self.grid != Some(grid) {
            self.grid = Some(grid);
            self.term.resize(grid);
            self.send_size();
        }
    }

    fn cells_bounds(&self, line: usize, column: usize, cells: usize) -> Bounds<Pixels> {
        let origin = self.bounds.origin + point(self.cell.width * column as f32, self.cell.height * line as f32);
        Bounds::new(origin, size(self.cell.width * cells as f32, self.cell.height))
    }

    /// The cell of the cursor, none while it is scrolled out of sight.
    fn cursor_cell(&self) -> Option<(usize, usize)> {
        let content = self.term.renderable_content();
        let line = content.cursor.point.line.0 + i32::try_from(content.display_offset).ok()?;
        let line = usize::try_from(line).ok()?;
        (line < self.term.screen_lines()).then_some((line, content.cursor.point.column.0))
    }

    /// Gathers the cells of the screen in the fewest pieces that can be painted at once.
    fn spans(&self, palette: &Palette, has_block_cursor: bool) -> (Vec<TextSpan>, Vec<Ground>) {
        let content = self.term.renderable_content();
        let cursor = has_block_cursor.then(|| self.cursor_cell()).flatten();
        let selected = palette.terminal_foreground.opacity(0.3);
        let (mut spans, mut grounds): (Vec<TextSpan>, Vec<Ground>) = (Vec::new(), Vec::new());
        for cell in content.display_iter {
            let Ok(line) = usize::try_from(cell.point.line.0 + content.display_offset as i32) else {
                continue;
            };
            let column = cell.point.column.0;
            let flags = cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let cells = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let is_bold = flags.contains(Flags::BOLD);
            let mut color = cell_color(cell.fg, is_bold, content.colors, palette);
            let mut ground = cell_color(cell.bg, false, content.colors, palette);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut color, &mut ground);
            }
            if flags.contains(Flags::DIM) {
                color = color.opacity(0.5);
            }
            if cursor == Some((line, column)) {
                (color, ground) = (palette.terminal, palette.terminal_foreground);
            }
            let is_selected = content
                .selection
                .is_some_and(|selection| selection.contains(cell.point));
            let ground = if is_selected {
                Some(selected)
            } else {
                (ground != palette.terminal).then_some(ground)
            };
            if let Some(color) = ground {
                match grounds.last_mut() {
                    Some(last) if last.line == line && last.column + last.cells == column && last.color == color => {
                        last.cells += cells;
                    }
                    _ => grounds.push(Ground {
                        line,
                        column,
                        cells,
                        color,
                    }),
                }
            }
            let look = CellLook {
                color,
                is_bold,
                is_italic: flags.contains(Flags::ITALIC),
                is_underlined: flags.intersects(Flags::ALL_UNDERLINES),
                is_struck: flags.contains(Flags::STRIKEOUT),
            };
            let is_decorated = look.is_underlined || look.is_struck;
            let is_hidden = flags.contains(Flags::HIDDEN) || cell.c == '\t';
            let character = if is_hidden { ' ' } else { cell.c };
            match spans.last_mut() {
                // One character a cell: past a wide one the next cell would be drawn too early.
                Some(last)
                    if last.line == line
                        && last.column + last.cells == column
                        && last.look == look
                        && last.text.chars().count() == last.cells =>
                {
                    last.text.push(character);
                    last.cells += cells;
                }
                _ if character == ' ' && !is_decorated => continue,
                _ => spans.push(TextSpan {
                    line,
                    column,
                    cells,
                    text: character.to_string(),
                    look,
                }),
            }
            if let (Some(marks), Some(last)) = (cell.zerowidth(), spans.last_mut()) {
                last.text.extend(marks);
            }
        }
        (spans, grounds)
    }

    fn frame(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Frame {
        self.fit(bounds, window);
        let palette = Palette::of(cx);
        let is_focused = self.focus.is_focused(window) && window.is_window_active();
        let shape = self.term.renderable_content().cursor.shape;
        let is_cursor_shown = shape != CursorShape::Hidden && (self.is_cursor_lit || !is_focused);
        let is_block = shape == CursorShape::Block && is_focused && is_cursor_shown;
        let (spans, grounds) = self.spans(&palette, is_block);
        let shape_text = |text: String, look: CellLook, force_width: Option<Pixels>| {
            let run = TextRun {
                len: text.len(),
                font: Font {
                    weight: if look.is_bold {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                    style: if look.is_italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    },
                    // Every character keeps its cell.
                    features: FontFeatures::disable_ligatures(),
                    ..font(MONO_FONT)
                },
                color: look.color,
                background_color: None,
                underline: look.is_underlined.then(|| UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(look.color),
                    wavy: false,
                }),
                strikethrough: look.is_struck.then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(look.color),
                }),
            };
            window
                .text_system()
                .shape_line(text.into(), FONT_SIZE, &[run], force_width)
        };
        let mut texts: Vec<_> = spans
            .into_iter()
            .map(|mut span| {
                if !span.look.is_underlined && !span.look.is_struck {
                    span.text.truncate(span.text.trim_end_matches(' ').len());
                }
                let origin = self.cells_bounds(span.line, span.column, 1).origin;
                (origin, shape_text(span.text, span.look, Some(self.cell.width)))
            })
            .collect();
        let cursor_cell = self.cursor_cell();
        if let (Some(text), Some((line, column))) = (&self.composing, cursor_cell) {
            let look = CellLook {
                color: palette.terminal_foreground,
                is_bold: false,
                is_italic: false,
                is_underlined: true,
                is_struck: false,
            };
            texts.push((
                self.cells_bounds(line, column, 1).origin,
                shape_text(text.clone(), look, None),
            ));
        }
        let cursor = cursor_cell
            .filter(|_| is_cursor_shown && !is_block)
            .map(|(line, column)| {
                let mut bounds = self.cells_bounds(line, column, 1);
                match shape {
                    CursorShape::Beam => bounds.size.width = px(1.0),
                    CursorShape::Underline => {
                        bounds.origin.y += bounds.size.height - px(2.0);
                        bounds.size.height = px(2.0);
                    }
                    _ => return (bounds, palette.terminal_foreground, true),
                }
                (bounds, palette.terminal_foreground, false)
            });
        Frame {
            grounds: grounds
                .into_iter()
                .map(|ground| {
                    (
                        self.cells_bounds(ground.line, ground.column, ground.cells),
                        ground.color,
                    )
                })
                .collect(),
            texts,
            cursor,
        }
    }

    /// The cell under the pointer, on the screen, and the half of it the pointer is on.
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, Side) {
        let local = position - self.bounds.origin;
        let column = (local.x / self.cell.width).max(0.0);
        let line = (local.y / self.cell.height).max(0.0);
        let side = if column.fract() < 0.5 { Side::Left } else { Side::Right };
        let last_column = self.term.columns() - 1;
        let side = if column as usize > last_column {
            Side::Right
        } else {
            side
        };
        (
            (line as usize).min(self.term.screen_lines() - 1),
            (column as usize).min(last_column),
            side,
        )
    }

    fn grid_point(&self, line: usize, column: usize) -> GridPoint {
        let offset = self.term.grid().display_offset() as i32;
        GridPoint::new(Line(line as i32 - offset), Column(column))
    }

    fn report_mouse(&self, report: MouseReport, position: Point<Pixels>) -> bool {
        let (line, column, _) = self.cell_at(position);
        let data = mouse_sequence(report, column, line, *self.term.mode());
        data.map(|data| self.send(TerminalClientEvent::Input { data }))
            .is_some()
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Shift selects even in a program that follows the mouse.
        if !event.modifiers.shift && self.report_mouse(MouseReport::Press, event.position) {
            return;
        }
        let kind = match event.click_count {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        let (line, column, side) = self.cell_at(event.position);
        self.term.selection = Some(Selection::new(kind, self.grid_point(line, column), side));
        self.is_selecting = true;
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !event.dragging() {
            return;
        }
        if !self.is_selecting {
            self.report_mouse(MouseReport::Drag, event.position);
            return;
        }
        let (line, column, side) = self.cell_at(event.position);
        let at = self.grid_point(line, column);
        if let Some(selection) = &mut self.term.selection {
            selection.update(at, side);
        }
        cx.notify();
    }

    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.is_selecting) {
            self.report_mouse(MouseReport::Release, event.position);
        } else if self.term.selection.as_ref().is_some_and(Selection::is_empty) {
            self.term.selection = None;
            cx.notify();
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scrolled += match event.delta {
            ScrollDelta::Pixels(delta) => delta.y,
            ScrollDelta::Lines(lines) => self.cell.height * lines.y,
        };
        let lines = (self.scrolled / self.cell.height) as i32;
        if lines == 0 {
            return;
        }
        self.scrolled -= self.cell.height * lines as f32;
        let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let report = if lines > 0 {
                MouseReport::WheelUp
            } else {
                MouseReport::WheelDown
            };
            for _ in 0..lines.abs() {
                self.report_mouse(report, event.position);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let arrow = if lines > 0 { "\u{1b}OA" } else { "\u{1b}OB" };
            let data = arrow.repeat(lines.unsigned_abs() as usize);
            self.send(TerminalClientEvent::Input { data });
        } else {
            self.term.scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    fn press_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let page = match keystroke.key.as_str() {
            "pageup" if keystroke.modifiers.shift => Some(Scroll::PageUp),
            "pagedown" if keystroke.modifiers.shift => Some(Scroll::PageDown),
            _ => None,
        };
        if let Some(page) = page {
            self.term.scroll_display(page);
            cx.notify();
        } else if let Some(data) = key_sequence(keystroke, *self.term.mode()) {
            self.type_text(data, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.term.selection_to_string().filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste_clipboard(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let data = pasted(&text, *self.term.mode());
            self.type_text(data, cx);
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let first = GridPoint::new(self.term.topmost_line(), Column(0));
        let last = GridPoint::new(self.term.bottommost_line(), self.term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, first, Side::Left);
        selection.update(last, Side::Right);
        self.term.selection = Some(selection);
        cx.notify();
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        // An empty place to type in: without one no input method would compose here.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_ref().map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        if !text.is_empty() {
            self.type_text(text.to_owned(), cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, column) = self.cursor_cell()?;
        Some(self.cells_bounds(line, column, 1))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (laid_out, painted) = (cx.entity(), cx.entity());
        let focus = self.focus.clone();
        let menu_focus = self.focus.clone();
        div()
            .id("terminal")
            .size_full()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .cursor_text()
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste_clipboard))
            .on_action(cx.listener(Self::select_all))
            .on_key_down(cx.listener(Self::press_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_scroll(cx.listener(Self::scroll))
            .child(
                canvas(
                    move |bounds, window, cx| laid_out.update(cx, |view, cx| view.frame(bounds, window, cx)),
                    move |bounds, frame, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, painted), cx);
                        for (bounds, color) in frame.grounds {
                            window.paint_quad(fill(bounds, color));
                        }
                        for (origin, text) in frame.texts {
                            // A glyph that cannot be drawn leaves its cell empty.
                            let _ = text.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx);
                        }
                        if let Some((bounds, color, is_hollow)) = frame.cursor {
                            window.paint_quad(if is_hollow {
                                outline(bounds, color, BorderStyle::Solid)
                            } else {
                                fill(bounds, color)
                            });
                        }
                    },
                )
                .size_full(),
            )
            .context_menu(move |menu, _, _| {
                menu.action_context(menu_focus.clone())
                    .menu(tr!("Copier", "Copy"), Box::new(Copy))
                    .menu(tr!("Coller", "Paste"), Box::new(Paste))
                    .separator()
                    .menu(tr!("Tout sélectionner", "Select all"), Box::new(SelectAll))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_256_colours_are_those_of_xterm() {
        assert_eq!(indexed_color(1), hex(0xcc0000));
        assert_eq!(indexed_color(16), hex(0x000000));
        assert_eq!(indexed_color(208), hex(0xff8700));
        assert_eq!(indexed_color(231), hex(0xffffff));
        assert_eq!(indexed_color(255), hex(0xeeeeee));
    }
}
