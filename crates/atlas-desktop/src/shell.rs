// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the window holds: the startup screen, then the rail, the list and the sheet that shows a
//! thread, a session or the settings.

use std::collections::HashMap;

use adret::components::window::{Shell as Frame, TitleBar};
use adret::icon::{Icon, IconName};
use adret::metrics::size;
use adret::typography::TextStyles as _;
use atlas_i18n::tr;
use atlas_link::settings::{KEEP_AWAKE, KEEP_AWAKE_NOW, MANUAL, OFF, ON, label};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Render, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

use crate::channel_text;
use crate::conversation::ConversationView;
use crate::deliveries::DeliveriesView;
use crate::factory::ThreadKey;
use crate::icons::{self, icon, logo, mark};
use crate::model::OnboardingStep;
use crate::navigation::{COVERED, ChannelList};
use crate::quota::QuotaMeter;
use crate::resident::close_window;
use crate::session_view::SessionView;
use crate::settings::{SettingsView, Tab};
use crate::store::{Gate, Section, Store};
use crate::tasks::TasksView;
use crate::text_menu::{self, Row, TextMenu};
use crate::theme::{Palette, text};
use crate::ui::{ButtonVariant, KeyboardStop as _, button, count_badge, drag_area, tip, tip_about};
use crate::updater::Updater;
use crate::welcome;

const STARTUP_LOGO_HEIGHT: f32 = 14.0;
/// What the window keeps around the rail, the list and the sheet.
const MARGIN: f32 = 10.0;
/// How much of the height of the title bar its logo takes.
const TITLE_LOGO_SHARE: f32 = 0.36;
const RAIL_WIDTH: f32 = 60.0;
/// What each icon of the rail takes, whatever it holds: they stay evenly apart.
pub const RAIL_SLOT: f32 = 44.0;
const LIST_WIDTH: f32 = 288.0;
/// For the lists whose rows say more than a name.
const WIDE_LIST_WIDTH: f32 = 396.0;
/// Where the rail starts: on macOS the buttons of the window are above it.
const RAIL_TOP: f32 = if cfg!(target_os = "macos") { 38.0 } else { 0.0 };
const RAIL_MARK_HEIGHT: f32 = 24.0;

pub struct Shell {
    store: Entity<Store>,
    updater: Entity<Updater>,
    list: Entity<ChannelList>,
    /// The threads that were opened: what is typed in one is still there on the way back.
    conversations: HashMap<ThreadKey, Entity<ConversationView>>,
    /// The channel in sight, to know when the user leaves it.
    shown_channel: Option<String>,
    session: Option<Entity<SessionView>>,
    settings: Option<Entity<SettingsView>>,
    tasks: Entity<TasksView>,
    deliveries: Entity<DeliveriesView>,
    quota: Entity<QuotaMeter>,
    text_menu: Entity<TextMenu>,
}

impl Shell {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |shell, _, window, cx| {
            shell.follow(window, cx);
            cx.notify();
        })
        .detach();
        let updater = cx.new(Updater::new);
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        let tasks = cx.new(|cx| TasksView::new(store.clone(), cx));
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        let deliveries = cx.new(|cx| DeliveriesView::new(store.clone(), cx));
        cx.observe(&deliveries, |_, _, cx| cx.notify()).detach();
        let mut shell = Self {
            list: cx.new(|cx| ChannelList::new(store.clone(), cx)),
            quota: cx.new(|cx| QuotaMeter::new(store.clone(), cx)),
            text_menu: TextMenu::install(cx),
            tasks,
            deliveries,
            store,
            updater,
            conversations: HashMap::new(),
            shown_channel: None,
            session: None,
            settings: None,
        };
        shell.follow(window, cx);
        shell
    }

    /// Opens the view of what the store shows, and drops those of what is gone.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        // One view per session: opening another agent starts afresh, with a terminal of its own.
        let opened = store.opened_agent().map(|agent| agent.id.clone());
        let key = store.thread.clone();
        let shown_tab = match store.section {
            Section::Settings(tab) => Some(tab),
            _ => None,
        };
        let shown = key.clone().filter(|_| store.section == Section::Channels);
        let left = std::mem::replace(&mut self.shown_channel, shown.clone()).filter(|id| shown.as_ref() != Some(id));
        if let Some(id) = left.filter(|id| store.is_blank_channel(id))
            && let Some(view) = self.conversations.get(&Some(id.clone()))
            && view.read(cx).is_untouched(cx)
        {
            // Its store is telling what changed: the call waits for the end of that.
            let store = self.store.clone();
            cx.defer(move |cx| store.update(cx, |store, cx| store.discard_channel(&id, cx)));
        }
        let store = self.store.read(cx);
        self.conversations
            .retain(|held, _| held.as_ref().is_none_or(|id| store.factory.channel(id).is_some()));
        if opened.as_deref() != self.session.as_ref().map(|session| session.read(cx).agent_id()) {
            let store = self.store.clone();
            self.session = opened.map(|agent_id| cx.new(|cx| SessionView::new(store, agent_id, window, cx)));
        }
        if !self.conversations.contains_key(&key) {
            let store = self.store.clone();
            let view = cx.new(|cx| ConversationView::new(store, key.clone(), window, cx));
            self.conversations.insert(key, view);
        }
        match shown_tab {
            None => self.settings = None,
            Some(tab) if self.settings.is_none() => {
                let (store, updater) = (self.store.clone(), self.updater.clone());
                self.settings = Some(cx.new(|cx| SettingsView::new(store, updater, tab, cx)));
            }
            Some(_) => {}
        }
    }

    /// Opens the general settings, where a new version comes first, whatever tab was shown.
    pub fn open_settings(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.show_section(Section::Settings(Tab::General), cx));
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| settings.show_tab(Tab::General, cx));
        }
    }

    #[cfg(test)]
    pub fn offer_update(&self, version: &str, cx: &mut Context<Self>) {
        self.updater.update(cx, |updater, cx| {
            updater.offer(version);
            cx.notify();
        });
    }

    #[cfg(test)]
    pub fn show_tools(&self, tools: Vec<crate::model::ToolView>, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| settings.show_tools(tools, cx));
        }
    }

    fn gate(&self, reason: Option<&str>, palette: &Palette) -> Div {
        let store = self.store.clone();
        let screen = div()
            .flex()
            .flex_col()
            .items_center()
            .max_w(px(448.0))
            .gap_3()
            .text_center()
            .child(div().py(px(21.0)).child(logo(STARTUP_LOGO_HEIGHT, palette.working)))
            .child(div().text_title().child("Atlas"));
        let screen = match reason {
            None => screen.child(
                div()
                    .text_color(palette.muted_foreground)
                    .child(tr!("Démarrage de l'usine...", "Starting the factory...")),
            ),
            Some(reason) => screen
                .child(div().text_color(palette.destructive).child(reason.to_owned()))
                .child(button(
                    "retry",
                    tr!("Réessayer", "Retry"),
                    ButtonVariant::Primary,
                    false,
                    move |_, _, cx| store.update(cx, Store::start),
                )),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .bg(palette.background)
            .text_color(palette.foreground)
            .child(screen)
    }

    fn rail_item(
        &self,
        id: &'static str,
        name: IconName,
        label: String,
        section: Section,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let shown = self.store.read(cx).section;
        let is_shown = match (section, shown) {
            // The archives are a list of channels too.
            (Section::Channels, Section::Archives) | (Section::Settings(_), Section::Settings(_)) => true,
            _ => section == shown,
        };
        let (store, hover) = (self.store.clone(), palette.bubble);
        div()
            .id(id)
            .relative()
            .flex()
            .flex_none()
            .size(px(RAIL_SLOT))
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(label.clone())
            .aria_selected(is_shown)
            .tooltip(tip(label))
            .map(|item| {
                if is_shown {
                    item.bg(palette.accent_wash)
                } else {
                    item.hover(move |style| style.bg(hover))
                }
            })
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.show_section(section, cx)))
            .child(Icon::new(name).active(is_shown).size(px(18.0)).color(if is_shown {
                palette.accent_text
            } else {
                palette.subtle
            }))
    }

    /// The menu of a right click on nothing in particular: where to go from there.
    fn open_menu(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let to_main = self.store.clone();
        let mut rows = vec![Row::new(
            "menu-main-thread",
            IconName::Chat,
            channel_text::main_title(),
            move |_, cx| {
                to_main.update(cx, |store, cx| store.open_thread(None, cx));
            },
        )];
        let places = [
            ("menu-tasks", IconName::List, tr!("Tâches", "Tasks"), Section::Tasks),
            (
                "menu-deliveries",
                IconName::Merge,
                tr!("Livraison", "Delivery"),
                Section::Deliveries,
            ),
            (
                "menu-settings",
                IconName::Settings,
                tr!("Réglages", "Settings"),
                Section::Settings(Tab::General),
            ),
        ];
        rows.extend(places.map(|(id, icon, label, section)| {
            let store = self.store.clone();
            Row::new(id, icon, label, move |_, cx| {
                store.update(cx, |store, cx| store.show_section(section, cx));
            })
        }));
        text_menu::open(event.position, rows, window, cx);
    }

    /// The cup of coffee: a switch when the machine is kept awake by hand, else a sign that it is.
    fn awake_item(&self, palette: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let factory = &self.store.read(cx).factory;
        let is_manual = factory.setting(KEEP_AWAKE) == Some(MANUAL) && !cfg!(windows);
        let is_awake = factory.is_keeping_awake;
        if !is_manual && !is_awake {
            return None;
        }
        let hover = palette.bubble;
        let item = div()
            .id("keep-awake")
            .flex()
            .flex_none()
            .size(px(RAIL_SLOT))
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(palette.subtle)
            .child(icon(icons::COFFEE, 18.0));
        if !is_manual {
            return Some(item.hover(move |style| style.bg(hover)).tooltip(tip_about(
                tr!("Machine maintenue éveillée", "Machine kept awake"),
                tr!(
                    "Jusqu'à ce que tous les channels aient fini. Se change dans les réglages.",
                    "Until every channel is done. It is changed in the settings."
                ),
            )));
        }
        let is_on = factory.setting(KEEP_AWAKE_NOW) == Some(ON);
        let (title, about) = if is_on {
            (
                tr!("Machine maintenue éveillée", "Machine kept awake"),
                tr!("Cliquez pour la laisser se mettre en veille.", "Click to let it sleep."),
            )
        } else {
            (
                tr!("Garder la machine éveillée", "Keep the machine awake"),
                tr!("Jusqu'à ce que vous cliquiez à nouveau.", "Until you click again."),
            )
        };
        let store = self.store.clone();
        Some(
            item.cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(label(KEEP_AWAKE))
                .aria_selected(is_on)
                .tooltip(tip_about(title, about))
                .map(|item| {
                    if is_on {
                        item.bg(palette.accent_wash).text_color(palette.accent_text)
                    } else {
                        item.hover(move |style| style.bg(hover))
                    }
                })
                .on_click(move |_, _, cx| {
                    let value = if is_on { OFF } else { ON };
                    store.update(cx, |store, cx| store.set_setting(KEEP_AWAKE_NOW, value, cx));
                }),
        )
    }

    fn rail(&self, palette: &Palette, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = || {
            div()
                .flex()
                .flex_none()
                .flex_col()
                .items_center()
                .gap_1()
                .w(px(RAIL_WIDTH))
                .rounded(px(RAIL_WIDTH / 2.0))
                .bg(palette.floating)
                .p_2()
                .occlude()
        };
        let factory = &self.store.read(cx).factory;
        let channels = self.rail_item(
            "rail-channels",
            IconName::Chat,
            "Channels".to_owned(),
            Section::Channels,
            palette,
            cx,
        );
        // The main thread counts for one, however many messages it has to read.
        let count = factory.waiting_channels().count() + usize::from(self.store.read(cx).is_main_unread(cx));
        let channels = channels.children(count_badge(count, palette));
        let tasks = self.rail_item(
            "rail-tasks",
            IconName::List,
            tr!("Tâches", "Tasks"),
            Section::Tasks,
            palette,
            cx,
        );
        let tasks = tasks.children(count_badge(factory.tasks_to_decide().count(), palette));
        let deliveries = self.rail_item(
            "rail-deliveries",
            IconName::Merge,
            tr!("Livraison", "Delivery"),
            Section::Deliveries,
            palette,
            cx,
        );
        let deliveries = deliveries.children(count_badge(factory.deliveries_to_handle().count(), palette));
        let settings = self.rail_item(
            "rail-settings",
            IconName::Settings,
            tr!("Réglages", "Settings"),
            Section::Settings(Tab::General),
            palette,
            cx,
        );
        let awake = self.awake_item(palette, cx);
        // Elsewhere the title bar shows the logo.
        let brand = cfg!(target_os = "macos").then(|| {
            div()
                .flex()
                .flex_none()
                .size(px(RAIL_WIDTH))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(palette.floating)
                .text_color(palette.foreground)
                // An A looks centred a little above its middle.
                .pb(px(2.0))
                .child(mark(RAIL_MARK_HEIGHT, palette.working))
        });
        let column = div()
            .flex()
            .flex_none()
            .flex_col()
            .justify_between()
            .h_full()
            .pt(px(RAIL_TOP))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(brand)
                    .child(group().child(channels).child(tasks).child(deliveries)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(self.update_item(palette, cx).map(|update| group().child(update)))
                    .child(group().children(awake).child(self.quota.clone()).child(settings)),
            );
        drag_area(column, "rail", window, cx)
    }

    /// The new version, once one is found; a click opens the settings, where it is installed.
    fn update_item(&self, palette: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let updater = self.updater.read(cx);
        let version = &updater.available.as_ref()?.version;
        let title = tr!("Atlas {version} est disponible", "Atlas {version} is available");
        let about = updater.progress().unwrap_or_else(|| {
            tr!(
                "Cliquez pour l'installer depuis les réglages.",
                "Click to install it from the settings."
            )
        });
        let hover = palette.accent.opacity(0.88);
        Some(
            div()
                .id("rail-update")
                .flex()
                .flex_none()
                .size(px(RAIL_SLOT))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(palette.accent)
                .hover(move |style| style.bg(hover))
                .cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(title.clone())
                .tooltip(tip_about(title, about))
                .on_click(cx.listener(|shell, _, window, cx| shell.open_settings(window, cx)))
                .child(Icon::new(IconName::ArrowDown).size(px(18.0)).color(gpui_kit::white())),
        )
    }

    fn list(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let store = self.store.read(cx);
        let is_welcome = store.factory.is_loaded && store.factory.onboarding != OnboardingStep::Done;
        let is_tasks = store.section == Section::Tasks;
        let is_deliveries = store.section == Section::Deliveries;
        let width = if is_tasks || is_deliveries {
            WIDE_LIST_WIDTH
        } else {
            LIST_WIDTH
        };
        let content = if let Some(settings) = &self.settings {
            settings.update(cx, |settings, cx| settings.tab_list(cx).into_any_element())
        } else if is_tasks {
            self.tasks.update(cx, |tasks, cx| tasks.list(cx).into_any_element())
        } else if is_deliveries {
            let deliveries = self.deliveries.clone();
            deliveries.update(cx, |deliveries, cx| deliveries.list(cx).into_any_element())
        } else if is_welcome {
            welcome::step_list(&self.store, palette, cx).into_any_element()
        } else {
            self.list.clone().into_any_element()
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_2()
            .w(px(width + COVERED))
            .h_full()
            // Straight on the side the sheet covers: its rounded corners show this ground behind them.
            .rounded_l(px(22.0))
            .bg(palette.sidebar)
            .p(px(MARGIN))
            .pr(px(MARGIN + COVERED))
            .child(div().flex_1().min_h_0().child(content))
    }

    fn sheet(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let filling = StyleRefinement::default().size_full();
        let content: AnyElement = if let Some(settings) = &self.settings {
            settings.clone().into_any_element()
        } else if self.store.read(cx).section == Section::Tasks {
            self.tasks.clone().into_any_element()
        } else if self.store.read(cx).section == Section::Deliveries {
            self.deliveries.clone().into_any_element()
        } else if let Some(session) = &self.session {
            // Cached: what moves elsewhere in the window would lay the terminal out again.
            session.clone().cached(filling).into_any_element()
        } else if self.store.read(cx).factory.is_loaded {
            let key = &self.store.read(cx).thread;
            div()
                .size_full()
                .children(self.conversations.get(key).cloned())
                .into_any_element()
        } else {
            div()
                .p_8()
                .text_color(palette.muted_foreground)
                .child(tr!("Connexion au daemon...", "Connecting to the daemon..."))
                .into_any_element()
        };
        let offline = self.store.read(cx).is_offline.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(palette.waiting_wash)
                .text_color(palette.waiting_text)
                .px_4()
                .py_2().text_size(text::LABEL)
                .child(icon(icons::WARNING, 16.0))
                .child(tr!(
                    "Atlas ne répond plus. Je le relance ; les actions sensibles des agents restent bloquées d'ici là.",
                    "Atlas no longer answers. It is being restarted; the sensitive actions of the agents stay blocked until then."
                ))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .ml(px(-COVERED))
            .overflow_hidden()
            .rounded(px(22.0))
            .border_1()
            .border_color(palette.line)
            .bg(palette.background)
            .children(offline)
            .child(div().flex_1().min_h_0().child(content))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let content = match &self.store.read(cx).gate {
            Gate::Connecting => self.gate(None, &palette),
            Gate::Failed(reason) => self.gate(Some(reason), &palette),
            Gate::Connected => {
                let rail = self.rail(&palette, window, cx).into_any_element();
                let list = self.list(&palette, cx);
                let sheet = self.sheet(&palette, cx);
                div()
                    .flex()
                    .size_full()
                    .bg(palette.window)
                    .text_color(palette.foreground)
                    .p(px(MARGIN))
                    .child(rail)
                    .child(div().flex_none().w(px(MARGIN)))
                    .child(list)
                    .child(sheet)
                    .child(self.text_menu.clone())
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::open_menu))
            }
        };
        let frame = Frame::new(content);
        // The system draws the buttons of the window on macOS only.
        if cfg!(target_os = "macos") {
            frame
        } else {
            let mark = div()
                .pl_2()
                .text_color(palette.foreground)
                .child(logo(f32::from(size::TITLEBAR) * TITLE_LOGO_SHARE, palette.working));
            frame.title_bar(TitleBar::new().start(mark).on_close(close_window))
        }
    }
}
