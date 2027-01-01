// SPDX-License-Identifier: Apache-2.0

//! Fog's IPC wire types and framing (FOG §Architecture/IPC). No filesystem I/O.
//!
//! A frame is a little-endian `u32` payload length followed by the postcard
//! encoding of an [`Envelope`]. Every frame carries [`VERSION`]; a peer with a
//! different major version (or, while major is 0, a different minor) is
//! refused, see [`compatible`]. Paths and names are raw bytes, never
//! assumed to be UTF-8.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Protocol version carried in every frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

/// The version this build speaks.
pub const VERSION: Version = Version {
    major: 0,
    minor: 10,
};

/// Largest payload accepted or produced, in bytes.
pub const MAX_FRAME: u32 = 64 << 20;

/// Every frame's payload: the version header, then the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope<T> {
    pub version: Version,
    pub body: T,
}

/// Entry type, from `d_type` (phase 1) or `statx` (phase 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
    Unknown,
}

/// One directory entry. `name` is the raw file name bytes.
///
/// Phase 1 (`getdents64`) fills only `name` and `kind`; `size`, `mtime_ns`
/// and `mode` stay `None` until phase-2 `statx` fills them through a
/// `DirDiff`'s `changed` (FOG §Performance model).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Entry {
    pub name: Vec<u8>,
    pub kind: Kind,
    pub size: Option<u64>,
    pub mtime_ns: Option<i128>,
    /// `st_mode`: file type and permission bits.
    pub mode: Option<u32>,
}

impl Entry {
    /// A phase-1 entry: name and kind, no metadata yet.
    pub fn new(name: Vec<u8>, kind: Kind) -> Self {
        Self {
            name,
            kind,
            size: None,
            mtime_ns: None,
            mode: None,
        }
    }

    /// The name for display: lossy UTF-8.
    pub fn display(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.name)
    }

    /// The type column, shared by the UI's display and `ec-fogd`'s
    /// [`SortKey::Type`] so the two always agree: `dir`, `link`, the special
    /// file kind from `mode`, a file's lower-cased extension, `exec` for an
    /// executable without one, else `file`. Empty while a phase-1 `Unknown`
    /// kind awaits `statx`.
    pub fn type_label(&self) -> Cow<'_, str> {
        const EXT_MAX: usize = 8;
        match self.kind {
            Kind::Dir => return "dir".into(),
            Kind::Symlink => return "link".into(),
            Kind::Unknown => return "".into(),
            Kind::Other => {
                return match self.mode.map(|m| m & 0o170000) {
                    Some(0o010000) => "fifo",
                    Some(0o140000) => "socket",
                    Some(0o020000) => "char",
                    Some(0o060000) => "block",
                    _ => "other",
                }
                .into()
            }
            Kind::File => {}
        }
        let ext = match self.name.iter().rposition(|&b| b == b'.') {
            Some(i) if i > 0 && i + 1 < self.name.len() => &self.name[i + 1..],
            _ => &[][..],
        };
        if !ext.is_empty() && ext.len() <= EXT_MAX {
            return String::from_utf8_lossy(ext).to_lowercase().into();
        }
        if self.mode.is_some_and(|m| m & 0o111 != 0) {
            return "exec".into();
        }
        "file".into()
    }
}

/// Daemon-assigned job id, unique for the life of `ec-fogd`.
pub type JobId = u64;

/// What a job does on a name collision (FOG §File operations/Conflicts).
/// `Ask` pauses the job in [`JobStatus::Conflict`]; headless callers must
/// pick one of the others, and `Fail` is their default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ConflictPolicy {
    Ask,
    Skip,
    /// Keep both: the incoming file becomes `name (2).ext`.
    Rename,
    Replace,
    #[default]
    Fail,
}

/// A mutation for `ec-fogd`'s job queue (FOG §File operations/Queue). Every
/// file change is one of these, whoever asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobSpec {
    /// Copy `srcs` into the directory `dest`.
    Copy {
        srcs: Vec<Vec<u8>>,
        dest: Vec<u8>,
        on_conflict: ConflictPolicy,
    },
    /// Move `srcs` into the directory `dest`.
    Move {
        srcs: Vec<Vec<u8>>,
        dest: Vec<u8>,
        on_conflict: ConflictPolicy,
    },
    /// Rename in place; `new_name` is a single path component.
    Rename {
        path: Vec<u8>,
        new_name: Vec<u8>,
        on_conflict: ConflictPolicy,
    },
    Trash {
        paths: Vec<Vec<u8>>,
        on_conflict: ConflictPolicy,
    },
    /// Permanent delete: never undoable (FOG §File operations/Undo journal).
    Delete {
        paths: Vec<Vec<u8>>,
        on_conflict: ConflictPolicy,
    },
    Mkdir {
        path: Vec<u8>,
        on_conflict: ConflictPolicy,
    },
    CreateFile {
        path: Vec<u8>,
        on_conflict: ConflictPolicy,
    },
    /// Restore [`TrashItem`]s, by `id`, to their original paths.
    Restore {
        trash_ids: Vec<Vec<u8>>,
        on_conflict: ConflictPolicy,
    },
    /// Mount, unmount or eject the drive filesystem `id`, an `id` from the
    /// latest [`Reply::Drives`]. A drive job is queued like any job but has no
    /// undo entry (FOG §Mounts). Unmount and eject wait for the jobs on the
    /// drive first ([`JobStatus::Waiting`]) and refuse new ones until they end.
    Drive { id: String, op: DriveOp },
}

/// Answer to a job paused in [`JobStatus::Conflict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Resolution {
    Replace,
    Skip,
    /// `name (2).ext`.
    KeepBoth,
    /// Directories only.
    Merge,
}

/// Control of a queued or running job. Pause and cancel take effect between
/// chunks and between files (FOG §File operations/Queue).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JobAction {
    Pause,
    Resume,
    Cancel,
    /// `apply_all` answers every later conflict in the job the same way.
    Resolve {
        choice: Resolution,
        apply_all: bool,
    },
}

/// Job lifecycle (FOG §File operations state diagram).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    /// An unmount or eject waiting for `jobs` jobs that touch its drive to
    /// end (queued, running, paused or waiting on a conflict). Cancelling the
    /// drive job leaves them running.
    Waiting {
        jobs: u32,
    },
    /// Waiting on [`JobAction::Resolve`]: `dest` already exists.
    Conflict {
        src: Vec<u8>,
        dest: Vec<u8>,
    },
    Done,
    Failed {
        errno: i32,
        msg: String,
    },
    Cancelled,
}

/// One item in the freedesktop trash (FOG §Filesystem backend/Trash).
/// `id` is opaque to clients; it names the item in `JobSpec::Restore`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrashItem {
    pub id: Vec<u8>,
    pub original_path: Vec<u8>,
    /// `DeletionDate` from the `.trashinfo`, as Unix seconds.
    pub deleted_s: Option<i64>,
    pub kind: Kind,
    pub size: Option<u64>,
}

/// Where a [`Place`] comes from (FOG §Desktop interop).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlaceKind {
    Home,
    /// An XDG user dir (Documents, Downloads, ...).
    UserDir,
    /// `~/.config/gtk-3.0/bookmarks`.
    Bookmark,
    /// `recently-used.xbel`.
    Recent,
    Trash,
    /// A udisks2 mount.
    Mount,
}

/// A sidebar place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub kind: PlaceKind,
    pub label: String,
    pub path: Vec<u8>,
}

/// Column a listing is ordered by (FOG §UI and navigation/Views).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    /// By [`Entry::type_label`].
    Type,
}

/// A listing's display order, computed in `ec-fogd` (FOG §Performance model,
/// technique 7). Names always compare naturally and break every tie;
/// `reverse` flips the key but never moves folders out of the front while
/// `dirs_first` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sort {
    pub key: SortKey,
    pub reverse: bool,
    pub dirs_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            reverse: false,
            dirs_first: true,
        }
    }
}

/// Client to `ec-fogd`. Paths are absolute, raw bytes.
///
/// `Subscribe` is answered like `ListDir`, then `ec-fogd` keeps pushing
/// `DirDiff`s for that listing's `dir` until `Unsubscribe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    ListDir {
        path: Vec<u8>,
    },
    Stat {
        path: Vec<u8>,
    },
    Subscribe {
        path: Vec<u8>,
    },
    Unsubscribe {
        dir: u64,
    },
    /// Answered with `JobAccepted`, then `JobProgress` and `JobState` pushes.
    Job(JobSpec),
    JobControl {
        id: JobId,
        action: JobAction,
    },
    /// Undo the newest journal entry; answered with `UndoResult`.
    Undo,
    /// Open with `app` (a `.desktop` id), else the `mimeapps.list` default.
    Open {
        path: Vec<u8>,
        app: Option<String>,
    },
    ListTrash,
    Places,
    /// Order listing `dir`, and every later generation of it, by `sort`. The
    /// sort belongs to the folder, not the client (FOG §Configuration:
    /// per-folder view state): `ec-fogd` publishes the new order to every
    /// subscriber as a `DirDiff` with no entry changes, then `Sorted`. An
    /// unknown `dir` is `Error { path: [], errno: ENOENT }`.
    SetSort {
        dir: u64,
        sort: Sort,
    },
    /// Free and total space of the filesystem holding `path` (`statvfs`),
    /// answered with `FsInfo`.
    FsInfo {
        path: Vec<u8>,
    },
    /// Recursive search of the names under the directory `root` (FOG
    /// §UI and navigation/Search). `id` is chosen by the client and echoed in
    /// every [`Reply::SearchBatch`] and the closing [`Reply::SearchDone`].
    /// `query` is a non-empty, case-insensitive subsequence match on each
    /// name (see [`fuzzy_match`]). `show_hidden` is the view's hidden-files
    /// setting. Walks never follow symlinks or leave `root`'s filesystem,
    /// and honour `.gitignore` and `.ignore` files and skip cache
    /// directories (`CACHEDIR.TAG`). A client has at most one search: a new
    /// `Search` cancels its previous one, which ends with `SearchDone` with
    /// `cancelled` set. Refused with `Error` (`EINVAL` for an empty or
    /// overlong query, else the errno of `root`) before any batch.
    Search {
        id: u64,
        root: Vec<u8>,
        query: String,
        show_hidden: bool,
    },
    /// Stop search `id` (the client's current one). Unknown or finished ids
    /// are ignored; the search still ends with `SearchDone`.
    CancelSearch {
        id: u64,
    },
    /// Thumbnails of `paths` (absolute, raw bytes), in priority order: the
    /// visible rows first (FOG §Performance model, Thumbnails). `id` is
    /// chosen by the client and echoed in every reply of this batch. A client
    /// has at most one batch: a new `Thumbnails` cancels its previous one, so
    /// a scroll re-sends what is now visible and drops the rest. Each path is
    /// answered with [`Reply::Thumbnail`] or [`Reply::ThumbnailFailed`], then
    /// the batch ends with [`Reply::ThumbnailsDone`]. More than
    /// [`MAX_THUMBNAILS`] paths is refused with `Error` (`EINVAL`), with no
    /// replies.
    Thumbnails {
        id: u64,
        size: ThumbSize,
        paths: Vec<Vec<u8>>,
    },
    /// Stop thumbnail batch `id` (the client's current one). Unknown or
    /// finished ids are ignored; the batch still ends with
    /// [`Reply::ThumbnailsDone`].
    CancelThumbnails {
        id: u64,
    },
    /// Quick Look (FOG §Performance model, Quick Look): a preview of `path`
    /// (absolute, raw bytes), answered by exactly one [`Reply::Preview`] or
    /// [`Reply::PreviewFailed`] carrying `id`, which the client chooses.
    /// `max_edge` bounds the longest edge of an image preview; the daemon
    /// clamps it to [`PREVIEW_EDGE_MIN`]..=[`PREVIEW_EDGE_MAX`]. A client has
    /// one preview in flight: a new `Preview` cancels its previous one, which
    /// is answered with `PreviewFailed` and [`PreviewFailure::Cancelled`].
    Preview {
        id: u64,
        path: Vec<u8>,
        max_edge: u32,
    },
    /// Stop preview `id` (the client's current one). Unknown or finished ids
    /// are ignored; a preview that was running is still answered, with
    /// [`PreviewFailure::Cancelled`].
    CancelPreview {
        id: u64,
    },
    /// Desktop applications that can open every path in `paths` (absolute,
    /// raw bytes, regular files; at most [`MAX_OPEN_PATHS`]). Answered with
    /// [`Reply::OpenApps`], or `Error` for the first path that cannot be
    /// opened (`ENOENT`, `EISDIR`, ...) or for a bad count (`EINVAL`).
    OpenApps {
        paths: Vec<Vec<u8>>,
    },
    /// Open `paths` (as for [`Request::OpenApps`]) with the desktop
    /// application `app`, a `.desktop` file name. The daemon resolves `app`
    /// and builds the command line itself; the client never supplies one.
    /// Answered with one `Opened` or `Error` per path, in order. An unknown or
    /// unusable `app` is `Error` (`ENOEXEC`) for every path.
    OpenWith {
        paths: Vec<Vec<u8>>,
        app: String,
    },
    /// Every visible installed application, answered with
    /// [`Reply::InstalledApps`].
    InstalledApps,
    /// Every removable drive's filesystem (FOG §Filesystem backend, Mounts),
    /// answered with [`Reply::Drives`]. Without udisks2 on the system bus,
    /// the answer is an empty list, never an error. Mount, unmount and eject
    /// are [`JobSpec::Drive`] jobs: `Request::Job`, then [`Reply::DriveDone`]
    /// or [`Reply::DriveFailed`]. The daemon never mounts anything itself:
    /// udisks2 does, under `/run/media/$USER`.
    Drives,
    /// [`Request::Drives`], then a [`Reply::Drives`] push whenever the list
    /// changes (a drive plugged in or out, mounted or unmounted), until
    /// [`Request::UnsubscribeDrives`] or the client disconnects.
    SubscribeDrives,
    UnsubscribeDrives,
}

/// `ec-fogd` to client.
///
/// `order` is the display order as indices into the entry list. After a
/// `DirDiff`, indices refer to the list produced by [`apply_diff`].
/// `complete == false` means more entries follow as `DirDiff`s. A diff's
/// `changed` carries new metadata for entries already held (matched by
/// name); it never moves an index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    DirSnapshot {
        path: Vec<u8>,
        dir: u64,
        generation: u64,
        entries: Vec<Entry>,
        order: Vec<u32>,
        complete: bool,
    },
    DirDiff {
        dir: u64,
        generation: u64,
        removed: Vec<Vec<u8>>,
        added: Vec<Entry>,
        changed: Vec<Entry>,
        order: Vec<u32>,
        complete: bool,
    },
    Stat(StatReply),
    Error {
        path: Vec<u8>,
        errno: i32,
    },
    JobAccepted {
        id: JobId,
    },
    /// `current` is the path being worked on. `files_skipped` counts the
    /// files a conflict answered with Skip left alone; they are included
    /// in `files_done` (and their bytes in `bytes_done`), so a job that
    /// skipped everything still reaches its totals. The last `JobProgress`
    /// before a job's end state carries its final counts.
    JobProgress {
        id: JobId,
        bytes_done: u64,
        bytes_total: u64,
        files_done: u64,
        files_total: u64,
        files_skipped: u64,
        current: Vec<u8>,
    },
    JobState {
        id: JobId,
        state: JobStatus,
    },
    /// A job's effects were written to the undo journal (broadcast before its
    /// end state). `undoable` is whether `Undo` can reverse them: false for a
    /// permanent delete or any job that replaced a file. A job with no
    /// `Journaled` wrote nothing to the journal. The newest undoable entry is
    /// the one `Undo` reverses, so a later undoable `Journaled` from any
    /// client moves that target (FOG §File operations/Undo journal).
    Journaled {
        id: JobId,
        undoable: bool,
    },
    /// `reason` explains a refused undo (FOG §File operations/Undo journal).
    UndoResult {
        ok: bool,
        reason: Option<String>,
    },
    TrashList(Vec<TrashItem>),
    PlacesList(Vec<Place>),
    /// `fog.kdl` was rejected and the previous valid config stays active
    /// (FOG §Configuration). `line` and `col` are 1-based.
    ConfigError {
        line: u32,
        col: u32,
        msg: String,
    },
    /// `Open` launched a handler for `path`.
    Opened {
        path: Vec<u8>,
    },
    /// Listing `dir` is ordered by `sort`. Follows the first `DirSnapshot`
    /// of every `ListDir` or `Subscribe`, and every `SetSort`.
    Sorted {
        dir: u64,
        sort: Sort,
    },
    /// Space on the filesystem holding `path`, in bytes. `free` is what an
    /// unprivileged user may still write (`f_bavail`).
    FsInfo {
        path: Vec<u8>,
        free: u64,
        total: u64,
    },
    /// `fog.kdl` or `abyss.kdl`'s `fog` block was reloaded and is now active
    /// (FOG §Configuration), broadcast to every client. `text` is `fog.kdl` as
    /// `ec-fogd` accepted it, empty when it is missing (the defaults). `keys`
    /// is the shortcuts as `(target, chords)`: a built-in action's name or a
    /// custom action's name, and its chords as `abyss.kdl` spells them. A
    /// client lays both over the defaults with `ec_fog_config::parse_with`.
    ConfigReloaded {
        text: String,
        keys: Vec<(String, String)>,
    },
    /// Applications for [`Request::OpenApps`]: those that can open every path,
    /// the default for the selection first, then the others. Empty when no
    /// application opens all of them.
    OpenApps {
        apps: Vec<AppInfo>,
    },
    /// Every visible installed application, for "Choose another app", sorted
    /// by display name.
    InstalledApps {
        apps: Vec<AppInfo>,
    },
    /// Hits of search `id`, in walk order (not sorted), in batches of up to
    /// 256. `path` is relative to the search root, components joined with
    /// `/`, raw bytes.
    SearchBatch {
        id: u64,
        hits: Vec<SearchHit>,
    },
    /// The last reply of search `id`. `truncated`: the walk stopped at the
    /// hit or entry bound, so more matches may exist. `cancelled`: stopped
    /// by `CancelSearch`, a newer `Search`, or the client's disconnect (the
    /// last that cannot be received). Batches before it are complete.
    SearchDone {
        id: u64,
        truncated: bool,
        cancelled: bool,
    },
    /// The thumbnail of `path` for batch `id`. `cached` is the absolute path
    /// of the PNG in the freedesktop thumbnail cache (raw bytes); the UI loads
    /// it from there. Pixels never cross the wire.
    Thumbnail {
        id: u64,
        path: Vec<u8>,
        cached: Vec<u8>,
    },
    /// No thumbnail of `path` for batch `id`; the UI keeps its placeholder.
    ThumbnailFailed {
        id: u64,
        path: Vec<u8>,
        reason: ThumbFailure,
    },
    /// The last reply of batch `id`. `cancelled`: stopped by a newer
    /// `Thumbnails`, by `CancelThumbnails`, or by the client's disconnect (the
    /// last that cannot be received). Replies before it are complete.
    ThumbnailsDone {
        id: u64,
        cancelled: bool,
    },
    /// The preview of `path` for request `id`. `size` and `mtime_ns` are the
    /// file's own, read from the file that was previewed (a followed symlink
    /// reports its target). `content` says what was found, see
    /// [`PreviewContent`].
    Preview {
        id: u64,
        path: Vec<u8>,
        size: u64,
        mtime_ns: i128,
        content: PreviewContent,
    },
    /// No preview of `path` for request `id`.
    PreviewFailed {
        id: u64,
        path: Vec<u8>,
        reason: PreviewFailure,
    },
    /// Removable drives, in `id` order: the whole list, sent in answer to
    /// [`Request::Drives`] and [`Request::SubscribeDrives`] and again on
    /// every change while subscribed.
    Drives {
        drives: Vec<Drive>,
    },
    /// A [`JobSpec::Drive`] job succeeded, broadcast before its end state.
    /// `mount_point` is where a mount landed (or where an already-mounted
    /// filesystem is); `None` after unmount and eject.
    DriveDone {
        id: String,
        op: DriveOp,
        mount_point: Option<Vec<u8>>,
    },
    /// A [`JobSpec::Drive`] job was refused, cancelled or failed, broadcast
    /// before its end state.
    DriveFailed {
        id: String,
        op: DriveOp,
        reason: DriveFailure,
    },
}

/// Most drives one [`Reply::Drives`] carries.
pub const MAX_DRIVES: usize = 256;

/// A removable drive's filesystem (FOG §Filesystem backend, Mounts), from
/// udisks2. `id` is the udisks2 object path of the filesystem's block device:
/// the handle [`JobSpec::Drive`] takes. `label` is the volume label, else
/// the udisks hint name, the drive's model, or the device node's name.
/// `mount_point` is the first mount, if mounted. `ejectable` means the
/// drive supports [`DriveOp::Eject`] (by power-off or eject). `size` is in
/// bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Drive {
    pub id: String,
    pub label: String,
    pub size: u64,
    pub mount_point: Option<Vec<u8>>,
    pub ejectable: bool,
}

/// What [`JobSpec::Drive`] does to a drive. `Eject` unmounts every mounted
/// partition of the drive, then powers it off where the drive supports that,
/// else ejects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DriveOp {
    Mount,
    Unmount,
    Eject,
}

/// Why a [`JobSpec::Drive`] job was refused, cancelled or failed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DriveFailure {
    /// `id` is not a removable drive in the current listing (or it vanished).
    NotListed,
    /// [`DriveOp::Unmount`] on a filesystem that is not mounted.
    NotMounted,
    /// [`DriveOp::Eject`] on a drive that can be neither ejected nor
    /// powered off.
    NotSupported,
    /// udisks2 is absent or the system bus is unreachable.
    Unavailable,
    /// polkit refused the action (udisks2 `NotAuthorized`).
    NotAuthorized,
    /// Any other udisks2 error, e.g. the device is busy. `msg` is the
    /// udisks2 error text, at most 256 bytes.
    Failed { msg: String },
    /// An eject or unmount of this drive is pending, so the drive operation
    /// is refused: the drive is about to be removed.
    Ejecting,
    /// Cancelled while waiting for the drive's jobs to end (nothing ran).
    Cancelled,
}

/// Largest thumbnail edge a [`ThumbSize`] asks for (freedesktop thumbnail
/// spec: `normal` 128, `large` 256).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThumbSize {
    Normal,
    Large,
}

/// Why [`Reply::ThumbnailFailed`] has no thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThumbFailure {
    /// Not an absolute path, inside the thumbnail cache, or thumbnails are
    /// not configured.
    Refused,
    /// A directory, FIFO, device, socket, or other non-regular file.
    NotAFile,
    /// Not a format the native decoders read.
    Unsupported,
    /// Larger than the source limit, or over the decoder's dimension or
    /// memory limits.
    TooLarge,
    /// The decoder rejected the file.
    Corrupt,
    /// Reading or writing failed; `errno` as in [`Reply::Error`].
    Io { errno: i32 },
}

/// Most paths one [`Request::Thumbnails`] may carry.
pub const MAX_THUMBNAILS: usize = 512;

/// Smallest and largest longest edge of an image preview, in pixels. A
/// [`Request::Preview`] asks for any `max_edge`; the daemon clamps it here.
pub const PREVIEW_EDGE_MIN: u32 = 256;
pub const PREVIEW_EDGE_MAX: u32 = 2048;

/// Most bytes of a text preview, and most lines of one.
pub const MAX_PREVIEW_TEXT: usize = 64 << 10;
pub const MAX_PREVIEW_LINES: usize = 2000;

/// Most entries a directory preview counts.
pub const MAX_PREVIEW_ITEMS: u32 = 10_000;

/// What a preview found (see [`Reply::Preview`]). Only what Quick Look can
/// show with no system dependency: images, UTF-8 text, directories, and the
/// basic facts of everything else.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PreviewContent {
    /// A PNG downscaled to fit the requested edge, never enlarged. `cached`
    /// is its absolute path in the daemon's private preview cache (raw
    /// bytes), which the UI loads from there; pixels never cross the wire.
    /// `width` and `height` are the original's size in pixels.
    Image {
        cached: Vec<u8>,
        width: u32,
        height: u32,
    },
    /// The file's leading text: valid UTF-8, at most [`MAX_PREVIEW_TEXT`]
    /// bytes and [`MAX_PREVIEW_LINES`] lines. `truncated` means the file
    /// holds more than `text`.
    Text { text: String, truncated: bool },
    /// Entries in the directory, counted up to [`MAX_PREVIEW_ITEMS`].
    /// `truncated` means there are more.
    Directory { items: u32, truncated: bool },
    /// Anything else (a binary file, a non-image, FIFO, device or socket,
    /// or a symlink that does not lead to a regular file, `kind` `Symlink`):
    /// size and mtime only, with `kind`.
    Other { kind: Kind },
}

/// Why [`Reply::PreviewFailed`] has no preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PreviewFailure {
    /// Not an absolute path, or image previews are not configured (no
    /// cache directory).
    Refused,
    /// Stopped by a newer [`Request::Preview`], by [`Request::CancelPreview`],
    /// or by the client's disconnect (the last cannot be received).
    Cancelled,
    /// An image larger than the source limit.
    TooLarge,
    /// A recognised image the decoder rejected.
    Corrupt,
    /// Reading or writing failed; `errno` as in [`Reply::Error`].
    Io { errno: i32 },
}
/// Most paths one [`Request::OpenApps`] or [`Request::OpenWith`] may carry.
pub const MAX_OPEN_PATHS: usize = 512;

/// Most applications one [`Reply::OpenApps`] or [`Reply::InstalledApps`]
/// carries.
pub const MAX_APPS: usize = 256;

/// A desktop application offered by "Open with" (FOG §Desktop interop).
/// `id` is the `.desktop` file name, the handle [`Request::OpenWith`] takes.
/// `name` is the display name, localized when a `Name[locale]` matches the
/// session's locale. `icon` is the `Icon` value, a theme name or a path;
/// empty when the entry has none. Each field is at most 256 bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
}

/// One match of a recursive search (see [`Reply::SearchBatch`]).
/// `kind` comes from the directory entry, without a stat. `size` and
/// `mtime_ns` are read with one `lstat` per match, and are `None` if that
/// failed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: Vec<u8>,
    pub kind: Kind,
    pub size: Option<u64>,
    pub mtime_ns: Option<i128>,
}

/// Longest accepted [`Request::Search`] query, in bytes.
pub const MAX_QUERY: usize = 256;

/// Case-insensitive (ASCII) subsequence match: every byte of `needle`, in
/// order, somewhere in `hay`. The type-to-filter and search matcher (FOG
/// §UI and navigation/Keyboard model); nothing is ranked.
pub fn fuzzy_match(needle: &str, hay: &[u8]) -> bool {
    let mut hay = hay.iter();
    needle
        .as_bytes()
        .iter()
        .all(|n| hay.any(|h| h.eq_ignore_ascii_case(n)))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatReply {
    pub path: Vec<u8>,
    pub kind: Kind,
    pub size: u64,
    pub mtime_ns: i128,
    pub inode: u64,
}

/// Apply a diff: drop entries whose name is in `removed` (order preserved),
/// replace entries named in `changed` in place, then append `added`. Daemon
/// and clients both use this so `order` indices agree on both sides. A
/// `changed` entry with no match is ignored.
pub fn apply_diff(
    entries: &mut Vec<Entry>,
    removed: &[Vec<u8>],
    added: &[Entry],
    changed: &[Entry],
) {
    if !removed.is_empty() {
        let gone: HashSet<&[u8]> = removed.iter().map(Vec::as_slice).collect();
        entries.retain(|e| !gone.contains(e.name.as_slice()));
    }
    if !changed.is_empty() {
        let new: HashMap<&[u8], &Entry> = changed.iter().map(|e| (e.name.as_slice(), e)).collect();
        for e in entries.iter_mut() {
            if let Some(&n) = new.get(e.name.as_slice()) {
                e.clone_from(n);
            }
        }
    }
    entries.extend_from_slice(added);
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("decode: {0}")]
    Decode(#[from] postcard::Error),
    #[error("frame of {0} bytes exceeds MAX_FRAME")]
    TooLarge(u32),
    #[error("protocol version {theirs:?} incompatible with {ours:?}")]
    Version { theirs: Version, ours: Version },
}

/// Encode `body` as one complete frame: length prefix + postcard(Envelope).
pub fn encode<T: Serialize>(body: &T) -> Result<Vec<u8>, FrameError> {
    let env = Envelope {
        version: VERSION,
        body,
    };
    let mut buf = postcard::to_extend(&env, vec![0u8; 4])?;
    let len = buf.len() - 4;
    if len > MAX_FRAME as usize {
        return Err(FrameError::TooLarge(u32::try_from(len).unwrap_or(u32::MAX)));
    }
    buf[..4].copy_from_slice(&(len as u32).to_le_bytes());
    Ok(buf)
}

/// Decode one complete frame (length prefix included). Rejects a different
/// major version before touching the body.
pub fn decode<T: DeserializeOwned>(frame: &[u8]) -> Result<T, FrameError> {
    let Some((hdr, payload)) = frame.split_first_chunk::<4>() else {
        return Err(postcard::Error::DeserializeUnexpectedEnd.into());
    };
    let len = u32::from_le_bytes(*hdr);
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    if payload.len() != len as usize {
        return Err(postcard::Error::DeserializeUnexpectedEnd.into());
    }
    decode_payload(payload)
}

/// Whether a peer speaking `theirs` can be decoded by `ours` (FOG
/// §Architecture/IPC). Postcard is not self-describing, so while the major
/// version is 0 any minor change may alter the layout and is refused; from
/// 1.0 on only the major must match.
pub fn compatible(theirs: Version, ours: Version) -> bool {
    theirs.major == ours.major && (ours.major != 0 || theirs.minor == ours.minor)
}

fn decode_payload<T: DeserializeOwned>(payload: &[u8]) -> Result<T, FrameError> {
    // Envelope fields are serialized in order, so the version is a prefix.
    let (theirs, rest): (Version, _) = postcard::take_from_bytes(payload)?;
    if !compatible(theirs, VERSION) {
        return Err(FrameError::Version {
            theirs,
            ours: VERSION,
        });
    }
    Ok(postcard::from_bytes(rest)?)
}

/// Write one frame.
pub async fn write_frame<W, T>(w: &mut W, body: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let frame = encode(body)?;
    w.write_all(&frame).await?;
    Ok(())
}

/// [`write_frame`] over blocking `std::io`, for threads that own a socket.
pub fn write_frame_blocking<W, T>(w: &mut W, body: &T) -> Result<(), FrameError>
where
    W: std::io::Write,
    T: Serialize,
{
    w.write_all(&encode(body)?)?;
    Ok(())
}

/// [`read_frame`] over blocking `std::io`.
pub fn read_frame_blocking<R, T>(r: &mut R) -> Result<Option<T>, FrameError>
where
    R: std::io::Read,
    T: DeserializeOwned,
{
    let mut hdr = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        let n = r.read(&mut hdr[got..])?;
        if n == 0 {
            if got == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        got += n;
    }
    let len = u32::from_le_bytes(hdr);
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;
    decode_payload(&payload).map(Some)
}

/// Read one frame. `Ok(None)` on clean EOF between frames; EOF mid-frame is
/// an `Io` error. A length over [`MAX_FRAME`] is refused before allocating.
pub async fn read_frame<R, T>(r: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut hdr = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        let n = r.read(&mut hdr[got..]).await?;
        if n == 0 {
            if got == 0 {
                return Ok(None);
            }
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        got += n;
    }
    let len = u32::from_le_bytes(hdr);
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload).await?;
    decode_payload(&payload).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &[u8], kind: Kind) -> Entry {
        Entry::new(name.to_vec(), kind)
    }

    #[tokio::test]
    async fn round_trip_over_duplex() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let bad = vec![b'x', 0xff, 0xfe, b'y'];
        let req = Request::ListDir {
            path: b"/tmp/\xffdir".to_vec(),
        };
        let snap = Reply::DirSnapshot {
            path: b"/tmp".to_vec(),
            dir: 7,
            generation: 3,
            entries: vec![e(&bad, Kind::File), e(b"sub", Kind::Dir)],
            order: vec![1, 0],
            complete: false,
        };
        let stat = Reply::Stat(StatReply {
            path: bad.clone(),
            kind: Kind::Symlink,
            size: 42,
            mtime_ns: -1_000_000_007,
            inode: u64::MAX,
        });
        write_frame(&mut a, &req).await.unwrap();
        write_frame(&mut a, &snap).await.unwrap();
        write_frame(&mut a, &stat).await.unwrap();
        drop(a);
        assert_eq!(read_frame::<_, Request>(&mut b).await.unwrap(), Some(req));
        let got: Reply = read_frame(&mut b).await.unwrap().unwrap();
        assert_eq!(got, snap);
        if let Reply::DirSnapshot { entries, .. } = &got {
            assert_eq!(entries[0].name, bad);
            assert_eq!(entries[0].display(), "x\u{fffd}\u{fffd}y");
        }
        assert_eq!(read_frame::<_, Reply>(&mut b).await.unwrap(), Some(stat));
        assert!(read_frame::<_, Reply>(&mut b).await.unwrap().is_none());
    }

    #[test]
    fn encode_decode_sync() {
        let r = Reply::Error {
            path: b"/nope".to_vec(),
            errno: 2,
        };
        assert_eq!(decode::<Reply>(&encode(&r).unwrap()).unwrap(), r);
    }

    #[tokio::test]
    async fn unknown_major_rejected() {
        let env = Envelope {
            version: Version {
                major: VERSION.major + 1,
                minor: 0,
            },
            body: Request::Stat {
                path: b"/".to_vec(),
            },
        };
        let payload = postcard::to_allocvec(&env).unwrap();
        let mut frame = (payload.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&payload);
        assert!(matches!(
            decode::<Request>(&frame),
            Err(FrameError::Version { theirs, ours }) if theirs.major == 1 && ours == VERSION
        ));
        let (mut a, mut b) = tokio::io::duplex(1024);
        a.write_all(&frame).await.unwrap();
        assert!(matches!(
            read_frame::<_, Request>(&mut b).await,
            Err(FrameError::Version { .. })
        ));
    }

    #[test]
    fn zero_major_minor_mismatch_rejected() {
        let v = |major, minor| Version { major, minor };
        assert!(!compatible(v(0, 1), v(0, 2)));
        assert!(!compatible(v(0, 2), v(0, 1)));
        assert!(compatible(v(0, 2), v(0, 2)));
        assert!(compatible(v(1, 3), v(1, 7)));
        assert!(compatible(v(1, 7), v(1, 3)));
        assert!(!compatible(v(2, 0), v(1, 0)));

        // Over the wire: a 0.1 frame is refused by this 0.2 build.
        let env = Envelope {
            version: v(0, 1),
            body: Request::Undo,
        };
        let payload = postcard::to_allocvec(&env).unwrap();
        let mut frame = (payload.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&payload);
        assert!(matches!(
            decode::<Request>(&frame),
            Err(FrameError::Version { theirs, .. }) if theirs == v(0, 1)
        ));
    }

    #[tokio::test]
    async fn oversized_length_refused() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&(MAX_FRAME + 1).to_le_bytes()).await.unwrap();
        assert!(matches!(
            read_frame::<_, Request>(&mut b).await,
            Err(FrameError::TooLarge(n)) if n == MAX_FRAME + 1
        ));
        let mut frame = u32::MAX.to_le_bytes().to_vec();
        frame.push(0);
        assert!(matches!(
            decode::<Request>(&frame),
            Err(FrameError::TooLarge(u32::MAX))
        ));
    }

    #[tokio::test]
    async fn eof_mid_header_is_error() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[1, 0]).await.unwrap();
        drop(a);
        assert!(matches!(
            read_frame::<_, Request>(&mut b).await,
            Err(FrameError::Io(_))
        ));
    }

    #[test]
    fn apply_diff_retains_order_then_appends() {
        let mut v = vec![
            e(b"a", Kind::File),
            e(b"b", Kind::Dir),
            e(b"c", Kind::File),
            e(b"d", Kind::Other),
        ];
        apply_diff(
            &mut v,
            &[b"b".to_vec(), b"zz".to_vec()],
            &[e(b"e", Kind::Symlink)],
            &[],
        );
        let names: Vec<&[u8]> = v.iter().map(|e| e.name.as_slice()).collect();
        assert_eq!(names, [&b"a"[..], b"c", b"d", b"e"]);
        apply_diff(&mut v, &[], &[], &[]);
        assert_eq!(v.len(), 4);
    }

    #[test]
    fn type_labels() {
        let t = |name: &[u8], kind, mode| {
            Entry {
                mode,
                ..e(name, kind)
            }
            .type_label()
            .into_owned()
        };
        assert_eq!(t(b"src", Kind::Dir, None), "dir");
        assert_eq!(t(b"l", Kind::Symlink, None), "link");
        assert_eq!(t(b"?", Kind::Unknown, None), "");
        assert_eq!(t(b"main.RS", Kind::File, None), "rs");
        assert_eq!(t(b".bashrc", Kind::File, None), "file");
        assert_eq!(t(b"trail.", Kind::File, None), "file");
        assert_eq!(t(b"a.verylongext", Kind::File, None), "file");
        assert_eq!(t(b"run", Kind::File, Some(0o100755)), "exec");
        assert_eq!(t(b"p", Kind::Other, Some(0o010644)), "fifo");
        assert_eq!(t(b"s", Kind::Other, Some(0o140755)), "socket");
        assert_eq!(t(b"x", Kind::Other, None), "other");
    }

    #[test]
    fn apply_diff_changed_updates_in_place() {
        let mut v = vec![e(b"a", Kind::File), e(b"b", Kind::File)];
        let b2 = Entry {
            size: Some(9),
            mtime_ns: Some(-5),
            mode: Some(0o100644),
            ..e(b"b", Kind::File)
        };
        apply_diff(
            &mut v,
            &[b"a".to_vec()],
            &[e(b"c", Kind::Dir)],
            &[b2.clone(), e(b"ghost", Kind::File)],
        );
        assert_eq!(v, [b2, e(b"c", Kind::Dir)]);
    }

    #[test]
    fn v02_requests_round_trip() {
        let p = |s: &[u8]| s.to_vec();
        let reqs = vec![
            Request::Subscribe { path: p(b"/\xffd") },
            Request::Unsubscribe { dir: u64::MAX },
            Request::Job(JobSpec::Copy {
                srcs: vec![p(b"/a"), p(b"/\xfeb")],
                dest: p(b"/d"),
                on_conflict: ConflictPolicy::Ask,
            }),
            Request::Job(JobSpec::Move {
                srcs: vec![p(b"/a")],
                dest: p(b"/d"),
                on_conflict: ConflictPolicy::Skip,
            }),
            Request::Job(JobSpec::Rename {
                path: p(b"/a"),
                new_name: p(b"b\xff"),
                on_conflict: ConflictPolicy::Rename,
            }),
            Request::Job(JobSpec::Trash {
                paths: vec![p(b"/a")],
                on_conflict: ConflictPolicy::Replace,
            }),
            Request::Job(JobSpec::Delete {
                paths: vec![],
                on_conflict: ConflictPolicy::default(),
            }),
            Request::Job(JobSpec::Mkdir {
                path: p(b"/n"),
                on_conflict: ConflictPolicy::Fail,
            }),
            Request::Job(JobSpec::CreateFile {
                path: p(b"/f"),
                on_conflict: ConflictPolicy::Fail,
            }),
            Request::Job(JobSpec::Restore {
                trash_ids: vec![p(b"t1"), p(b"t2")],
                on_conflict: ConflictPolicy::Ask,
            }),
            Request::JobControl {
                id: 1,
                action: JobAction::Pause,
            },
            Request::JobControl {
                id: 2,
                action: JobAction::Resume,
            },
            Request::JobControl {
                id: 3,
                action: JobAction::Cancel,
            },
            Request::JobControl {
                id: 4,
                action: JobAction::Resolve {
                    choice: Resolution::KeepBoth,
                    apply_all: true,
                },
            },
            Request::JobControl {
                id: 5,
                action: JobAction::Resolve {
                    choice: Resolution::Merge,
                    apply_all: false,
                },
            },
            Request::Undo,
            Request::Open {
                path: p(b"/x.txt"),
                app: Some("micro.desktop".into()),
            },
            Request::Open {
                path: p(b"/x.txt"),
                app: None,
            },
            Request::ListTrash,
            Request::Places,
            Request::SetSort {
                dir: 3,
                sort: Sort {
                    key: SortKey::Modified,
                    reverse: true,
                    dirs_first: false,
                },
            },
            Request::FsInfo { path: p(b"/\xffm") },
            Request::Search {
                id: 4,
                root: p(b"/\xffroot"),
                query: "rep".into(),
                show_hidden: true,
            },
            Request::CancelSearch { id: 4 },
        ];
        assert_eq!(ConflictPolicy::default(), ConflictPolicy::Fail);
        for r in reqs {
            assert_eq!(decode::<Request>(&encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn fuzzy_is_an_ordered_case_folded_subsequence() {
        assert!(fuzzy_match("", b"x"));
        assert!(fuzzy_match("RPT", b"report.txt"));
        assert!(fuzzy_match("rep", b"REPORT"));
        assert!(!fuzzy_match("tr", b"report"));
        assert!(!fuzzy_match("aa", b"a"));
        // Raw non-UTF-8 bytes are matched as bytes; only ASCII folds.
        assert!(fuzzy_match("ab", b"\xffa\xfeb"));
    }

    #[tokio::test]
    async fn v02_replies_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let full = Entry {
            size: Some(u64::MAX),
            mtime_ns: Some(i128::MIN),
            mode: Some(0o40755),
            ..e(b"\xffx", Kind::Dir)
        };
        let replies = vec![
            Reply::DirDiff {
                dir: 1,
                generation: 2,
                removed: vec![b"gone".to_vec()],
                added: vec![e(b"new", Kind::File)],
                changed: vec![full],
                order: vec![1, 0],
                complete: true,
            },
            Reply::JobAccepted { id: 7 },
            Reply::JobProgress {
                id: 7,
                bytes_done: 8 << 20,
                bytes_total: u64::MAX,
                files_done: 1,
                files_total: 3,
                files_skipped: 1,
                current: b"/src/\xff".to_vec(),
            },
            Reply::JobState {
                id: 7,
                state: JobStatus::Conflict {
                    src: b"/a/f".to_vec(),
                    dest: b"/b/f".to_vec(),
                },
            },
            Reply::JobState {
                id: 7,
                state: JobStatus::Failed {
                    errno: 28,
                    msg: "no space".into(),
                },
            },
            Reply::JobState {
                id: 8,
                state: JobStatus::Cancelled,
            },
            Reply::Journaled {
                id: 7,
                undoable: true,
            },
            Reply::Journaled {
                id: 8,
                undoable: false,
            },
            Reply::UndoResult {
                ok: false,
                reason: Some("target changed since the operation".into()),
            },
            Reply::UndoResult {
                ok: true,
                reason: None,
            },
            Reply::TrashList(vec![TrashItem {
                id: b"f.txt".to_vec(),
                original_path: b"/home/u/f.txt".to_vec(),
                deleted_s: Some(1_790_000_000),
                kind: Kind::File,
                size: None,
            }]),
            Reply::PlacesList(vec![
                Place {
                    kind: PlaceKind::Home,
                    label: "Home".into(),
                    path: b"/home/u".to_vec(),
                },
                Place {
                    kind: PlaceKind::Bookmark,
                    label: "src".into(),
                    path: b"/home/u/\xffsrc".to_vec(),
                },
            ]),
            Reply::ConfigError {
                line: 3,
                col: 5,
                msg: "unknown key `shwo-hidden`".into(),
            },
            Reply::Opened {
                path: b"/x.txt".to_vec(),
            },
            Reply::Sorted {
                dir: 3,
                sort: Sort::default(),
            },
            Reply::FsInfo {
                path: b"/".to_vec(),
                free: 1 << 30,
                total: u64::MAX,
            },
            Reply::ConfigReloaded {
                text: "appearance {\n    reduce-motion #true\n}\n".into(),
                keys: vec![("view-list".into(), "ctrl+shift+1".into())],
            },
            Reply::ConfigReloaded {
                text: String::new(),
                keys: Vec::new(),
            },
            Reply::SearchBatch {
                id: u64::MAX,
                hits: vec![
                    SearchHit {
                        path: b"a/\xffb".to_vec(),
                        kind: Kind::Symlink,
                        size: None,
                        mtime_ns: None,
                    },
                    SearchHit {
                        path: b"c".to_vec(),
                        kind: Kind::File,
                        size: Some(u64::MAX),
                        mtime_ns: Some(-1),
                    },
                ],
            },
            Reply::SearchDone {
                id: 9,
                truncated: true,
                cancelled: false,
            },
        ];
        for r in &replies {
            write_frame(&mut a, r).await.unwrap();
        }
        drop(a);
        for r in replies {
            assert_eq!(read_frame::<_, Reply>(&mut b).await.unwrap(), Some(r));
        }
        assert!(read_frame::<_, Reply>(&mut b).await.unwrap().is_none());
    }

    #[test]
    fn v04_thumbnails_round_trip() {
        let reqs = vec![
            Request::Thumbnails {
                id: 3,
                size: ThumbSize::Large,
                paths: vec![b"/a/\xffb.png".to_vec(), b"/c".to_vec()],
            },
            Request::Thumbnails {
                id: 0,
                size: ThumbSize::Normal,
                paths: Vec::new(),
            },
            Request::CancelThumbnails { id: u64::MAX },
        ];
        for r in reqs {
            let frame = encode(&r).unwrap();
            assert_eq!(decode::<Request>(&frame).unwrap(), r);
        }
        let replies = vec![
            Reply::Thumbnail {
                id: 3,
                path: b"/a/x".to_vec(),
                cached: b"/home/u/.cache/thumbnails/large/0.png".to_vec(),
            },
            Reply::ThumbnailFailed {
                id: 3,
                path: b"/a/\xfe".to_vec(),
                reason: ThumbFailure::Io { errno: 13 },
            },
            Reply::ThumbnailFailed {
                id: 3,
                path: Vec::new(),
                reason: ThumbFailure::TooLarge,
            },
            Reply::ThumbnailsDone {
                id: 3,
                cancelled: true,
            },
        ];
        for r in replies {
            let frame = encode(&r).unwrap();
            assert_eq!(decode::<Reply>(&frame).unwrap(), r);
        }
    }

    #[test]
    fn v05_open_with_round_trip() {
        let reqs = vec![
            Request::OpenApps {
                paths: vec![b"/a/\xffb.txt".to_vec(), b"/c".to_vec()],
            },
            Request::OpenWith {
                paths: vec![b"/x".to_vec()],
                app: "micro.desktop".into(),
            },
            Request::InstalledApps,
        ];
        for r in reqs {
            assert_eq!(decode::<Request>(&encode(&r).unwrap()).unwrap(), r);
        }
        let app = AppInfo {
            id: "micro.desktop".into(),
            name: "Micro".into(),
            icon: String::new(),
        };
        let replies = vec![
            Reply::OpenApps {
                apps: vec![app.clone()],
            },
            Reply::OpenApps { apps: Vec::new() },
            Reply::InstalledApps { apps: vec![app] },
        ];
        for r in replies {
            assert_eq!(decode::<Reply>(&encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn v06_drives_round_trip() {
        let reqs = vec![
            Request::Drives,
            Request::SubscribeDrives,
            Request::UnsubscribeDrives,
        ];
        for r in reqs {
            assert_eq!(decode::<Request>(&encode(&r).unwrap()).unwrap(), r);
        }
        let drive = Drive {
            id: "/org/freedesktop/UDisks2/block_devices/sdb1".into(),
            label: "My Disk".into(),
            size: 1 << 34,
            mount_point: Some(b"/run/media/u/My Disk".to_vec()),
            ejectable: true,
        };
        let replies = vec![
            Reply::Drives { drives: Vec::new() },
            Reply::Drives {
                drives: vec![drive.clone()],
            },
            Reply::DriveDone {
                id: drive.id.clone(),
                op: DriveOp::Unmount,
                mount_point: None,
            },
            Reply::DriveFailed {
                id: drive.id.clone(),
                op: DriveOp::Mount,
                reason: DriveFailure::NotAuthorized,
            },
            Reply::DriveFailed {
                id: drive.id,
                op: DriveOp::Eject,
                reason: DriveFailure::Failed {
                    msg: "device is busy".into(),
                },
            },
        ];
        for r in replies {
            assert_eq!(decode::<Reply>(&encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn preview_messages_round_trip() {
        let reqs = [
            Request::Preview {
                id: 3,
                path: b"/home/u/pic.png".to_vec(),
                max_edge: 1024,
            },
            Request::CancelPreview { id: 3 },
        ];
        for r in reqs {
            assert_eq!(decode::<Request>(&encode(&r).unwrap()).unwrap(), r);
        }
        let replies = [
            Reply::Preview {
                id: 3,
                path: b"/home/u/pic.png".to_vec(),
                size: 4096,
                mtime_ns: 1_700_000_000_123_456_789,
                content: PreviewContent::Image {
                    cached: b"/c/fog/preview/x.png".to_vec(),
                    width: 4000,
                    height: 3000,
                },
            },
            Reply::Preview {
                id: 3,
                path: b"/home/u/notes.txt".to_vec(),
                size: 12,
                mtime_ns: -1,
                content: PreviewContent::Text {
                    text: "héllo\n".into(),
                    truncated: true,
                },
            },
            Reply::Preview {
                id: 3,
                path: b"/home/u".to_vec(),
                size: 4096,
                mtime_ns: 0,
                content: PreviewContent::Directory {
                    items: 12,
                    truncated: false,
                },
            },
            Reply::Preview {
                id: 3,
                path: b"/dev/fifo".to_vec(),
                size: 0,
                mtime_ns: 0,
                content: PreviewContent::Other { kind: Kind::Other },
            },
            Reply::PreviewFailed {
                id: 3,
                path: b"/x".to_vec(),
                reason: PreviewFailure::Io { errno: 2 },
            },
            Reply::PreviewFailed {
                id: 3,
                path: b"/x".to_vec(),
                reason: PreviewFailure::Cancelled,
            },
        ];
        for r in replies {
            assert_eq!(decode::<Reply>(&encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn v09_drive_jobs_round_trip() {
        let id = "/org/freedesktop/UDisks2/block_devices/sdb1";
        let reqs = [
            Request::Job(JobSpec::Drive {
                id: id.into(),
                op: DriveOp::Mount,
            }),
            Request::Job(JobSpec::Drive {
                id: id.into(),
                op: DriveOp::Eject,
            }),
        ];
        for r in reqs {
            assert_eq!(decode::<Request>(&encode(&r).unwrap()).unwrap(), r);
        }
        let replies = [
            Reply::JobState {
                id: 9,
                state: JobStatus::Waiting { jobs: 2 },
            },
            Reply::DriveFailed {
                id: id.into(),
                op: DriveOp::Eject,
                reason: DriveFailure::Ejecting,
            },
            Reply::DriveFailed {
                id: id.into(),
                op: DriveOp::Unmount,
                reason: DriveFailure::Cancelled,
            },
        ];
        for r in replies {
            assert_eq!(decode::<Reply>(&encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn v08_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        old[4 + 1] = 8;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 8 } && ours == VERSION
        ));
    }

    #[test]
    fn v07_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        // Envelope prefix: major (u16 varint) then minor (u16 varint).
        old[4 + 1] = 7;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 7 } && ours == VERSION
        ));
    }

    #[test]
    fn v06_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        // Envelope prefix: major (u16 varint) then minor (u16 varint).
        old[4 + 1] = 6;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 6 } && ours == VERSION
        ));
    }

    #[test]
    fn v05_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        // Envelope prefix: major (u16 varint) then minor (u16 varint).
        old[4 + 1] = 5;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 5 } && ours == VERSION
        ));
    }

    #[test]
    fn v03_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        // Envelope prefix: major (u16 varint) then minor (u16 varint).
        old[4 + 1] = 3;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 3 } && ours == VERSION
        ));
    }

    #[test]
    fn v04_peers_are_refused() {
        let frame = encode(&Request::Places).unwrap();
        let mut old = frame.clone();
        // Envelope prefix: major (u16 varint) then minor (u16 varint).
        old[4 + 1] = 4;
        assert!(matches!(
            decode::<Request>(&old),
            Err(FrameError::Version { theirs, ours })
                if theirs == Version { major: 0, minor: 4 } && ours == VERSION
        ));
    }
}
