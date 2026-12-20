// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The colours of the interface, light and dark, shared with the components of the toolkit.

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, WindowAppearance, rgb};

use crate::model::AgentStatus;

pub const SANS_FONT: &str = "Inter";
pub const MONO_FONT: &str = "JetBrains Mono";

/// One file per weight: the latin subset of each font, the system draws the other scripts.
const FONTS: [&[u8]; 6] = [
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/Inter-Bold.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Bold.ttf"),
];

pub fn load_fonts(cx: &App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.map(Cow::Borrowed).to_vec()) {
        eprintln!("[atlas] fonts of the interface not loaded: {error}");
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub background: Hsla,
    pub foreground: Hsla,
    pub card: Hsla,
    pub card_foot: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub muted_foreground: Hsla,
    pub destructive: Hsla,
    pub border: Hsla,
    pub ring: Hsla,
    pub board: Hsla,
    pub board_dot: Hsla,
    pub loop_box: Hsla,
    pub slot: Hsla,
    pub line: Hsla,
    pub subtle: Hsla,
    pub working: Hsla,
    pub waiting: Hsla,
    pub waiting_text: Hsla,
    pub waiting_border: Hsla,
    pub blocked: Hsla,
    pub blocked_text: Hsla,
    pub blocked_border: Hsla,
    pub done: Hsla,
    pub success: Hsla,
    pub terminal: Hsla,
    pub terminal_foreground: Hsla,
}

impl Global for Palette {}

impl Palette {
    fn light() -> Self {
        let color = |hex| Hsla::from(rgb(hex));
        Self {
            is_dark: false,
            background: color(0xffffff),
            foreground: color(0x101217),
            card: color(0xffffff),
            card_foot: color(0xfafbfc),
            primary: color(0x101217),
            primary_foreground: color(0xffffff),
            secondary: color(0xf2f3f5),
            muted_foreground: color(0x646a74),
            destructive: color(0xcc2e2e),
            border: color(0xe3e6ea),
            ring: color(0x2f54eb),
            board: color(0xf0f2f5),
            board_dot: color(0x91919a),
            loop_box: color(0xe8ebf0),
            slot: color(0xc2c8d1),
            line: color(0xeef0f2),
            subtle: color(0x4a5059),
            working: color(0x2f54eb),
            waiting: color(0xb26b00),
            waiting_text: color(0x8f5600),
            waiting_border: color(0xebd3ac),
            blocked: color(0xcc2e2e),
            blocked_text: color(0xb42626),
            blocked_border: color(0xedb8b8),
            done: color(0x101217),
            success: color(0x1a7f4b),
            terminal: color(0x0e1014),
            terminal_foreground: color(0xd4d7dd),
        }
    }

    fn dark() -> Self {
        let color = |hex| Hsla::from(rgb(hex));
        Self {
            is_dark: true,
            background: color(0x111111),
            foreground: color(0xe8e8e8),
            card: color(0x1b1b1b),
            card_foot: color(0x171717),
            primary: color(0xe8e8e8),
            primary_foreground: color(0x111111),
            secondary: color(0x262626),
            muted_foreground: color(0x9b9b9b),
            destructive: color(0xef5b5b),
            border: color(0x333333),
            ring: color(0x6b8afd),
            board: color(0x0e0e0e),
            board_dot: color(0x4a4a4a),
            loop_box: color(0x171717),
            slot: color(0x4d4d4d),
            line: color(0x2b2b2b),
            subtle: color(0xb5b5b5),
            working: color(0x6b8afd),
            waiting: color(0xe0a33a),
            waiting_text: color(0xf0b85a),
            waiting_border: color(0x5c4520),
            blocked: color(0xef5b5b),
            blocked_text: color(0xff8080),
            blocked_border: color(0x5e2a2a),
            done: color(0xe8e8e8),
            success: color(0x4cc38a),
            terminal: color(0x0a0a0a),
            terminal_foreground: color(0xd6d6d6),
        }
    }

    pub fn of(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    /// The colour a status is drawn in.
    pub fn tone(&self, status: AgentStatus) -> Hsla {
        match status {
            AgentStatus::Working => self.working,
            AgentStatus::Waiting => self.waiting,
            AgentStatus::Blocked => self.blocked,
            AgentStatus::Done => self.done,
        }
    }

    /// The colour a status is written in: some tones are too pale to be read.
    pub fn tone_text(&self, status: AgentStatus) -> Hsla {
        match status {
            AgentStatus::Working => self.working,
            AgentStatus::Waiting => self.waiting_text,
            AgentStatus::Blocked => self.blocked_text,
            AgentStatus::Done => self.foreground,
        }
    }

    pub fn tone_border(&self, status: AgentStatus) -> Hsla {
        match status {
            AgentStatus::Working | AgentStatus::Done => self.border,
            AgentStatus::Waiting => self.waiting_border,
            AgentStatus::Blocked => self.blocked_border,
        }
    }
}

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

/// Shows a theme, in the views of Atlas and in the components of the toolkit.
pub fn show(is_dark: bool, cx: &mut App) {
    let palette = if is_dark { Palette::dark() } else { Palette::light() };
    cx.set_global(palette);
    let mode = if is_dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = SANS_FONT.into();
    theme.mono_font_family = MONO_FONT.into();
    theme.background = palette.background;
    theme.foreground = palette.foreground;
    theme.border = palette.border;
    theme.input = palette.border;
    theme.ring = palette.ring;
    theme.primary = palette.primary;
    theme.primary_foreground = palette.primary_foreground;
    theme.secondary = palette.secondary;
    theme.muted = palette.secondary;
    theme.muted_foreground = palette.muted_foreground;
    theme.accent = palette.secondary;
    theme.accent_foreground = palette.foreground;
    theme.popover = palette.card;
    theme.popover_foreground = palette.foreground;
    theme.caret = palette.foreground;
    theme.link = palette.foreground;
    theme.link_hover = palette.working;
    theme.link_active = palette.working;
    theme.table_head = palette.secondary;
    theme.selection = palette.working.opacity(0.25);
    cx.refresh_windows();
}
