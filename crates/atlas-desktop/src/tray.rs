// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icon in the menu bar or the tray, and its menu: the window back, and the two ways to quit.

use anyhow::{Context as _, Result};
use async_channel::Receiver;
use atlas_i18n::tr;
use atlas_link::CHANNEL;
use gpui_kit::App;

use crate::resident;

pub use system::{reword, start};

const ICON: &[u8] = include_bytes!(concat!(env!("ATLAS_ICONS"), "/64x64.png"));

#[derive(Debug, Clone, Copy)]
enum Choice {
    Open,
    Quit,
    Stop,
}

impl Choice {
    fn label(self) -> String {
        let name = CHANNEL.app_name();
        match self {
            Self::Open => tr!("Ouvrir {name}", "Open {name}"),
            Self::Quit => tr!(
                "Quitter l'interface (les agents continuent)",
                "Quit the interface (the agents carry on)"
            ),
            Self::Stop => tr!("Arrêter {name} et ses agents", "Stop {name} and its agents"),
        }
    }
}

/// The menu answers on a thread of its own: its choices come back to the one of the interface here.
fn follow(choices: Receiver<Choice>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(choice) = choices.recv().await {
            cx.update(|cx| match choice {
                Choice::Open => resident::show_factory(cx),
                Choice::Quit => cx.quit(),
                Choice::Stop => resident::stop_daemon_and_quit(cx),
            });
        }
    })
    .detach();
}

struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn icon() -> Result<Pixels> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(ICON)).read_info()?;
    let mut rgba = vec![0; reader.output_buffer_size().context("icon too large")?];
    let frame = reader.next_frame(&mut rgba)?;
    rgba.truncate(frame.buffer_size());
    Ok(Pixels {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}

#[cfg(not(target_os = "linux"))]
mod system {
    use std::sync::Arc;

    use anyhow::Result;
    use atlas_link::CHANNEL;
    use gpui_kit::{App, Global};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    use super::Choice;

    /// The icon lives as long as this, and its items are worded again when the language changes.
    struct Tray {
        items: [(Choice, MenuItem); 3],
        _icon: TrayIcon,
    }

    impl Global for Tray {}

    pub fn start(cx: &mut App) -> Result<()> {
        let items = [Choice::Open, Choice::Quit, Choice::Stop]
            .map(|choice| (choice, MenuItem::new(choice.label(), true, None)));
        let [(_, open), (_, quit), (_, stop)] = &items;
        let menu = Menu::with_items(&[open, &PredefinedMenuItem::separator(), quit, stop])?;
        let pixels = super::icon()?;
        let icon = TrayIconBuilder::new()
            .with_tooltip(CHANNEL.app_name())
            .with_menu(Box::new(menu))
            .with_icon(Icon::from_rgba(pixels.rgba, pixels.width, pixels.height)?)
            .build()?;
        let (sender, choices) = async_channel::unbounded();
        let choice_of = items.each_ref().map(|(choice, item)| (*choice, item.id().clone()));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if let Some((choice, _)) = choice_of.iter().find(|(_, id)| *id == event.id) {
                let _ = sender.send_blocking(*choice);
            }
        })));
        super::follow(choices, cx);
        cx.set_global(Tray { items, _icon: icon });
        Ok(())
    }

    pub fn reword(cx: &App) {
        if let Some(tray) = cx.try_global::<Tray>() {
            for (choice, item) in &tray.items {
                item.set_text(choice.label());
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use anyhow::Result;
    use async_channel::Sender;
    use atlas_link::CHANNEL;
    use gpui_kit::{App, AppContext as _, Global};
    use ksni::blocking::{Handle, TrayMethods as _};
    use ksni::menu::StandardItem;
    use ksni::{Icon, MenuItem, ToolTip};

    use super::Choice;

    struct Indicator {
        icon: Icon,
        choices: Sender<Choice>,
    }

    impl Indicator {
        fn item(choice: Choice) -> MenuItem<Self> {
            StandardItem {
                label: choice.label(),
                activate: Box::new(move |indicator: &mut Self| indicator.choose(choice)),
                ..Default::default()
            }
            .into()
        }

        fn choose(&self, choice: Choice) {
            let _ = self.choices.try_send(choice);
        }
    }

    impl ksni::Tray for Indicator {
        fn id(&self) -> String {
            CHANNEL.daemon_binary_stem().replace("-daemon", "")
        }

        fn title(&self) -> String {
            CHANNEL.app_name().to_owned()
        }

        fn icon_pixmap(&self) -> Vec<Icon> {
            vec![self.icon.clone()]
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip {
                title: CHANNEL.app_name().to_owned(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.choose(Choice::Open);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                Self::item(Choice::Open),
                MenuItem::Separator,
                Self::item(Choice::Quit),
                Self::item(Choice::Stop),
            ]
        }
    }

    struct Tray(Handle<Indicator>);

    impl Global for Tray {}

    pub fn start(cx: &mut App) -> Result<()> {
        let pixels = super::icon()?;
        let mut data = pixels.rgba;
        for pixel in data.as_chunks_mut::<4>().0 {
            // The specification wants the alpha first.
            pixel.rotate_right(1);
        }
        let icon = Icon {
            width: pixels.width.try_into()?,
            height: pixels.height.try_into()?,
            data,
        };
        let (sender, choices) = async_channel::unbounded();
        super::follow(choices, cx);
        let indicator = Indicator { icon, choices: sender };
        // A desktop may start its tray after its applications: the icon then comes with it.
        let starting = cx.background_spawn(async move { indicator.assume_sni_available(true).spawn() });
        cx.spawn(async move |cx| match starting.await {
            Ok(handle) => cx.update(|cx| cx.set_global(Tray(handle))),
            Err(error) => eprintln!("[atlas] no tray icon: {error}"),
        })
        .detach();
        Ok(())
    }

    pub fn reword(cx: &App) {
        if let Some(Tray(handle)) = cx.try_global::<Tray>() {
            // The menu is read again after each update, in the language of now.
            handle.update(|_| ());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_of_the_tray_is_readable() {
        let pixels = super::icon().expect("a readable icon");
        assert_eq!(pixels.rgba.len(), (pixels.width * pixels.height * 4) as usize);
    }
}
