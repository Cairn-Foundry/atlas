// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The folders and the files a delivery changes, as a tree.

use std::collections::{BTreeMap, HashSet};

use adret::components::tree::{Tree, TreeNode};
use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{
    Context, ElementId, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::DeliveriesView;
use crate::model::{FileChange, FileStatus};
use crate::navigation::search_field;
use crate::sticky::{StickyColumn, sticky_column};
use crate::theme::Palette;

pub(super) const TREE_WIDTH: f32 = 260.0;
/// The height of the header of a file, which it stands beside.
const SEARCH_HEIGHT: f32 = 44.0;
/// Between the search and the tree, then under it once it follows the scroll.
const MARGIN: f32 = 12.0;

#[derive(Debug, Default, PartialEq, Eq)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    /// The name of each file, and its place in the list.
    files: BTreeMap<String, usize>,
}

impl Folder {
    fn of<'a>(paths: impl Iterator<Item = &'a str>) -> Self {
        let mut root = Self::default();
        for (index, path) in paths.enumerate() {
            let mut parts: Vec<_> = path.split('/').collect();
            let name = parts.pop().unwrap_or(path);
            let folder = parts.into_iter().fold(&mut root, |folder, part| {
                folder.folders.entry(part.to_owned()).or_default()
            });
            folder.files.insert(name.to_owned(), index);
        }
        root
    }

    /// Folders that only hold another one are one row: `src/invoices`.
    fn shortened(self) -> Self {
        let folders = self.folders.into_iter().map(|(name, folder)| {
            let mut folder = folder.shortened();
            if folder.files.is_empty()
                && folder.folders.len() == 1
                && let Some((inner, only)) = folder.folders.pop_first()
            {
                return (format!("{name}/{inner}"), only);
            }
            (name, folder)
        });
        Self {
            folders: folders.collect(),
            files: self.files,
        }
    }

    fn nodes(&self, parent: &str, files: &[&FileChange], folded: &HashSet<String>, palette: &Palette) -> Vec<TreeNode> {
        let folders = self.folders.iter().map(|(name, folder)| {
            let path = format!("{parent}{name}/");
            let is_open = !folded.contains(&path);
            TreeNode::new(SharedString::from(path.clone()), name.clone())
                .icon(IconName::Folder)
                .children(is_open, folder.nodes(&path, files, folded, palette))
        });
        let files = self.files.iter().filter_map(|(name, index)| {
            let file = files.get(*index)?;
            let counts = [(file.added, '+'), (file.removed, '-')];
            let note: Vec<_> = counts
                .iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, sign)| format!("{sign}{count}"))
                .collect();
            let color = match file.status {
                FileStatus::Added => palette.success_text,
                FileStatus::Removed => palette.blocked_text,
                FileStatus::Changed => palette.subtle,
            };
            Some(
                TreeNode::new(SharedString::from(file.path.clone()), name.clone())
                    .icon(IconName::File)
                    .content(div().truncate().text_color(color).child(name.clone()))
                    .note(note.join(" ")),
            )
        });
        folders.chain(files).collect()
    }
}

impl DeliveriesView {
    pub(super) fn tree(&self, files: &[&FileChange], palette: &Palette, cx: &Context<Self>) -> StickyColumn {
        let nodes = Folder::of(files.iter().map(|file| file.path.as_str()))
            .shortened()
            .nodes("", files, &self.folded, palette);
        let (picker, toggler) = (cx.entity(), cx.entity());
        let toggle = |this: &mut Self, path: &SharedString| {
            if !this.folded.remove(path.as_ref()) {
                this.folded.insert(path.to_string());
            }
        };
        let tree = Tree::new(
            "changed-files",
            tr!("Fichiers modifiés", "Changed files"),
            nodes,
            self.picked_file
                .clone()
                .map(|path| ElementId::from(SharedString::from(path))),
        )
        .on_select(move |id, window, cx| {
            let ElementId::Name(path) = id else { return };
            picker.update(cx, |this, cx| {
                if path.ends_with('/') {
                    toggle(this, &path);
                    cx.notify();
                } else {
                    this.go_to_file(&path, window, cx);
                }
            });
        })
        .on_toggle(move |id, _, _, cx| {
            let ElementId::Name(path) = id else { return };
            toggler.update(cx, |this, cx| {
                toggle(this, &path);
                cx.notify();
            });
        });
        // Taller than the sheet it would never show its end: it scrolls on its own. Not drawn yet, the
        // sheet has no height.
        let sheet = self.scroll.bounds().size.height;
        let list = div()
            .id("changed-files-scroll")
            .overflow_y_scroll()
            .when(sheet > px(0.0), |list| {
                list.max_h((sheet - px(SEARCH_HEIGHT + 2.0 * MARGIN + 18.0)).max(px(120.0)))
            })
            .child(tree);
        let frame = div()
            .overflow_hidden()
            .p_2()
            .rounded(px(18.0))
            .border_1()
            .border_color(palette.line)
            .child(list);
        let column = div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(TREE_WIDTH))
            .gap(px(MARGIN))
            // The wheel moves the tree, never the sheet under it.
            .occlude()
            .child(
                search_field(&self.file_search, palette)
                    .h(px(SEARCH_HEIGHT))
                    .bg(palette.bubble),
            )
            .child(frame);
        // At the top of the sheet like the header of the file being read, on the same line.
        sticky_column(column, px(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_the_folders_that_only_hold_one_in_a_single_row() {
        let paths = [
            "src/invoices/list.tsx",
            "src/invoices/export.ts",
            "tests/unit/export.test.ts",
            "README.md",
        ];
        let tree = Folder::of(paths.into_iter()).shortened();
        let folders: Vec<_> = tree.folders.keys().map(String::as_str).collect();
        assert_eq!(folders, ["src/invoices", "tests/unit"]);
        assert_eq!(tree.files.get("README.md"), Some(&3));
        assert_eq!(tree.folders["src/invoices"].files.len(), 2);
    }
}
