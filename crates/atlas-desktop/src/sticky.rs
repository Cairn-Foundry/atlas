// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A section whose header stays at the top of the scrolled area as long as some of its body shows.

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels,
    Style, Window, point, px, relative,
};

pub struct StickySection {
    header: AnyElement,
    body: Option<AnyElement>,
}

/// The header passes over the body: it needs an opaque ground, and to keep the pointer from what it covers.
pub fn sticky_section(header: impl IntoElement, body: Option<impl IntoElement>) -> StickySection {
    StickySection {
        header: header.into_any_element(),
        body: body.map(IntoElement::into_any_element),
    }
}

/// How far down its section a header stands, so as not to leave the area that shows nor the section.
fn header_offset(area_top: Pixels, section: Bounds<Pixels>, header_height: Pixels) -> Pixels {
    let room = (section.size.height - header_height).max(px(0.0));
    (area_top - section.top()).clamp(px(0.0), room)
}

impl Element for StickySection {
    type RequestLayoutState = LayoutId;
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
    ) -> (LayoutId, LayoutId) {
        let header = self.header.request_layout(window, cx);
        let body = self.body.as_mut().map(|body| body.request_layout(window, cx));
        let mut style = Style {
            display: gpui_kit::Display::Flex,
            flex_direction: gpui_kit::FlexDirection::Column,
            flex_shrink: 0.0,
            ..Style::default()
        };
        style.size.width = relative(1.0).into();
        let children = std::iter::once(header).chain(body);
        (window.request_layout(style, children, cx), header)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        header: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let header_height = window.layout_bounds(*header).size.height;
        let offset = header_offset(window.content_mask().bounds.top(), bounds, header_height);
        if let Some(body) = &mut self.body {
            body.prepaint(window, cx);
        }
        // After the body: what comes last is what the pointer meets first.
        window.with_element_offset(point(px(0.0), offset), |window| self.header.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(body) = &mut self.body {
            body.paint(window, cx);
        }
        self.header.paint(window, cx);
    }
}

/// What stands beside a longer column, and follows the scroll down to the end of it.
pub struct StickyColumn {
    content: AnyElement,
    /// Kept from the top of the scrolled area.
    margin: Pixels,
}

/// For a row whose items start at its top: this one takes its whole height, to have room to move in.
pub fn sticky_column(content: impl IntoElement, margin: Pixels) -> StickyColumn {
    StickyColumn {
        content: content.into_any_element(),
        margin,
    }
}

impl Element for StickyColumn {
    type RequestLayoutState = LayoutId;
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
    ) -> (LayoutId, LayoutId) {
        let content = self.content.request_layout(window, cx);
        let style = Style {
            display: gpui_kit::Display::Flex,
            flex_direction: gpui_kit::FlexDirection::Column,
            flex_shrink: 0.0,
            align_self: Some(gpui_kit::AlignSelf::Stretch),
            ..Style::default()
        };
        (window.request_layout(style, [content], cx), content)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        content: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = window.layout_bounds(*content).size.height;
        let top = window.content_mask().bounds.top() + self.margin;
        let offset = header_offset(top, bounds, height);
        window.with_element_offset(point(px(0.0), offset), |window| self.content.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::size;

    use super::*;

    #[test]
    fn a_header_stays_in_sight_but_not_out_of_its_section() {
        let offset = |section_top: f32| {
            let section = Bounds::new(point(px(0.0), px(section_top)), size(px(300.0), px(200.0)));
            header_offset(px(100.0), section, px(44.0))
        };
        assert_eq!(offset(120.0), px(0.0));
        assert_eq!(offset(60.0), px(40.0));
        assert_eq!(offset(-90.0), px(156.0));
    }
}
