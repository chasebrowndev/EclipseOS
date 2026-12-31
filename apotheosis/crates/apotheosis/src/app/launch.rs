// SPDX-License-Identifier: AGPL-3.0-only
//! The `launch` action (AUTOMATION-09, T-13 §3-§4): a tab, window, split, overlay pane or
//! background process, with cwd policy, environment, stdin source, hold, title and split
//! location.
//!
//! Each launch type accepts only the options it can honour. Anything else is refused before
//! anything starts, so a refused launch has no effect. The clipboard-writer type is refused
//! until its stream is decided (reported gap). Launch content is never logged.

use std::path::PathBuf;

use apoth_action::Argv;
use apoth_action::enums::{CwdPolicy, LaunchType, Source, SplitDir};
use apoth_proto::ErrorCode;

use super::App;
use super::extra::MAX_PIN_TITLE;
use super::take::{TextSink, TextSource};
use super::{clip, split_dir};

/// Environment variables a launch may not set: the pane sets its own identity and terminal.
const RESERVED_ENV: &[&str] = &[
    "TERM",
    "COLORTERM",
    "TERMINFO",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
];

/// The `launch` arguments, as the grammar gives them.
#[derive(Debug)]
pub(crate) struct LaunchReq {
    pub(crate) kind: LaunchType,
    pub(crate) cwd: Option<CwdPolicy>,
    pub(crate) workdir: Option<String>,
    pub(crate) env: Vec<String>,
    pub(crate) stdin: Option<Source>,
    pub(crate) hold: bool,
    pub(crate) location: Option<SplitDir>,
    pub(crate) bias: Option<u32>,
    pub(crate) profile: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) argv: Option<Argv>,
}

/// Which optional arguments a launch type takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Takes {
    pub(crate) env: bool,
    pub(crate) stdin: bool,
    pub(crate) hold: bool,
    pub(crate) title: bool,
    pub(crate) location: bool,
    pub(crate) profile: bool,
    pub(crate) argv_required: bool,
}

/// The options each launch type honours (pure table; see the module docs).
pub(crate) fn takes(kind: LaunchType) -> Option<Takes> {
    let pane = Takes {
        env: true,
        stdin: false,
        hold: true,
        title: true,
        location: false,
        profile: true,
        argv_required: false,
    };
    Some(match kind {
        LaunchType::Tab | LaunchType::Overlay => pane,
        LaunchType::Split => Takes {
            location: true,
            ..pane
        },
        LaunchType::Window => Takes {
            env: false,
            stdin: false,
            hold: false,
            title: false,
            location: false,
            profile: true,
            argv_required: false,
        },
        LaunchType::Background => Takes {
            env: false,
            stdin: true,
            hold: false,
            title: false,
            location: false,
            profile: false,
            argv_required: true,
        },
        LaunchType::Clipboard => return None,
    })
}

/// Which of the optional arguments of `r` the type does not take; `None` when all are
/// accepted. The bias is never taken: a split is always half (MUX-19).
pub(crate) fn unsupported(r: &LaunchReq, t: Takes) -> Option<&'static str> {
    if r.bias.is_some() {
        return Some("bias");
    }
    if !t.env && !r.env.is_empty() {
        return Some("env");
    }
    if !t.stdin && r.stdin.is_some() {
        return Some("stdin");
    }
    if !t.hold && r.hold {
        return Some("hold");
    }
    if !t.title && r.title.is_some() {
        return Some("title");
    }
    if !t.location && r.location.is_some() {
        return Some("location");
    }
    if !t.profile && r.profile.is_some() {
        return Some("profile");
    }
    if t.argv_required && r.argv.is_none() {
        return Some("argv");
    }
    None
}

/// Why `r` cannot start, from its arguments alone (no app state): an unbuilt type, an option
/// the type does not take, or a malformed environment entry. The socket reports it; a bind
/// only logs it. `None` when the launch may proceed to the checks that need the app.
pub(crate) fn refusal(r: &LaunchReq) -> Option<(ErrorCode, String)> {
    let Some(t) = takes(r.kind) else {
        return Some((
            ErrorCode::Unsupported,
            format!("launch {} is not built yet", r.kind.as_str()),
        ));
    };
    if let Some(what) = unsupported(r, t) {
        return Some((
            ErrorCode::Unsupported,
            format!("launch {} does not take {what}", r.kind.as_str()),
        ));
    }
    if env_pairs(&r.env).is_none() {
        return Some((ErrorCode::BadRequest, "bad environment entry".to_owned()));
    }
    None
}

/// `KEY=VALUE` entries as pairs, minus the reserved names. `None` when an entry has no `=`,
/// an empty or non-identifier name. Returns the pairs and how many reserved names were
/// dropped.
pub(crate) fn env_pairs(entries: &[String]) -> Option<(Vec<(String, String)>, usize)> {
    let mut out = Vec::with_capacity(entries.len());
    let mut dropped = 0;
    for e in entries {
        let (k, v) = e.split_once('=')?;
        let ident = !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ident {
            return None;
        }
        if k.starts_with("APOTHEOSIS_") || RESERVED_ENV.contains(&k) {
            dropped += 1;
            continue;
        }
        out.push((k.to_owned(), v.to_owned()));
    }
    Some((out, dropped))
}

impl App {
    /// Run a `launch` action. A refusal starts nothing and is recorded for the caller (the
    /// socket answers `action.run` with it; a bind only logs it).
    pub(super) fn launch_action(&mut self, r: LaunchReq) {
        self.launch_refusal = None;
        let kind = r.kind;
        if let Some((code, why)) = refusal(&r) {
            tracing::info!(kind = kind.as_str(), "launch refused: arguments");
            self.launch_refusal = Some((code, why));
            return;
        }
        let env = match env_pairs(&r.env) {
            Some((pairs, dropped)) => {
                if dropped > 0 {
                    tracing::info!(dropped, "launch: reserved environment names dropped");
                }
                pairs
            }
            None => return,
        };
        let Some(cwd) = self.launch_cwd(r.cwd, r.workdir.as_deref()) else {
            tracing::info!(
                kind = kind.as_str(),
                "launch refused: bad working directory"
            );
            self.launch_refusal = Some((ErrorCode::BadRequest, "bad working directory".to_owned()));
            return;
        };
        let argv = match r.argv.as_ref() {
            Some(a) => match self.expand_argv(a).filter(|v| !v.is_empty()) {
                Some(v) => Some(v),
                None => {
                    tracing::info!(kind = kind.as_str(), "launch refused: bad argv");
                    self.launch_refusal = Some((ErrorCode::BadRequest, "bad argv".to_owned()));
                    return;
                }
            },
            None => None,
        };
        match kind {
            LaunchType::Window => self.spawn_window(argv, cwd, r.profile),
            LaunchType::Background => match r.stdin {
                Some(src) => {
                    let argv = argv.unwrap_or_default();
                    self.take_text(TextSource::of(src), TextSink::Command { argv, cwd });
                }
                None => self.spawn_command(argv.unwrap_or_default(), cwd, None),
            },
            LaunchType::Tab | LaunchType::Split | LaunchType::Overlay => {
                let Some((argv, cwd, profile_env)) =
                    self.with_profile(r.profile.as_deref(), argv, cwd)
                else {
                    return;
                };
                let env: Vec<(String, String)> = env.into_iter().chain(profile_env).collect();
                let title = r.title.map(|t| clip(&t, MAX_PIN_TITLE).to_owned());
                let hold = r.hold;
                let id = self.extra_hold_scope(hold, |app| match kind {
                    LaunchType::Split => {
                        let dir = split_dir(r.location.unwrap_or(SplitDir::Right));
                        app.split(dir, argv, cwd, env)
                    }
                    LaunchType::Overlay => app.float(argv, cwd, env),
                    _ => app.new_tab_with(argv, cwd, env),
                });
                if let (Some(id), Some(title)) = (id, title.as_deref()) {
                    self.set_pinned_title(Some(id), Some(title));
                }
            }
            LaunchType::Clipboard => {}
        }
    }

    /// The working directory a launch starts in: an explicit `workdir`, else the cwd policy.
    /// `Home` is `$HOME`; `LastReported` is the focused pane's OSC 7 directory, else the
    /// inherited one. `None` when the explicit path is not absolute.
    fn launch_cwd(
        &self,
        policy: Option<CwdPolicy>,
        workdir: Option<&str>,
    ) -> Option<Option<PathBuf>> {
        if let Some(w) = workdir {
            let p = PathBuf::from(w);
            return p.is_absolute().then_some(Some(p));
        }
        Some(match policy {
            Some(CwdPolicy::Home) => std::env::var_os("HOME").map(PathBuf::from),
            Some(CwdPolicy::LastReported) => self
                .focused()
                .and_then(|id| self.panes.get(&id))
                .and_then(|p| p.cwd.clone())
                .or_else(|| self.inherited_cwd()),
            Some(CwdPolicy::Current) | None => self.inherited_cwd(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_action::ArgvElem;

    fn req(kind: LaunchType) -> LaunchReq {
        LaunchReq {
            kind,
            cwd: None,
            workdir: None,
            env: Vec::new(),
            stdin: None,
            hold: false,
            location: None,
            bias: None,
            profile: None,
            title: None,
            argv: None,
        }
    }

    #[test]
    fn clipboard_writers_are_not_built() {
        assert!(takes(LaunchType::Clipboard).is_none());
    }

    #[test]
    fn refusals_are_named_for_the_caller() {
        // AUTOMATION-09: each of these replied `ok` over action.run and changed nothing. Each
        // now names what was refused.
        let clip = refusal(&req(LaunchType::Clipboard)).unwrap();
        assert_eq!(clip.0, ErrorCode::Unsupported);
        assert!(clip.1.contains("clipboard"), "{}", clip.1);
        let mut r = req(LaunchType::Split);
        r.bias = Some(30);
        let why = refusal(&r).unwrap();
        assert_eq!(why.0, ErrorCode::Unsupported);
        assert!(why.1.contains("bias"), "{}", why.1);
        let mut r = req(LaunchType::Window);
        r.env = vec!["A=1".into()];
        assert!(refusal(&r).unwrap().1.contains("env"));
        let mut r = req(LaunchType::Tab);
        r.stdin = Some(Source::Visible);
        assert!(refusal(&r).unwrap().1.contains("stdin"));
        let mut r = req(LaunchType::Tab);
        r.env = vec!["NOEQUALS".into()];
        assert_eq!(refusal(&r).unwrap().0, ErrorCode::BadRequest);
        // A plain tab, and a split with a location, are accepted.
        assert!(refusal(&req(LaunchType::Tab)).is_none());
        let mut r = req(LaunchType::Split);
        r.location = Some(SplitDir::Down);
        assert!(refusal(&r).is_none());
    }

    #[test]
    fn a_plain_tab_takes_no_stdin_or_location() {
        let r = req(LaunchType::Tab);
        assert_eq!(unsupported(&r, takes(LaunchType::Tab).unwrap()), None);
        let mut r = req(LaunchType::Tab);
        r.stdin = Some(Source::Visible);
        assert_eq!(
            unsupported(&r, takes(LaunchType::Tab).unwrap()),
            Some("stdin")
        );
        let mut r = req(LaunchType::Tab);
        r.location = Some(SplitDir::Down);
        assert_eq!(
            unsupported(&r, takes(LaunchType::Tab).unwrap()),
            Some("location")
        );
    }

    #[test]
    fn a_split_takes_its_location_but_never_a_bias() {
        let mut r = req(LaunchType::Split);
        r.location = Some(SplitDir::Down);
        r.hold = true;
        r.title = Some("t".into());
        assert_eq!(unsupported(&r, takes(LaunchType::Split).unwrap()), None);
        r.bias = Some(3);
        assert_eq!(
            unsupported(&r, takes(LaunchType::Split).unwrap()),
            Some("bias")
        );
    }

    #[test]
    fn a_window_refuses_what_another_process_cannot_carry() {
        let t = takes(LaunchType::Window).unwrap();
        let mut r = req(LaunchType::Window);
        r.profile = Some("dev".into());
        assert_eq!(unsupported(&r, t), None);
        r.env = vec!["A=1".into()];
        assert_eq!(unsupported(&r, t), Some("env"));
        let mut r = req(LaunchType::Window);
        r.hold = true;
        assert_eq!(unsupported(&r, t), Some("hold"));
    }

    #[test]
    fn a_background_process_needs_an_argv_and_no_profile() {
        let t = takes(LaunchType::Background).unwrap();
        let r = req(LaunchType::Background);
        assert_eq!(unsupported(&r, t), Some("argv"));
        let mut r = req(LaunchType::Background);
        r.argv = Some(Argv::new(vec![ArgvElem::Literal("true".into())]).unwrap());
        assert_eq!(unsupported(&r, t), None);
        r.profile = Some("x".into());
        assert_eq!(unsupported(&r, t), Some("profile"));
    }

    #[test]
    fn env_entries_are_pairs_with_identifier_names() {
        let (pairs, dropped) = env_pairs(&[
            "FOO=bar=baz".into(),
            "TERM=xterm".into(),
            "APOTHEOSIS_PANE=9".into(),
            "EMPTY=".into(),
        ])
        .unwrap();
        assert_eq!(dropped, 2);
        assert_eq!(
            pairs,
            [
                ("FOO".to_owned(), "bar=baz".to_owned()),
                ("EMPTY".to_owned(), String::new())
            ]
        );
        assert!(env_pairs(&["NOEQUALS".into()]).is_none());
        assert!(env_pairs(&["=x".into()]).is_none());
        assert!(env_pairs(&["1A=x".into()]).is_none());
        assert!(env_pairs(&["A-B=x".into()]).is_none());
    }
}
