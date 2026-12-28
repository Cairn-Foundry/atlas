// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What outlives the window: the menus, the window hidden and shown again, and the two ways to quit.
//!
//! The window is a view on the factory: closing it hides it, and the tray or the Dock brings it back.
//! Not on Linux, where a desktop may show no tray: closing the window quits there, the daemon carries
//! on, and the next launch finds it.

use async_channel::Receiver;
use atlas_i18n::tr;
use atlas_link::CHANNEL;
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, AppContext as _, Entity, Global, KeyBinding, Menu, MenuItem, OsAction, Window, actions};

use crate::connection;
use crate::shell::Shell;
use crate::store::{LanguageChanged, Store};
use crate::tray;

actions!(atlas, [OpenSettings, HideWindow, HideOthers, ShowAll, Quit]);

struct MainWindow {
    handle: gpui_kit::AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Global for MainWindow {}

/// Brings the window back; a daemon stopped meanwhile is started again, and the store finds it by itself.
pub fn show_factory(cx: &mut App) {
    cx.activate(true);
    if let Some(main) = cx.try_global::<MainWindow>() {
        let _ = main.handle.update(cx, |_, window, _| {
            #[cfg(windows)]
            window_state::set_visible(window, true);
            window.activate_window();
        });
    }
    cx.background_spawn(async {
        // A port that cannot be read is reported by connect.
        if !atlas_link::configured_port(&atlas_link::atlas_home()).is_ok_and(atlas_link::is_running)
            && let Err(error) = connection::connect()
        {
            eprintln!("[atlas] {error}");
        }
    })
    .detach();
}

/// Stops the daemon, then quits. A daemon that would not stop keeps the window open on the factory:
/// quitting would tell the master that their agents stopped while they carry on.
pub fn stop_daemon_and_quit(cx: &mut App) {
    let stopping = cx.background_spawn(async { connection::stop_daemon() });
    cx.spawn(async move |cx| {
        let stopped = stopping.await;
        cx.update(|cx| match stopped {
            Ok(()) => cx.quit(),
            Err(error) => {
                eprintln!(
                    "[atlas] {}",
                    tr!(
                        "{error} : l'interface reste ouverte",
                        "{error}: the interface stays open"
                    )
                );
                show_factory(cx);
            }
        });
    })
    .detach();
}

fn set_menus(cx: &App) {
    let name = CHANNEL.app_name();
    cx.set_menus([
        Menu::new(name).items([
            MenuItem::action(tr!("Paramètres...", "Settings..."), OpenSettings),
            MenuItem::separator(),
            MenuItem::action(tr!("Masquer {name}", "Hide {name}"), HideWindow),
            MenuItem::action(tr!("Masquer les autres", "Hide Others"), HideOthers),
            MenuItem::action(tr!("Tout afficher", "Show All"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(tr!("Quitter {name}", "Quit {name}"), Quit),
        ]),
        Menu::new(tr!("Édition", "Edit")).items([
            MenuItem::os_action(tr!("Annuler", "Undo"), Undo, OsAction::Undo),
            MenuItem::os_action(tr!("Rétablir", "Redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(tr!("Couper", "Cut"), Cut, OsAction::Cut),
            MenuItem::os_action(tr!("Copier", "Copy"), Copy, OsAction::Copy),
            MenuItem::os_action(tr!("Coller", "Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(tr!("Tout sélectionner", "Select All"), SelectAll, OsAction::SelectAll),
        ]),
    ]);
}

/// Sets the menus and the tray, in words that follow the language, and answers the later launches.
pub fn start(store: &Entity<Store>, launches: Receiver<()>, cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", HideWindow, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
    ]);
    // Not ctrl + Q: the programs of a terminal read it.
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("ctrl-,", OpenSettings, None)]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &HideWindow, cx| cx.hide());
    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    }
    cx.on_action(|_: &OpenSettings, cx| {
        if let Some(main) = cx.try_global::<MainWindow>() {
            let (handle, shell) = (main.handle, main.shell.clone());
            show_factory(cx);
            let _ = handle.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_settings(window, cx));
            });
        }
    });
    set_menus(cx);
    if let Err(error) = tray::start(cx) {
        eprintln!("[atlas] no tray icon: {error}");
    }
    cx.subscribe(store, |_, _: &LanguageChanged, cx| {
        set_menus(cx);
        tray::reword(cx);
    })
    .detach();
    cx.spawn(async move |cx| {
        while launches.recv().await.is_ok() {
            cx.update(show_factory);
        }
    })
    .detach();
}

/// Makes `window` the one the tray shows, and keeps it when it is closed.
pub fn keep_window(shell: Entity<Shell>, window: &Window, cx: &mut App) {
    cx.set_global(MainWindow {
        handle: window.window_handle(),
        shell,
    });
    window.on_window_should_close(cx, |window, cx| {
        close_window(window, cx);
        false
    });
}

/// What closing the window does, from the system or from the button of its title bar.
pub fn close_window(_window: &mut Window, _cx: &mut App) {
    #[cfg(target_os = "macos")]
    _cx.hide();
    #[cfg(windows)]
    window_state::set_visible(_window, false);
    #[cfg(target_os = "linux")]
    _cx.quit();
}

/// GPUI has no call to hide a window on Windows.
#[cfg(windows)]
mod window_state {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindowAsync};

    pub fn set_visible(window: &Window, is_visible: bool) {
        // Not the method of GPUI of the same name, which gives its own handle.
        let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
        if let Ok(RawWindowHandle::Win32(handle)) = handle {
            let command = if is_visible { SW_SHOW } else { SW_HIDE };
            // SAFETY: the handle is that of a window still open, borrowed here. The call only posts a
            // message: the answer of the window comes once GPUI can be borrowed again.
            unsafe { ShowWindowAsync(handle.hwnd.get() as _, command) };
        }
    }
}
