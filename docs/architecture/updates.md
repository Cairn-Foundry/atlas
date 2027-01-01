# Updates

## Choice

The application updates itself from signed packages and a manifest that keep the names and the format of the Tauri updater. The stable version reads its manifest from the latest release, the beta from a branch kept for it.

## Why

Copies installed when Atlas was still built with Tauri update into the current one: any other format would leave them behind for good. Published releases are immutable, so a beta cannot put a new manifest in an old release.

## What it imposes

- The names of the packages, the signatures and the keys of the manifest do not change.
- A release is drafted, filled, then published: nothing can be added to it afterwards.
- A release that misses a package or a signature fails rather than publishes an incomplete manifest.
- The beta feed never goes back to an older version, and a stable release never touches it.
- The address and the key of the updates come from the release job, never from the sources: a fork must not update from this repository.

## Rejected

- **A release that holds the beta feed**: an immutable release cannot take a new manifest.
