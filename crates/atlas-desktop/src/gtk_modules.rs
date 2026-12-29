// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the session tells GTK programs to load, without the modules that GTK now refuses out loud.

#[cfg(target_os = "linux")]
const VARIABLE: &str = "GTK_MODULES";
/// Part of GTK itself since its version 3: asked for again, each program prints that it ignores them.
const BUILT_IN: [&str; 2] = ["gail", "atk-bridge"];

fn kept(modules: &str) -> String {
    let kept: Vec<_> = modules
        .split(':')
        .filter(|module| !module.is_empty() && !BUILT_IN.contains(module))
        .collect();
    kept.join(":")
}

/// Keeps the programs Atlas starts, which share its console, from printing about these modules.
/// To be called before any thread starts.
#[cfg(target_os = "linux")]
pub fn drop_built_in() {
    let Ok(modules) = std::env::var(VARIABLE) else { return };
    let kept = kept(&modules);
    // SAFETY: the process has a single thread here, so nothing reads the environment meanwhile.
    unsafe {
        if kept.is_empty() {
            std::env::remove_var(VARIABLE);
        } else {
            std::env::set_var(VARIABLE, kept);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_modules_of_the_session_stay() {
        assert_eq!(kept("gail:atk-bridge"), "");
        assert_eq!(kept("canberra-gtk-module:atk-bridge"), "canberra-gtk-module");
        assert_eq!(kept("appmenu-gtk-module"), "appmenu-gtk-module");
    }
}
