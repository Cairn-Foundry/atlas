// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where everything of the board stands: the order of its rows, the frames of the features and the view on them.

use std::collections::HashSet;
use std::sync::Arc;

use crate::model::{AgentStatus, AgentView, BrickSummary, FeatureView};
use crate::workflow::{RowItem, current_step, group_loops};

pub const COLUMN_WIDTH: f32 = 208.0;
pub const COLUMN_GAP: f32 = 24.0;
/// Row header (24) + gap (8) + card (104).
pub const ROW_HEIGHT: f32 = 136.0;
/// Space between a loop's frame and its cells, and between the cells and its band.
pub const LOOP_PADDING: f32 = 8.0;
pub const LOOP_BAND_HEIGHT: f32 = 36.0;
pub const LOOP_BORDER: f32 = 1.0;
/// Space between two cells inside a loop's box.
pub const LOOP_CELL_GAP: f32 = 10.0;
/// What a loop's border and padding put above its cells: the plain cells of its row are pushed down by as much.
pub const LOOP_TOP_OFFSET: f32 = LOOP_BORDER + LOOP_PADDING;
/// What a loop adds to the height of its row: above and under the cells, its borders included.
pub const LOOP_EXTRA_HEIGHT: f32 = LOOP_TOP_OFFSET + LOOP_PADDING + LOOP_BAND_HEIGHT + LOOP_BORDER;
const ROW_GAP: f32 = 32.0;
/// Space between a feature's frame and its rows.
pub const FRAME_PADDING: f32 = 20.0;
pub const FRAME_HEADER_HEIGHT: f32 = 52.0;
/// A frame stays wide enough for its header even around a row of one step.
const FRAME_MIN_CONTENT_WIDTH: f32 = 2.0 * COLUMN_WIDTH + COLUMN_GAP;
/// Space between two features, and between the last one and the agents of no feature.
const GROUP_GAP: f32 = 40.0;
const MIN_ZOOM: f32 = 0.4;
const MAX_ZOOM: f32 = 1.0;
/// Space kept between the board and the edges of the canvas when the view is framed.
const VIEW_MARGIN: f32 = 48.0;

/// Rows drawn together: the agents of one feature, or the agents of none.
#[derive(Debug)]
pub struct BoardGroup {
    pub feature: Option<FeatureView>,
    pub agents: Vec<Arc<AgentView>>,
}

/// Features first, in the order of their oldest agent, each with its agents oldest first; the
/// agents of no feature come after them, so a large piece of work never splits the loose ones.
pub fn group_rows(agents: &[Arc<AgentView>]) -> Vec<BoardGroup> {
    let mut ordered: Vec<_> = agents.iter().map(Arc::clone).collect();
    ordered.sort_by(|one, other| one.created_at.cmp(&other.created_at));
    let mut groups: Vec<BoardGroup> = Vec::new();
    let mut loose = Vec::new();
    for agent in ordered {
        let Some(feature) = agent.feature.clone() else {
            loose.push(agent);
            continue;
        };
        let known = groups
            .iter_mut()
            .find(|group| group.feature.as_ref().is_some_and(|other| other.id == feature.id));
        match known {
            Some(group) => group.agents.push(agent),
            None => groups.push(BoardGroup {
                feature: Some(feature),
                agents: vec![agent],
            }),
        }
    }
    if !loose.is_empty() {
        groups.push(BoardGroup {
            feature: None,
            agents: loose,
        });
    }
    groups
}

pub fn count_with(agents: &[Arc<AgentView>], status: AgentStatus) -> usize {
    agents.iter().filter(|agent| agent.status == status).count()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug)]
pub struct Frame {
    /// Index of its group.
    pub group: usize,
    pub rect: Rect,
    pub is_collapsed: bool,
}

#[derive(Debug)]
pub struct Row {
    pub agent: Arc<AgentView>,
    pub rect: Rect,
}

#[derive(Debug)]
pub struct BoardLayout {
    pub frames: Vec<Frame>,
    /// Rows of a collapsed feature are left out: only its frame's header is drawn.
    pub rows: Vec<Row>,
    pub bounds: Rect,
}

/// The box of a loop: its columns and the gaps between them, inside its padding and borders.
pub fn loop_width(column_count: usize) -> f32 {
    let columns = column_count as f32;
    columns * COLUMN_WIDTH + (columns - 1.0).max(0.0) * LOOP_CELL_GAP + 2.0 * (LOOP_PADDING + LOOP_BORDER)
}

/// Width and height of an agent's row: one column per ordinary step, the box of each loop, and one
/// column for the agent card at the end when no step is current.
fn row_size(agent: &AgentView, bricks: &[BrickSummary]) -> (f32, f32) {
    let items = group_loops(&agent.steps, bricks);
    let has_loop = items.iter().any(|item| matches!(item, RowItem::Loop(_)));
    let mut widths: Vec<f32> = items
        .iter()
        .map(|item| match item {
            RowItem::Loop(found) => loop_width(found.column_count()),
            RowItem::Step(_) => COLUMN_WIDTH,
        })
        .collect();
    if current_step(agent).is_none() {
        widths.push(COLUMN_WIDTH);
    }
    let gaps = widths.len().saturating_sub(1) as f32 * COLUMN_GAP;
    let height = ROW_HEIGHT + if has_loop { LOOP_EXTRA_HEIGHT } else { 0.0 };
    (widths.iter().sum::<f32>() + gaps, height)
}

/// The groups stacked top to bottom in the given order. Every row starts at x 0 so the steps line
/// up across the board; a feature's frame reaches out left of its rows by its padding.
pub fn layout_board(groups: &[BoardGroup], collapsed: &HashSet<String>, bricks: &[BrickSummary]) -> BoardLayout {
    let mut frames = Vec::new();
    let mut rows = Vec::new();
    let mut stack = |agents: &[Arc<AgentView>], top: f32| {
        let mut y = top;
        let mut widest: f32 = 0.0;
        for agent in agents {
            let (width, height) = row_size(agent, bricks);
            rows.push(Row {
                agent: Arc::clone(agent),
                rect: Rect {
                    x: 0.0,
                    y,
                    width,
                    height,
                },
            });
            y += height + ROW_GAP;
            widest = widest.max(width);
        }
        (widest, y - top - ROW_GAP)
    };
    let mut top = 0.0;
    let mut right: f32 = 0.0;
    for (index, group) in groups.iter().enumerate() {
        let Some(feature) = &group.feature else {
            let (width, height) = stack(&group.agents, top);
            top += height + GROUP_GAP;
            right = right.max(width);
            continue;
        };
        let is_collapsed = collapsed.contains(&feature.id);
        let (widest, height) = if is_collapsed {
            // Its rows are not drawn, but the frame keeps the width they take once unfolded.
            let widths = group.agents.iter().map(|agent| row_size(agent, bricks).0);
            (widths.fold(0.0, f32::max), FRAME_HEADER_HEIGHT)
        } else {
            let (width, height) = stack(&group.agents, top + FRAME_HEADER_HEIGHT);
            (width, FRAME_HEADER_HEIGHT + height + FRAME_PADDING)
        };
        let width = widest.max(FRAME_MIN_CONTENT_WIDTH) + 2.0 * FRAME_PADDING;
        frames.push(Frame {
            group: index,
            rect: Rect {
                x: -FRAME_PADDING,
                y: top,
                width,
                height,
            },
            is_collapsed,
        });
        top += height + GROUP_GAP;
        right = right.max(width - FRAME_PADDING);
    }
    let left = if frames.is_empty() { 0.0 } else { -FRAME_PADDING };
    BoardLayout {
        frames,
        rows,
        bounds: Rect {
            x: left,
            y: 0.0,
            width: right - left,
            height: (top - GROUP_GAP).max(0.0),
        },
    }
}

/// Where the board is looked at from: the place of its origin on the canvas, and the zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Viewport {
    /// First view of the board: zoom 1, anchored top-left so the first steps are always in sight.
    pub fn initial(left: f32) -> Self {
        Self {
            x: (VIEW_MARGIN - left).round(),
            y: VIEW_MARGIN * 0.75,
            zoom: 1.0,
        }
    }

    /// The whole board, centred with a margin on each side and anchored to the top, never zoomed in past 1.
    pub fn fitting(bounds: Rect, width: f32, height: f32) -> Self {
        let fit_width = (width - 2.0 * VIEW_MARGIN) / bounds.width.max(1.0);
        let fit_height = (height - 2.0 * VIEW_MARGIN) / bounds.height.max(1.0);
        let zoom = fit_width.min(fit_height).clamp(MIN_ZOOM, MAX_ZOOM);
        Self {
            x: ((width - bounds.width * zoom) / 2.0 - bounds.x * zoom).round(),
            y: (VIEW_MARGIN * 0.75 - bounds.y * zoom).round(),
            zoom,
        }
    }

    /// Zooms by `factor` and keeps the point of the board under (`x`, `y`) where it is.
    pub fn zoomed_at(self, factor: f32, x: f32, y: f32) -> Self {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = zoom / self.zoom;
        Self {
            x: x - (x - self.x) * ratio,
            y: y - (y - self.y) * ratio,
            zoom,
        }
    }

    pub fn panned(self, x: f32, y: f32) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            ..self
        }
    }

    /// The view at `share` of the way to `other`: the point both keep in place stays there in between.
    pub fn toward(self, other: Self, share: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * share;
        Self {
            x: between(self.x, other.x),
            y: between(self.y, other.y),
            zoom: between(self.zoom, other.zoom),
        }
    }

    /// Whether any of `rect`, in board coordinates, shows on a canvas of this size.
    pub fn shows(self, rect: Rect, width: f32, height: f32) -> bool {
        let left = self.x + rect.x * self.zoom;
        let top = self.y + rect.y * self.zoom;
        left < width && top < height && left + rect.width * self.zoom > 0.0 && top + rect.height * self.zoom > 0.0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::factory::tests::agent;
    use crate::workflow::tests::{brick, step};

    fn aged(id: &str, day: u32, feature: Option<&str>) -> Arc<AgentView> {
        Arc::new(agent(
            id,
            json!({
                "createdAt": format!("2026-01-{day:02}T00:00:00Z"),
                "feature": feature.map(|id| json!({ "id": id, "title": id, "epicRef": null })),
            }),
        ))
    }

    #[test]
    fn features_come_first_by_their_oldest_agent_then_the_loose_ones() {
        let groups = group_rows(&[
            aged("d", 4, Some("second")),
            aged("a", 1, None),
            aged("c", 3, Some("first")),
            aged("b", 2, Some("second")),
        ]);
        let names: Vec<_> = groups
            .iter()
            .map(|group| {
                let ids: Vec<_> = group.agents.iter().map(|agent| agent.id.as_str()).collect();
                (group.feature.as_ref().map(|feature| feature.id.as_str()), ids)
            })
            .collect();
        assert_eq!(
            names,
            [
                (Some("second"), vec!["b", "d"]),
                (Some("first"), vec!["c"]),
                (None, vec!["a"])
            ]
        );
    }

    #[test]
    fn a_collapsed_feature_keeps_its_width_and_hides_its_rows() {
        let groups = group_rows(&[aged("a", 1, Some("f")), aged("b", 2, None)]);
        let open = layout_board(&groups, &HashSet::new(), &[]);
        let folded = layout_board(&groups, &HashSet::from(["f".to_owned()]), &[]);
        assert_eq!((open.rows.len(), folded.rows.len()), (2, 1));
        assert_eq!(open.frames[0].rect.width, folded.frames[0].rect.width);
        assert_eq!(folded.frames[0].rect.height, FRAME_HEADER_HEIGHT);
        assert_eq!(folded.rows[0].rect.y, FRAME_HEADER_HEIGHT + GROUP_GAP);
        assert_eq!(open.bounds.x, -FRAME_PADDING);
    }

    #[test]
    fn a_loop_makes_its_row_taller_and_takes_the_columns_of_one_turn() {
        let mut looping = agent("a", json!({}));
        looping.steps = vec![
            step("1", "code", "done", 1),
            step("2", "review", "done", 1),
            step("3", "fix", "current", 1),
            step("4", "review", "upcoming", 2),
        ];
        let (width, height) = row_size(&looping, &[brick("review", &["fix"], false)]);
        assert_eq!(width, COLUMN_WIDTH + COLUMN_GAP + loop_width(2));
        assert_eq!(height, ROW_HEIGHT + LOOP_EXTRA_HEIGHT);
    }

    #[test]
    fn framing_never_zooms_in_nor_under_the_minimum() {
        let bounds = |width, height| Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        assert_eq!(Viewport::fitting(bounds(100.0, 100.0), 1000.0, 800.0).zoom, MAX_ZOOM);
        assert_eq!(Viewport::fitting(bounds(90_000.0, 100.0), 1000.0, 800.0).zoom, MIN_ZOOM);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let before = Viewport {
            x: 10.0,
            y: 20.0,
            zoom: 1.0,
        };
        let after = before.zoomed_at(0.5, 110.0, 220.0);
        let on_board = |view: Viewport| ((110.0 - view.x) / view.zoom, (220.0 - view.y) / view.zoom);
        assert_eq!(on_board(before), on_board(after));
    }
}
