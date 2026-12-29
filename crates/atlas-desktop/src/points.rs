// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cloud of points that stands for Atlas while it thinks: a sphere that gathers, turns and lights up.

use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

use gpui_kit::{Bounds, Hsla, IntoElement, Pixels, Point, Styled, Window, canvas, fill, point, px, size};

type Triplet = [f32; 3];

const POINTS: usize = 40;
/// The side the radius of a dot is given for.
const NOMINAL_SIDE: f32 = 22.0;
/// Radius of a dot at mid depth.
const DOT: f32 = 0.8;
/// Radians per second.
const SPIN: f32 = 2.6;
const GATHER_MS: f32 = 1500.0;
/// Share of the gathering over which the points leave one after another.
const GATHER_STAGGER: f32 = 0.45;
const CAMERA_DISTANCE: f32 = 3.4;
const TILT: f32 = -0.32;
const WAVE_SPEED: f32 = 0.95;
const WAVE_LIFE_MS: f32 = 1600.0;
const WAVE_WIDTH: f32 = 0.1;
const WAVE_EVERY_MS: f64 = 1500.0;

/// The points of the sphere inside the unit ball, y up.
fn sphere() -> Vec<Triplet> {
    (0..POINTS)
        .map(|index| {
            let at = index as f32;
            let y = 1.0 - (2.0 * (at + 0.5)) / POINTS as f32;
            let radius = (1.0 - y * y).sqrt();
            let angle = at * PI * (3.0 - 5.0_f32.sqrt());
            [0.86 * radius * angle.cos(), 0.86 * y, 0.86 * radius * angle.sin()]
        })
        .collect()
}

fn noise(seed: f32) -> f32 {
    let value = f64::from(seed).sin() * 43758.5453;
    (value - value.floor()) as f32
}

fn ease_in_out(progress: f32) -> f32 {
    if progress < 0.5 {
        4.0 * progress.powi(3)
    } else {
        1.0 - (-2.0 * progress + 2.0).powi(3) / 2.0
    }
}

pub fn paint_dot(center: Point<Pixels>, radius: f32, color: Hsla, window: &mut Window) {
    let bounds = Bounds::new(
        point(center.x - px(radius), center.y - px(radius)),
        size(px(radius * 2.0), px(radius * 2.0)),
    );
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
}

pub struct PointCloud {
    target: Vec<Triplet>,
    /// The scattered ring the points gather from.
    origin: Vec<Triplet>,
    seeds: Vec<f32>,
    started_at: Option<f64>,
    last_frame_at: f64,
    last_wave_at: f64,
    angle: f32,
    /// When each wave left the centre.
    waves: Vec<f64>,
}

/// A cloud kept from one frame to the next by the view that draws it.
pub type SharedCloud = Rc<RefCell<PointCloud>>;

impl PointCloud {
    pub fn shared() -> SharedCloud {
        let origin = (0..POINTS)
            .map(|index| {
                let index = index as f32;
                let angle = noise(index * 7.31) * TAU;
                let radius = 0.9 + noise(index * 3.77) * 0.6;
                [
                    radius * angle.cos(),
                    radius * angle.sin() * 0.8,
                    (noise(index * 5.13) - 0.5) * 0.8,
                ]
            })
            .collect();
        Rc::new(RefCell::new(Self {
            target: sphere(),
            origin,
            seeds: (0..POINTS).map(|index| noise(index as f32 * 12.9898 + 4.1)).collect(),
            started_at: None,
            last_frame_at: 0.0,
            last_wave_at: 0.0,
            angle: 0.0,
            waves: Vec::new(),
        }))
    }

    fn spawn_wave(&mut self, now: f64) {
        self.waves
            .retain(|started_at| now - started_at < f64::from(WAVE_LIFE_MS));
        if now - self.last_wave_at >= WAVE_EVERY_MS {
            self.last_wave_at = now;
            self.waves.push(now);
        }
    }

    fn wave_light(&self, now: f64, [x, y, z]: Triplet) -> f32 {
        self.waves.iter().fold(0.0, |light, started_at| {
            let age = (now - started_at) as f32;
            let gap = ((x * x + y * y + z * z).sqrt() - age / 1000.0 * WAVE_SPEED) / WAVE_WIDTH;
            light.max((-gap * gap).exp() * (1.0 - age / WAVE_LIFE_MS))
        })
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, now: f64, base: Hsla, accent: Hsla, window: &mut Window) {
        let elapsed = if self.last_frame_at == 0.0 {
            0.0
        } else {
            (now - self.last_frame_at).clamp(0.0, 64.0) as f32
        };
        self.last_frame_at = now;
        let gathered = (now - *self.started_at.get_or_insert(now)) as f32 / GATHER_MS;
        self.angle = (self.angle + SPIN * elapsed / 1000.0) % TAU;
        self.spawn_wave(now);

        let side = f32::from(bounds.size.width.min(bounds.size.height));
        let unit = side / 2.0 / 1.1;
        let dot = DOT * side / NOMINAL_SIDE;
        let center = bounds.center();
        let (sin, cos) = self.angle.sin_cos();
        let (tilt_sin, tilt_cos) = TILT.sin_cos();
        let mut lit = Vec::new();
        for (index, target) in self.target.iter().enumerate() {
            let seed = self.seeds[index];
            let turned_x = target[0] * cos + target[2] * sin;
            let turned_z = target[2] * cos - target[0] * sin;
            let mut at = [
                turned_x,
                target[1] * tilt_cos - turned_z * tilt_sin,
                target[1] * tilt_sin + turned_z * tilt_cos,
            ];
            let mut light = self.wave_light(now, *target);
            if gathered < 1.0 {
                let local = (gathered * (1.0 + GATHER_STAGGER) - seed * GATHER_STAGGER).clamp(0.0, 1.0);
                let eased = ease_in_out(local);
                let arc = (PI * eased).sin();
                let burst = 1.0 + 0.22 * arc;
                let origin = self.origin[index];
                at = [0, 1, 2].map(|axis| (origin[axis] + (at[axis] - origin[axis]) * eased) * burst);
                light = light.max(arc * 0.75);
            } else {
                let breath = 1.0 + 0.018 * ((now * 0.0016 % f64::from(TAU)) as f32 + seed * 40.0).sin();
                at = at.map(|value| value * breath);
            }
            let scale = CAMERA_DISTANCE / (CAMERA_DISTANCE - at[2]) * unit;
            let depth = ((at[2] + 1.0) / 2.0).clamp(0.0, 1.0);
            let alpha = (0.3 + 0.95 * depth).min(1.0);
            let place = point(center.x + px(at[0] * scale), center.y - px(at[1] * scale));
            let radius = dot * (0.55 + 0.6 * alpha);
            paint_dot(place, radius, base.opacity(alpha * (1.0 - 0.7 * light)), window);
            if light >= 0.04 {
                lit.push((place, radius * (1.0 + 0.9 * light), light, alpha));
            }
        }
        for (place, radius, light, alpha) in lit {
            paint_dot(place, radius * 2.8, accent.opacity(light * 0.07), window);
            paint_dot(place, radius, accent.opacity((light * (0.4 + alpha)).min(1.0)), window);
        }
    }
}

/// Draws the cloud at the instant `now`, in milliseconds.
pub fn point_cloud(cloud: &SharedCloud, side: f32, now: f64, base: Hsla, accent: Hsla) -> impl IntoElement {
    let cloud = Rc::clone(cloud);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| cloud.borrow_mut().paint(bounds, now, base, accent, window),
    )
    .flex_none()
    .size(px(side))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sphere_stays_inside_the_unit_ball() {
        assert!(sphere().iter().all(|[x, y, z]| x * x + y * y + z * z <= 1.0));
    }
}
