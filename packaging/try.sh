#!/bin/sh
# Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Runs this checkout beside an installed Atlas, on a folder and a port of its own. The Claude Code
# it starts is the real one.
#
#   packaging/try.sh          build, then open the window
#   packaging/try.sh stop     stop the window and its daemon, which outlives it
#
# ATLAS_TRY_HOME and ATLAS_TRY_PORT choose another folder and another port.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
bin="$root/crates/target/release"
home=${ATLAS_TRY_HOME:-$HOME/.atlas-try}

if [ "${1:-}" = stop ]; then
  pkill -f "$bin/atlas-desktop" || true
  pkill -f "$bin/atlas-daemon" || true
  exit 0
fi

(cd "$root/crates" && cargo build --release -p atlas-daemon -p atlas-desktop)
mkdir -p "$home"
[ -f "$home/config.yml" ] || echo "port: ${ATLAS_TRY_PORT:-4327}" >"$home/config.yml"
echo "Atlas runs on $home"
# Started from a session of Claude Code, the agents would take themselves for part of it.
unset CLAUDECODE
ATLAS_HOME="$home" exec "$bin/atlas-desktop"
