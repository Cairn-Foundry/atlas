// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Picks the icons of the channel built, and puts them in the executable on Windows.

use std::error::Error;
use std::path::PathBuf;
use std::{env, fs};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=ATLAS_CHANNEL");
    let is_beta = env::var("ATLAS_CHANNEL").is_ok_and(|channel| channel == "beta");
    let icons = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join(if is_beta { "icons-beta" } else { "icons" });
    println!("cargo::rustc-env=ATLAS_ICONS={}", icons.display());
    if env::var("CARGO_CFG_TARGET_OS")? == "windows" {
        let icon = icons.join("icon.ico");
        println!("cargo::rerun-if-changed={}", icon.display());
        let resources = PathBuf::from(env::var("OUT_DIR")?).join("atlas.rc");
        // GPUI shows the icon of number 1 on its windows.
        let path = icon.display().to_string().replace('\\', "/");
        fs::write(&resources, format!("1 ICON \"{path}\"\n"))?;
        embed_resource::compile(resources, embed_resource::NONE).manifest_required()?;
    }
    Ok(())
}
