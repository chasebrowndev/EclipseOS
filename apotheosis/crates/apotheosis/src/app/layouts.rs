// SPDX-License-Identifier: AGPL-3.0-only
//! Named layouts (T-13 §6): `layout.apply`, `layout.save`, `session.save`, `session.restore`,
//! `--layout NAME` at startup and `launch --layout` (T-12 §5), and `tab.reopen-closed`'s
//! tab.
//!
//! A layout is one KDL file per name in `~/.config/eclipse/layouts/NAME.kdl` (or
//! `$XDG_CONFIG_HOME/apotheosis/layouts/` where only the XDG config exists). The file holds
//! `layout "NAME" { tab … }` blocks, read by `apoth_mux::parse_layouts` (the grammar the mux
//! pins; T-13 §6 leaves it open). Files cross a trust boundary: the size cap and the parser's
//! limits apply, and no error carries file content.
//!
//! Spawn: a layout that carries any command argv is class `spawn` (T-11 §1). The socket gate
//! sees that through [`App::layout_has_argv`] and asks the same question of the peer as for
//! any other spawn; a bind or palette action is the user's own choice, as with `pane.split`.

use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use apoth_mux::{LayoutSpec, MAX_INPUT_BYTES, parse_layouts, write_layouts};

use super::App;
use crate::pane::PaneKey;

/// Longest layout name: a file name, so a plain token.
pub(super) const MAX_LAYOUT_NAME: usize = 64;
/// The name `session.save` and `session.restore` use without one.
pub(super) const SESSION_NAME: &str = "session";

/// Is `name` a layout name that is also a safe file name?
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_LAYOUT_NAME
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The directory of layout files for this user.
pub(crate) fn layouts_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let eclipse = home.join(".config/eclipse");
    if eclipse.is_dir() {
        return Some(eclipse.join("layouts"));
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dir = xdg.join("apotheosis");
    if dir.is_dir() {
        return Some(dir.join("layouts"));
    }
    Some(eclipse.join("layouts"))
}

/// The layout called `name` in `dir`. Errors are fixed phrases, never file content.
pub(crate) fn load_from(dir: &Path, name: &str) -> Result<LayoutSpec, &'static str> {
    if !valid_name(name) {
        return Err("not a layout name");
    }
    let file =
        std::fs::File::open(dir.join(format!("{name}.kdl"))).map_err(|_| "no such layout")?;
    let mut src = String::new();
    file.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_string(&mut src)
        .map_err(|_| "the layout file cannot be read")?;
    if src.len() > MAX_INPUT_BYTES {
        return Err("the layout file is too large");
    }
    let layouts = parse_layouts(&src).map_err(|e| {
        tracing::warn!(line = e.line, "layout file does not parse");
        "the layout file does not parse"
    })?;
    layouts
        .into_iter()
        .find(|l| l.name == name)
        .ok_or("the file holds no layout of that name")
}

/// Write `spec` as `dir/NAME.kdl`: a temp file (0600), fsync, rename over the old file.
pub(crate) fn save_to(dir: &Path, name: &str, spec: &LayoutSpec) -> Result<(), &'static str> {
    if !valid_name(name) {
        return Err("not a layout name");
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|_| "cannot create the layouts directory")?;
    let text = write_layouts(std::slice::from_ref(spec));
    let tmp = dir.join(format!(".{name}.kdl.tmp"));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|_| "cannot write the layout file")?;
        f.write_all(text.as_bytes())
            .and_then(|()| f.sync_all())
            .map_err(|_| "cannot write the layout file")?;
    }
    std::fs::rename(&tmp, dir.join(format!("{name}.kdl"))).map_err(|_| "cannot save the layout")
}

/// The layout called `name` from the user's directory.
pub(crate) fn load(name: &str) -> Result<LayoutSpec, &'static str> {
    load_from(&layouts_dir().ok_or("no home directory")?, name)
}

impl App {
    /// Does layout `name` carry any command argv? `None` when it cannot be read (the gate then
    /// treats it as spawning, the strict answer).
    pub(super) fn layout_has_argv(&self, name: &str) -> Option<bool> {
        load(name).ok().map(|l| l.has_command())
    }

    /// `layout.apply {name}` from the user's directory. The first pane made, if any.
    pub(super) fn apply_named(&mut self, name: &str) -> Option<PaneKey> {
        match load(name) {
            Ok(spec) => self.apply_spec(&spec),
            Err(why) => {
                tracing::info!(why, "layout.apply not run");
                None
            }
        }
    }

    /// `layout.save {name}`: the live tabs of this window, as a layout file.
    pub(super) fn save_named(&self, name: &str) {
        let Ok(dir) = layouts_dir().ok_or("no home directory") else {
            tracing::info!("layout.save not run: no home directory");
            return;
        };
        let Ok(spec) = self.session.capture_layout(self.mux_win, name) else {
            tracing::info!("layout.save not run: no window");
            return;
        };
        match save_to(&dir, name, &spec) {
            Ok(()) => tracing::info!(tabs = spec.tabs.len(), "layout saved"),
            Err(why) => tracing::info!(why, "layout.save not run"),
        }
    }

    /// Create a layout's tabs in this window and start their panes. The first pane of the
    /// first tab is returned (`None` when the layout could not be applied; nothing is made).
    pub(super) fn apply_spec(&mut self, spec: &LayoutSpec) -> Option<PaneKey> {
        let tabs = match self.session.apply_layout(self.mux_win, spec, |_, _| ()) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = ?e, "layout not applied");
                return None;
            }
        };
        let mut panes = Vec::new();
        for t in &tabs {
            if let Some(tab) = self.session.tab(*t) {
                panes.extend(tab.panes());
            }
        }
        let mut first = None;
        for pid in panes {
            let Some(meta) = self.session.pane(pid) else {
                continue;
            };
            let ps = meta.spec.clone();
            let argv = (!ps.argv.is_empty()).then(|| ps.argv.clone());
            let cwd = ps
                .cwd
                .as_deref()
                .map(PathBuf::from)
                .or_else(|| self.inherited_cwd());
            let Some((argv, cwd, env)) = self.with_profile(ps.profile.as_deref(), argv, cwd) else {
                let _ = self.session.close_pane(pid);
                continue;
            };
            self.finish_new_pane(pid, argv, cwd, env);
            if let Some(p) = ps.profile.as_deref() {
                self.set_explicit_profile(pid, p);
            }
            if self.panes.contains_key(&pid) {
                first.get_or_insert(pid);
            }
        }
        first
    }

    /// `--layout NAME` at startup: the window's first pane was made with the window, and is
    /// dropped once the layout's tabs exist. `hold` is the launch's `--hold`. If the layout
    /// cannot be applied the window keeps its shell.
    pub(super) fn startup_layout(
        &mut self,
        name: &str,
        initial: PaneKey,
        dims: (usize, usize),
        hold: bool,
    ) {
        self.extra.launch_hold = hold;
        let first = load(name).ok().and_then(|s| self.apply_spec(&s));
        self.extra.launch_hold = false;
        match first {
            Some(f) => {
                let _ = self.session.close_pane(initial);
                self.first_pane = f;
            }
            None => {
                tracing::warn!("layout not applied at startup; starting a shell");
                match self.spawn_pane(initial, dims, None, None, Vec::new()) {
                    Ok(p) => {
                        self.panes.insert(initial, p);
                    }
                    Err(why) => tracing::warn!(%why, "cannot start a pane"),
                }
            }
        }
    }

    /// Keep the tab about to close, for `tab.reopen-closed`.
    pub(super) fn remember_tab(&mut self, tid: apoth_mux::TabId) {
        if let Ok(spec) = self.session.capture_tab(tid) {
            self.extra.remember_closed(spec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_mux::{Session, Size, TabSpec};

    fn dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let d = std::env::temp_dir().join(format!(
            "apoth-layouts-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sample() -> LayoutSpec {
        let src = r#"layout "dev" {
    tab "code" {
        split "h" ratio=500000 {
            pane cwd="/src" { argv "nvim" "." }
            pane
        }
    }
}"#;
        parse_layouts(src).unwrap().remove(0)
    }

    #[test]
    fn names_are_plain_file_names() {
        assert!(valid_name("dev"));
        assert!(valid_name("work-2.v1_x"));
        assert!(!valid_name(""));
        assert!(!valid_name(".hidden"));
        assert!(!valid_name("../etc"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name("a b"));
        assert!(!valid_name(&"x".repeat(MAX_LAYOUT_NAME + 1)));
    }

    #[test]
    fn save_then_load_round_trips_and_reports_argv() {
        let d = dir("roundtrip");
        let spec = sample();
        save_to(&d, "dev", &spec).unwrap();
        assert!(
            std::fs::read_to_string(d.join("dev.kdl"))
                .unwrap()
                .contains("nvim")
        );
        let back = load_from(&d, "dev").unwrap();
        assert_eq!(back, spec);
        assert!(back.has_command());
        // Overwriting is atomic: the old file is replaced, no temp is left behind.
        save_to(&d, "dev", &spec).unwrap();
        assert!(!d.join(".dev.kdl.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_or_bad_file_is_a_fixed_phrase() {
        let d = dir("bad");
        assert_eq!(load_from(&d, "nope"), Err("no such layout"));
        assert_eq!(load_from(&d, "../x"), Err("not a layout name"));
        std::fs::write(
            d.join("junk.kdl"),
            "layout \"junk\" { tab { split \"q\" {} } }",
        )
        .unwrap();
        assert!(load_from(&d, "junk").is_err());
        std::fs::write(d.join("other.kdl"), "layout \"other\" { tab { pane } }").unwrap();
        assert_eq!(
            load_from(&d, "dev"),
            Err("no such layout"),
            "a file names its layouts, not its own"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_layout_without_argv_is_not_spawn() {
        let plain = parse_layouts("layout \"p\" { tab { pane } }")
            .unwrap()
            .remove(0);
        assert!(!plain.has_command());
    }

    #[test]
    fn a_saved_tab_round_trips_through_the_session() {
        // What `tab.reopen-closed` restores is the tab `capture_tab` kept.
        let mut s: Session<()> = Session::new("main");
        let (w, t0, _) = s.new_window(Size { cols: 80, rows: 24 }, None, Default::default(), ());
        s.apply_layout(w, &sample(), |_, _| ()).unwrap();
        let kept: TabSpec = s.capture_tab(t0).unwrap();
        let spec = LayoutSpec {
            name: String::new(),
            tabs: vec![kept.clone()],
        };
        assert_eq!(spec.tabs[0], kept);
        spec.validate().unwrap();
    }
}
