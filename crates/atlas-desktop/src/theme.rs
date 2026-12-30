// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Adret design system set up for Atlas, and its colours named by what Atlas draws with them.

use adret::Config;
use adret::labels::Labels;
use adret::light::Light;
use adret::metrics::radius;
use adret::theme::{ActiveTheme as _, Mode, SyntaxColors, Theme as Adret};
use adret::typography::Fonts;
use atlas_i18n::tr;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Pixels, WindowAppearance, px, rgb};

use crate::model::AgentStatus;

pub const SANS_FONT: &str = "Familjen Grotesk";
pub const MONO_FONT: &str = "Commit Mono";

/// The sizes text is written in.
pub mod text {
    use gpui_kit::{Pixels, px};

    pub const TINY: Pixels = px(11.0);
    pub const SMALL: Pixels = px(12.0);
    /// Controls, rows and secondary text.
    pub const LABEL: Pixels = px(13.0);
    pub const BODY: Pixels = px(14.0);
    /// What Atlas and the master say to each other.
    pub const PROSE: Pixels = px(15.0);
    pub const HEADING: Pixels = px(16.0);
    pub const TITLE: Pixels = px(28.0);
}

/// Widest a text gets: past that, the eye loses its line.
pub const READING_WIDTH: Pixels = px(720.0);

/// The blue of Atlas, which its light is drawn from.
const LIGHT: u32 = 0x2f54eb;

/// The colours of Atlas that Adret has no name for, as the design of the channels draws them.
struct Tones {
    window: u32,
    sidebar: u32,
    sheet: u32,
    /// What is typed in, on a sheet: barely apart from it, since a grey field looks out of reach.
    field: u32,
    /// The bubbles of Atlas and the resting fill of a control.
    bubble: u32,
    bubble_hover: u32,
    /// What floats on the window or on the sidebar: the pills of the rail, the search field.
    floating: u32,
    high: u32,
    mid: u32,
    low: u32,
    border: u32,
    strong: u32,
    selected: u32,
    accent: u32,
    accent_text: u32,
    accent_wash: u32,
    /// The name of a new file and of a removed one: vivid enough to be told from a black one.
    added: u32,
    removed: u32,
    /// The pieces of a line of code: each readable on the grounds of an added and of a removed line.
    code_string: u32,
    code_type: u32,
    code_call: u32,
    code_value: u32,
    code_keyword: u32,
    code_comment: u32,
}

const LIGHT_TONES: Tones = Tones {
    window: 0xe6e9f3,
    sidebar: 0xf2f4fa,
    sheet: 0xffffff,
    field: 0xfafbfd,
    bubble: 0xf1f2f6,
    bubble_hover: 0xe6e8ef,
    floating: 0xffffff,
    high: 0x131313,
    mid: 0x474747,
    low: 0x5e5e66,
    border: 0xe3e5ec,
    strong: 0xc9cedf,
    selected: 0xdde1ef,
    accent: LIGHT,
    accent_text: 0x2340bf,
    accent_wash: 0xdce4ff,
    added: 0x0c8038,
    removed: 0xd1242f,
    code_string: 0x0b7a2f,
    code_type: 0x8a5300,
    code_call: 0x0b57d0,
    code_value: 0xb3380f,
    code_keyword: 0x8a1fc7,
    code_comment: 0x646b78,
};

const DARK_TONES: Tones = Tones {
    window: 0x07080b,
    sidebar: 0x0f1015,
    sheet: 0x16181e,
    field: 0x1b1e25,
    bubble: 0x23262f,
    bubble_hover: 0x2e323d,
    floating: 0x23262f,
    high: 0xf2f2f2,
    mid: 0xb7b9c1,
    low: 0x979aa5,
    border: 0x282b35,
    strong: 0x383d4b,
    selected: 0x262b3b,
    accent: 0x3f63ee,
    accent_text: 0xa3b6ff,
    accent_wash: 0x1d2a5e,
    added: 0x4ade80,
    removed: 0xff7b72,
    code_string: 0x7ee787,
    code_type: 0xffcb6b,
    code_call: 0x6cb6ff,
    code_value: 0xff9e64,
    code_keyword: 0xd59bff,
    code_comment: 0x8f96a5,
};

impl Tones {
    fn of(mode: Mode) -> &'static Self {
        if mode == Mode::Dark { &DARK_TONES } else { &LIGHT_TONES }
    }
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// Gives the components of Adret the colours of Atlas.
fn recolor(theme: &mut Adret) {
    let tones = Tones::of(theme.mode);
    let (high, mid, low) = (hex(tones.high), hex(tones.mid), hex(tones.low));
    theme.surface.window = hex(tones.window);
    theme.surface.sheet = hex(tones.sheet);
    theme.surface.well = hex(tones.field);
    theme.surface.control = hex(tones.bubble);
    theme.surface.control_hover = hex(tones.bubble_hover);
    theme.surface.control_pressed = hex(tones.bubble_hover);
    theme.ink.high = high;
    theme.ink.mid = mid;
    theme.ink.low = low;
    theme.line.hair = hex(tones.border);
    theme.line.strong = hex(tones.strong);
    theme.glass.smoke = hex(tones.window);
    theme.glass.smoke_float = hex(tones.floating);
    theme.glass.edge = hex(tones.border);
    theme.glass.hover = hex(tones.bubble);
    theme.glass.ink_high = high;
    theme.glass.ink_mid = mid;
    theme.glass.ink_low = low;
    theme.glass.ink_inverse = theme.ink.inverse;
    theme.glass.focus_ring = theme.focus.ring;
    theme.slope.ink_high = high;
    theme.slope.ink_mid = mid;
    theme.light.solid_float = hex(tones.floating);
    theme.light.marker = hex(tones.accent);
    theme.syntax = SyntaxColors {
        string: hex(tones.code_string),
        r#type: hex(tones.code_type),
        call: hex(tones.code_call),
        value: hex(tones.code_value),
        keyword: hex(tones.code_keyword),
        comment: hex(tones.code_comment),
    };
}

/// Sets up Adret. Before the first call to [`show`] and to [`reword`].
pub fn init(cx: &mut App) {
    let config = Config::new()
        .light(Light::from_color("Atlas", rgb(LIGHT)))
        .colors(recolor)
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
    /// Behind everything: the rail lies on it.
    pub window: Hsla,
    pub sidebar: Hsla,
    /// What is laid on the window or on the sidebar.
    pub floating: Hsla,
    pub bubble: Hsla,
    pub bubble_hover: Hsla,
    pub selected: Hsla,
    /// The fill of the main action and of what is done.
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub accent_wash: Hsla,
    pub added: Hsla,
    pub removed: Hsla,
    pub waiting_wash: Hsla,
    pub success_text: Hsla,
    pub line: Hsla,
    pub subtle: Hsla,
    /// The hue of the light: for what is alive or progresses, never for text.
    pub working: Hsla,
    pub waiting: Hsla,
    pub waiting_text: Hsla,
    pub blocked: Hsla,
    pub blocked_text: Hsla,
    pub done: Hsla,
    pub success: Hsla,
    pub terminal: Hsla,
    pub terminal_foreground: Hsla,
}

impl Global for Palette {}

impl Palette {
    fn new(theme: &Adret) -> Self {
        let (surface, ink, line, state) = (theme.surface, theme.ink, theme.line, theme.state);
        let tones = Tones::of(theme.mode);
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
            window: hex(tones.window),
            sidebar: hex(tones.sidebar),
            floating: hex(tones.floating),
            bubble: hex(tones.bubble),
            bubble_hover: hex(tones.bubble_hover),
            selected: hex(tones.selected),
            accent: hex(tones.accent),
            accent_text: hex(tones.accent_text),
            accent_wash: hex(tones.accent_wash),
            added: hex(tones.added),
            removed: hex(tones.removed),
            waiting_wash: state.warning.wash,
            success_text: state.success.ink,
            line: line.hair,
            subtle: ink.mid,
            working: theme.light.marker,
            waiting: state.warning.mark,
            waiting_text: state.warning.ink,
            blocked: state.danger.mark,
            blocked_text: state.danger.ink,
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
    // Through `update`: the scrollbar reads a copy of the theme that `global_mut` leaves behind.
    Theme::update(cx, |theme| dress(theme, &palette));
    cx.refresh_windows();
}

fn dress(theme: &mut Theme, palette: &Palette) {
    theme.scrollbar = gpui_kit::transparent_black();
    theme.scrollbar_thumb = palette.muted_foreground.opacity(0.35);
    theme.scrollbar_thumb_hover = palette.muted_foreground.opacity(0.6);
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
}
