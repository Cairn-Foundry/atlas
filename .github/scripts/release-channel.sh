#!/usr/bin/env bash
# Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Prints the channel a release tag publishes: `stable` for vX.Y.Z, `beta` for vX.Y.Z-beta.N, and
# fails for any other shape, which would otherwise be published as one of the two. The dot before the
# number is what ranks beta.10 above beta.9 for the updater: semver compares `beta-10` as text.

set -euo pipefail

TAG=${1:?usage: release-channel.sh <tag>}

if [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo stable
elif [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+$ ]]; then
  echo beta
else
  echo "unsupported release tag '$TAG': expected vX.Y.Z or vX.Y.Z-beta.N" >&2
  exit 1
fi
