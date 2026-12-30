// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Markdown of the agents and the orchestrator, with the agents and projects it mentions brought out.

use std::collections::HashMap;
use std::sync::Arc;

use adret::metrics::radius;
use atlas_i18n::tr;
use gpui_kit::component::input::{Copy, SelectAll};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView, TextViewState, TextViewStyle,
    markdown_ast,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Div, Entity, Global, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px, rems,
};

use crate::mentions::{MentionTarget, find_mentions};
use crate::model::{AgentView, ProjectSummary};
use crate::store::Store;
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::tip;

const AGENT_SCHEME: &str = "atlas-agent:";
/// Only marks the name of a project, which has no page to open.
const PROJECT_LINK: &str = "atlas-project:";
const CHANNEL_SCHEME: &str = "atlas-channel:";
/// Longer, in bytes, a text is read by the toolkit away from the interface: it has no height until then.
const READ_AT_ONCE: usize = 4 * 1024;
/// What the name of a channel may be quoted with.
const QUOTES: [(char, char); 3] = [('\u{ab}', '\u{bb}'), ('\u{201c}', '\u{201d}'), ('"', '"')];
const WEB_SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// Whether a link leaves Atlas for the browser or the mail; every other one stays plain text.
pub fn is_external_link(url: &str) -> bool {
    WEB_SCHEMES.iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

/// Writes the mentions of `line` as links, its code spans and links left as they are.
fn mark_line(line: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary], marked: &mut String) {
    let mut written = 0;
    for mention in find_mentions(line, agents, projects) {
        let before = &line[..mention.range.start];
        let is_in_code = before.matches('`').count() % 2 == 1;
        let is_in_link = before.rfind('[').is_some_and(|open| !before[open..].contains(')'));
        if is_in_code || is_in_link {
            continue;
        }
        marked.push_str(&line[written..mention.range.start]);
        let shown = &line[mention.range.clone()];
        match &mention.target {
            MentionTarget::Agent(agent) => marked.push_str(&format!("[{shown}]({AGENT_SCHEME}{})", agent.id)),
            MentionTarget::Project(_) => marked.push_str(&format!("[{shown}]({PROJECT_LINK})")),
        }
        written = mention.range.end;
    }
    marked.push_str(&line[written..]);
}

fn mark_mentions(text: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> String {
    if !text.contains('@') {
        return text.to_owned();
    }
    let mut marked = String::with_capacity(text.len());
    let mut fence = None;
    for line in text.split_inclusive('\n') {
        let start = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|mark| start.starts_with(mark));
        match (fence, mark) {
            (None, Some(mark)) => fence = Some(mark),
            (Some(open), Some(mark)) if open == mark => fence = None,
            (None, None) => {
                mark_line(line, agents, projects, &mut marked);
                continue;
            }
            _ => {}
        }
        marked.push_str(line);
    }
    marked
}

/// Makes a link of the first place where `text` names the channel, the quotes around it left out;
/// none when it does not, or only in code.
pub fn link_channel(text: &str, title: &str, channel_id: &str) -> Option<String> {
    let is_in_code = |at: usize| text[..at].matches('`').count() % 2 == 1;
    let (at, _) = text.match_indices(title).find(|(at, _)| !is_in_code(*at))?;
    let (mut before, mut after) = (&text[..at], &text[at + title.len()..]);
    for (open, close) in QUOTES {
        let is_space = |character: char| character == ' ' || character == '\u{a0}' || character == '\u{202f}';
        let quoted = before
            .trim_end_matches(is_space)
            .strip_suffix(open)
            .zip(after.trim_start_matches(is_space).strip_prefix(close));
        if let Some(outside) = quoted {
            (before, after) = outside;
            break;
        }
    }
    let mut linked = format!("{before}[");
    escape(title, &mut linked);
    Some(format!("{linked}]({CHANNEL_SCHEME}{channel_id}){after}"))
}

fn style(palette: &Palette) -> TextViewStyle {
    let mut code_block = gpui_kit::StyleRefinement::default();
    code_block.text.font_size = Some(px(12.0).into());
    TextViewStyle {
        is_dark: palette.is_dark,
        ..TextViewStyle::default()
    }
    .paragraph_gap(rems(0.5))
    // Every heading of a message weighs the same: a message is no document.
    .heading_font_size(|_, base| base)
    .code_block(code_block)
}

/// What a chip leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ChipTarget {
    Agent(String),
    Channel(String),
    Project,
}

fn chip_target(url: &str) -> Option<ChipTarget> {
    if url == PROJECT_LINK {
        return Some(ChipTarget::Project);
    }
    let named = |scheme: &str| url.strip_prefix(scheme).map(str::to_owned);
    named(AGENT_SCHEME)
        .map(ChipTarget::Agent)
        .or_else(|| named(CHANNEL_SCHEME).map(ChipTarget::Channel))
}

/// Draws the mentions of a text: that of an agent opens its session, that of a channel its thread.
/// The name of a channel is one of the words of the sentence, and stays so: a link, no chip.
struct MentionChips {
    store: Entity<Store>,
}

impl MarkdownPlugin for MentionChips {
    fn name(&self) -> &str {
        "mention"
    }

    fn parse(&self, node: &markdown_ast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let markdown_ast::Node::Link(link) = node else {
            return None;
        };
        let target = chip_target(&link.url)?;
        let shown = node.to_string();
        Some(
            MarkdownNode::new(self.name().to_owned(), target)
                .text(shown.clone())
                .markdown(shown),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let shown = node.as_text().to_owned();
        let name = shown.trim_start_matches('@');
        let chip = div()
            .id("mention")
            .rounded(radius::CONTROL)
            .border_1()
            .border_color(palette.border)
            .bg(palette.background.opacity(0.7))
            .px_1()
            .line_height(px(17.0))
            .text_color(palette.foreground);
        let code = |chip: Stateful<Div>| chip.font_family(MONO_FONT).text_size(px(12.5));
        let (store, hover) = (self.store.clone(), palette.background);
        match node.data::<ChipTarget>().cloned() {
            Some(ChipTarget::Channel(channel_id)) => div()
                .id("channel")
                .text_color(palette.accent_text)
                .cursor_pointer()
                .hover(|style| style.underline())
                .tooltip(tip(tr!("Ouvrir le channel", "Open the channel")))
                .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_channel(&channel_id, cx)))
                .child(shown),
            Some(ChipTarget::Agent(agent_id)) => code(chip)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(tip(tr!("Ouvrir la session de {name}", "Open the session of {name}")))
                .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_agent(&agent_id, cx)))
                .child(shown),
            _ => code(chip)
                .tooltip(tip(tr!("Projet {name}", "Project {name}")))
                .child(shown),
        }
    }
}

/// The address of the web link written at `offset` of a Markdown source, `[text](address)` or bare.
fn link_at(source: &str, offset: usize) -> Option<&str> {
    let (before, after) = source.split_at_checked(offset)?;
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let end = after.find('\n').map_or(source.len(), |at| offset + at);
    let (line, at) = (&source[start..end], offset - start);
    let mut read = 0;
    while let Some(middle) = line[read..].find("](").map(|found| read + found) {
        let close = line[middle..].find(')').map_or(line.len(), |found| middle + found);
        let open = line[read..middle].rfind('[').map_or(middle, |found| read + found);
        if (open..=close).contains(&at) {
            let address = line[middle + 2..close].split_whitespace().next()?;
            return Some(address.trim_matches(['<', '>'])).filter(|address| is_external_link(address));
        }
        read = close;
    }
    let is_around = |character: char| character.is_whitespace() || "<>()[]\"`".contains(character);
    let word_end = line[at..].find(is_around).map_or(line.len(), |found| at + found);
    let word = line[..word_end].rsplit(is_around).next()?;
    let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
    is_external_link(word).then_some(word)
}

/// The long texts that were read, by id, as long as something holds them.
#[derive(Default)]
struct LongTexts(HashMap<SharedString, WeakEntity<TextViewState>>);

impl Global for LongTexts {}

/// The text drawn under `id`: the one already read when it is long and still held.
fn held_text(id: &SharedString, source: &str, cx: &mut App) -> Entity<TextViewState> {
    let known = cx
        .try_global::<LongTexts>()
        .and_then(|texts| texts.0.get(id)?.upgrade());
    if let Some(known) = known {
        return known;
    }
    let text = cx.new(|cx| TextViewState::markdown(source, cx).hit_testable(true));
    if source.len() > READ_AT_ONCE {
        let texts = &mut cx.default_global::<LongTexts>().0;
        texts.retain(|_, text| text.upgrade().is_some());
        texts.insert(id.clone(), text.downgrade());
    }
    text
}

/// The long texts whose id is wanted. Held, they do not have to be read again once out of sight,
/// which would give them another height for a moment each time they come back.
pub fn long_texts(is_wanted: impl Fn(&str) -> bool, cx: &App) -> Vec<Entity<TextViewState>> {
    let texts = cx.try_global::<LongTexts>().into_iter().flat_map(|texts| &texts.0);
    texts
        .filter(|(id, _)| is_wanted(id))
        .filter_map(|(_, text)| text.upgrade())
        .collect()
}

#[derive(IntoElement)]
struct Message {
    id: SharedString,
    source: SharedString,
    store: Entity<Store>,
}

impl RenderOnce for Message {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let source = self.source;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| {
            let text = held_text(&self.id, &source, cx);
            cx.observe(&text, |_, _, cx| cx.notify()).detach();
            text
        });
        let state = state.read(cx).clone();
        state.update(cx, |state, cx| state.set_text(&source, cx));
        let (clicked, picked) = (self.store.clone(), self.store.clone());
        let mentions = MarkdownExtensions::default()
            .plugin(MentionChips { store: self.store })
            // The same at each frame: the text is not read again.
            .parser_revision(1);
        let view = TextView::new(&state)
            .style(style(&Palette::of(cx)))
            .selectable(true)
            .markdown_extensions(mentions)
            .link(|link, _| is_external_link(&link.url).then(|| link.clone()))
            .on_link_click(move |url, click, _, cx| {
                if !click.is_right_click() && is_external_link(url) {
                    clicked.update(cx, |store, cx| store.open_link(url, cx));
                }
            });
        let menu_id = SharedString::from(format!("menu:{}", self.id));
        div()
            .id(menu_id)
            .min_w_0()
            .child(view)
            .context_menu(move |menu, window, cx| {
                let state = state.read(cx);
                let hit = state.source_offset_for_point(window.mouse_position());
                let link = hit.and_then(|hit| link_at(&source, hit.offset()));
                let menu = menu
                    .action_context(state.focus_handle().clone())
                    .menu(tr!("Copier", "Copy"), Box::new(Copy))
                    .menu(tr!("Tout sélectionner", "Select all"), Box::new(SelectAll));
                let Some(link) = link.map(str::to_owned) else {
                    return menu;
                };
                let (copied, store) = (link.clone(), picked.clone());
                menu.separator()
                    .item(
                        PopupMenuItem::new(tr!("Ouvrir le lien", "Open link"))
                            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_link(&link, cx))),
                    )
                    .item(
                        PopupMenuItem::new(tr!("Copier l'adresse du lien", "Copy link address"))
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))),
                    )
            })
    }
}

/// `id` names the text for good: its selection is kept from one frame to the next.
pub fn markdown(
    id: impl Into<SharedString>,
    text: &str,
    mentionable: &[Arc<AgentView>],
    projects: &[ProjectSummary],
    store: &Entity<Store>,
) -> Div {
    div()
        .min_w_0()
        .text_size(text::LABEL)
        .line_height(px(20.0))
        .child(Message {
            id: id.into(),
            source: mark_mentions(text, mentionable, projects).into(),
            store: store.clone(),
        })
}

/// Writes `text` so that Markdown shows it as it is, line breaks and indentation included.
fn escape(text: &str, escaped: &mut String) {
    let mut is_line_start = text.is_empty() || escaped.is_empty() || escaped.ends_with('\n');
    for character in text.chars() {
        match character {
            '\n' => escaped.push_str("\\\n"),
            ' ' if is_line_start => escaped.push('\u{a0}'),
            _ if character.is_ascii_punctuation() => escaped.extend(['\\', character]),
            _ => escaped.push(character),
        }
        is_line_start = character == '\n' || (is_line_start && character == ' ');
    }
}

fn escape_but_mentions(text: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> String {
    let mut escaped = String::with_capacity(text.len() * 2);
    let mut written = 0;
    for mention in find_mentions(text, agents, projects) {
        escape(&text[written..mention.range.start], &mut escaped);
        escaped.push('[');
        escape(&text[mention.range.clone()], &mut escaped);
        match &mention.target {
            MentionTarget::Agent(agent) => escaped.push_str(&format!("]({AGENT_SCHEME}{})", agent.id)),
            MentionTarget::Project(_) => escaped.push_str(&format!("]({PROJECT_LINK})")),
        }
        written = mention.range.end;
    }
    escape(&text[written..], &mut escaped);
    escaped
}

/// What the master typed, shown as typed: only its mentions stand out.
pub fn plain_text(
    id: impl Into<SharedString>,
    text: &str,
    agents: &[Arc<AgentView>],
    projects: &[ProjectSummary],
    store: &Entity<Store>,
) -> Div {
    markdown(id, &escape_but_mentions(text, agents, projects), &[], &[], store)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::factory::tests::agent;

    #[test]
    fn mentions_become_links_but_not_in_code() {
        let agents = [Arc::new(agent("app-1", json!({})))];
        let projects = [ProjectSummary {
            name: "shop".to_owned(),
            path: "/projects/shop".to_owned(),
        }];
        let marked = |text| mark_mentions(text, &agents, &projects);
        assert_eq!(
            marked("see @APP-1 in @shop"),
            "see [@APP-1](atlas-agent:app-1) in [@shop](atlas-project:)"
        );
        assert_eq!(marked("run `@APP-1`"), "run `@APP-1`");
        assert_eq!(marked("```\n@APP-1\n```\n"), "```\n@APP-1\n```\n");
    }

    #[test]
    fn a_channel_named_in_a_text_becomes_a_link_without_its_quotes() {
        let linked = |text| link_channel(text, "Shop: cart", "c1");
        let quoted = "Started in \u{ab}\u{a0}Shop: cart\u{a0}\u{bb}: one agent.";
        let expected = "Started in [Shop\\: cart](atlas-channel:c1): one agent.";
        assert_eq!(linked(quoted).as_deref(), Some(expected));
        assert_eq!(
            linked("Started in Shop: cart: one agent.").as_deref(),
            Some("Started in [Shop\\: cart](atlas-channel:c1): one agent.")
        );
        assert_eq!(linked("Started in `Shop: cart`."), None);
        assert_eq!(linked("Started."), None);
        assert_eq!(
            chip_target("atlas-channel:c1"),
            Some(ChipTarget::Channel("c1".to_owned()))
        );
        assert_eq!(chip_target("https://example.com"), None);
    }

    #[test]
    fn typed_text_keeps_its_signs_and_its_lines() {
        let agents = [Arc::new(agent("app-1", json!({})))];
        let typed = |text| escape_but_mentions(text, &agents, &[]);
        assert_eq!(typed("# a *b*"), "\\# a \\*b\\*");
        assert_eq!(typed("a\n  b"), "a\\\n\u{a0}\u{a0}b");
        assert_eq!(typed("see @APP-1 now"), "see [\\@APP\\-1](atlas-agent:app-1) now");
    }

    #[test]
    fn the_link_under_a_place_of_the_text_is_found() {
        let source = "first\nsee [the page](https://example.com/a \"t\") or https://example.com/b.\n[x](file:///c)";
        let at = |word: &str| link_at(source, source.find(word).expect("the word"));
        assert_eq!(at("page"), Some("https://example.com/a"));
        assert_eq!(at("example.com/b"), Some("https://example.com/b"));
        assert_eq!(at("see"), None);
        assert_eq!(at("x]"), None);
        assert_eq!(link_at(source, source.len() + 1), None);
    }

    #[test]
    fn only_web_and_mail_links_leave_atlas() {
        assert!(is_external_link("HTTPS://example.com"));
        assert!(is_external_link("mailto:jane@example.com"));
        for url in ["file:///etc/hosts", "/settings", "javascript:alert(1)", "vscode://open"] {
            assert!(!is_external_link(url), "{url}");
        }
    }
}
