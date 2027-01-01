// SPDX-License-Identifier: AGPL-3.0-only

//! The undo bar's state (FOG §File operations/Undo journal, §UI). After one
//! of our operations ends, a line near the foot of the listing says in plain
//! words what happened, with Undo when the journal can reverse it. Undo
//! names what it reversed, or says why it could not. Pure state: the view
//! draws it, the app feeds it replies and clock ticks.

use std::time::{Duration, Instant};

use ec_fog_proto::JobStatus;

use crate::ops::{reversible, Job, JobKind};

/// How long a line with an Undo offer stays up, paused while the pointer is
/// over it.
pub const OFFER_LINGER: Duration = Duration::from_secs(8);
/// How long any other line stays up.
pub const RESULT_LINGER: Duration = Duration::from_secs(5);

/// One line of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// One of our operations ended. `undo` is set when the journal can
    /// reverse it, and the bar offers Undo.
    Did { text: String, undo: bool },
    /// An undo ran: what it reversed, or why it was refused.
    Undid { text: String, ok: bool },
}

impl Line {
    fn linger(&self) -> Duration {
        match self {
            Self::Did { undo: true, .. } => OFFER_LINGER,
            _ => RESULT_LINGER,
        }
    }
}

/// The bar's one line, its time left, and whether the pointer is on it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoBar {
    line: Option<Line>,
    /// Time left on the line. Only counts down while not hovered.
    left: Duration,
    hovered: bool,
    /// When the clock last ticked; the next tick counts from here.
    at: Option<Instant>,
}

impl UndoBar {
    pub fn line(&self) -> Option<&Line> {
        self.line.as_ref()
    }

    /// Replace the line (`None` clears it) and start its time from `now`.
    pub fn show(&mut self, line: Option<Line>, now: Instant) {
        self.left = line.as_ref().map_or(Duration::ZERO, Line::linger);
        self.line = line;
        self.at = Some(now);
    }

    /// A later operation of ours was submitted: an offer to undo the last
    /// one no longer describes what Undo would do. Other lines stay.
    pub fn clear_offer(&mut self) {
        if matches!(self.line, Some(Line::Did { undo: true, .. })) {
            self.line = None;
        }
    }

    /// One of our operations ended: its line, or none. Other clients' jobs
    /// leave the bar alone.
    pub fn on_ended(&mut self, j: &Job, now: Instant) {
        if matches!(j.kind, JobKind::Other | JobKind::Undo) {
            return;
        }
        self.show(did(j), now);
    }

    /// `Undo` answered: what it reversed, or why it did not.
    pub fn on_undone(&mut self, of: Option<&Job>, ok: bool, reason: Option<&str>, now: Instant) {
        self.show(Some(undid(of, ok, reason)), now);
    }

    pub fn set_hover(&mut self, on: bool) {
        self.hovered = on;
    }

    /// Count the line down. Returns whether it went away.
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(prev) = self.at.replace(now) else {
            return false;
        };
        if self.hovered || self.line.is_none() {
            return false;
        }
        self.left = self
            .left
            .saturating_sub(now.saturating_duration_since(prev));
        if self.left.is_zero() {
            self.line = None;
            return true;
        }
        false
    }
}

/// The line for an operation of ours that ended, if it has one. A job that
/// skipped everything changed nothing and says so in the status line; a
/// cancelled job that journaled nothing has nothing to say.
pub fn did(j: &Job) -> Option<Line> {
    // Drive operations are not journaled, so there is nothing to undo and
    // no line about them here (the sidebar says how they went).
    if matches!(
        j.kind,
        JobKind::Other | JobKind::Undo | JobKind::Mount | JobKind::Unmount | JobKind::Eject
    ) || j.skipped_all()
    {
        return None;
    }
    let undo = reversible(j);
    let text = match &j.status {
        JobStatus::Done if j.journaled.is_none() => "Nothing changed".to_owned(),
        JobStatus::Done => {
            let mut t = phrase(j);
            if j.files_skipped > 0 {
                t.push_str(&format!(" ({} skipped)", j.files_skipped));
            }
            t
        }
        JobStatus::Failed { msg, .. } if undo => format!("{} failed part way: {msg}", noun(j)),
        JobStatus::Failed { msg, .. } => format!("{} failed: {msg}", noun(j)),
        JobStatus::Cancelled if undo => format!("{} cancelled part way", noun(j)),
        _ => return None,
    };
    Some(Line::Did {
        text: capitalise(&text),
        undo,
    })
}

/// The line for an undo that ran (`ok`) or was refused (`reason`). `of` is
/// the operation it most likely reversed, when we know it.
pub fn undid(of: Option<&Job>, ok: bool, reason: Option<&str>) -> Line {
    let text = if ok {
        match of {
            Some(j) => format!("Undid: {}", lower_first(&phrase(j))),
            None => "Undid the last change".to_owned(),
        }
    } else {
        format!("Couldn't undo: {}", reason.unwrap_or("refused"))
    };
    Line::Undid { text, ok }
}

/// A finished operation in past tense: "Moved 3 items to Trash".
pub fn phrase(j: &Job) -> String {
    let n = items(j.count);
    let name = base(&j.subject);
    match j.kind {
        JobKind::Copy => format!("Copied {n} to {}", base(&j.dest)),
        JobKind::Move => format!("Moved {n} to {}", base(&j.dest)),
        JobKind::Trash => format!("Moved {n} to Trash"),
        JobKind::Delete => format!("Deleted {n} for good"),
        JobKind::Rename => format!("Renamed {name} to {}", String::from_utf8_lossy(&j.dest)),
        JobKind::Mkdir => format!("Created folder {name}"),
        JobKind::CreateFile => format!("Created file {name}"),
        JobKind::Restore => format!("Restored {n} from Trash"),
        JobKind::Mount => format!("Mounted {name}"),
        JobKind::Unmount => format!("Unmounted {name}"),
        JobKind::Eject => format!("Ejected {name}"),
        JobKind::Undo | JobKind::Other => "Undid the last change".to_owned(),
    }
}

/// What the operation was, as a noun for a failure line.
fn noun(j: &Job) -> &'static str {
    match j.kind {
        JobKind::Copy => "Copy",
        JobKind::Move => "Move",
        JobKind::Rename => "Rename",
        JobKind::Trash => "Move to Trash",
        JobKind::Delete => "Delete",
        JobKind::Mkdir => "New folder",
        JobKind::CreateFile => "New file",
        JobKind::Restore => "Restore",
        JobKind::Mount => "Mount",
        JobKind::Unmount => "Unmount",
        JobKind::Eject => "Eject",
        JobKind::Undo | JobKind::Other => "Job",
    }
}

fn items(n: usize) -> String {
    match n {
        1 => "1 item".to_owned(),
        n => format!("{n} items"),
    }
}

/// The last path component; `/` for the root.
fn base(p: &[u8]) -> String {
    let s = String::from_utf8_lossy(p);
    let t = s.trim_end_matches('/');
    if t.is_empty() {
        return "/".to_owned();
    }
    t.rsplit('/').next().unwrap_or(t).to_owned()
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(kind: JobKind, status: JobStatus, journaled: Option<bool>) -> Job {
        let mut j = Job::new(1, kind);
        j.count = 3;
        j.subject = b"/home/u/Downloads/a.txt".to_vec();
        j.dest = b"/home/u/Documents".to_vec();
        j.status = status;
        j.journaled = journaled;
        j
    }

    fn text(l: Option<Line>) -> String {
        match l {
            Some(Line::Did { text, .. } | Line::Undid { text, .. }) => text,
            None => panic!("no line"),
        }
    }

    #[test]
    fn a_trash_offers_undo_in_plain_words() {
        let j = job(JobKind::Trash, JobStatus::Done, Some(true));
        assert_eq!(
            did(&j),
            Some(Line::Did {
                text: "Moved 3 items to Trash".into(),
                undo: true
            })
        );
    }

    #[test]
    fn what_the_journal_did_not_take_is_not_offered() {
        let del = job(JobKind::Delete, JobStatus::Done, Some(false));
        assert_eq!(
            did(&del),
            Some(Line::Did {
                text: "Deleted 3 items for good".into(),
                undo: false
            })
        );
        let replaced = job(JobKind::Copy, JobStatus::Done, Some(false));
        assert!(matches!(
            did(&replaced),
            Some(Line::Did { undo: false, .. })
        ));
        // Journaled nothing: says so, offers nothing.
        let same = job(JobKind::Rename, JobStatus::Done, None);
        assert_eq!(text(did(&same)), "Nothing changed");
    }

    #[test]
    fn failures_and_cancels_say_what_happened() {
        let failed = job(
            JobKind::Move,
            JobStatus::Failed {
                errno: 28,
                msg: "no space left".into(),
            },
            None,
        );
        assert_eq!(text(did(&failed)), "Move failed: no space left");
        let partial = job(
            JobKind::Copy,
            JobStatus::Failed {
                errno: 5,
                msg: "I/O error".into(),
            },
            Some(true),
        );
        let l = did(&partial).unwrap();
        assert_eq!(
            l,
            Line::Did {
                text: "Copy failed part way: I/O error".into(),
                undo: true
            }
        );
        let cancelled = job(JobKind::Move, JobStatus::Cancelled, None);
        assert_eq!(did(&cancelled), None, "nothing written, nothing to say");
    }

    #[test]
    fn skipped_everything_is_left_to_the_status_line() {
        let mut j = job(JobKind::Copy, JobStatus::Done, None);
        j.files_total = 3;
        j.files_skipped = 3;
        assert_eq!(did(&j), None);
    }

    #[test]
    fn undo_names_what_it_reversed_or_why_it_refused() {
        let j = job(JobKind::Trash, JobStatus::Done, Some(true));
        assert_eq!(
            undid(Some(&j), true, None),
            Line::Undid {
                text: "Undid: moved 3 items to Trash".into(),
                ok: true
            }
        );
        assert_eq!(
            undid(None, true, None),
            Line::Undid {
                text: "Undid the last change".into(),
                ok: true
            }
        );
        assert_eq!(
            undid(Some(&j), false, Some("/x was modified since the operation")),
            Line::Undid {
                text: "Couldn't undo: /x was modified since the operation".into(),
                ok: false
            }
        );
    }

    #[test]
    fn rename_and_folder_lines_name_their_items() {
        let mut j = job(JobKind::Rename, JobStatus::Done, Some(true));
        j.dest = b"b.txt".to_vec();
        assert_eq!(phrase(&j), "Renamed a.txt to b.txt");
        let m = job(JobKind::Mkdir, JobStatus::Done, Some(true));
        assert_eq!(phrase(&m), "Created folder a.txt");
    }

    #[test]
    fn an_offer_lingers_until_it_runs_down() {
        let t0 = Instant::now();
        let mut bar = UndoBar::default();
        bar.show(
            Some(Line::Did {
                text: "x".into(),
                undo: true,
            }),
            t0,
        );
        assert!(!bar.tick(t0 + OFFER_LINGER / 2));
        assert!(bar.line().is_some());
        assert!(bar.tick(t0 + OFFER_LINGER));
        assert!(bar.line().is_none());
    }

    #[test]
    fn hovering_pauses_the_countdown() {
        let t0 = Instant::now();
        let mut bar = UndoBar::default();
        bar.show(
            Some(Line::Undid {
                text: "x".into(),
                ok: true,
            }),
            t0,
        );
        bar.set_hover(true);
        // Ten times the linger passes while hovered: still there.
        for i in 1..=10 {
            assert!(!bar.tick(t0 + RESULT_LINGER * i));
        }
        assert!(bar.line().is_some());
        bar.set_hover(false);
        let t = t0 + RESULT_LINGER * 10;
        assert!(!bar.tick(t + RESULT_LINGER / 2));
        assert!(bar.tick(t + RESULT_LINGER));
        assert!(bar.line().is_none());
    }

    #[test]
    fn a_later_operation_replaces_an_offer_but_not_a_result() {
        let t0 = Instant::now();
        let mut bar = UndoBar::default();
        let offer = Line::Did {
            text: "Moved 1 item to Trash".into(),
            undo: true,
        };
        bar.show(Some(offer), t0);
        bar.clear_offer();
        assert!(bar.line().is_none());
        bar.show(
            Some(Line::Undid {
                text: "Undid the last change".into(),
                ok: true,
            }),
            t0,
        );
        bar.clear_offer();
        assert!(bar.line().is_some(), "a result is not an offer");
    }

    #[test]
    fn other_clients_jobs_leave_the_bar_alone() {
        let t0 = Instant::now();
        let mut bar = UndoBar::default();
        bar.show(
            Some(Line::Did {
                text: "x".into(),
                undo: true,
            }),
            t0,
        );
        let foreign = Job::new(9, JobKind::Other);
        bar.on_ended(&foreign, t0);
        assert!(bar.line().is_some());
        let ours = job(JobKind::Trash, JobStatus::Done, Some(true));
        bar.on_ended(&ours, t0);
        assert!(matches!(bar.line(), Some(Line::Did { undo: true, .. })));
    }

    #[test]
    fn drive_operations_say_nothing_in_the_undo_bar() {
        for kind in [JobKind::Mount, JobKind::Unmount, JobKind::Eject] {
            assert!(did(&job(kind, JobStatus::Done, None)).is_none());
            assert!(did(&job(kind, JobStatus::Cancelled, None)).is_none());
            let failed = JobStatus::Failed {
                errno: 16,
                msg: "busy".into(),
            };
            assert!(did(&job(kind, failed, None)).is_none());
        }
    }
}
