// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Long blocks of a scrolled area, drawn only near the part that shows.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    ScrollHandle, Styled, Window, div, point, px,
};

/// Where a block stood the last time the area was drawn, from the start of what scrolls.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    top: Pixels,
    height: Pixels,
}

impl Spot {
    /// Within a screen of the part that shows, which starts at `scrolled`.
    fn is_near(self, scrolled: Pixels, screen: Pixels) -> bool {
        self.top < scrolled + screen * 2.0 && self.top + self.height > scrolled - screen
    }

    /// How far what shows moves when the block, all of it above, takes another height.
    fn shift(self, height: Pixels, scrolled: Pixels) -> Pixels {
        if self.top + self.height <= scrolled {
            height - self.height
        } else {
            px(0.0)
        }
    }
}

/// What is known of one block from one frame to the next.
#[derive(Clone, Default)]
pub struct Place(Rc<Cell<Option<Spot>>>);

impl Place {
    /// Whether the block is worth drawing; none until the area was drawn once.
    pub fn is_near(&self, scroll: &ScrollHandle) -> Option<bool> {
        let screen = scroll.bounds().size.height;
        let spot = self.0.get().filter(|_| screen > px(0.0))?;
        Some(spot.is_near(-scroll.offset().y, screen))
    }

    /// Where the block starts, from the start of what scrolls; none until it was drawn or held once.
    pub fn top(&self) -> Option<Pixels> {
        self.0.get().map(|spot| spot.top)
    }

    /// Draws the block, or keeps its room: the height it had, else `estimate`.
    pub fn hold(&self, scroll: &ScrollHandle, content: Option<AnyElement>, estimate: Pixels) -> Held {
        let is_drawn = content.is_some();
        let room = || {
            let height = self.0.get().map_or(estimate, |spot| spot.height);
            div().h(height).into_any_element()
        };
        Held {
            place: self.clone(),
            scroll: scroll.clone(),
            is_drawn,
            content: content.unwrap_or_else(room),
        }
    }
}

pub struct Held {
    place: Place,
    scroll: ScrollHandle,
    is_drawn: bool,
    content: AnyElement,
}

impl Element for Held {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.content.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.prepaint(window, cx);
        let screen = self.scroll.bounds();
        let scrolled = -self.scroll.offset().y;
        let spot = Spot {
            top: bounds.top() - screen.top() + scrolled,
            height: bounds.size.height,
        };
        let known = self.place.0.replace(Some(spot));
        let shift = known.map_or(px(0.0), |known| known.shift(spot.height, scrolled));
        let is_missing = !self.is_drawn && spot.is_near(scrolled, screen.size.height);
        if shift == px(0.0) && !is_missing {
            return;
        }
        let scroll = self.scroll.clone();
        window.on_next_frame(move |window, _| {
            // What the master reads stays under his eyes when what is above it is drawn at last.
            scroll.set_offset(scroll.offset() - point(px(0.0), shift));
            window.refresh();
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(top: f32, height: f32) -> Spot {
        Spot {
            top: px(top),
            height: px(height),
        }
    }

    #[test]
    fn draws_what_is_within_a_screen_of_the_part_that_shows() {
        let is_near = |top: f32, height: f32| spot(top, height).is_near(px(5000.0), px(1000.0));
        assert!(is_near(0.0, 9000.0), "the one being read");
        assert!(is_near(6900.0, 50.0) && is_near(3900.0, 200.0));
        assert!(!is_near(7100.0, 50.0) && !is_near(0.0, 3900.0));
    }

    #[test]
    fn only_what_is_above_moves_what_shows() {
        assert_eq!(spot(0.0, 400.0).shift(px(460.0), px(1000.0)), px(60.0));
        assert_eq!(spot(900.0, 400.0).shift(px(460.0), px(1000.0)), px(0.0));
    }
}
