// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What moves under the text of an agent card: a field of dots and a border, each status in its own way.

use std::f32::consts::{FRAC_PI_2, TAU};

use gpui_kit::{
    BorderStyle, Bounds, ContentMask, Hsla, IntoElement, Pixels, Styled, Window, canvas, fill, linear_color_stop,
    linear_gradient, point, px, quad, size, transparent_black,
};

use crate::model::AgentStatus;
use crate::points::paint_dot;

const DOT_GAP: f32 = 8.0;
const DOT_RADIUS: f32 = 1.0;
pub const CORNER: f32 = 5.0;
const FLASH_MS: f64 = 900.0;
const SWEEP_MS: f64 = 2800.0;
const ORBIT_MS: f64 = 3200.0;
const RIPPLE_MS: f64 = 3200.0;
const GLITCH_MS: f64 = 3600.0;
/// Share of the glitch, shift of the dots, then the band of the card that tears: top and bottom, in shares of its height.
const TEARS: [(f32, f32, f32, f32); 4] = [
    (0.86, -5.0, 0.16, 0.46),
    (0.89, 6.0, 0.58, 0.90),
    (0.92, -3.0, 0.34, 0.70),
    (0.95, 3.0, 0.04, 0.24),
];

fn phase(now: f64, period: f64) -> f32 {
    (now.rem_euclid(period) / period) as f32
}

/// Goes up from 0 at `from` to 1 at `to`.
fn ramp(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

fn ease_out(progress: f32) -> f32 {
    1.0 - (1.0 - progress).powi(2)
}

/// Light of a band that crosses the card left to right, at a place given in shares of the width.
fn sweep_light(x: f32, progress: f32, half_width: f32) -> f32 {
    let center = -half_width + progress * (1.0 + 2.0 * half_width);
    (1.0 - (x - center).abs() / half_width).max(0.0)
}

/// How bright the dot at (`x`, `y`) is, in the units of a card at zoom 1.
fn dot_light(status: AgentStatus, x: f32, y: f32, width: f32, height: f32, now: f64) -> f32 {
    let across = x / width;
    match status {
        AgentStatus::Working => {
            // The band leans: it reaches the bottom of the card after its top.
            let leaning = across + (y - height / 2.0) / width * 0.36;
            let wave = 0.6 * sweep_light(leaning, phase(now, SWEEP_MS), 0.42) * (0.2 + 0.8 * across);
            let corner = (width - x).hypot(y) / (width.hypot(height) * 0.62);
            wave.max(0.22 * (1.0 - corner).max(0.0))
        }
        AgentStatus::Waiting => {
            let distance = (x - 24.0).hypot(y - 24.0);
            [0.0, 0.5].into_iter().fold(0.0, |light, offset| {
                let progress = ease_out((phase(now, RIPPLE_MS) + offset).fract());
                let radius = 280.0 * progress;
                let ring = ramp(distance, radius - 38.0, radius - 6.0) * (1.0 - ramp(distance, radius - 6.0, radius));
                light.max(ring * 0.85 * (1.0 - progress))
            })
        }
        AgentStatus::Blocked => 0.5 * ramp(across, 0.15, 1.0),
        AgentStatus::Done => {
            let corner = (width - x).hypot(height - y) / (width.hypot(height) * 0.58);
            0.32 * (1.0 - corner).max(0.0)
        }
    }
}

/// A place on the outline of a rounded rectangle, `distance` along it from the end of its top-left corner.
fn outline_point(distance: f32, width: f32, height: f32, corner: f32) -> (f32, f32) {
    let arc = corner * FRAC_PI_2;
    let (across, down) = (width - 2.0 * corner, height - 2.0 * corner);
    let mut rest = distance;
    let sides = [(across, 0), (down, 1), (across, 2), (down, 3)];
    for (length, side) in sides {
        if rest < length {
            return match side {
                0 => (corner + rest, 0.0),
                1 => (width, corner + rest),
                2 => (width - corner - rest, height),
                _ => (0.0, height - corner - rest),
            };
        }
        rest -= length;
        if rest < arc {
            let angle = rest / corner + side as f32 * FRAC_PI_2 - FRAC_PI_2;
            let center = match side {
                0 => (width - corner, corner),
                1 => (width - corner, height - corner),
                2 => (corner, height - corner),
                _ => (corner, corner),
            };
            return (center.0 + corner * angle.cos(), center.1 + corner * angle.sin());
        }
        rest -= arc;
    }
    (corner, 0.0)
}

/// A light that runs around the border, its tail behind it.
fn paint_beam(bounds: Bounds<Pixels>, zoom: f32, now: f64, tone: Hsla, window: &mut Window) {
    const STEP: f32 = 1.5;
    let width = f32::from(bounds.size.width) / zoom;
    let height = f32::from(bounds.size.height) / zoom;
    let length = 2.0 * (width + height - 4.0 * CORNER) + TAU * CORNER;
    let turned = phase(now, ORBIT_MS);
    let mut distance = 0.0;
    while distance < length {
        let (x, y) = outline_point(distance, width, height, CORNER);
        let angle = (y - height / 2.0).atan2(x - width / 2.0) / TAU + 0.25;
        let along = (angle - turned).rem_euclid(1.0);
        let light = ramp(along, 0.6, 0.97) * (1.0 - ramp(along, 0.97, 1.0));
        if light > 0.03 {
            let place = point(bounds.origin.x + px(x * zoom), bounds.origin.y + px(y * zoom));
            paint_dot(place, 0.9 * zoom, tone.opacity(light), window);
        }
        distance += STEP;
    }
}

fn paint_halo(bounds: Bounds<Pixels>, zoom: f32, now: f64, tone: Hsla, window: &mut Window) {
    let progress = ease_out((phase(now, RIPPLE_MS) / 0.6).min(1.0));
    let spread = px(5.0 * progress * zoom);
    if progress < 1.0 {
        window.paint_quad(quad(
            bounds.dilate(spread),
            px(CORNER * zoom) + spread,
            transparent_black(),
            spread,
            tone.opacity(0.28 * (1.0 - progress)),
            BorderStyle::Solid,
        ));
    }
}

fn paint_scan(bounds: Bounds<Pixels>, zoom: f32, now: f64, tone: Hsla, window: &mut Window) {
    let progress = phase(now, GLITCH_MS) / 0.55;
    if progress < 1.0 {
        let line = Bounds::new(
            point(bounds.origin.x, bounds.origin.y + px((-14.0 + 140.0 * progress) * zoom)),
            size(bounds.size.width, px(14.0 * zoom)),
        );
        window.paint_quad(fill(
            line,
            linear_gradient(
                180.0,
                linear_color_stop(tone.opacity(0.0), 0.0),
                linear_color_stop(tone.opacity(0.13), 1.0),
            ),
        ));
    }
}

fn paint(
    bounds: Bounds<Pixels>,
    status: AgentStatus,
    tone: Hsla,
    zoom: f32,
    now: f64,
    changed_at: Option<f64>,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width) / zoom;
    let height = f32::from(bounds.size.height) / zoom;
    let flash = changed_at
        .map(|changed_at| (now - changed_at) / FLASH_MS)
        .filter(|progress| (0.0..1.0).contains(progress))
        .map(|progress| ease_out(progress as f32));
    let tear = (status == AgentStatus::Blocked)
        .then(|| phase(now, GLITCH_MS))
        .and_then(|at| {
            TEARS
                .into_iter()
                .rfind(|(starts_at, ..)| at >= *starts_at)
                .filter(|_| at < 0.98)
        });
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mut y = DOT_GAP;
        while y < height {
            let mut x = DOT_GAP;
            while x < width {
                let mut light = dot_light(status, x, y, width, height, now);
                let mut shift = 0.0;
                if let Some((_, by, top, bottom)) = tear {
                    shift = by;
                    if !(top..bottom).contains(&(y / height)) {
                        light = 0.0;
                    }
                }
                if let Some(progress) = flash {
                    light = light.max(sweep_light(x / width, progress, 0.6));
                }
                if light > 0.02 {
                    let place = point(bounds.origin.x + px((x + shift) * zoom), bounds.origin.y + px(y * zoom));
                    paint_dot(place, DOT_RADIUS * zoom, tone.opacity(light), window);
                }
                x += DOT_GAP;
            }
            y += DOT_GAP;
        }
        if status == AgentStatus::Blocked {
            paint_scan(bounds, zoom, now, tone, window);
        }
    });
    match status {
        AgentStatus::Working => paint_beam(bounds, zoom, now, tone, window),
        AgentStatus::Waiting => paint_halo(bounds, zoom, now, tone, window),
        AgentStatus::Blocked | AgentStatus::Done => {}
    }
}

/// Whether the card still changes by itself: a done one only plays the sweep of its last change.
pub fn is_moving(status: AgentStatus, now: f64, changed_at: Option<f64>) -> bool {
    status != AgentStatus::Done || changed_at.is_some_and(|changed_at| now - changed_at < FLASH_MS)
}

/// The moving ground of a card, to lay under its text; `changed_at` is when its status last changed.
pub fn card_effects(status: AgentStatus, tone: Hsla, zoom: f32, now: f64, changed_at: Option<f64>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| paint(bounds, status, tone, zoom, now, changed_at, window),
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_closes_and_stays_on_the_border() {
        let (width, height) = (208.0, 104.0);
        let length = 2.0 * (width + height - 4.0 * CORNER) + TAU * CORNER;
        let mut previous = outline_point(0.0, width, height, CORNER);
        let mut distance = 0.0;
        while distance < length {
            let at = outline_point(distance, width, height, CORNER);
            assert!((-0.01..=width + 0.01).contains(&at.0) && (-0.01..=height + 0.01).contains(&at.1));
            assert!(
                (at.0 - previous.0).hypot(at.1 - previous.1) < 1.1,
                "a jump at {distance}"
            );
            previous = at;
            distance += 1.0;
        }
    }

    #[test]
    fn the_light_of_a_dot_is_a_share() {
        for status in [
            AgentStatus::Working,
            AgentStatus::Waiting,
            AgentStatus::Blocked,
            AgentStatus::Done,
        ] {
            for step in 0..64 {
                let light = dot_light(status, 100.0, 40.0, 208.0, 104.0, f64::from(step) * 97.0);
                assert!((0.0..=1.0).contains(&light), "{status:?}: {light}");
            }
        }
    }
}
