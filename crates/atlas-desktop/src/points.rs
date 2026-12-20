// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clouds of points: a shape that turns, lights up and morphs into the next one, for a status and for the orchestrator.

use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

use gpui_kit::{Bounds, Hsla, IntoElement, Pixels, Point, Styled, Window, canvas, fill, point, px, size};

use crate::model::AgentStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Sphere,
    Rings,
    Cross,
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waves {
    None,
    Random,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub shape: Shape,
    /// Radians per second; only the sphere turns, the other shapes face the viewer.
    pub spin: f32,
    /// Radius of a dot at mid depth.
    pub dot: f32,
    pub waves: Waves,
    pub has_glitch: bool,
}

type Triplet = [f32; 3];

const MORPH_MS: f32 = 1500.0;
/// Share of the morph over which the points leave one after another.
const MORPH_STAGGER: f32 = 0.45;
const CAMERA_DISTANCE: f32 = 3.4;
const TILT: f32 = -0.32;
const WAVE_SPEED: f32 = 0.95;
const WAVE_LIFE_MS: f32 = 1600.0;
const WAVE_WIDTH: f32 = 0.1;
const RANDOM_WAVE_EVERY_MS: f64 = 1100.0;
const CENTER_WAVE_EVERY_MS: f64 = 1500.0;
const GLITCH_EVERY_MS: f64 = 2600.0;
const GLITCH_MS: f64 = 240.0;
const STATUS_POINTS: usize = 44;
const ORCHESTRATOR_POINTS: usize = 40;

/// Small seeded generator (mulberry32): a shape is the same on every build.
fn shuffled(seed: u32) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state = state.wrapping_add(0x6d2b_79f5);
        let mut mixed = (state ^ (state >> 15)).wrapping_mul(1 | state);
        mixed = mixed.wrapping_add((mixed ^ (mixed >> 7)).wrapping_mul(61 | mixed)) ^ mixed;
        f64::from(mixed ^ (mixed >> 14)) / 4_294_967_296.0
    }
}

fn sample(shape: Shape, index: usize, count: usize) -> Triplet {
    let (at, total) = (index as f32, count as f32);
    match shape {
        Shape::Sphere => {
            let y = 1.0 - (2.0 * (at + 0.5)) / total;
            let radius = (1.0 - y * y).sqrt();
            let angle = at * PI * (3.0 - 5.0_f32.sqrt());
            [0.86 * radius * angle.cos(), 0.86 * y, 0.86 * radius * angle.sin()]
        }
        Shape::Rings => {
            let center = (total * 0.12).round().max(1.0);
            let inner = ((total - center) * 0.38).round();
            let (position, ring, radius) = if at < center {
                (at, center, 0.14)
            } else if at - center < inner {
                (at - center, inner, 0.5)
            } else {
                (at - center - inner, total - center - inner, 0.88)
            };
            let angle = position / ring * TAU;
            [radius * angle.cos(), radius * angle.sin(), 0.0]
        }
        Shape::Cross => {
            let half = (total / 2.0).ceil();
            let is_first = at < half;
            let along = if is_first {
                at / (half - 1.0)
            } else {
                (at - half) / (total - half - 1.0)
            };
            let offset = (along * 2.0 - 1.0) * 0.7;
            [offset, if is_first { offset } else { -offset }, 0.0]
        }
        Shape::Check => {
            const START: [f32; 2] = [-0.72, -0.02];
            const CORNER: [f32; 2] = [-0.24, -0.5];
            const END: [f32; 2] = [0.76, 0.52];
            let length = |from: [f32; 2], to: [f32; 2]| (to[0] - from[0]).hypot(to[1] - from[1]);
            let (short, long) = (length(START, CORNER), length(CORNER, END));
            let distance = at / (total - 1.0) * (short + long);
            let (from, to, along) = if distance < short {
                (START, CORNER, distance / short)
            } else {
                (CORNER, END, (distance - short) / long)
            };
            [
                from[0] + (to[0] - from[0]) * along,
                from[1] + (to[1] - from[1]) * along,
                0.0,
            ]
        }
    }
}

/// The points of a shape inside the unit ball, y up. The order is shuffled the same way for every
/// shape, so that morphing from one to another reads as a swarm regrouping.
fn build_shape(shape: Shape, count: usize) -> Vec<Triplet> {
    let mut points: Vec<_> = (0..count).map(|index| sample(shape, index, count)).collect();
    let mut random = shuffled(0x9e37);
    for index in (1..count).rev() {
        points.swap(index, (random() * (index + 1) as f64) as usize);
    }
    points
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

struct Wave {
    from: Triplet,
    started_at: f64,
}

pub struct PointCloud {
    look: Look,
    target: Vec<Triplet>,
    /// Where each point left from when the shape last changed.
    origin: Vec<Triplet>,
    position: Vec<Triplet>,
    seeds: Vec<f32>,
    morph_started_at: Option<f64>,
    last_frame_at: f64,
    last_wave_at: f64,
    angle: f32,
    waves: Vec<Wave>,
}

/// A cloud kept from one frame to the next by the view that draws it.
pub type SharedCloud = Rc<RefCell<PointCloud>>;

impl PointCloud {
    fn new(count: usize, look: Look) -> Self {
        // The cloud first gathers from a scattered ring.
        let origin = (0..count)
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
            .collect::<Vec<_>>();
        Self {
            look,
            target: build_shape(look.shape, count),
            position: origin.clone(),
            origin,
            seeds: (0..count).map(|index| noise(index as f32 * 12.9898 + 4.1)).collect(),
            morph_started_at: None,
            last_frame_at: 0.0,
            last_wave_at: 0.0,
            angle: 0.0,
            waves: Vec::new(),
        }
    }

    pub fn for_status(status: AgentStatus) -> SharedCloud {
        Rc::new(RefCell::new(Self::new(STATUS_POINTS, status_look(status))))
    }

    pub fn for_orchestrator() -> SharedCloud {
        Rc::new(RefCell::new(Self::new(ORCHESTRATOR_POINTS, orchestrator_look(false))))
    }

    /// The cloud morphs into the shape of the new look.
    pub fn set_look(&mut self, look: Look) {
        if look.shape != self.look.shape {
            self.origin.clone_from(&self.position);
            self.target = build_shape(look.shape, self.target.len());
            self.morph_started_at = None;
        }
        self.look = look;
    }

    /// Whether the cloud still changes from one frame to the next.
    pub fn is_moving(&self, now: f64) -> bool {
        self.look.spin != 0.0 && self.look.shape == Shape::Sphere
            || self.look.waves != Waves::None
            || self.look.has_glitch
            || self
                .morph_started_at
                .is_none_or(|started_at| now - started_at <= f64::from(MORPH_MS))
    }

    fn spawn_waves(&mut self, now: f64) {
        self.waves
            .retain(|wave| now - wave.started_at < f64::from(WAVE_LIFE_MS));
        let every = match self.look.waves {
            Waves::None => return,
            Waves::Center => CENTER_WAVE_EVERY_MS,
            Waves::Random => RANDOM_WAVE_EVERY_MS,
        };
        if now - self.last_wave_at < every {
            return;
        }
        self.last_wave_at = now;
        let from = if self.look.waves == Waves::Center {
            [0.0; 3]
        } else {
            let picked = noise((now % 100_000.0) as f32) * self.target.len() as f32;
            self.target[(picked as usize).min(self.target.len() - 1)]
        };
        self.waves.push(Wave { from, started_at: now });
    }

    fn wave_light(&self, now: f64, at: Triplet) -> f32 {
        self.waves.iter().fold(0.0, |light, wave| {
            let age = (now - wave.started_at) as f32;
            let [x, y, z] = [0, 1, 2].map(|axis| at[axis] - wave.from[axis]);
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
        let morph = (now - *self.morph_started_at.get_or_insert(now)) as f32 / MORPH_MS;
        self.angle = (self.angle + self.look.spin * elapsed / 1000.0) % TAU;
        self.spawn_waves(now);

        let side = f32::from(bounds.size.width.min(bounds.size.height));
        let unit = side / 2.0 / 1.1;
        let dot = self.look.dot * side / self.nominal_side();
        let center = bounds.center();
        let (sin, cos) = self.angle.sin_cos();
        let (tilt_sin, tilt_cos) = TILT.sin_cos();
        let is_glitching = self.look.has_glitch && now % GLITCH_EVERY_MS < GLITCH_MS;
        let glitch_tick = ((now / 70.0).floor() % 10_000.0) as f32;
        let mut lit = Vec::new();
        for index in 0..self.target.len() {
            let target = self.target[index];
            let seed = self.seeds[index];
            let mut at = target;
            if self.look.shape == Shape::Sphere {
                let turned_x = target[0] * cos + target[2] * sin;
                let turned_z = target[2] * cos - target[0] * sin;
                at = [
                    turned_x,
                    target[1] * tilt_cos - turned_z * tilt_sin,
                    target[1] * tilt_sin + turned_z * tilt_cos,
                ];
            }
            let mut light = self.wave_light(now, target);
            if morph < 1.0 {
                let local = (morph * (1.0 + MORPH_STAGGER) - seed * MORPH_STAGGER).clamp(0.0, 1.0);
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
            self.position[index] = at;
            if is_glitching {
                let band = ((at[1] + 1.0) * 3.5).floor();
                at[0] += (noise(band * 12.9898 + glitch_tick * 78.233) - 0.5) * 0.6;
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

    /// The side its dots were sized for: they follow the cloud when the board is zoomed.
    fn nominal_side(&self) -> f32 {
        if self.target.len() == STATUS_POINTS { 24.0 } else { 22.0 }
    }
}

pub fn status_look(status: AgentStatus) -> Look {
    let (shape, spin, waves, has_glitch) = match status {
        AgentStatus::Working => (Shape::Sphere, 1.5, Waves::Random, false),
        AgentStatus::Waiting => (Shape::Rings, 0.0, Waves::Center, false),
        AgentStatus::Blocked => (Shape::Cross, 0.0, Waves::None, true),
        AgentStatus::Done => (Shape::Check, 0.0, Waves::None, false),
    };
    Look {
        shape,
        spin,
        dot: 0.9,
        waves,
        has_glitch,
    }
}

pub fn orchestrator_look(is_busy: bool) -> Look {
    Look {
        shape: Shape::Sphere,
        spin: if is_busy { 2.6 } else { 0.35 },
        dot: 0.8,
        waves: if is_busy { Waves::Center } else { Waves::None },
        has_glitch: false,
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
    fn every_shape_stays_inside_the_unit_ball() {
        for shape in [Shape::Sphere, Shape::Rings, Shape::Cross, Shape::Check] {
            for count in [STATUS_POINTS, ORCHESTRATOR_POINTS] {
                let points = build_shape(shape, count);
                let is_inside = |[x, y, z]: &Triplet| x * x + y * y + z * z <= 1.0;
                assert!(points.iter().all(is_inside), "{shape:?}");
            }
        }
    }

    #[test]
    fn a_settled_check_no_longer_moves() {
        let mut cloud = PointCloud::new(STATUS_POINTS, status_look(AgentStatus::Done));
        assert!(cloud.is_moving(0.0));
        cloud.morph_started_at = Some(0.0);
        assert!(!cloud.is_moving(f64::from(MORPH_MS) + 1.0));
        cloud.set_look(status_look(AgentStatus::Working));
        assert!(cloud.is_moving(10_000.0));
    }
}
