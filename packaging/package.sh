#!/usr/bin/env bash
# Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Builds the client and the daemon, and packages them for one system:
#
#   npm ci --prefix packaging
#   packaging/package.sh [--target <triple>] [--bundles <list>] [--config <json>]
#
# The bundles are `app,dmg` on macOS and `nsis` on Windows; Linux always gets its AppImage and its
# deb. They are written in crates/target/<triple>/release/bundle.
#
# The environment decides the rest, as it does for cargo: ATLAS_CHANNEL=beta builds the beta, and
# ATLAS_UPDATE_ENDPOINT with ATLAS_UPDATE_PUBKEY an application that looks for updates there. Its
# packages are then signed, with the key in TAURI_SIGNING_PRIVATE_KEY.
#
# Nothing of Tauri is in the application. Its bundler makes the packages so that they keep the
# names, the signatures and the installer of those already out, which update into these.

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
crate="$root/crates/atlas-desktop"
tauri="$root/packaging/node_modules/.bin/tauri"

target=$(rustc -vV | sed -n 's/^host: //p')
bundles=""
extra_config=""
while [ $# -gt 0 ]; do
  case "$1" in
    --target) target=${2:?} ;;
    --bundles) bundles=${2:?} ;;
    --config) extra_config=${2:?} ;;
    *)
      echo "unknown option $1" >&2
      exit 1
      ;;
  esac
  shift 2
done

endpoint=${ATLAS_UPDATE_ENDPOINT:-}
pubkey=${ATLAS_UPDATE_PUBKEY:-}
if [ -z "$endpoint$pubkey" ]; then
  is_updated=false
elif [ -n "$endpoint" ] && [ -n "$pubkey" ]; then
  is_updated=true
else
  echo "ATLAS_UPDATE_ENDPOINT and ATLAS_UPDATE_PUBKEY go together" >&2
  exit 1
fi

# Both channels may be installed in one folder: each has names of its own. cargo refuses any other.
if [ "${ATLAS_CHANNEL:-}" = "beta" ]; then
  binary=atlas-beta
  daemon=atlas-beta-daemon
else
  binary=atlas-desktop
  daemon=atlas-daemon
fi
extension=""
case "$target" in *windows*) extension=".exe" ;; esac

(cd "$root/crates" && cargo build --release --locked --target "$target" -p atlas-desktop -p atlas-daemon)

built="$root/crates/target/$target/release"
if [ "$binary" != atlas-desktop ]; then cp "$built/atlas-desktop$extension" "$built/$binary$extension"; fi

case "$target" in
  *linux*)
    TAURI="$tauri" IS_SIGNED=$is_updated "$root/packaging/linux.sh" "$target" "$binary" "$daemon"
    exit 0
    ;;
esac

mkdir -p "$crate/binaries"
cp "$built/atlas-daemon$extension" "$crate/binaries/$daemon-$target$extension"

options=(--target "$target")
if [ "$binary" = atlas-beta ]; then options+=(--config tauri.beta.conf.json); fi
if [ "$is_updated" = true ]; then
  options+=(--config "{\"bundle\":{\"createUpdaterArtifacts\":true},\"plugins\":{\"updater\":{\"endpoints\":[\"$endpoint\"],\"pubkey\":\"$pubkey\"}}}")
fi
case "$target" in
  *darwin*)
    # What the compiler built for, rather than the older system the bundler would promise.
    minimum=$(vtool -show-build "$built/$binary" | awk '$1 == "minos" || $1 == "version" { print $2; exit }')
    options+=(--config "{\"bundle\":{\"macOS\":{\"minimumSystemVersion\":\"${minimum:?}\"}}}")
    options+=(--bundles "${bundles:-app,dmg}")
    ;;
  *) options+=(--bundles "${bundles:-nsis}") ;;
esac
if [ -n "$extra_config" ]; then options+=(--config "$extra_config"); fi

cd "$crate"
"$tauri" bundle "${options[@]}"
