// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-assetgen`: offline generators for the checked-in art and fonts.
//!
//! ```text
//! ec-assetgen hud-atlas --font F --px N --scale S --charset C --out O [--fallback G] [--embolden PX]
//! ec-assetgen trusted-sans <fontdir> <outdir>
//! ec-assetgen wallpapers [OUT_DIR] [--all] [--preview]   # black-and-gold eclipse
//! ```
//!
//! Run from `abyss/` as `cargo run -p ec-assetgen -- <command> ...`. The
//! atlases are compiled into the compositor and must regenerate byte-for-byte;
//! see `assets/fonts/README.md`.

mod ft;
mod hud;
mod rng;
mod sans;
mod wallpaper;

use std::process::ExitCode;

const USAGE: &str = "usage: ec-assetgen <hud-atlas|trusted-sans|wallpapers> [args...]";

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = argv.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let result = match cmd.as_str() {
        "hud-atlas" => hud::run(rest),
        "trusted-sans" => sans::run(rest),
        "wallpapers" => wallpaper::run(rest),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("ec-assetgen: {e:#}");
            ExitCode::from(1)
        }
    }
}
