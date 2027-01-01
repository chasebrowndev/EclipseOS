// SPDX-License-Identifier: AGPL-3.0-only

//! The places sidebar's model (FOG §UI and navigation, Layout; §Filesystem
//! backend, Mounts): which rows it shows and under which of its three
//! headings, where each row sits in the column, how wide the column is at a
//! window's width, and the removable drives: the live list, the operations
//! in flight and the last outcome of each.
//!
//! It draws nothing and sends nothing. [`crate::view`] lays the rows out,
//! [`crate::app`] sends the requests and runs the menus' acts.

use std::collections::HashMap;

use ec_fog_proto::{Drive, DriveFailure, DriveOp, Place, PlaceKind};

use crate::theme::size;

/// The sidebar's headings, top to bottom. A heading with no row is not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Favourites,
    Drives,
    Trash,
}

impl Section {
    /// The heading as the column draws it (upper-cased by the view).
    pub fn title(self) -> &'static str {
        match self {
            Section::Favourites => "Favourites",
            Section::Drives => "Drives",
            Section::Trash => "Trash",
        }
    }
}

/// One row of the column: an index into `App::places`, or into the drive list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Place(usize),
    Drive(usize),
}

/// Where a place of `kind` is kept among the places: its order within the
/// column, so the places list and the cursor walk what is drawn.
pub fn rank(kind: PlaceKind) -> u8 {
    match kind {
        PlaceKind::Home => 0,
        PlaceKind::UserDir => 1,
        PlaceKind::Bookmark => 2,
        PlaceKind::Recent => 3,
        PlaceKind::Mount => 4,
        PlaceKind::Trash => 5,
    }
}

/// Every row of the column, top to bottom, with its heading.
///
/// Favourites are the home folder, the XDG user dirs, bookmarks and recent.
/// Drives are the live drives, then any mount that no drive accounts for (a
/// mount udisks2 does not list: it can be opened, not mounted or ejected, so
/// it is offered as a place). A mount that a drive already names is not
/// listed twice. Trash is the freedesktop trash. An empty heading is absent.
pub fn rows(places: &[Place], drives: &[Drive]) -> Vec<(Section, Row)> {
    let mut out = Vec::new();
    for (i, p) in places.iter().enumerate() {
        if matches!(
            p.kind,
            PlaceKind::Home | PlaceKind::UserDir | PlaceKind::Bookmark | PlaceKind::Recent
        ) {
            out.push((Section::Favourites, Row::Place(i)));
        }
    }
    for j in 0..drives.len() {
        out.push((Section::Drives, Row::Drive(j)));
    }
    for (i, p) in places.iter().enumerate() {
        let named = drives
            .iter()
            .any(|d| d.mount_point.as_deref() == Some(p.path.as_slice()));
        if p.kind == PlaceKind::Mount && !named {
            out.push((Section::Drives, Row::Place(i)));
        }
    }
    for (i, p) in places.iter().enumerate() {
        if p.kind == PlaceKind::Trash {
            out.push((Section::Trash, Row::Place(i)));
        }
    }
    out
}

/// One row's place in the column's scroll content: its top edge and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub top: f32,
    pub height: f32,
}

/// The spans of `rows`, in order. Each heading takes a gap, then its caption;
/// the rows that follow take their own heights. The view stacks its blocks the
/// same way, so a span here is where its row is drawn.
pub fn spans(rows: &[(Section, Row)]) -> Vec<Span> {
    let mut out = Vec::with_capacity(rows.len());
    let mut y = 0.0;
    let mut last = None;
    for &(section, row) in rows {
        if last != Some(section) {
            y += size::SECTION_GAP + size::HEADER_H;
            last = Some(section);
        }
        let height = match row {
            Row::Place(_) => size::PLACE_H,
            Row::Drive(_) => size::DRIVE_H,
        };
        out.push(Span { top: y, height });
        y += height;
    }
    out
}

/// The column's width in a window `room_w` wide: the design width, narrowed
/// on a tile so the list keeps its room, never below the minimum.
pub fn width(room_w: f32) -> f32 {
    size::SIDEBAR_W.min((room_w * size::SIDEBAR_SHARE).max(size::SIDEBAR_MIN_W))
}

/// Whether `path` is `mount` or lies under it, by path component (so
/// `/run/media/u/AB` is not under `/run/media/u/A`).
pub fn inside(path: &[u8], mount: &[u8]) -> bool {
    path == mount || (path.starts_with(mount) && path.get(mount.len()) == Some(&b'/'))
}

/// The verb a drive operation is named by in a failure: "Mount failed".
pub fn verb(op: DriveOp) -> &'static str {
    match op {
        DriveOp::Mount => "Mount",
        DriveOp::Unmount => "Unmount",
        DriveOp::Eject => "Eject",
    }
}

/// What a drive operation in flight says while it runs.
pub fn busy_text(op: DriveOp) -> &'static str {
    match op {
        DriveOp::Mount => "Mounting…",
        DriveOp::Unmount => "Unmounting…",
        DriveOp::Eject => "Ejecting…",
    }
}

/// Longest udisks2 message shown; the rest is cut so a row stays one line.
const FAIL_CHARS: usize = 80;

/// A refused or failed drive operation, in plain words.
pub fn failure_text(op: DriveOp, reason: &DriveFailure) -> String {
    let why = match reason {
        DriveFailure::NotListed => "the drive is no longer there".to_owned(),
        DriveFailure::NotMounted => "it is not mounted".to_owned(),
        DriveFailure::NotSupported => "it cannot be ejected".to_owned(),
        DriveFailure::Unavailable => "the drive service is not running".to_owned(),
        DriveFailure::NotAuthorized => "an administrator has to allow it".to_owned(),
        DriveFailure::Ejecting => "the drive is being ejected".to_owned(),
        DriveFailure::Cancelled => "it was cancelled".to_owned(),
        DriveFailure::Failed { msg } => {
            let msg = msg.trim();
            if msg.is_empty() {
                "unknown error".to_owned()
            } else {
                msg.chars().take(FAIL_CHARS).collect()
            }
        }
    };
    format!("{} failed: {why}", verb(op))
}

/// A drive's detail line: its size, quietly, and whether it is mounted.
pub fn detail(d: &Drive) -> String {
    let size = crate::view::bytes(d.size);
    if d.mount_point.is_some() {
        format!("{size}, mounted")
    } else {
        size
    }
}

/// A drive operation in flight. `open` is set when a click asked for the
/// drive to be opened: the mount is followed by a visit to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy {
    pub op: DriveOp,
    pub open: bool,
}

/// The last outcome of a drive's operation, shown until the next one starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Failed { op: DriveOp, reason: DriveFailure },
    Ejected,
}

/// What a drive's row says about it, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Busy(DriveOp),
    Failed(String),
    Ejected,
}

impl Status {
    /// The row's status line.
    pub fn text(&self) -> String {
        match self {
            Status::Busy(op) => busy_text(*op).to_owned(),
            Status::Failed(t) => t.clone(),
            Status::Ejected => "Safe to remove".to_owned(),
        }
    }
}

/// The removable drives as the sidebar knows them, and what is happening to
/// each. The list is ec-fogd's latest `Reply::Drives`; the rest is the
/// window's own bookkeeping of the operations it asked for.
#[derive(Debug, Default)]
pub struct DriveBook {
    list: Vec<Drive>,
    busy: HashMap<String, Busy>,
    notes: HashMap<String, Note>,
}

impl DriveBook {
    pub fn list(&self) -> &[Drive] {
        &self.list
    }

    pub fn find(&self, id: &str) -> Option<&Drive> {
        self.list.iter().find(|d| d.id == id)
    }

    pub fn busy(&self, id: &str) -> Option<Busy> {
        self.busy.get(id).copied()
    }

    /// What the row says now: an operation in flight, else the last outcome.
    pub fn status(&self, id: &str) -> Option<Status> {
        if let Some(b) = self.busy.get(id) {
            return Some(Status::Busy(b.op));
        }
        match self.notes.get(id)? {
            Note::Failed { op, reason } => Some(Status::Failed(failure_text(*op, reason))),
            Note::Ejected => Some(Status::Ejected),
        }
    }

    /// Take ec-fogd's list. Returns the mount points that went away: a drive
    /// that was mounted at one and is now unmounted or gone. Tabs inside one
    /// of those must move. Operations and outcomes for drives that are no
    /// longer listed are dropped.
    pub fn replace(&mut self, drives: Vec<Drive>) -> Vec<Vec<u8>> {
        let gone = self
            .list
            .iter()
            .filter_map(|old| {
                let mp = old.mount_point.as_ref()?;
                let stays = drives
                    .iter()
                    .any(|d| d.id == old.id && d.mount_point.as_ref() == Some(mp));
                (!stays).then(|| mp.clone())
            })
            .collect();
        self.busy.retain(|id, _| drives.iter().any(|d| &d.id == id));
        self.notes
            .retain(|id, _| drives.iter().any(|d| &d.id == id));
        self.list = drives;
        gone
    }

    /// Record an operation about to be sent. `false` when one is already in
    /// flight for this drive, so nothing is sent.
    pub fn start(&mut self, id: &str, op: DriveOp, open: bool) -> bool {
        if self.busy.contains_key(id) {
            return false;
        }
        self.notes.remove(id);
        self.busy.insert(id.to_owned(), Busy { op, open });
        true
    }

    /// `Reply::DriveDone`. A mount that a click was waiting on returns the
    /// mount point to visit. An eject leaves the drive safe to remove.
    pub fn done(&mut self, id: &str, op: DriveOp, mount_point: Option<&[u8]>) -> Option<Vec<u8>> {
        let b = self.busy.remove(id);
        match op {
            DriveOp::Mount => b.filter(|b| b.open).and(mount_point.map(<[u8]>::to_vec)),
            DriveOp::Unmount => None,
            DriveOp::Eject => {
                self.notes.insert(id.to_owned(), Note::Ejected);
                None
            }
        }
    }

    /// `Reply::DriveFailed`.
    pub fn fail(&mut self, id: &str, op: DriveOp, reason: DriveFailure) {
        self.busy.remove(id);
        self.notes
            .insert(id.to_owned(), Note::Failed { op, reason });
    }

    /// The daemon went away: what was in flight is not known any more. The
    /// list stays until ec-fogd sends a new one.
    pub fn forget_in_flight(&mut self) {
        self.busy.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(kind: PlaceKind, path: &str) -> Place {
        Place {
            kind,
            label: path.rsplit('/').next().unwrap_or(path).to_owned(),
            path: path.as_bytes().to_vec(),
        }
    }

    fn drive(id: &str, mount: Option<&str>, ejectable: bool) -> Drive {
        Drive {
            id: id.to_owned(),
            label: id.to_owned(),
            size: 16 << 30,
            mount_point: mount.map(|m| m.as_bytes().to_vec()),
            ejectable,
        }
    }

    #[test]
    fn rows_group_favourites_drives_and_trash() {
        let places = vec![
            place(PlaceKind::Home, "/home/u"),
            place(PlaceKind::UserDir, "/home/u/Documents"),
            place(PlaceKind::Mount, "/run/media/u/A"),
            place(PlaceKind::Trash, "/home/u/.trash"),
            place(PlaceKind::Bookmark, "/srv/x"),
            place(PlaceKind::Mount, "/mnt/nas"),
        ];
        let drives = vec![drive("/dev/a", Some("/run/media/u/A"), true)];
        assert_eq!(
            rows(&places, &drives),
            vec![
                (Section::Favourites, Row::Place(0)),
                (Section::Favourites, Row::Place(1)),
                (Section::Favourites, Row::Place(4)),
                (Section::Drives, Row::Drive(0)),
                (Section::Drives, Row::Place(5)),
                (Section::Trash, Row::Place(3)),
            ]
        );
    }

    #[test]
    fn a_mount_a_drive_names_is_listed_once() {
        let places = vec![place(PlaceKind::Mount, "/run/media/u/A")];
        let drives = vec![drive("/dev/a", Some("/run/media/u/A"), false)];
        let r = rows(&places, &drives);
        assert_eq!(r, vec![(Section::Drives, Row::Drive(0))]);
    }

    #[test]
    fn an_empty_heading_is_absent() {
        let places = vec![place(PlaceKind::Home, "/home/u")];
        let r = rows(&places, &[]);
        assert!(r.iter().all(|(s, _)| *s == Section::Favourites));
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn spans_stack_headings_then_rows() {
        let r = vec![
            (Section::Favourites, Row::Place(0)),
            (Section::Drives, Row::Drive(0)),
        ];
        let s = spans(&r);
        let first = size::SECTION_GAP + size::HEADER_H;
        assert_eq!(
            s[0],
            Span {
                top: first,
                height: size::PLACE_H
            }
        );
        let second = first + size::PLACE_H + size::SECTION_GAP + size::HEADER_H;
        assert_eq!(
            s[1],
            Span {
                top: second,
                height: size::DRIVE_H
            }
        );
    }

    #[test]
    fn width_narrows_on_a_tile_and_keeps_its_minimum() {
        assert_eq!(width(1040.0), size::SIDEBAR_W);
        assert_eq!(width(400.0), size::SIDEBAR_MIN_W);
        let mid = width(600.0);
        assert!(mid < size::SIDEBAR_W && mid > size::SIDEBAR_MIN_W);
    }

    #[test]
    fn inside_matches_whole_path_components() {
        assert!(inside(b"/run/media/u/A", b"/run/media/u/A"));
        assert!(inside(b"/run/media/u/A/x/y", b"/run/media/u/A"));
        assert!(!inside(b"/run/media/u/AB", b"/run/media/u/A"));
        assert!(!inside(b"/home/u", b"/run/media/u/A"));
    }

    #[test]
    fn detail_is_quiet_and_says_when_mounted() {
        let off = drive("/dev/a", None, true);
        let on = drive("/dev/a", Some("/run/media/u/A"), true);
        assert_eq!(detail(&off), crate::view::bytes(16 << 30));
        assert!(detail(&on).ends_with(", mounted"));
    }

    #[test]
    fn replace_reports_a_mount_that_went_away() {
        let mut b = DriveBook::default();
        assert!(b
            .replace(vec![drive("/dev/a", Some("/m/a"), true)])
            .is_empty());
        // Unmounted: the mount is gone.
        let gone = b.replace(vec![drive("/dev/a", None, true)]);
        assert_eq!(gone, vec![b"/m/a".to_vec()]);
        // A drive that is mounted at the same point stays; nothing went away.
        let mut c = DriveBook::default();
        c.replace(vec![drive("/dev/a", Some("/m/a"), true)]);
        assert!(c
            .replace(vec![drive("/dev/a", Some("/m/a"), true)])
            .is_empty());
        // The drive vanished while it was mounted.
        let mut d = DriveBook::default();
        d.replace(vec![drive("/dev/a", Some("/m/a"), true)]);
        assert_eq!(d.replace(vec![]), vec![b"/m/a".to_vec()]);
    }

    #[test]
    fn one_operation_at_a_time_per_drive() {
        let mut b = DriveBook::default();
        assert!(b.start("/dev/a", DriveOp::Mount, true));
        assert!(!b.start("/dev/a", DriveOp::Eject, false));
        assert_eq!(
            b.busy("/dev/a"),
            Some(Busy {
                op: DriveOp::Mount,
                open: true
            })
        );
        assert_eq!(b.status("/dev/a"), Some(Status::Busy(DriveOp::Mount)));
        assert_eq!(b.status("/dev/a").unwrap().text(), "Mounting…");
    }

    #[test]
    fn a_mount_asked_by_a_click_opens_its_mount_point() {
        let mut b = DriveBook::default();
        b.start("/dev/a", DriveOp::Mount, true);
        let open = b.done("/dev/a", DriveOp::Mount, Some(b"/run/media/u/A"));
        assert_eq!(open, Some(b"/run/media/u/A".to_vec()));
        assert_eq!(b.status("/dev/a"), None);
    }

    #[test]
    fn a_mount_from_the_menu_does_not_move_the_tab() {
        let mut b = DriveBook::default();
        b.start("/dev/a", DriveOp::Mount, false);
        assert_eq!(b.done("/dev/a", DriveOp::Mount, Some(b"/m")), None);
    }

    #[test]
    fn eject_leaves_the_drive_safe_to_remove_until_the_next_op() {
        let mut b = DriveBook::default();
        b.replace(vec![drive("/dev/a", None, true)]);
        b.start("/dev/a", DriveOp::Eject, false);
        assert_eq!(b.done("/dev/a", DriveOp::Eject, None), None);
        assert_eq!(b.status("/dev/a"), Some(Status::Ejected));
        assert_eq!(b.status("/dev/a").unwrap().text(), "Safe to remove");
        b.start("/dev/a", DriveOp::Mount, false);
        assert_eq!(b.status("/dev/a"), Some(Status::Busy(DriveOp::Mount)));
    }

    #[test]
    fn a_failure_is_kept_in_plain_words_until_the_next_op() {
        let mut b = DriveBook::default();
        b.replace(vec![drive("/dev/a", None, true)]);
        b.start("/dev/a", DriveOp::Mount, true);
        b.fail("/dev/a", DriveOp::Mount, DriveFailure::NotAuthorized);
        assert_eq!(
            b.status("/dev/a"),
            Some(Status::Failed(
                "Mount failed: an administrator has to allow it".to_owned()
            ))
        );
        assert!(b.busy("/dev/a").is_none());
        b.start("/dev/a", DriveOp::Mount, false);
        assert_eq!(b.status("/dev/a"), Some(Status::Busy(DriveOp::Mount)));
    }

    #[test]
    fn failure_text_names_each_reason() {
        let f = |r| failure_text(DriveOp::Unmount, &r);
        assert_eq!(
            f(DriveFailure::NotListed),
            "Unmount failed: the drive is no longer there"
        );
        assert_eq!(
            f(DriveFailure::NotMounted),
            "Unmount failed: it is not mounted"
        );
        assert_eq!(
            f(DriveFailure::NotSupported),
            "Unmount failed: it cannot be ejected"
        );
        assert_eq!(
            f(DriveFailure::Unavailable),
            "Unmount failed: the drive service is not running"
        );
        assert_eq!(
            f(DriveFailure::Failed {
                msg: "  Device busy  ".into()
            }),
            "Unmount failed: Device busy"
        );
        assert_eq!(
            f(DriveFailure::Failed { msg: " ".into() }),
            "Unmount failed: unknown error"
        );
        let long = "x".repeat(200);
        let cut = f(DriveFailure::Failed { msg: long });
        assert_eq!(cut.len(), "Unmount failed: ".len() + FAIL_CHARS);
    }

    #[test]
    fn a_daemon_restart_forgets_what_was_in_flight_but_keeps_the_list() {
        let mut b = DriveBook::default();
        b.replace(vec![drive("/dev/a", Some("/m/a"), true)]);
        b.start("/dev/a", DriveOp::Eject, false);
        b.forget_in_flight();
        assert!(b.busy("/dev/a").is_none());
        assert_eq!(b.list().len(), 1);
    }

    #[test]
    fn a_vanished_drive_takes_its_state_with_it() {
        let mut b = DriveBook::default();
        b.replace(vec![drive("/dev/a", Some("/m/a"), true)]);
        b.start("/dev/a", DriveOp::Unmount, false);
        b.replace(vec![]);
        assert!(b.status("/dev/a").is_none());
        assert!(b.find("/dev/a").is_none());
    }
}
