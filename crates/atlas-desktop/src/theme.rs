// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Adret design system set up for Atlas, and its colours named by what Atlas draws with them.

use adret::Config;
use adret::labels::Labels;
use adret::light::Light;
use adret::metrics::radius;
use adret::theme::{ActiveTheme as _, Mode, Theme as Adret};
use adret::typography::Fonts;
use atlas_i18n::tr;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, WindowAppearance, rgb};

use crate::model::AgentStatus;

pub const SANS_FONT: &str = "Familjen Grotesk";
pub const MONO_FONT: &str = "Commit Mono";

/// The blue of Atlas, which its light is drawn from.
const LIGHT: u32 = 0x2f54eb;

/// Sets up Adret. Before the first call to [`show`] and to [`reword`].
pub fn init(cx: &mut App) {
    let config = Config::new()
        .light(Light::from_color("Atlas", rgb(LIGHT)))
        .fonts(Fonts::default().ui(SANS_FONT).data(MONO_FONT));
    if let Err(error) = adret::init(cx, config) {
        eprintln!("[atlas] fonts of the interface not loaded: {error}");
    }
}

/// Gives the components of Adret their own words in the current language.
pub fn reword(cx: &mut App) {
    Labels {
        close: tr!("Fermer", "Close").into(),
        minimize: tr!("Réduire", "Minimize").into(),
        maximize: tr!("Agrandir", "Maximize").into(),
        ..Labels::default()
    }
    .set(cx);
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
    /// The outline of what can be typed in or pressed, seen better than a border.
    pub control_border: Hsla,
    pub ring: Hsla,
    pub board_dot: Hsla,
    pub loop_box: Hsla,
    pub slot: Hsla,
    pub line: Hsla,
    pub subtle: Hsla,
    /// The hue of the light: for what is alive or progresses, never for text.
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
    fn new(theme: &Adret) -> Self {
        let (surface, ink, line, state) = (theme.surface, theme.ink, theme.line, theme.state);
        // The programs of a terminal pick colours for a dark ground.
        let terminal = Adret::new(Mode::Dark, theme.light_source.clone(), theme.glass_mode);
        Self {
            is_dark: theme.mode == Mode::Dark,
            background: surface.sheet,
            foreground: ink.high,
            card: surface.raised,
            card_foot: surface.raised_hover,
            primary: surface.inverse,
            primary_foreground: ink.inverse,
            secondary: surface.control,
            muted_foreground: ink.low,
            destructive: state.danger.ink,
            border: line.strong,
            control_border: line.control,
            ring: theme.focus.ring,
            board_dot: line.strong,
            loop_box: surface.well,
            slot: line.control,
            line: line.hair,
            subtle: ink.mid,
            working: theme.light.marker,
            waiting: state.warning.mark,
            waiting_text: state.warning.ink,
            waiting_border: state.warning.mark.opacity(0.5),
            blocked: state.danger.mark,
            blocked_text: state.danger.ink,
            blocked_border: state.danger.mark.opacity(0.5),
            done: ink.high,
            success: state.success.mark,
            terminal: terminal.surface.well,
            terminal_foreground: terminal.ink.high,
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
            AgentStatus::Working | AgentStatus::Done => self.foreground,
            AgentStatus::Waiting => self.waiting_text,
            AgentStatus::Blocked => self.blocked_text,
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

/// Shows a theme, in Adret, in the views of Atlas and in the components of the toolkit.
pub fn show(is_dark: bool, cx: &mut App) {
    Adret::set_mode(if is_dark { Mode::Dark } else { Mode::Light }, cx);
    let palette = Palette::new(cx.theme());
    cx.set_global(palette);
    let mode = if is_dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = SANS_FONT.into();
    theme.mono_font_family = MONO_FONT.into();
    theme.radius = radius::CONTROL;
    theme.radius_lg = radius::FLOAT;
    theme.background = palette.background;
    theme.foreground = palette.foreground;
    theme.border = palette.border;
    theme.input = palette.control_border;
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
    theme.link_hover = palette.subtle;
    theme.link_active = palette.subtle;
    theme.table_head = palette.secondary;
    theme.selection = palette.foreground.opacity(0.2);
    cx.refresh_windows();
}
