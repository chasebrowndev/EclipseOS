// SPDX-License-Identifier: AGPL-3.0-only
//! When to tell the human that updates are waiting (ADR 0085 amendment).
//!
//! An EclipseOS release or a security fix is announced as soon as a check sees
//! it, once. Anything else is a reminder, at most once per chosen interval.
//! "Off" silences both.
//!
//! Security fixes come from the Arch security tracker's public list, fetched
//! whole so the request says nothing about what is installed. The tracker does
//! not cover every fix; one it misses falls back to the reminder.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use zbus::blocking::{Connection, Proxy};

use crate::updates::{is_eclipse, PendingPkg, Runner};

const ADVISORIES: &str = "https://security.archlinux.org/issues/all.json";
const FETCH_TIMEOUT: Duration = Duration::from_secs(90);
const VERCMP_TIMEOUT: Duration = Duration::from_secs(10);
/// An advisory can be published after its package, so an unchanged pending
/// list is still asked about again.
const ADVISORY_REFRESH: Duration = Duration::from_secs(6 * 60 * 60);

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What has been announced, kept across restarts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct State {
    /// Unix seconds of the last notification of either kind.
    pub last: u64,
    /// `name=version` of every release or security fix already announced.
    pub told: BTreeSet<String>,
}

impl State {
    fn parse(text: &str) -> State {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        State {
            last: v["last"].as_u64().unwrap_or(0),
            told: v["told"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect(),
        }
    }

    fn render(&self) -> String {
        json!({ "last": self.last, "told": self.told }).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub summary: String,
    pub body: String,
}

fn id(p: &PendingPkg) -> String {
    format!("{}={}", p.name, p.new)
}

/// What to say now, if anything, and the state to keep once it has been said.
/// `security` names the pending packages that fix an advisory.
pub fn decide(
    pending: &[PendingPkg],
    security: &BTreeSet<String>,
    state: &State,
    now: u64,
    every: Duration,
) -> Option<(Notice, State)> {
    if pending.is_empty() {
        return None;
    }
    let fresh = |p: &&PendingPkg| !state.told.contains(&id(p));
    let release = pending.iter().filter(fresh).any(|p| is_eclipse(&p.name));
    let fixes = pending
        .iter()
        .filter(fresh)
        .filter(|p| security.contains(&p.name))
        .count();
    let due = state.last > now || now - state.last >= every.as_secs();
    if !release && fixes == 0 && !due {
        return None;
    }

    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let (summary, body) = if release {
        let body = if fixes > 0 {
            "A new release and security fixes are ready."
        } else {
            "A new release is ready."
        };
        ("EclipseOS update available", body.to_owned())
    } else if fixes > 0 {
        (
            "Security update available",
            count(
                fixes,
                "package has a security fix.",
                "packages have security fixes.",
            ),
        )
    } else {
        (
            "Updates available",
            count(
                pending.len(),
                "package can be updated.",
                "packages can be updated.",
            ),
        )
    };

    // Only what is still pending is remembered, so the set cannot grow without
    // end, and a failed advisory fetch does not forget what was said.
    let still: BTreeSet<String> = pending.iter().map(id).collect();
    let mut told: BTreeSet<String> = state.told.intersection(&still).cloned().collect();
    told.extend(
        pending
            .iter()
            .filter(|p| is_eclipse(&p.name) || security.contains(&p.name))
            .map(id),
    );
    Some((
        Notice {
            summary: summary.to_owned(),
            body,
        },
        State { last: now, told },
    ))
}

/// The pending packages whose upgrade crosses an advisory's fixed version:
/// `old < fixed <= new`. `None` if the advisory list could not be read.
fn security_fixes(runner: &dyn Runner, pending: &[PendingPkg]) -> Option<BTreeSet<String>> {
    let argv = [
        "curl",
        "--fail",
        "--silent",
        "--location",
        "--proto",
        "=https",
        "--max-time",
        "60",
        "--max-filesize",
        "33554432",
        ADVISORIES,
    ]
    .map(str::to_owned);
    let got = runner.capture(&argv, FETCH_TIMEOUT).ok()?;
    if got.code != Some(0) {
        return None;
    }
    let advisories: Value = serde_json::from_str(&got.stdout).ok()?;
    let mut fixed: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for a in advisories.as_array()? {
        let Some(version) = a["fixed"].as_str() else {
            continue;
        };
        for name in a["packages"].as_array().into_iter().flatten() {
            if let Some(name) = name.as_str() {
                fixed.entry(name).or_default().insert(version);
            }
        }
    }
    let cmp = |a: &str, b: &str| -> Option<i32> {
        let argv = ["vercmp", a, b].map(str::to_owned);
        runner
            .capture(&argv, VERCMP_TIMEOUT)
            .ok()?
            .stdout
            .trim()
            .parse()
            .ok()
    };
    Some(
        pending
            .iter()
            .filter(|p| {
                fixed.get(p.name.as_str()).is_some_and(|versions| {
                    versions.iter().any(|v| {
                        // A version is data from the network: never an option.
                        !v.starts_with('-')
                            && cmp(&p.old, v).is_some_and(|c| c < 0)
                            && cmp(&p.new, v).is_some_and(|c| c >= 0)
                    })
                })
            })
            .map(|p| p.name.clone())
            .collect(),
    )
}

fn state_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("eclipse/update-notify.json"))
}

type Looked = (Vec<PendingPkg>, Instant, BTreeSet<String>);

/// The sending half: remembers what was said, asks about advisories, and posts
/// the toast whose click opens the update page.
#[derive(Default)]
pub struct Announcer {
    every: Option<Duration>,
    looked: Option<Looked>,
    bus: Option<(Connection, Arc<Mutex<Vec<u32>>>)>,
}

impl Announcer {
    /// `None` is off. Returns whether the setting changed.
    pub fn set_every(&mut self, every: Option<Duration>) -> bool {
        std::mem::replace(&mut self.every, every) != every
    }

    pub fn consider(&mut self, runner: &dyn Runner, pending: &[PendingPkg]) {
        let Some(every) = self.every else { return };
        let Some(path) = state_path() else { return };
        let security = self.security(runner, pending);
        let state = std::fs::read_to_string(&path)
            .map(|t| State::parse(&t))
            .unwrap_or_default();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let Some((notice, next)) = decide(pending, &security, &state, now, every) else {
            return;
        };
        // Nothing is recorded unless the toast was accepted, so a check made
        // before the notification daemon is up tries again.
        if let Err(e) = self.send(&notice) {
            eprintln!("eclipse-updates: notification not sent: {e}");
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, next.render()) {
            eprintln!("eclipse-updates: notification state not saved: {:?}", e.kind());
        }
    }

    fn security(&mut self, runner: &dyn Runner, pending: &[PendingPkg]) -> BTreeSet<String> {
        if pending.iter().all(|p| is_eclipse(&p.name)) {
            return BTreeSet::new();
        }
        if let Some((list, at, found)) = &self.looked {
            if list.as_slice() == pending && at.elapsed() < ADVISORY_REFRESH {
                return found.clone();
            }
        }
        match security_fixes(runner, pending) {
            Some(found) => {
                self.looked = Some((pending.to_vec(), Instant::now(), found.clone()));
                found
            }
            None => BTreeSet::new(),
        }
    }

    fn send(&mut self, notice: &Notice) -> zbus::Result<()> {
        if self.bus.is_none() {
            let conn = Connection::session()?;
            let ours = Arc::new(Mutex::new(Vec::new()));
            listen(&conn, Arc::clone(&ours))?;
            self.bus = Some((conn, ours));
        }
        let Some((conn, ours)) = &self.bus else {
            return Ok(());
        };
        let proxy = Proxy::new(conn, DEST, PATH, DEST)?;
        let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
        // Held across the call so a click cannot arrive before the id is known.
        let mut ids = ours.lock().unwrap_or_else(|e| e.into_inner());
        let id: u32 = proxy.call(
            "Notify",
            &(
                "EclipseOS",
                0u32,
                "system-software-update",
                notice.summary.as_str(),
                notice.body.as_str(),
                vec!["default", "Open"],
                hints,
                -1i32,
            ),
        )?;
        ids.push(id);
        Ok(())
    }
}

/// Watches for a click on one of our toasts. Subscribed before anything is
/// sent.
fn listen(conn: &Connection, ours: Arc<Mutex<Vec<u32>>>) -> zbus::Result<()> {
    let proxy = Proxy::new(conn, DEST, PATH, DEST)?;
    let clicks = proxy.receive_signal("ActionInvoked")?;
    thread::Builder::new()
        .name("eclipse-update-click".into())
        .spawn(move || {
            for signal in clicks {
                let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let known = ours.lock().unwrap_or_else(|e| e.into_inner()).contains(&id);
                if known && action == "default" {
                    open_settings();
                }
            }
        })?;
    Ok(())
}

/// The update page, in its own scope: an upgrade started there must not die
/// with the bar.
fn open_settings() {
    let argv = crate::app_scope::wrap(
        "ec-settings",
        vec!["ec-settings".to_owned(), "overview".to_owned()],
    );
    let Some((program, args)) = argv.split_first() else {
        return;
    };
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("eclipse-updates: Settings not started: {:?}", e.kind()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::{Captured, RunError};

    const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);
    const NOW: u64 = 2_000_000_000;

    fn pkg(name: &str, old: &str, new: &str) -> PendingPkg {
        PendingPkg {
            name: name.into(),
            old: old.into(),
            new: new.into(),
        }
    }

    fn said(at: u64) -> State {
        State {
            last: at,
            told: BTreeSet::new(),
        }
    }

    #[test]
    fn system_updates_wait_for_the_interval() {
        let p = [pkg("glibc", "1", "2")];
        let none = BTreeSet::new();
        assert!(decide(&p, &none, &said(NOW - 60), NOW, WEEK).is_none());
        let (n, next) = decide(&p, &none, &said(NOW - WEEK.as_secs()), NOW, WEEK).unwrap();
        assert_eq!(n.summary, "Updates available");
        assert_eq!(next.last, NOW);
        assert!(decide(&[], &none, &State::default(), NOW, WEEK).is_none());
    }

    #[test]
    fn a_release_is_told_at_once_and_only_once() {
        let p = [pkg("eclipseos-abyss", "0.5.0-1", "0.5.1-1")];
        let none = BTreeSet::new();
        let (n, next) = decide(&p, &none, &said(NOW - 60), NOW, WEEK).unwrap();
        assert_eq!(n.summary, "EclipseOS update available");
        assert!(decide(&p, &none, &next, NOW + 1800, WEEK).is_none());
        let newer = [pkg("eclipseos-abyss", "0.5.0-1", "0.5.2-1")];
        assert!(decide(&newer, &none, &next, NOW + 1800, WEEK).is_some());
    }

    #[test]
    fn a_security_fix_is_told_at_once_and_survives_a_failed_fetch() {
        let p = [pkg("openssl", "1", "2")];
        let fix = BTreeSet::from(["openssl".to_owned()]);
        let (n, next) = decide(&p, &fix, &said(NOW - 60), NOW, WEEK).unwrap();
        assert_eq!(n.summary, "Security update available");
        let (_, later) = decide(&p, &BTreeSet::new(), &next, NOW + WEEK.as_secs(), WEEK).unwrap();
        assert!(decide(&p, &fix, &later, NOW + WEEK.as_secs() + 1, WEEK).is_none());
    }

    #[test]
    fn state_round_trips_and_junk_is_empty() {
        let s = State {
            last: 7,
            told: BTreeSet::from(["a=1".to_owned()]),
        };
        assert_eq!(State::parse(&s.render()), s);
        assert_eq!(State::parse("not json"), State::default());
    }

    struct Tracker;

    impl Runner for Tracker {
        fn capture(&self, argv: &[String], _: Duration) -> Result<Captured, RunError> {
            let stdout = match argv[0].as_str() {
                "curl" => r#"[{"packages":["openssl"],"fixed":"3"},
                              {"packages":["zlib"],"fixed":null},
                              {"packages":["curl"],"fixed":"1"}]"#
                    .to_owned(),
                _ => {
                    let n = |s: &str| s.parse::<i32>().unwrap();
                    (n(&argv[1]) - n(&argv[2])).signum().to_string()
                }
            };
            Ok(Captured {
                code: Some(0),
                stdout,
            })
        }

        fn stream(
            &self,
            _: &[String],
            _: Duration,
            _: &mut dyn FnMut(&str),
        ) -> Result<Option<i32>, RunError> {
            Ok(None)
        }
    }

    #[test]
    fn only_an_upgrade_that_crosses_the_fix_counts() {
        let p = [
            pkg("openssl", "2", "3"),
            pkg("zlib", "1", "2"),
            pkg("curl", "2", "3"),
        ];
        assert_eq!(
            security_fixes(&Tracker, &p),
            Some(BTreeSet::from(["openssl".to_owned()]))
        );
    }
}
