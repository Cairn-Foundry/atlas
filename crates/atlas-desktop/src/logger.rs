// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes what GPUI and the libraries report on the standard error, beside the messages of Atlas.

use log::{LevelFilter, Log, Metadata, Record};

/// Read when the client starts: `info` tells which graphics card draws the window, for example.
const LEVEL_VARIABLE: &str = "ATLAS_LOG";

struct StandardError;

impl Log for StandardError {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}: {}", record.target(), record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Without it, a window GPUI cannot open or a graphics card it lost leave no trace.
pub fn start() {
    let level = std::env::var(LEVEL_VARIABLE)
        .ok()
        .and_then(|level| level.parse().ok())
        .unwrap_or(LevelFilter::Error);
    if log::set_logger(&StandardError).is_ok() {
        log::set_max_level(level);
    }
}
