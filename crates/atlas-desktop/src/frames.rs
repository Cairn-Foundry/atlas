// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pace of the animations: that of the screen, up to 60 frames a second. The eye sees no more,
//! and a 120 Hz screen would double the work.

use std::collections::HashSet;
use std::mem;

use gpui_kit::{Context, EntityId, Global, Window};

use crate::store::animation_now;

const FRAME_MS: f64 = 1000.0 / 60.0;
/// Without it a 60 Hz screen would skip every other frame.
const SLACK_MS: f64 = 2.0;

/// The views to draw at the next frame. All share one clock: on a 120 Hz screen, two clocks would
/// fall on alternate frames, and the window would be drawn for each.
#[derive(Default)]
struct Waiting {
    views: HashSet<EntityId>,
    drawn_at: f64,
}

impl Global for Waiting {}

/// Draws the view again at the next frame. An occluded window draws none: its animations cost nothing.
pub fn request<V: 'static>(window: &Window, cx: &mut Context<V>) {
    let view = cx.entity_id();
    let views = &mut cx.default_global::<Waiting>().views;
    let is_first = views.is_empty();
    views.insert(view);
    if is_first {
        wait(window);
    }
}

fn wait(window: &Window) {
    window.on_next_frame(|window, cx| {
        let now = animation_now();
        let waiting = cx.default_global::<Waiting>();
        if now - waiting.drawn_at + SLACK_MS < FRAME_MS {
            return wait(window);
        }
        waiting.drawn_at = now;
        for view in mem::take(&mut waiting.views) {
            cx.notify(view);
        }
    });
}
