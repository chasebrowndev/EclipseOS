// SPDX-License-Identifier: AGPL-3.0-only

//! ec-fog-ui: the iced frontend for Fog (FOG §UI and navigation).
//!
//! `ec-fog-ui [PATH]` — opens PATH, or the current directory. All listing I/O
//! and sorting happens in `ec-fogd`; this process only draws what it sends.
//! `ec-fog-ui --pick MODE …` is the portal's file picker ([`pick`], ADR 0100).

mod anchored;
mod app;
mod bench;
mod boxsel;
mod clip;
mod conn;
mod context;
mod edit;
mod filekind;
mod grid;
mod motion;
mod ops;
mod palette;
mod parts;
mod pick;
mod picker;
mod quicklook;
mod sidebar;
mod state;
mod theme;
mod thumbs;
mod undo;
mod view;

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use iced::{window, Size};

/// Wayland app-id, so Radiant priorities and zones can target Fog.
const APP_ID: &str = "os.eclipse.fog";

/// `arg` made absolute against `cwd` and normalized lexically (`.` dropped,
/// `..` pops), like a shell's `cd`. No filesystem access.
fn resolve(cwd: &Path, arg: Option<OsString>) -> Vec<u8> {
    let joined = match arg {
        Some(a) => cwd.join(from_uri(a)),
        None => cwd.to_path_buf(),
    };
    let mut out = PathBuf::from("/");
    for c in joined.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out.as_os_str().as_bytes().to_vec()
}

/// A `file://` URI (as `%U` in the desktop entry passes it) decoded to its
/// path; anything else is returned unchanged.
fn from_uri(arg: OsString) -> OsString {
    let b = arg.as_bytes();
    let Some(rest) = b.strip_prefix(b"file://") else {
        return arg;
    };
    let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
    let mut out = Vec::with_capacity(rest.len());
    let mut i = 0;
    while i < rest.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            rest[i],
            rest.get(i + 1).copied().and_then(hex),
            rest.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    OsString::from_vec(out)
}

fn main() -> iced::Result {
    // Before anything else, and before any thread: picker mode moves stdout
    // aside for its answer.
    let pick = match pick::parse(std::env::args_os().skip(1)) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ec-fog-ui: {e}");
            std::process::exit(2);
        }
    };
    if pick.is_some() {
        if let Err(e) = pick::claim_stdout() {
            eprintln!("ec-fog-ui: cannot take stdout for the pick: {e}");
            std::process::exit(2);
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));

    // Read before iced starts: the UI thread never does filesystem I/O. The
    // shortcuts come from abyss.kdl's `fog` block, with fog.kdl beside them.
    let (keys, refused) = ec_fog_config::abyss_keys(&ec_fog_config::abyss_files());
    for w in &refused {
        eprintln!("ec-fog-ui: {w}");
    }
    let config = match ec_fog_config::path().map(|p| ec_fog_config::load(&p, &keys)) {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            eprintln!("ec-fog-ui: {e}; using defaults");
            ec_fog_config::parse_with("", &keys).unwrap_or_else(|_| ec_fog_config::defaults())
        }
        None => ec_fog_config::parse_with("", &keys).unwrap_or_else(|_| ec_fog_config::defaults()),
    };
    for w in &config.warnings {
        eprintln!("ec-fog-ui: {w}");
    }
    // The modified column's zone and `~`, likewise read up front.
    let tz = jiff::tz::TimeZone::system();
    let home = std::env::var_os("HOME")
        .map(OsStringExt::into_vec)
        .unwrap_or_else(|| b"/".to_vec());
    let path = match &pick {
        Some(p) => match &p.current_folder {
            Some(dir) => resolve(&cwd, Some(OsString::from_vec(dir.clone()))),
            None => home.clone(),
        },
        None => resolve(&cwd, std::env::args_os().nth(1)),
    };
    let picking = pick.is_some();
    // The live palette, faces and accent come from ec-ui: synced before iced
    // starts (a socket read, never a filesystem one), then followed through
    // `theme_subscription`. The desktop's rounding, blur and motion, and
    // fog.kdl's `appearance`, are read here too.
    ec_ui::ipc::sync_theme_now();
    theme::init(theme::Desktop::read(), config.appearance);

    let app = iced::application(
        move || {
            let mut app = app::App::new(path.clone(), config.clone(), tz.clone(), home.clone());
            if let Some(req) = pick.clone() {
                app.start_pick(req);
            }
            app
        },
        app::update,
        view::view,
    );
    let result = ec_ui::FONTS
        .iter()
        .fold(app, |app, face| app.font(*face))
        .font(theme::font::MONO_BYTES)
        .title(|app: &app::App| match &app.pick {
            Some(req) => picker::title(req),
            None => "Fog".to_owned(),
        })
        .subscription(app::subscription)
        .theme(|_: &app::App| ec_ui::theme::theme())
        .style(ec_ui::theme::clear_window)
        .default_font(theme::DEFAULT_FONT)
        .window(window::Settings {
            size: Size::new(theme::size::WINDOW_W, theme::size::WINDOW_H),
            transparent: true,
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.to_owned(),
                ..Default::default()
            },
            ..window::Settings::default()
        })
        .run();
    // A confirmed pick has already exited 0 from `pick::confirm`; reaching
    // here means the window closed without one.
    if picking {
        if let Err(e) = &result {
            eprintln!("ec-fog-ui: {e}");
            std::process::exit(2);
        }
        pick::cancel();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::resolve;
    use std::path::Path;

    #[test]
    fn resolve_is_lexical_and_absolute() {
        let cwd = Path::new("/home/u");
        assert_eq!(resolve(cwd, None), b"/home/u");
        assert_eq!(resolve(cwd, Some("src/./x/..".into())), b"/home/u/src");
        assert_eq!(resolve(cwd, Some("/etc/".into())), b"/etc");
        assert_eq!(resolve(cwd, Some("../../..".into())), b"/");
    }

    #[test]
    fn resolve_decodes_file_uris() {
        let cwd = Path::new("/home/u");
        assert_eq!(resolve(cwd, Some("file:///tmp/a%20b".into())), b"/tmp/a b");
        assert_eq!(resolve(cwd, Some("file://localhost/etc".into())), b"/etc");
        assert_eq!(resolve(cwd, Some("file:///x/%zz".into())), b"/x/%zz");
    }
}
