#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Regenerate the annotation HUD's atlases (title/body/readout, 1x and 2x) from
# the vendored Onest statics, JetBrains Mono filling the codepoints Onest lacks
# (Greek, maths, arrows). Usage: sh assets/fonts/hud/gen_hud.sh
# The rasteriser is `ec-assetgen hud-atlas` (abyss/crates/ec-assetgen), which
# calls the system FreeType the C generator used to.
set -e
here=$(cd "$(dirname "$0")" && pwd)
fonts=$here/..
abyss=$(cd "$here/../../../abyss" && pwd)
gen() { # name font fallback px
    for s in 1 2; do
        (cd "$abyss" && cargo run --quiet -p ec-assetgen -- hud-atlas \
            --font "$fonts/$2" --fallback "$fonts/$3" --px "$4" --scale $s \
            --charset "$here/charset.txt" --out "$here/$1-${s}x.a8")
    done
}
gen title Onest-SemiBold.ttf JetBrainsMono-Medium.ttf 13
gen body Onest-Regular.ttf JetBrainsMono-Regular.ttf 12.5
gen readout Onest-Medium.ttf JetBrainsMono-Medium.ttf 11
