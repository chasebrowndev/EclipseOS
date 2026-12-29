// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-cursor-theme <dir> [accent]`: write the Eclipse xcursor theme for
//! `accent` (`rrggbb`, default `f2c33c`) into `dir`, atomically. Standalone and
//! not run by the compositor; the caller picks the directory and the moment.

use std::{path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("usage: ec-cursor-theme <dir> [rrggbb]");
        return ExitCode::from(2);
    };
    let accent = match args.next() {
        None => ec_style_tokens::accent::FILL,
        Some(a) => match u32::from_str_radix(a.trim_start_matches('#'), 16) {
            Ok(v) if v <= 0xff_ffff => v,
            _ => {
                eprintln!("ec-cursor-theme: accent must be rrggbb");
                return ExitCode::from(2);
            }
        },
    };
    match ec_abyss_render::xcursor_gen::write_theme(&dir, accent) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ec-cursor-theme: {}: {e}", dir.display());
            ExitCode::FAILURE
        }
    }
}
