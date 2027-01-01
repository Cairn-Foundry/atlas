// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Line icons and the Atlas wordmark, drawn from SVG path data in the colour of the text around them.

use gpui_kit::{Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point, Styled, Window, canvas, point, px};

/// Path data and the side of the square it is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Icon {
    path: &'static str,
    side: f32,
    stroke: f32,
}

#[cfg(test)]
impl Icon {
    pub fn is_drawable(self) -> bool {
        parse_path(self.path).is_some_and(|segments| segments.len() > 1)
    }
}

/// Finer than the icons of the actions: a tree shows many of them at once.
pub const fn file_icon(path: &'static str) -> Icon {
    Icon {
        path,
        side: 16.0,
        stroke: 1.4,
    }
}

const fn icon_16(path: &'static str) -> Icon {
    Icon {
        path,
        side: 16.0,
        stroke: 1.5,
    }
}

const fn icon_14(path: &'static str) -> Icon {
    Icon {
        path,
        side: 14.0,
        stroke: 1.4,
    }
}

pub const QUESTION: Icon =
    icon_16("M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM6.3 6.2a1.8 1.8 0 1 1 2.4 1.7c-.5.2-.7.6-.7 1.1M8 11.2v.1");
pub const BLOCKED: Icon = icon_16("M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM3.8 3.8l8.4 8.4");
pub const PLAN: Icon = icon_16("M4 2.5h8v11H4zM6 6h4M6 8.5h4M6 11h2");
pub const PAUSE: Icon = icon_16("M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM6.5 6v4M9.5 6v4");
pub const WARNING: Icon = icon_16("M8 2.5l6 11H2zM8 6.5v3M8 11.6v.1");
pub const REPOSITORY: Icon = icon_16("M4 13.5V3a.5.5 0 0 1 .5-.5H12v9H5a1 1 0 0 0 0 2h7");
pub const NOTE: Icon = icon_16("M4 2.5h8v11l-4-2.8-4 2.8z");
pub const CATALOGUE: Icon = icon_16("M3 3.5h3.5L8 5l1.5-1.5H13v9H9.5L8 14l-1.5-1.5H3zM8 5v9");
pub const LAUNCH: Icon = icon_16("M5 3.5l7 4.5-7 4.5z");
pub const CHECK: Icon = icon_16("M3 8.5l3.2 3.2L13 4.8");
pub const DECISION: Icon = icon_16("M4 2.5v11M4 9c0-3 8-1.5 8-6.5M9.5 4.5L12 2.5l2 2.5");
pub const WORKFLOW: Icon = icon_16("M3 5h8L9 3M13 11H5l2 2");
pub const MERGE_REQUEST: Icon = icon_16(
    "M4.5 5v6M4.5 5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4.5 14a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 14a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 11V7L9 4.5",
);
pub const CHEVRON_RIGHT: Icon = icon_16("M6 4l4 4-4 4");
pub const CHEVRON_DOWN: Icon = icon_16("M4 6l4 4 4-4");
pub const FOLD_ALL: Icon = icon_16("M4.5 2.5L8 6l3.5-3.5M4.5 13.5L8 10l3.5 3.5");
pub const UNFOLD_ALL: Icon = icon_16("M4.5 6L8 2.5 11.5 6M4.5 10L8 13.5l3.5-3.5");
pub const COPY: Icon = icon_16("M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3");
pub const EXPAND: Icon = icon_16("M9.5 2.5h4v4M13.5 2.5L9 7M6.5 13.5h-4v-4M2.5 13.5L7 9");
pub const COFFEE: Icon = icon_16(
    "M3 6.5h8v3.5a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3zM11 7.5h0.75a1.75 1.75 0 0 1 0 3.5H10.6M5.5 2.25c-.5.6.5 1.15 0 1.75M8.5 2.25c-.5.6.5 1.15 0 1.75",
);
pub const CLOSE: Icon = icon_14("M3.5 3.5l7 7M10.5 3.5l-7 7");

#[derive(Debug, Clone, Copy, PartialEq)]
enum Segment {
    Move([f32; 2]),
    Line([f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Arc {
        radii: [f32; 2],
        rotation: f32,
        is_large: bool,
        is_sweep: bool,
        to: [f32; 2],
    },
    Close,
}

/// Reads the numbers of SVG path data, which may touch each other: `-.5.2`, `0 010 7`.
struct Numbers<'a> {
    rest: &'a str,
}

impl Numbers<'_> {
    fn skip_separators(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',', '\n']);
    }

    fn command(&mut self) -> Option<char> {
        self.skip_separators();
        let first = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        Some(first)
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_separators();
        let mut has_point = false;
        let end = self
            .rest
            .char_indices()
            .find(|(index, character)| match character {
                '-' | '+' => *index > 0,
                '.' => std::mem::replace(&mut has_point, true),
                other => !other.is_ascii_digit(),
            })
            .map_or(self.rest.len(), |(index, _)| index);
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        number.parse().ok()
    }

    /// The flags of an arc are one digit each, with nothing needed between them.
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let flag = self.rest.chars().next()?;
        self.rest = &self.rest[1..];
        Some(flag == '1')
    }

    fn pair(&mut self, origin: [f32; 2]) -> Option<[f32; 2]> {
        Some([origin[0] + self.number()?, origin[1] + self.number()?])
    }

    fn has_number(&mut self) -> bool {
        self.skip_separators();
        self.rest
            .starts_with(|character: char| character.is_ascii_digit() || matches!(character, '-' | '+' | '.'))
    }
}

fn parse_path(data: &str) -> Option<Vec<Segment>> {
    let mut numbers = Numbers { rest: data };
    let mut segments = Vec::new();
    let mut at = [0.0, 0.0];
    let mut start = at;
    while let Some(command) = numbers.command() {
        let mut command = command;
        loop {
            let origin = if command.is_ascii_lowercase() { at } else { [0.0, 0.0] };
            match command.to_ascii_lowercase() {
                'm' => {
                    at = numbers.pair(origin)?;
                    start = at;
                    segments.push(Segment::Move(at));
                    // Further pairs of a move are lines.
                    command = if command == 'm' { 'l' } else { 'L' };
                }
                'l' => {
                    at = numbers.pair(origin)?;
                    segments.push(Segment::Line(at));
                }
                'h' => {
                    at[0] = origin[0] + numbers.number()?;
                    segments.push(Segment::Line(at));
                }
                'v' => {
                    at[1] = origin[1] + numbers.number()?;
                    segments.push(Segment::Line(at));
                }
                'c' => {
                    let first = numbers.pair(origin)?;
                    let second = numbers.pair(origin)?;
                    at = numbers.pair(origin)?;
                    segments.push(Segment::Cubic(first, second, at));
                }
                'a' => {
                    let radii = numbers.pair([0.0, 0.0])?;
                    let rotation = numbers.number()?;
                    let is_large = numbers.flag()?;
                    let is_sweep = numbers.flag()?;
                    at = numbers.pair(origin)?;
                    segments.push(Segment::Arc {
                        radii,
                        rotation,
                        is_large,
                        is_sweep,
                        to: at,
                    });
                }
                'z' => {
                    at = start;
                    segments.push(Segment::Close);
                }
                _ => return None,
            }
            if !numbers.has_number() {
                break;
            }
        }
    }
    Some(segments)
}

/// Traces path data into `builder`, its origin at `origin` and its unit worth `scale` pixels.
fn trace(builder: &mut PathBuilder, data: &str, origin: Point<Pixels>, scale: f32) {
    let place = |at: [f32; 2]| point(origin.x + px(at[0] * scale), origin.y + px(at[1] * scale));
    let segments = parse_path(data);
    debug_assert!(segments.is_some(), "unreadable path data: {data}");
    for segment in segments.unwrap_or_default() {
        match segment {
            Segment::Move(to) => builder.move_to(place(to)),
            Segment::Line(to) => builder.line_to(place(to)),
            Segment::Cubic(first, second, to) => builder.cubic_bezier_to(place(to), place(first), place(second)),
            Segment::Arc {
                radii,
                rotation,
                is_large,
                is_sweep,
                to,
            } => builder.arc_to(
                point(px(radii[0] * scale), px(radii[1] * scale)),
                px(rotation),
                is_large,
                is_sweep,
                place(to),
            ),
            Segment::Close => builder.close(),
        }
    }
}

fn paint_stroke(data: &str, origin: Point<Pixels>, scale: f32, stroke: f32, color: Hsla, window: &mut Window) {
    let mut builder = PathBuilder::stroke(px(stroke * scale));
    trace(&mut builder, data, origin, scale);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// An icon `size` pixels wide, in the colour of the text around it.
pub fn icon(icon: Icon, size: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let color = window.text_style().color;
            paint_stroke(icon.path, bounds.origin, size / icon.side, icon.stroke, color, window);
        },
    )
    .flex_none()
    .size(px(size))
}

/// The side of the ring of the quota, in its own units.
const RING_SIDE: f32 = 36.0;
const RING_RADIUS: f32 = 15.5;
const RING_STROKE: f32 = 3.0;

/// A point of a circle around the middle of the ring, `share` of a turn after the top.
fn on_ring(share: f32, radius: f32) -> (f32, f32) {
    let angle = share * std::f32::consts::TAU;
    let middle = RING_SIDE / 2.0;
    (middle + radius * angle.sin(), middle - radius * angle.cos())
}

/// A ring filled from the top up to `share`, with a mark at `limit`. Both go from 0 to 1.
pub fn ring(size: f32, share: Option<(f32, f32)>, fill: Hsla, track: Hsla, mark: Hsla) -> impl IntoElement {
    // A whole turn would end where it starts, and draw nothing.
    let arc = |share: f32| {
        let share = share.clamp(0.0, 0.999);
        let ((from_x, from_y), (x, y)) = (on_ring(0.0, RING_RADIUS), on_ring(share, RING_RADIUS));
        let is_large = u8::from(share > 0.5);
        format!("M{from_x} {from_y} A{RING_RADIUS} {RING_RADIUS} 0 {is_large} 1 {x} {y}")
    };
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let scale = size / RING_SIDE;
            let mut stroke =
                |path: &str, width: f32, color| paint_stroke(path, bounds.origin, scale, width, color, window);
            stroke(&arc(1.0), RING_STROKE, track);
            let Some((share, limit)) = share else {
                return;
            };
            if share > 0.0 {
                stroke(&arc(share), RING_STROKE, fill);
            }
            let ((from_x, from_y), (x, y)) = (on_ring(limit, RING_RADIUS - 3.0), on_ring(limit, RING_RADIUS + 2.0));
            stroke(&format!("M{from_x} {from_y} L{x} {y}"), 2.0, mark);
        },
    )
    .absolute()
    .inset_0()
}

/// Letter outlines on a 16-unit cap height: where each starts, its path, and the dot that bars an A.
/// The legs of an A run past the baseline and are clipped flat.
const LETTERS: [(f32, &str, Option<f32>); 5] = [
    (0.0, "M-0.55 18 L6.5 2.7 L13.55 18", Some(6.5)),
    (14.6, "M0 1.2 H11 M5.5 1.2 V16", None),
    (28.4, "M1.2 0 V14.8 H9", None),
    (38.2, "M-0.55 18 L6.5 2.7 L13.55 18", Some(6.5)),
    (
        54.0,
        "M9.4 3.4 C8.6 1.8 7 1.2 5.1 1.2 C2.8 1.2 1.2 2.5 1.2 4.4 C1.2 6.5 3 7.3 5.2 8 C7.6 8.7 9.3 9.5 9.3 11.7 C9.3 13.7 7.5 14.8 5.2 14.8 C3.1 14.8 1.5 14.1 0.6 12.4",
        None,
    ),
];
const LOGO_WIDTH: f32 = 65.2;
const LOGO_HEIGHT: f32 = 16.0;
const LOGO_STROKE: f32 = 2.4;
const LOGO_DOT_Y: f32 = 12.2;
const LOGO_DOT_RADIUS: f32 = 1.55;

/// The Atlas wordmark, its height given.
pub fn logo(height: f32, dot: Hsla) -> impl IntoElement {
    let scale = height / LOGO_HEIGHT;
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let color = window.text_style().color;
            window.with_content_mask(Some(gpui_kit::ContentMask { bounds }), |window| {
                for (x, path, dot_x) in LETTERS {
                    let origin = point(bounds.origin.x + px(x * scale), bounds.origin.y);
                    paint_stroke(path, origin, scale, LOGO_STROKE, color, window);
                    if let Some(dot_x) = dot_x {
                        let center = point(origin.x + px(dot_x * scale), origin.y + px(LOGO_DOT_Y * scale));
                        crate::points::paint_dot(center, LOGO_DOT_RADIUS * scale, dot, window);
                    }
                }
            });
        },
    )
    .flex_none()
    .w(px(LOGO_WIDTH * scale))
    .h(px(height))
}

/// The A of the application icon, its outline and its dot measured on the 256 pixels of that icon.
const MARK_OUTLINE: [[f32; 2]; 6] = [
    [128.0, 44.0],
    [201.0, 196.0],
    [168.5, 196.0],
    [128.0, 110.0],
    [87.5, 196.0],
    [55.0, 196.0],
];
const MARK_DOT: [f32; 2] = [128.0, 171.0];
const MARK_DOT_RADIUS: f32 = 18.5;

/// The mark of the application icon, in the colour of the text around it, its height given.
pub fn mark(height: f32, dot: Hsla) -> impl IntoElement {
    let ([_, top], [right, bottom], [left, _]) = (MARK_OUTLINE[0], MARK_OUTLINE[1], MARK_OUTLINE[5]);
    let scale = height / (bottom - top);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, (), window, _| {
            let at = |[x, y]: [f32; 2]| {
                let (x, y) = ((x - left) * scale, (y - top) * scale);
                point(bounds.origin.x + px(x), bounds.origin.y + px(y))
            };
            let mut outline = PathBuilder::fill();
            outline.move_to(at(MARK_OUTLINE[0]));
            for corner in &MARK_OUTLINE[1..] {
                outline.line_to(at(*corner));
            }
            outline.close();
            if let Ok(outline) = outline.build() {
                window.paint_path(outline, window.text_style().color);
            }
            crate::points::paint_dot(at(MARK_DOT), MARK_DOT_RADIUS * scale, dot, window);
        },
    )
    .flex_none()
    .w(px((right - left) * scale))
    .h(px(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_and_flags_that_touch() {
        let segments = parse_path("M4.5 4.5a5 5 0 000 7c-.5.2-.7.6-.7 1.1z").expect("a path");
        assert_eq!(segments.len(), 4);
        assert_eq!(
            segments[1],
            Segment::Arc {
                radii: [5.0, 5.0],
                rotation: 0.0,
                is_large: false,
                is_sweep: false,
                to: [4.5, 11.5]
            }
        );
        assert!(matches!(segments[2], Segment::Cubic(first, _, _) if first == [4.0, 11.7]));
    }

    #[test]
    fn a_command_goes_on_with_the_numbers_that_follow() {
        let segments = parse_path("M1 1 2 2h1 1").expect("a path");
        assert_eq!(
            segments,
            [
                Segment::Move([1.0, 1.0]),
                Segment::Line([2.0, 2.0]),
                Segment::Line([3.0, 2.0]),
                Segment::Line([4.0, 2.0])
            ]
        );
    }

    #[test]
    fn every_icon_and_letter_can_be_read() {
        let icons = [
            QUESTION,
            BLOCKED,
            PLAN,
            PAUSE,
            WARNING,
            REPOSITORY,
            NOTE,
            CATALOGUE,
            LAUNCH,
            CHECK,
            DECISION,
            WORKFLOW,
            MERGE_REQUEST,
            CHEVRON_RIGHT,
            CHEVRON_DOWN,
            COPY,
            COFFEE,
            CLOSE,
        ];
        for path in icons
            .map(|icon| icon.path)
            .into_iter()
            .chain(LETTERS.map(|letter| letter.1))
        {
            assert!(parse_path(path).is_some_and(|segments| segments.len() > 1), "{path}");
        }
    }
}
