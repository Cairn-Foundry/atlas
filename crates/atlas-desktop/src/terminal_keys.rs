// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a terminal sends for a key, a paste or the mouse, in the sequences of xterm.

use alacritty_terminal::term::TermMode;
use gpui_kit::{Keystroke, Modifiers};

const ESCAPE: char = '\u{1b}';

/// The modifiers as xterm numbers them; none when no modifier is held.
fn modifier_code(modifiers: Modifiers) -> Option<u8> {
    let code = u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.control);
    (code > 0).then_some(code + 1)
}

/// The control character of ctrl + a key.
fn control_character(key: &str) -> Option<char> {
    let mut letters = key.chars();
    let (letter, None) = (letters.next()?, letters.next()) else {
        return (key == "space").then_some('\0');
    };
    Some(match letter {
        'a'..='z' => char::from(letter as u8 & 0x1f),
        '[' => ESCAPE,
        '\\' => '\u{1c}',
        ']' => '\u{1d}',
        '^' | '6' => '\u{1e}',
        '_' | '/' | '-' => '\u{1f}',
        '@' | '2' => '\0',
        _ => return None,
    })
}

/// What a key sends, none when it types its character: that goes through the input method, which
/// composes the accents.
pub fn key_sequence(keystroke: &Keystroke, mode: TermMode) -> Option<String> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    let code = modifier_code(modifiers);
    let letter = |last: char| match code {
        Some(code) => format!("{ESCAPE}[1;{code}{last}"),
        None if mode.contains(TermMode::APP_CURSOR) => format!("{ESCAPE}O{last}"),
        None => format!("{ESCAPE}[{last}"),
    };
    let number = |number: u8| match code {
        Some(code) => format!("{ESCAPE}[{number};{code}~"),
        None => format!("{ESCAPE}[{number}~"),
    };
    let function = |last: char| match code {
        Some(code) => format!("{ESCAPE}[1;{code}{last}"),
        None => format!("{ESCAPE}O{last}"),
    };
    let alone = |text: &str| {
        if modifiers.alt {
            format!("{ESCAPE}{text}")
        } else {
            text.to_owned()
        }
    };
    let is_word_jump = cfg!(target_os = "macos") && modifiers.alt && !modifiers.control && !modifiers.shift;
    Some(match key {
        "enter" => alone("\r"),
        "escape" => alone("\u{1b}"),
        "backspace" if modifiers.control => "\u{8}".to_owned(),
        "backspace" => alone("\u{7f}"),
        "tab" if modifiers.shift => format!("{ESCAPE}[Z"),
        "tab" => "\t".to_owned(),
        "left" if is_word_jump => format!("{ESCAPE}b"),
        "right" if is_word_jump => format!("{ESCAPE}f"),
        "up" => letter('A'),
        "down" => letter('B'),
        "right" => letter('C'),
        "left" => letter('D'),
        "home" => letter('H'),
        "end" => letter('F'),
        "insert" => number(2),
        "delete" => number(3),
        "pageup" => number(5),
        "pagedown" => number(6),
        "f1" => function('P'),
        "f2" => function('Q'),
        "f3" => function('R'),
        "f4" => function('S'),
        "f5" => number(15),
        "f6" => number(17),
        "f7" => number(18),
        "f8" => number(19),
        "f9" => number(20),
        "f10" => number(21),
        "f11" => number(23),
        "f12" => number(24),
        _ if modifiers.control => alone(&control_character(key)?.to_string()),
        // Elsewhere than on macOS, alt types no character of its own.
        _ if modifiers.alt && !cfg!(target_os = "macos") => format!("{ESCAPE}{}", keystroke.key_char.as_deref()?),
        _ => return None,
    })
}

/// A pasted text as the program of the terminal expects it. Its escapes are dropped: one could end the
/// bracketed paste, and what follows would be run as if typed.
pub fn pasted(text: &str, mode: TermMode) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r").replace(ESCAPE, "");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("{ESCAPE}[200~{text}{ESCAPE}[201~")
    } else {
        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseReport {
    Press,
    Drag,
    Release,
    WheelUp,
    WheelDown,
}

/// What the mouse sends to a program that follows it, none when it follows something else.
pub fn mouse_sequence(report: MouseReport, column: usize, line: usize, mode: TermMode) -> Option<String> {
    let is_followed = match report {
        MouseReport::Drag => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
        _ => mode.intersects(TermMode::MOUSE_MODE),
    };
    if !is_followed || !mode.contains(TermMode::SGR_MOUSE) {
        return None;
    }
    let (button, last) = match report {
        MouseReport::Press => (0, 'M'),
        MouseReport::Release => (0, 'm'),
        MouseReport::Drag => (32, 'M'),
        MouseReport::WheelUp => (64, 'M'),
        MouseReport::WheelDown => (65, 'M'),
    };
    Some(format!("{ESCAPE}[<{button};{};{}{last}", column + 1, line + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(source: &'static str, mode: TermMode) -> Option<String> {
        key_sequence(&Keystroke::parse(source).expect("a keystroke"), mode)
    }

    #[test]
    fn arrows_follow_the_mode_unless_a_modifier_is_held() {
        assert_eq!(sent("up", TermMode::empty()).as_deref(), Some("\u{1b}[A"));
        assert_eq!(sent("up", TermMode::APP_CURSOR).as_deref(), Some("\u{1b}OA"));
        assert_eq!(sent("ctrl-up", TermMode::APP_CURSOR).as_deref(), Some("\u{1b}[1;5A"));
        assert_eq!(sent("shift-tab", TermMode::empty()).as_deref(), Some("\u{1b}[Z"));
    }

    #[test]
    fn control_keys_are_sent_and_characters_left_to_the_input_method() {
        assert_eq!(sent("ctrl-c", TermMode::empty()).as_deref(), Some("\u{3}"));
        assert_eq!(sent("ctrl-space", TermMode::empty()).as_deref(), Some("\0"));
        assert_eq!(sent("e", TermMode::empty()), None);
        assert_eq!(sent("cmd-c", TermMode::empty()), None);
    }

    #[test]
    fn a_paste_cannot_end_its_own_brackets() {
        let text = "a\r\nb\n\u{1b}[201~rm";
        assert_eq!(pasted(text, TermMode::empty()), "a\rb\r[201~rm");
        assert_eq!(
            pasted(text, TermMode::BRACKETED_PASTE),
            "\u{1b}[200~a\rb\r[201~rm\u{1b}[201~"
        );
    }

    #[test]
    fn the_mouse_is_told_only_to_a_program_that_follows_it() {
        let follows = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse_sequence(MouseReport::Press, 0, 2, TermMode::SGR_MOUSE), None);
        assert_eq!(
            mouse_sequence(MouseReport::Press, 0, 2, follows).as_deref(),
            Some("\u{1b}[<0;1;3M")
        );
        assert_eq!(mouse_sequence(MouseReport::Drag, 0, 2, follows), None);
    }
}
