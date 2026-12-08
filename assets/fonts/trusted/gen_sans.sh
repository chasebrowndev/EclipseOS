#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Rebuild sans-{1,2,3}x.bin + sans-metrics.txt (deterministic). Runs
# `ec-assetgen trusted-sans` (abyss/crates/ec-assetgen); needs cargo and freetype2.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../../abyss"
cargo run --quiet -p ec-assetgen -- trusted-sans "$here/.." "$here"
