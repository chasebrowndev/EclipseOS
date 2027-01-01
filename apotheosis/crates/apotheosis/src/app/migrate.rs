// SPDX-License-Identifier: AGPL-3.0-only
//! The foot migration offer (T-24 §5, T-10 §6).
//!
//! On start, when `foot/foot.ini` exists (under `XDG_CONFIG_HOME`, or `~/.config`) and no
//! user `apotheosis.kdl` does, a glass bar offers once to import it. Nothing is imported
//! silently and foot's file is never written. Either answer, import or decline, is remembered
//! by a marker in the state directory (`$XDG_STATE_HOME/apotheosis/foot-migration`, mode
//! 0600), so the bar never returns. File contents are never logged.
//!
//! The answer uses the same input guard and key rules as the consent bar (T-18 §3): the offer
//! owns the keyboard until answered, and Return and Space are refused.

use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use apoth_config::edit::Editor;
use apoth_config::fs::{Fs, RealFs};
use apoth_config::import::{Status, import_foot};
use apoth_config::load::default_input;
use apoth_config::types::Value;
use apoth_ui::bar::{BarKind, BarSpec, ButtonSpec, Key as BarKey};
use apoth_ui::tokens::size;
use apoth_ui::{TextRun, WidgetId};

use super::App;

/// The bar's headline. The bar is recognised by it while it is on screen.
pub(crate) const HEADLINE: &str = "Import your foot settings?";
/// Button index of "Import".
pub(crate) const IMPORT: usize = 0;
/// Button index of "Don't import" (also Escape).
pub(crate) const DECLINE: usize = 1;

/// The state marker's file name, under `$XDG_STATE_HOME/apotheosis/`.
const MARKER: &str = "foot-migration";

/// The environment the paths are resolved from (`HOME`, `XDG_CONFIG_HOME`, `XDG_STATE_HOME`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Env {
    pub(crate) home: Option<PathBuf>,
    pub(crate) xdg_config: Option<PathBuf>,
    pub(crate) xdg_state: Option<PathBuf>,
}

impl Env {
    pub(crate) fn from_process() -> Env {
        let get = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Env {
            home: get("HOME"),
            xdg_config: get("XDG_CONFIG_HOME"),
            xdg_state: get("XDG_STATE_HOME"),
        }
    }
}

/// Every path the offer reads or writes, for one environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Paths {
    /// `foot/foot.ini` (read only).
    pub(crate) foot: PathBuf,
    /// The user `apotheosis.kdl` the import writes: the loader's own choice (T-10 §2).
    pub(crate) target: PathBuf,
    /// The user `apotheosis.kdl` locations the loader reads; either one counts as "set up".
    pub(crate) user_files: [PathBuf; 2],
    /// The marker that remembers an answer.
    pub(crate) marker: PathBuf,
}

/// The paths for `env`, or `None` when no home is known (then nothing is offered: an answer
/// could not be remembered, so the bar could come back forever).
pub(crate) fn paths(fs: &dyn Fs, env: &Env) -> Option<Paths> {
    let home = env.home.as_deref()?;
    let config = env
        .xdg_config
        .clone()
        .unwrap_or_else(|| home.join(".config"));
    let state = env
        .xdg_state
        .clone()
        .unwrap_or_else(|| home.join(".local/state"));
    let target = default_input(fs, home, env.xdg_config.as_deref()).user?;
    Some(Paths {
        foot: config.join("foot/foot.ini"),
        target,
        user_files: [
            home.join(".config/eclipse/apotheosis.kdl"),
            config.join("apotheosis/apotheosis.kdl"),
        ],
        marker: state.join("apotheosis").join(MARKER),
    })
}

/// The show/don't-show decision (T-24 §5): offer only when foot's file exists, no user
/// `apotheosis.kdl` does and no answer has been remembered.
pub(crate) fn should_offer(foot_exists: bool, user_exists: bool, answered: bool) -> bool {
    foot_exists && !user_exists && !answered
}

/// Whether the offer is due for `p`. The foot and user files are read through `fs`; the
/// marker lives on disk beside the state it protects.
pub(crate) fn offered(fs: &dyn Fs, p: &Paths) -> bool {
    should_offer(
        fs.exists(&p.foot),
        p.user_files.iter().any(|f| fs.exists(f)),
        p.marker.exists(),
    )
}

/// Why an import did not write: the error kinds only, never file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportError {
    Read(ErrorKind),
    Parse,
    Write(ErrorKind),
}

/// Translate foot's file and merge it into the user file at `target`, never overwriting a
/// value the user already set (the `apoth config import foot` rule). foot's file is only read.
/// Returns the number of keys written.
pub(crate) fn import_foot_into(
    fs: &dyn Fs,
    foot: &Path,
    target: &Path,
) -> Result<usize, ImportError> {
    let text = fs
        .read_to_string(foot)
        .map_err(|e| ImportError::Read(e.kind()))?;
    let imp = import_foot(&text);
    let translated = Editor::parse(&imp.kdl).map_err(|_| ImportError::Parse)?;
    let mut settings: Vec<(&'static str, Value)> = Vec::new();
    for e in &imp.report {
        if e.status == Status::Unmapped {
            continue;
        }
        for t in &e.targets {
            if settings.iter().any(|(p, _)| p == t) {
                continue;
            }
            if let Ok(Some(v)) = translated.get(t) {
                settings.push((*t, v));
            }
        }
    }
    let old = match fs.read_to_string(target) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(ImportError::Read(e.kind())),
    };
    let mut ed = Editor::parse(&old).map_err(|_| ImportError::Parse)?;
    if old.trim().is_empty() {
        ed.ensure_version().map_err(|_| ImportError::Parse)?;
    }
    let mut written = 0;
    for (path, v) in &settings {
        if matches!(ed.get(path), Ok(Some(_))) {
            continue;
        }
        if ed.set(path, v).is_ok() {
            written += 1;
        }
    }
    let new = ed.text();
    if new != old {
        fs.write_atomic(target, &new)
            .map_err(|e| ImportError::Write(e.kind()))?;
    }
    Ok(written)
}

/// Remember an answer: an empty marker, created 0600 inside a 0700 directory. The marker's
/// presence is the answer; its one word says which.
pub(crate) fn remember(marker: &Path, word: &str) -> io::Result<()> {
    if let Some(dir) = marker.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(marker)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    writeln!(f, "{word}")
}

/// What an answer did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Imported this many keys; the caller reloads the configuration.
    Imported(usize),
    /// The import failed (the kind is logged); the answer is still remembered.
    Failed,
    Declined,
}

/// Settle an answer: import on [`IMPORT`], then remember the outcome so the bar never returns.
pub(crate) fn settle(fs: &dyn Fs, p: &Paths, button: usize) -> Answer {
    let (answer, word) = if button == IMPORT {
        match import_foot_into(fs, &p.foot, &p.target) {
            Ok(n) => {
                tracing::info!(keys = n, "foot settings imported");
                (Answer::Imported(n), "imported")
            }
            Err(e) => {
                tracing::warn!(error = ?e, "foot settings not imported");
                (Answer::Failed, "failed")
            }
        }
    } else {
        (Answer::Declined, "declined")
    };
    if remember(&p.marker, word).is_err() {
        tracing::warn!("cannot remember the foot import answer; the offer may return");
    }
    answer
}

/// The offer's bar: interface headline, a note that foot's file is kept, and two answers.
/// Escape declines. Both answers are explicit letters, never Return or Space.
pub(crate) fn offer_bar(id: WidgetId) -> BarSpec {
    BarSpec {
        id,
        kind: BarKind::Consent,
        headline: TextRun::interface(HEADLINE, size::BODY).strong(),
        detail: Some(TextRun::interface(
            "Keeps every value already set. foot.ini is not changed.",
            size::BODY_SMALL,
        )),
        buttons: vec![
            ButtonSpec {
                label: "Import".into(),
                key: BarKey::Char('i'),
                primary: true,
            },
            ButtonSpec {
                label: "Don't import".into(),
                key: BarKey::Char('n'),
                primary: false,
            },
        ],
        escape: Some(DECLINE),
        body: None,
    }
}

/// The offer's runtime state: the paths while an offer is pending, `None` otherwise.
#[derive(Default)]
pub(crate) struct Migrate {
    pending: Option<Paths>,
}

impl App {
    /// On start: offer the foot import when it is due (T-24 §5). Shows the bar.
    pub(super) fn start_migration(&mut self) {
        let fs = RealFs;
        self.migrate.pending = paths(&fs, &Env::from_process()).filter(|p| offered(&fs, p));
        if self.migrate.pending.is_some() {
            self.refresh_bar();
        }
    }

    /// The offer's bar while it is pending.
    pub(super) fn migration_bar(&self) -> Option<BarSpec> {
        self.migrate
            .pending
            .as_ref()
            .map(|_| offer_bar(self.windows()[0]))
    }

    /// True while the offer is the bar on screen: it then owns the keyboard (T-18 §3).
    pub(super) fn migration_showing(&self) -> bool {
        self.migrate.pending.is_some()
            && self
                .bar
                .as_ref()
                .is_some_and(|o| o.spec.headline.text == HEADLINE)
    }

    /// A key answers the offer once the input guard has passed. Return, Space and unknown
    /// keys are refused and the offer stays up.
    pub(super) fn answer_migration_key(&mut self, key: apoth_input::Key) {
        let Some(o) = &self.bar else { return };
        let age = o.shown_at.elapsed().as_millis() as u64;
        if let Some(button) = super::paste_answer(&o.spec, age, key) {
            self.answer_migration(button);
        }
    }

    /// Button `button` of the offer (key or click): import or decline, then remember it.
    pub(super) fn answer_migration(&mut self, button: usize) {
        let Some(p) = self.migrate.pending.take() else {
            return;
        };
        if let Answer::Imported(_) = settle(&RealFs, &p, button) {
            // The new file applies now; the watcher would also see it, this does not wait.
            self.start_reload();
        }
        self.refresh_bar();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_config::fs::MemFs;
    use apoth_input::{Key, Named};
    use apoth_ui::tokens::motion::CONSENT_GUARD_MS;
    use std::os::unix::fs::PermissionsExt;

    const HOME: &str = "/home/t";
    const FOOT_INI: &str = "[main]\nfont=Fira Code:size=10\npad=8x8\n[cursor]\nstyle=beam\n";

    /// A fresh directory for one test's marker (the marker lives on the real disk).
    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "apoth-migrate-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn env(xdg_config: Option<&str>, xdg_state: Option<&str>) -> Env {
        Env {
            home: Some(PathBuf::from(HOME)),
            xdg_config: xdg_config.map(PathBuf::from),
            xdg_state: xdg_state.map(PathBuf::from),
        }
    }

    /// Paths with the marker in `dir`, so no test touches the real state directory.
    fn paths_in(dir: &Path, foot: &str, target: &str) -> Paths {
        Paths {
            foot: PathBuf::from(foot),
            target: PathBuf::from(target),
            user_files: [
                PathBuf::from(format!("{HOME}/.config/eclipse/apotheosis.kdl")),
                PathBuf::from(format!("{HOME}/.config/apotheosis/apotheosis.kdl")),
            ],
            marker: dir.join("apotheosis").join(MARKER),
        }
    }

    #[test]
    fn decision_offers_only_when_foot_exists_and_nothing_is_set_up_or_answered() {
        assert!(should_offer(true, false, false));
        assert!(!should_offer(false, false, false), "no foot file, no bar");
        assert!(!should_offer(true, true, false), "a user file exists");
        assert!(!should_offer(true, false, true), "an answer is remembered");
        assert!(!should_offer(false, true, true));
    }

    #[test]
    fn offered_follows_the_files_and_the_marker() {
        let dir = scratch("offered");
        let p = paths_in(
            &dir,
            &format!("{HOME}/.config/foot/foot.ini"),
            &format!("{HOME}/.config/eclipse/apotheosis.kdl"),
        );
        let fs = MemFs::new().with(&p.foot, FOOT_INI);
        assert!(offered(&fs, &p), "foot present, nothing else");
        let fs_xdg = MemFs::new()
            .with(&p.foot, FOOT_INI)
            .with(&p.user_files[1], "version 1\n");
        assert!(!offered(&fs_xdg, &p), "the XDG user file counts as set up");
        let fs_none = MemFs::new();
        assert!(!offered(&fs_none, &p), "no foot file");
        remember(&p.marker, "declined").unwrap();
        assert!(!offered(&fs, &p), "remembered answer");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_honour_xdg_and_fall_back_to_home() {
        let fs = MemFs::new();
        let d = paths(&fs, &env(None, None)).unwrap();
        assert_eq!(d.foot, PathBuf::from("/home/t/.config/foot/foot.ini"));
        assert_eq!(
            d.target,
            PathBuf::from("/home/t/.config/eclipse/apotheosis.kdl")
        );
        assert_eq!(
            d.marker,
            PathBuf::from("/home/t/.local/state/apotheosis/foot-migration")
        );
        let x = paths(&fs, &env(Some("/x/cfg"), Some("/x/state"))).unwrap();
        assert_eq!(x.foot, PathBuf::from("/x/cfg/foot/foot.ini"));
        assert_eq!(
            x.marker,
            PathBuf::from("/x/state/apotheosis/foot-migration")
        );
        assert!(
            paths(
                &fs,
                &Env {
                    home: None,
                    xdg_config: None,
                    xdg_state: None
                }
            )
            .is_none(),
            "no home: nothing is offered, so an answer could not be kept"
        );
    }

    #[test]
    fn accept_imports_into_the_user_file_and_leaves_foot_alone() {
        let dir = scratch("accept");
        let foot = format!("{HOME}/.config/foot/foot.ini");
        let target = format!("{HOME}/.config/eclipse/apotheosis.kdl");
        let p = paths_in(&dir, &foot, &target);
        let fs = MemFs::new().with(&foot, FOOT_INI);
        assert!(offered(&fs, &p));
        let answer = settle(&fs, &p, IMPORT);
        let Answer::Imported(n) = answer else {
            panic!("expected an import, got {answer:?}");
        };
        assert!(n >= 2, "font and padding map: {n}");
        let written = fs.get(&target).expect("user file written");
        assert!(written.starts_with("version 1"), "{written}");
        assert!(written.contains("Fira Code"), "{written}");
        assert_eq!(
            fs.get(&foot).as_deref(),
            Some(FOOT_INI),
            "foot is never modified"
        );
        assert!(p.marker.exists(), "the answer is remembered");
        assert!(!offered(&fs, &p), "the bar never returns after an import");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accept_keeps_values_the_user_already_set() {
        let dir = scratch("keep");
        let foot = format!("{HOME}/.config/foot/foot.ini");
        let target = format!("{HOME}/.config/eclipse/apotheosis.kdl");
        let p = paths_in(&dir, &foot, &target);
        let user = "version 1\nfont {\n    family \"Mine\"\n}\n";
        let fs = MemFs::new().with(&foot, FOOT_INI).with(&target, user);
        let _ = settle(&fs, &p, IMPORT);
        let written = fs.get(&target).unwrap();
        assert!(
            written.contains("Mine"),
            "the user's value stays: {written}"
        );
        assert!(!written.contains("Fira Code"), "{written}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decline_writes_nothing_and_remembers_the_answer() {
        let dir = scratch("decline");
        let foot = format!("{HOME}/.config/foot/foot.ini");
        let target = format!("{HOME}/.config/eclipse/apotheosis.kdl");
        let p = paths_in(&dir, &foot, &target);
        let fs = MemFs::new().with(&foot, FOOT_INI);
        assert_eq!(settle(&fs, &p, DECLINE), Answer::Declined);
        assert!(
            fs.get(&target).is_none(),
            "nothing imported silently or on decline"
        );
        assert!(p.marker.exists());
        assert!(!offered(&fs, &p), "a decline is remembered");
        let mode = std::fs::metadata(&p.marker).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the marker is private");
        let dir_mode = std::fs::metadata(p.marker.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_import_is_still_remembered() {
        let dir = scratch("failed");
        let foot = format!("{HOME}/.config/foot/foot.ini");
        let target = format!("{HOME}/.config/eclipse/apotheosis.kdl");
        let p = paths_in(&dir, &foot, &target);
        let fs = MemFs::new();
        assert_eq!(settle(&fs, &p, IMPORT), Answer::Failed);
        assert!(
            !offered(&fs, &p),
            "a failed import does not bring the bar back"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_writes_nothing_when_foot_has_nothing_to_translate() {
        let fs = MemFs::new().with("/f/foot.ini", "[unknown]\nzzz=1\n");
        let n = import_foot_into(
            &fs,
            Path::new("/f/foot.ini"),
            Path::new("/u/apotheosis.kdl"),
        );
        assert_eq!(n, Ok(0));
        assert_eq!(fs.get("/u/apotheosis.kdl").as_deref(), Some("version 1\n"));
    }

    #[test]
    fn the_offer_bar_is_recognised_and_its_answers_are_letters_and_escape() {
        let spec = offer_bar(WidgetId(1));
        assert_eq!(spec.headline.text, HEADLINE);
        assert_eq!(spec.buttons.len(), 2);
        assert!(spec.buttons[IMPORT].primary);
        assert_eq!(spec.escape, Some(DECLINE));
        let ch = Key::Char;
        let guard = CONSENT_GUARD_MS;
        assert_eq!(
            super::super::paste_answer(&spec, guard - 1, ch('i')),
            None,
            "in flight"
        );
        assert_eq!(
            super::super::paste_answer(&spec, 0, ch('i')),
            None,
            "in flight"
        );
        assert_eq!(
            super::super::paste_answer(&spec, guard, ch('i')),
            Some(IMPORT)
        );
        assert_eq!(
            super::super::paste_answer(&spec, guard, ch('I')),
            Some(IMPORT)
        );
        assert_eq!(
            super::super::paste_answer(&spec, guard, ch('n')),
            Some(DECLINE)
        );
        assert_eq!(
            super::super::paste_answer(&spec, guard, Key::Named(Named::Escape)),
            Some(DECLINE)
        );
        assert_eq!(
            super::super::paste_answer(&spec, guard, Key::Named(Named::Enter)),
            None
        );
        assert_eq!(super::super::paste_answer(&spec, guard, ch(' ')), None);
        assert_eq!(super::super::paste_answer(&spec, guard, ch('x')), None);
    }
}
