// SPDX-License-Identifier: AGPL-3.0-only
//! Export the drawn icons as a freedesktop icon theme ("Eclipse").
//!
//! `cargo run -p ec-ui --example icon_theme -- <out-dir>`
//!
//! Writes, under `<out-dir>`:
//! - `index.theme` (`Inherits=hicolor`),
//! - `scalable/<context>/<name>.svg`: a fixed-ink icon (the palette's text
//!   colour) for every name in `Icon::names()`,
//! - `symbolic/<context>/<name>-symbolic.svg`: the same geometry as filled
//!   outlines in `currentColor`, which is the only form GTK recolours.
//!
//! The SVG comes from the same op list the panes paint (`icons::svg`), so the
//! theme cannot drift from the shell.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs, io};

use ec_ui::icons::svg::{context, svg, svg_symbolic, CONTEXTS};
use ec_ui::icons::Icon;
use ec_ui::tokens::color;

/// `#rrggbb` of a palette colour.
fn hex(c: iced::Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

fn write(path: &Path, body: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, body)
}

fn index_theme() -> String {
    let mut dirs = Vec::new();
    for (d, _) in CONTEXTS {
        dirs.push(format!("scalable/{d}"));
    }
    for (d, _) in CONTEXTS {
        dirs.push(format!("symbolic/{d}"));
    }
    let mut s = String::from(
        "[Icon Theme]\nName=Eclipse\nComment=The Eclipse desktop's own icons, drawn from the shell's geometry\n",
    );
    let _ = writeln!(
        s,
        "Inherits=hicolor\nDirectories={}\nExample=folder\n",
        dirs.join(",")
    );
    for (kind, size) in [("scalable", 48), ("symbolic", 16)] {
        for (d, ctx) in CONTEXTS {
            let _ = writeln!(
                s,
                "[{kind}/{d}]\nContext={ctx}\nSize={size}\nMinSize=8\nMaxSize=512\nType=Scalable\n"
            );
        }
    }
    s
}

fn main() -> io::Result<()> {
    let Some(out) = env::args().nth(1) else {
        eprintln!("usage: icon_theme <out-dir>");
        std::process::exit(2);
    };
    let out = Path::new(&out);
    let ink = hex(color::text());
    let mut files = 0;
    for &icon in Icon::ALL {
        let ctx = context(icon);
        let fixed = svg(icon, &ink);
        let symbolic = svg_symbolic(icon);
        for name in icon.names() {
            write(&out.join(format!("scalable/{ctx}/{name}.svg")), &fixed)?;
            write(
                &out.join(format!("symbolic/{ctx}/{name}-symbolic.svg")),
                &symbolic,
            )?;
            files += 2;
        }
    }
    write(&out.join("index.theme"), &index_theme())?;
    println!(
        "{} icons, {files} svg files, index.theme -> {}",
        Icon::ALL.len(),
        out.display()
    );
    Ok(())
}
