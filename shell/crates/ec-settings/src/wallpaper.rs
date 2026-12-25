// SPDX-License-Identifier: AGPL-3.0-only
//! The Wallpaper page's one place to set the picture, per display or for all
//! (`wallpaper.path`, `.mode`, `.color` and the `wallpaper.output` overrides).
//!
//! The page lists the displays and has one card for the display picked. The
//! default target is "All displays", whose card writes the global keys with
//! `set_config_value`; any other display's card writes that display's override
//! block. With exactly one connected display there is only that one card, and
//! it writes the global keys and removes the display's override in the same
//! action: a stale override can never hide a change (it did on a single
//! HDMI-A-1 monitor). One undo takes back both. The schema page no longer
//! carries the global picture, sizing or colour rows.
//!
//! The compositor keeps one global picture (`wallpaper.path`, `.mode`,
//! `.color`) and a list of per-connector overrides. The list comes back from
//! `get_config` under `collections."wallpaper.output"`; every write is a
//! `set_config_collection` call on one connector. An upsert replaces the whole
//! override block, so each write carries the block's other fields as they are,
//! and a `null` field inherits the global value. A block with nothing left in
//! it is removed, which is what "Use the same as all displays" does.
//!
//! Every change applies live, as the Display pane's do, and is undoable: the
//! toast takes back the block as it was. A picture's size is read from its
//! file header, so the page can say when a picture is much smaller than the
//! display it is set to cover. Nothing here decodes an image for the size;
//! the lock picture's thumbnail is decoded once, off the UI thread, by the
//! login screen's own reader.
//!
//! The lock screen's picture (`wallpaper.lock-path`) is a global key, not a
//! collection, so it has its own block under the desktop picture. It is set
//! and cleared with `set_config_value` (`null` clears it), read with
//! `get_config {path}`, and undone the same way as an override: the toast
//! takes back the value it replaced. A chosen file must have a header this
//! page can read; one that does not is refused with the banner and nothing
//! is written. A file the compositor cannot draw falls back to the desktop
//! picture at draw time, which is not an error here.

mod view;

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use iced::Task;
use serde_json::{json, Value};

use crate::app::{App, Message, Undoable};
use crate::conn::Problem;
use crate::output::Output;

pub use view::{card, hero, lock_block, status};

/// The collection node, as `get_config` and `set_config_collection` name it.
pub const COLLECTION: &str = "wallpaper.output";
/// The global keys an override inherits.
pub const PATH: &str = "wallpaper.path";
pub const MODE: &str = "wallpaper.mode";
pub const COLOR: &str = "wallpaper.color";
/// The picture the lock screen shows instead of `PATH`; unset keeps `PATH`.
pub const LOCK_PATH: &str = "wallpaper.lock-path";
/// The target name that means the global keys ("All displays"). A connector is
/// never called this, so it can share a `String` with connector names.
pub const ALL: &str = "*";
/// What the compositor does with a global key nobody has set.
pub const DEFAULT_MODE: &str = "fill";
/// A picture needing more than this to cover its display is called out. Above
/// about 2x the enlargement is visible as softness, so a note is worth a line.
pub const WARN_SCALE: f64 = 2.0;

/// One connector's override block. `None` is a field that inherits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub name: String,
    pub path: Option<String>,
    pub mode: Option<String>,
    pub color: Option<String>,
}

impl Entry {
    /// A block with no field set is no override at all.
    fn is_empty(&self) -> bool {
        self.path.is_none() && self.mode.is_none() && self.color.is_none()
    }
}

/// A display in the page's list: a connected output, or an unplugged one
/// that still has an override (so the override can be changed or removed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub connected: bool,
}

/// One edit to a connector's block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Path(Option<String>),
    Mode(Option<String>),
    Color(Option<String>),
    /// "Use the same as all displays": the whole block goes.
    Clear,
}

/// What one write sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Upsert(Entry),
    Remove(String),
}

/// What undoing one change writes back: a display's block as it was (or none),
/// or the lock picture as it was (or unset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restore {
    Output(OutputRestore),
    Lock(Option<String>),
    /// A global key and/or a display's override, as they were.
    Global(GlobalRestore),
}

/// What undoing a global write puts back: the key as it was (when the write
/// changed one), and the override block the write removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalRestore {
    pub global: Option<(&'static str, Option<String>)>,
    pub output: Option<OutputRestore>,
}

/// The global keys as the compositor holds them; `None` is unset.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Globals {
    pub path: Option<String>,
    pub mode: Option<String>,
    pub color: Option<String>,
}

impl Globals {
    fn get(&self, key: &str) -> Option<&String> {
        match key {
            PATH => self.path.as_ref(),
            MODE => self.mode.as_ref(),
            _ => self.color.as_ref(),
        }
    }
}

/// One write to the global keys: the `set_config_value` params (if a key
/// changes), the override to remove (if one was in the way) and the undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalWrite {
    pub set: Option<Value>,
    pub remove: Option<Plan>,
    pub undo: GlobalRestore,
}

/// One display's block, as it was before a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputRestore {
    pub name: String,
    pub before: Option<Entry>,
}

/// One change to the lock picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockChange {
    /// Use this file. It has passed [`check_picture`].
    Choose(String),
    /// Back to the desktop picture.
    Clear,
}

/// What one lock change writes, the undo it leaves, and what the toast says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockWrite {
    pub params: Value,
    pub undo: Restore,
    pub note: String,
}

/// The page's state. Read on every reload and on every config change, so it
/// is never older than the compositor's answer.
#[derive(Debug, Clone, Default)]
pub struct Pane {
    /// Every override the compositor reports, in file order.
    pub entries: Vec<Entry>,
    /// The displays the page lists: connected first, then unplugged overrides.
    pub listed: Vec<Listed>,
    /// Header-read size of each picture a listed display uses, by path. A
    /// picture that cannot be read is absent.
    pub sizes: HashMap<String, (u32, u32)>,
    /// The display the page is about; `None` is "All displays".
    pub selected: Option<String>,
    /// The target whose colour picker is open ([`ALL`] or a connector).
    pub picker: Option<String>,
    /// A colour held in the picker and not yet written. It is written on
    /// release, so a drag is one write and not one per pixel.
    pub drag: Option<(String, [u8; 4])>,
    /// The lock-screen picture the compositor reports; `None` is unset, and
    /// the lock keeps the desktop picture.
    pub lock: Option<String>,
    /// What each connected display shows behind the lock when the lock has no
    /// picture of its own: that display's resolved desktop picture.
    pub faces: Vec<Face>,
    /// Thumbnails by path, for the lock picture or the displays' pictures. A
    /// `None` picture is one that would not decode: it is held like any
    /// other, so it is not retried on every message.
    pub lock_thumbs: HashMap<String, (Stamp, Option<iced::widget::image::Handle>)>,
    /// The path whose thumbnail is being decoded now.
    pub lock_busy: Option<String>,
}

/// A file's modification time and length, so a thumbnail is decoded again
/// when the file under its path is replaced. A missing file is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stamp(Option<std::time::SystemTime>, u64);

impl Stamp {
    /// The stamp of `path` now (one `stat`; never from a `view`).
    pub fn of(path: &str) -> Stamp {
        std::fs::metadata(path)
            .map(|m| Stamp(m.modified().ok(), m.len()))
            .unwrap_or_default()
    }
}

/// One connected display's resolved desktop picture, as the lock draws it
/// when it has no picture of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    pub name: String,
    /// Its own picture, else the global one; `None` is the colour alone.
    pub path: Option<String>,
    /// Its sizing mode, resolved.
    pub mode: String,
    /// Whether its own block sets a mode other than the global one.
    pub mode_differs: bool,
    /// Its colour, `#rrggbb[aa]`, if either level sets one.
    pub color: Option<String>,
}

/// The faces of the connected displays, in list order, each resolved the way
/// the compositor resolves it: the display's own field, else the global key.
pub fn faces(listed: &[Listed], entries: &[Entry], g: &Globals) -> Vec<Face> {
    let gmode = g.mode.clone().unwrap_or_else(|| DEFAULT_MODE.to_owned());
    listed
        .iter()
        .filter(|l| l.connected)
        .map(|l| {
            let e = entries.iter().find(|e| e.name == l.name);
            let own_mode = e.and_then(|e| e.mode.clone());
            Face {
                name: l.name.clone(),
                path: e.and_then(|e| e.path.clone()).or_else(|| g.path.clone()),
                mode_differs: own_mode.as_ref().is_some_and(|m| *m != gmode),
                mode: own_mode.unwrap_or_else(|| gmode.clone()),
                color: e.and_then(|e| e.color.clone()).or_else(|| g.color.clone()),
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Pick a display; `None` is "All displays".
    Select(Option<String>),
    /// Open the file chooser for this display's picture.
    Browse(String),
    /// The chooser answered: a path, a cancel, or why it could not open.
    Browsed(String, Result<Option<std::path::PathBuf>, String>),
    /// Set this display's sizing mode.
    Mode(String, String),
    /// Open or close this display's colour picker.
    Picker(String),
    /// The picker moved to this colour.
    Drag(String, [u8; 4]),
    /// The picker was let go: write the colour held.
    Release(String),
    /// Use the same as all displays.
    Clear(String),
    /// Choose the lock screen's picture with the file chooser.
    LockBrowse,
    /// The chooser answered for the lock picture.
    LockBrowsed(Result<Option<PathBuf>, String>),
    /// The lock screen goes back to the desktop picture.
    LockClear,
    /// A thumbnail decoded for this lock path; `None` if it would not decode.
    LockThumb(String, Stamp, Option<iced::widget::image::Handle>),
}

impl Pane {
    /// The entry for a connector, if it has an override.
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// The display the card is about, when there is one to show.
    pub fn card_for(&self) -> Option<&str> {
        let name = self.selected.as_deref()?;
        self.listed.iter().any(|l| l.name == name).then_some(name)
    }

    /// The only connected display, when there is exactly one. Its card is the
    /// global one: there is nothing for an override to be different from.
    pub fn single(&self) -> Option<&str> {
        let mut it = self.listed.iter().filter(|l| l.connected);
        let first = it.next()?;
        it.next().is_none().then_some(first.name.as_str())
    }

    /// The card the page shows: a display's own, or the global one. The one
    /// connected display never has a card of its own.
    pub fn card_target(&self) -> Option<&str> {
        self.card_for().filter(|n| self.single() != Some(*n))
    }

    /// The key of the target shown ([`ALL`] or a connector), for the picker.
    pub fn target_key(&self) -> &str {
        self.card_target().unwrap_or(ALL)
    }
}

/// Read the `wallpaper.output` collection out of a `get_config` reply's
/// `collections`. The connector field is `name` in the contract; the
/// compositor's read spells it `output`, so both are taken. An entry without
/// one is skipped, not an error.
pub fn parse(collections: &Value) -> Vec<Entry> {
    collections
        .get(COLLECTION)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(entry_of).collect())
        .unwrap_or_default()
}

fn entry_of(v: &Value) -> Option<Entry> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| v.get("output").and_then(Value::as_str))?;
    let field = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Some(Entry {
        name: name.to_owned(),
        path: field("path"),
        mode: field("mode"),
        color: field("color"),
    })
}

/// The display list: every connected connector, then each unplugged one that
/// has an override. A connector is listed once.
pub fn listed(connected: &[&str], entries: &[Entry]) -> Vec<Listed> {
    let mut out: Vec<Listed> = Vec::new();
    for name in connected {
        if !out.iter().any(|l| l.name == *name) {
            out.push(Listed {
                name: (*name).to_owned(),
                connected: true,
            });
        }
    }
    for e in entries {
        if !out.iter().any(|l| l.name == e.name) {
            out.push(Listed {
                name: e.name.clone(),
                connected: false,
            });
        }
    }
    out
}

/// The block a change leaves a connector with, as one write: `None` when the
/// change is a no-op (nothing is sent), otherwise an upsert of the whole
/// block, or a removal when nothing is left in it.
pub fn plan(current: Option<&Entry>, name: &str, change: Change) -> Option<Plan> {
    let mut next = current.cloned().unwrap_or_else(|| Entry {
        name: name.to_owned(),
        ..Entry::default()
    });
    match change {
        Change::Path(v) => next.path = v,
        Change::Mode(v) => next.mode = v,
        Change::Color(v) => next.color = v,
        Change::Clear => {
            next.path = None;
            next.mode = None;
            next.color = None;
        }
    }
    match current {
        None if next.is_empty() => None,
        None => Some(Plan::Upsert(next)),
        Some(c) if *c == next => None,
        Some(_) if next.is_empty() => Some(Plan::Remove(name.to_owned())),
        Some(_) => Some(Plan::Upsert(next)),
    }
}

/// The `set_config_collection` params for a plan. Every field of an upsert is
/// sent, `null` included: an absent key would be read as "keep", and the
/// block is replaced whole.
pub fn params(plan: &Plan) -> Value {
    match plan {
        Plan::Upsert(e) => json!({
            "collection": COLLECTION,
            "op": "upsert",
            "name": e.name,
            "entry": { "path": e.path, "mode": e.mode, "color": e.color },
        }),
        Plan::Remove(name) => json!({
            "collection": COLLECTION,
            "op": "remove",
            "name": name,
        }),
    }
}

/// The write that takes an undo back.
pub fn restore_plan(r: &OutputRestore) -> Plan {
    match &r.before {
        Some(e) => Plan::Upsert(e.clone()),
        None => Plan::Remove(r.name.clone()),
    }
}

/// The write one change to the global card makes. `stale` is the override of
/// the display the card covers when it is the only one connected: it is
/// removed in the same action, so the change shows. `None` when nothing
/// changes (the same value and no override in the way, or a change that is
/// not a global one).
pub fn global_write(globals: &Globals, change: &Change, stale: Option<&Entry>) -> Option<GlobalWrite> {
    let (key, next) = match change {
        Change::Path(v) => (PATH, v),
        // Sizing and colour always hold a value; "inherit" means nothing here.
        Change::Mode(Some(v)) => (MODE, &Some(v.clone())),
        Change::Color(Some(v)) => (COLOR, &Some(v.clone())),
        Change::Mode(None) | Change::Color(None) | Change::Clear => return None,
    };
    let current = globals.get(key).cloned();
    let changes = *next != current;
    if !changes && stale.is_none() {
        return None;
    }
    Some(GlobalWrite {
        set: changes.then(|| global_params(key, next.as_deref())),
        remove: stale.map(|e| Plan::Remove(e.name.clone())),
        undo: GlobalRestore {
            global: changes.then_some((key, current)),
            output: stale.map(|e| OutputRestore {
                name: e.name.clone(),
                before: Some(e.clone()),
            }),
        },
    })
}

/// The `set_config_value` params for a global key; `null` unsets it.
pub fn global_params(key: &str, value: Option<&str>) -> Value {
    json!({ "path": key, "value": value })
}

/// The `get_config` params that read the lock picture.
pub fn lock_request() -> Value {
    json!({ "path": LOCK_PATH })
}

/// The lock picture a `get_config` reply holds: the first key's `value`, or
/// `None` when it is `null`, empty or missing (the desktop picture is kept).
pub fn lock_of(reply: &Value) -> Option<String> {
    reply
        .get("keys")?
        .as_array()?
        .first()?
        .get("value")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The `set_config_value` params for the lock picture: its path, and the
/// file, or `null` to clear it. Every write and every undo sends this shape.
pub fn lock_params(value: Option<&str>) -> Value {
    json!({ "path": LOCK_PATH, "value": value })
}

/// The write a lock change makes against the picture `current`, the undo it
/// leaves and the toast's words. `None` when nothing changes (the same file
/// again, or clearing an unset lock): nothing is sent and nothing is undone.
pub fn lock_write(current: Option<&str>, change: LockChange) -> Option<LockWrite> {
    let next = match change {
        LockChange::Choose(p) => Some(p),
        LockChange::Clear => None,
    };
    if next.as_deref() == current {
        return None;
    }
    Some(LockWrite {
        params: lock_params(next.as_deref()),
        undo: Restore::Lock(current.map(str::to_owned)),
        note: describe_lock(next.as_deref()),
    })
}

/// What the toast says a lock change did.
fn describe_lock(next: Option<&str>) -> String {
    match next {
        Some(p) => format!("lock screen: picture {}", file_name(p)),
        None => "lock screen: same as desktop".to_owned(),
    }
}

/// A path's file name, for the toast and the banner: never its directory.
pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |f| f.to_string_lossy().into_owned())
}

/// The page's own check on a file chosen for the lock: it must open and have
/// a header this page can read (PNG or JPEG). The refusal names the file only.
pub fn check_picture(path: &Path) -> Result<(), String> {
    let name = file_name(&path.to_string_lossy());
    let mut file = File::open(path).map_err(|_| format!("{name} could not be read. Nothing was changed."))?;
    check_header(&mut file, &name)
}

/// [`check_picture`] over any seekable reader, for a file already open.
pub fn check_header<R: Read + Seek>(r: &mut R, name: &str) -> Result<(), String> {
    header_size(r)
        .map(|_| ())
        .ok_or_else(|| format!("{name} is not a PNG or JPEG the page can read. Nothing was changed."))
}

/// The next picture a thumbnail is wanted for: the lock's own, else each
/// display's. One decode runs at a time; the next starts when it lands.
pub fn thumb_wanted(pane: &Pane) -> Option<&str> {
    if pane.lock_busy.is_some() {
        return None;
    }
    let shown: Vec<&str> = match pane.lock.as_deref() {
        Some(p) => vec![p],
        None => pane.faces.iter().filter_map(|f| f.path.as_deref()).collect(),
    };
    // Held at the file's current stamp is done; a replaced file is wanted again.
    shown.into_iter().find(|p| {
        pane.lock_thumbs
            .get(*p)
            .is_none_or(|(held, _)| *held != Stamp::of(p))
    })
}

/// The picture's pixel size from its file header, for PNG and JPEG only. A
/// file that is missing, unreadable or another format is `None`, and the
/// page shows nothing for it.
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    header_size(&mut file)
}

/// [`image_size`] over any seekable reader.
pub fn header_size<R: Read + Seek>(r: &mut R) -> Option<(u32, u32)> {
    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    r.seek(SeekFrom::Start(0)).ok()?;
    let mut sig = [0u8; 8];
    r.read_exact(&mut sig).ok()?;
    if sig == PNG {
        // length(4), "IHDR"(4), width(4), height(4), all big-endian.
        let mut ihdr = [0u8; 16];
        r.read_exact(&mut ihdr).ok()?;
        if &ihdr[4..8] != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes(ihdr[8..12].try_into().ok()?);
        let h = u32::from_be_bytes(ihdr[12..16].try_into().ok()?);
        return dims(w, h);
    }
    if sig[..2] == [0xFF, 0xD8] {
        return jpeg_size(r);
    }
    None
}

/// Walk the JPEG segments to the first frame header (SOF0..SOF15, but not the
/// DHT, JPG and DAC markers that share the range). Each step consumes at least
/// two bytes, so a short or corrupt file ends in a read error, not a loop.
fn jpeg_size<R: Read + Seek>(r: &mut R) -> Option<(u32, u32)> {
    r.seek(SeekFrom::Start(2)).ok()?;
    let mut b = [0u8; 1];
    loop {
        r.read_exact(&mut b).ok()?;
        if b[0] != 0xFF {
            return None;
        }
        // Fill bytes may pad a marker.
        loop {
            r.read_exact(&mut b).ok()?;
            if b[0] != 0xFF {
                break;
            }
        }
        let m = b[0];
        match m {
            // Standalone markers carry no length.
            0x01 | 0xD0..=0xD7 => continue,
            // End of image or start of scan before any frame header.
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let mut len = [0u8; 2];
        r.read_exact(&mut len).ok()?;
        let len = i64::from(u16::from_be_bytes(len));
        if len < 2 {
            return None;
        }
        let frame = (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC);
        if frame {
            // precision(1), height(2), width(2).
            let mut sof = [0u8; 5];
            r.read_exact(&mut sof).ok()?;
            let h = u32::from(u16::from_be_bytes([sof[1], sof[2]]));
            let w = u32::from(u16::from_be_bytes([sof[3], sof[4]]));
            return dims(w, h);
        }
        r.seek(SeekFrom::Current(len - 2)).ok()?;
    }
}

fn dims(w: u32, h: u32) -> Option<(u32, u32)> {
    (w > 0 && h > 0).then_some((w, h))
}

/// How far a picture is enlarged to cover a display: the larger of the two
/// ratios, so the picture fills both ways. A picture bigger than the display
/// is below 1.
pub fn cover_scale(picture: (u32, u32), display: (i64, i64)) -> f64 {
    let (pw, ph) = (f64::from(picture.0), f64::from(picture.1));
    let (dw, dh) = (display.0 as f64, display.1 as f64);
    (dw / pw).max(dh / ph)
}

/// The enlargement to call out, or `None` when it is at or under
/// [`WARN_SCALE`].
pub fn scale_warning(picture: (u32, u32), display: (i64, i64)) -> Option<f64> {
    let s = cover_scale(picture, display);
    (s > WARN_SCALE).then_some(s)
}

/// The global keys as the page last read them.
pub fn globals(app: &App) -> Globals {
    let get = |k: &str| {
        app.key(k)
            .and_then(|k| k.value.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Globals {
        path: get(PATH),
        mode: get(MODE),
        color: get(COLOR),
    }
}

/// The picture a display shows: its own, else the global one. `None` when
/// the global path is unset (the colour alone).
pub fn effective_path(app: &App, name: &str) -> Option<String> {
    let own = app.wall.entry(name).and_then(|e| e.path.clone());
    own.or_else(|| {
        app.key(PATH)
            .and_then(|k| k.value.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    })
}

/// Re-read the overrides and the picture sizes. Runs on every reload and
/// config change, never from a `view`: a header read is a few bytes, but it
/// is still a file.
pub(crate) fn read(app: &mut App) {
    app.wall.entries = parse(&app.conn.collections);
    relist(app);
    let mut sizes = HashMap::new();
    for l in &app.wall.listed {
        if let Some(path) = effective_path(app, &l.name) {
            if let Some(size) = image_size(Path::new(&path)) {
                sizes.insert(path, size);
            }
        }
    }
    app.wall.sizes = sizes;
    // The lock picture is a key of its own, read on every reload with the rest.
    match app.conn.call("get_config", lock_request()) {
        Ok(reply) => app.wall.lock = lock_of(&reply),
        Err(e) => app.banner = Some(e),
    }
}

/// Rebuild the display list from the outputs and overrides held now.
pub(crate) fn relist(app: &mut App) {
    let connected: Vec<&str> = app.outputs.iter().map(|o| o.name.as_str()).collect();
    let listed = listed(&connected, &app.wall.entries);
    app.wall.listed = listed;
    if app
        .wall
        .selected
        .as_ref()
        .is_some_and(|s| !app.wall.listed.iter().any(|l| &l.name == s))
    {
        app.wall.selected = None;
    }
    if app
        .wall
        .picker
        .as_ref()
        .is_some_and(|p| p != app.wall.target_key())
    {
        app.wall.picker = None;
    }
    let g = globals(app);
    app.wall.faces = faces(&app.wall.listed, &app.wall.entries, &g);
}

/// The thumbnail task the lock picture needs, if any: the decode runs on a
/// thread (the login screen's reader, which is the same picture the greeter
/// shows), and its answer comes back as [`Msg::LockThumb`]. Called after
/// every message while the page is open, so a reload or an outside change
/// is picked up without a view ever reading a file.
pub fn thumb_task(app: &mut App) -> Task<Message> {
    let Some(path) = thumb_wanted(&app.wall).map(str::to_owned) else {
        return Task::none();
    };
    app.wall.lock_busy = Some(path.clone());
    let stamp = Stamp::of(&path);
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    let worker = path.clone();
    std::thread::spawn(move || {
        let preview = thumb_of(Path::new(&worker));
        let _ = tx.send(preview);
    });
    Task::perform(async move { rx.await.ok().flatten() }, move |preview| {
        Message::Wall(Msg::LockThumb(path.clone(), stamp, preview))
    })
}

/// The thumbnail of a picture for a lock tile: shrunk to fit 640 on its long
/// side, aspect kept and nothing cropped, so the tile's frame can show what
/// `fill`, `fit` and `center` do to it. Off the UI thread; any failure is
/// `None` (the colour stands in).
fn thumb_of(path: &Path) -> Option<iced::widget::image::Handle> {
    /// The same ceiling the login page reads a chosen file under.
    const MAX_FILE: u64 = 128 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let thumb = reader.decode().ok()?.thumbnail(640, 640).to_rgba8();
    Some(iced::widget::image::Handle::from_rgba(
        thumb.width(),
        thumb.height(),
        thumb.into_raw(),
    ))
}

/// The output a listed connector is, if it is connected.
pub fn output_of<'a>(app: &'a App, name: &str) -> Option<&'a Output> {
    app.outputs.iter().find(|o| o.name == name)
}

pub fn update(app: &mut App, msg: Msg) -> Task<Message> {
    match msg {
        Msg::Select(sel) => {
            app.wall.selected = sel;
            app.wall.picker = None;
            app.wall.drag = None;
        }
        Msg::Browse(name) => {
            return Task::perform(crate::portal::pick_image(), move |r| {
                Message::Wall(Msg::Browsed(name.clone(), r))
            });
        }
        Msg::Browsed(name, result) => match result {
            // As the lock's Choose does: a file the page cannot read is refused
            // with the banner, and nothing is written.
            Ok(Some(p)) => match check_picture(&p) {
                Ok(()) => write(app, &name, Change::Path(Some(p.to_string_lossy().into_owned()))),
                Err(e) => return crate::app::refuse(app, e),
            },
            Ok(None) => {}
            Err(e) => app.banner = Some(Problem::Other(e)),
        },
        Msg::Mode(name, mode) => write(app, &name, Change::Mode(Some(mode))),
        Msg::Picker(name) => {
            app.wall.picker = if app.wall.picker.as_ref() == Some(&name) {
                None
            } else {
                Some(name)
            };
        }
        Msg::Drag(name, rgba) => app.wall.drag = Some((name, rgba)),
        Msg::Release(name) => {
            if let Some((held, rgba)) = app.wall.drag.clone() {
                if held == name {
                    app.wall.drag = None;
                    let hex = crate::schema::hex(rgba, false);
                    write(app, &name, Change::Color(Some(hex)));
                }
            }
        }
        Msg::Clear(name) => write(app, &name, Change::Clear),
        Msg::LockBrowse => {
            return Task::perform(crate::portal::pick_image(), |r| {
                Message::Wall(Msg::LockBrowsed(r))
            });
        }
        Msg::LockBrowsed(result) => match result {
            Ok(Some(p)) => match check_picture(&p) {
                Ok(()) => write_lock(app, LockChange::Choose(p.to_string_lossy().into_owned())),
                // The page's error treatment: the note, and nothing written.
                Err(e) => return crate::app::refuse(app, e),
            },
            Ok(None) => {}
            Err(e) => app.banner = Some(Problem::Other(e)),
        },
        Msg::LockClear => write_lock(app, LockChange::Clear),
        Msg::LockThumb(path, stamp, preview) => {
            if app.wall.lock_busy.as_deref() == Some(path.as_str()) {
                app.wall.lock_busy = None;
            }
            app.wall.lock_thumbs.insert(path, (stamp, preview));
        }
    }
    Task::none()
}

/// One lock change, live: send it, toast it with its undo, and re-read. A
/// refusal is the banner, as the display writes are.
fn write_lock(app: &mut App, change: LockChange) {
    let current = app.wall.lock.clone();
    let Some(w) = lock_write(current.as_deref(), change) else {
        return;
    };
    match app.conn.call("set_config_value", w.params).map(|_| ()) {
        Ok(()) => {
            app.banner = None;
            app.undo.push(w.note, Undoable::Wall(w.undo));
            app.reload();
        }
        Err(problem) => app.banner = Some(problem),
    }
}

/// One change, live: send it, toast it with its undo, and re-read. A refusal
/// is the banner, with the compositor's own words (`entry.mode: …`).
fn write(app: &mut App, name: &str, change: Change) {
    // The global card, or the only connected display (whose card is the global
    // one): write the global keys, and clear that display's override with it.
    let single = app.wall.single().map(str::to_owned);
    if name == ALL || single.as_deref() == Some(name) {
        let label = if name == ALL { "All displays" } else { name };
        let note = describe(label, &change);
        let stale = single.as_deref().and_then(|n| app.wall.entry(n)).cloned();
        let Some(w) = global_write(&globals(app), &change, stale.as_ref()) else {
            return;
        };
        let sent = match &w.set {
            Some(p) => app.conn.call("set_config_value", p.clone()).map(|_| ()),
            None => Ok(()),
        };
        let sent = sent.and_then(|()| match &w.remove {
            Some(r) => send(app, r),
            None => Ok(()),
        });
        match sent {
            Ok(()) => {
                app.banner = None;
                app.undo.push(note, Undoable::Wall(Restore::Global(w.undo)));
                app.reload();
            }
            // A half-done write still changed something: re-read what is true.
            Err(problem) => {
                app.reload();
                app.banner = Some(problem);
            }
        }
        return;
    }
    let current = app.wall.entry(name).cloned();
    let note = describe(name, &change);
    let Some(p) = plan(current.as_ref(), name, change) else {
        return;
    };
    match send(app, &p) {
        Ok(()) => {
            app.banner = None;
            app.undo.push(
                note,
                Undoable::Wall(Restore::Output(OutputRestore {
                    name: name.to_owned(),
                    before: current,
                })),
            );
            app.reload();
        }
        Err(problem) => app.banner = Some(problem),
    }
}

/// Debug builds only: `SETTINGS_PREVIEW_WALL=<connector>` opens the page on
/// that display's card, so the card can be screenshotted without a pointer.
/// A name the page does not list shows the "All displays" view.
#[cfg(debug_assertions)]
pub fn preview_env(app: &mut App) {
    if let Ok(name) = std::env::var("SETTINGS_PREVIEW_WALL") {
        app.wall.selected = Some(name);
    }
}

/// Take an override change back. Returns the note the toast says afterwards.
pub fn undo(app: &mut App, note: &str, r: Restore) -> Result<String, Problem> {
    match r {
        Restore::Output(o) => send(app, &restore_plan(&o))?,
        Restore::Lock(before) => {
            app.conn
                .call("set_config_value", lock_params(before.as_deref()))?;
        }
        Restore::Global(g) => {
            if let Some((key, before)) = &g.global {
                // Sizing and colour were always set; only the picture can be unset.
                if before.is_some() || *key == PATH {
                    app.conn
                        .call("set_config_value", global_params(key, before.as_deref()))?;
                }
            }
            if let Some(o) = &g.output {
                send(app, &restore_plan(o))?;
            }
        }
    }
    app.banner = None;
    app.reload();
    Ok(format!("Undone: {note}"))
}

fn send(app: &mut App, plan: &Plan) -> Result<(), Problem> {
    let reply = app.conn.call("set_config_collection", params(plan))?;
    if reply.get("applied").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let why = reply
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|e| e.first())
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("The compositor did not write it.");
    Err(Problem::Other(why.to_owned()))
}

/// What the toast says a change did.
fn describe(name: &str, change: &Change) -> String {
    match change {
        Change::Path(Some(p)) => format!("{name}: picture {}", file_name(p)),
        Change::Path(None) => format!("{name}: no picture"),
        Change::Mode(Some(m)) => format!("{name}: {m}"),
        Change::Mode(None) => format!("{name}: sizing from all displays"),
        Change::Color(Some(c)) => format!("{name}: colour {c}"),
        Change::Color(None) => format!("{name}: colour from all displays"),
        Change::Clear => format!("{name} uses all displays again"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn entry(name: &str, path: Option<&str>, mode: Option<&str>, color: Option<&str>) -> Entry {
        Entry {
            name: name.into(),
            path: path.map(Into::into),
            mode: mode.map(Into::into),
            color: color.map(Into::into),
        }
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b.extend_from_slice(&[0, 0, 0, 0]);
        b
    }

    /// A JPEG with an APP0 and a DQT ahead of the frame header, and a fill
    /// byte before the frame marker.
    fn jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        b.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00]);
        b.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x05, 0x00, 0x01, 0x02]);
        b.extend_from_slice(&[0xFF, 0xFF, 0xC0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        b
    }

    #[test]
    fn a_picture_is_sized_from_its_png_header() {
        let got = header_size(&mut Cursor::new(png(736, 414)));
        assert_eq!(got, Some((736, 414)));
    }

    #[test]
    fn a_picture_is_sized_from_its_jpeg_frame_header() {
        let got = header_size(&mut Cursor::new(jpeg(1080, 1920)));
        assert_eq!(got, Some((1080, 1920)));
    }

    #[test]
    fn a_truncated_or_foreign_file_has_no_size() {
        let whole = png(736, 414);
        assert_eq!(header_size(&mut Cursor::new(&whole[..20])), None);
        assert_eq!(header_size(&mut Cursor::new(b"GIF89a....".to_vec())), None);
        assert_eq!(header_size(&mut Cursor::new(Vec::<u8>::new())), None);
        let mut no_ihdr = png(1, 1);
        no_ihdr[12..16].copy_from_slice(b"IDAT");
        assert_eq!(header_size(&mut Cursor::new(no_ihdr)), None);
        let jpg = jpeg(0, 0);
        assert_eq!(header_size(&mut Cursor::new(jpg)), None);
    }

    #[test]
    fn a_missing_file_shows_nothing() {
        assert_eq!(image_size(Path::new("/nonexistent/ec-wallpaper.png")), None);
    }

    #[test]
    fn a_small_picture_on_a_portrait_display_is_called_out() {
        // The case the page exists for: 736x414 on a 1080x1920 portrait output.
        let s = scale_warning((736, 414), (1080, 1920)).expect("warned");
        assert!((s - 1920.0 / 414.0).abs() < 1e-9, "{s}");
        assert!(s > WARN_SCALE);
    }

    #[test]
    fn the_warning_threshold_is_about_two_times() {
        // Exactly 2x is not above it; a hair over is.
        assert_eq!(scale_warning((960, 540), (1920, 1080)), None);
        assert!(scale_warning((959, 539), (1920, 1080)).is_some());
        // A picture that covers its display, or is bigger, is never called out.
        assert_eq!(scale_warning((1920, 1080), (1080, 1920)), None);
        assert_eq!(scale_warning((4000, 4000), (1920, 1080)), None);
    }

    #[test]
    fn a_change_sends_the_whole_block_so_the_other_fields_survive() {
        let cur = entry("DP-1", Some("/p/a.png"), None, Some("#112233"));
        let p = plan(Some(&cur), "DP-1", Change::Mode(Some("fit".into()))).unwrap();
        assert_eq!(
            params(&p),
            json!({
                "collection": "wallpaper.output",
                "op": "upsert",
                "name": "DP-1",
                "entry": { "path": "/p/a.png", "mode": "fit", "color": "#112233" },
            })
        );
    }

    #[test]
    fn an_inherited_field_is_sent_as_null() {
        let p = plan(None, "HDMI-A-2", Change::Path(Some("/p/b.png".into()))).unwrap();
        let v = params(&p);
        assert_eq!(
            v["entry"],
            json!({ "path": "/p/b.png", "mode": null, "color": null })
        );
        assert_eq!(v["name"], "HDMI-A-2");
    }

    #[test]
    fn a_colour_write_sends_only_the_colour_field_changed() {
        let cur = entry("DP-1", None, Some("center"), None);
        let p = plan(Some(&cur), "DP-1", Change::Color(Some("#0b0906".into()))).unwrap();
        assert_eq!(
            params(&p)["entry"],
            json!({ "path": null, "mode": "center", "color": "#0b0906" })
        );
    }

    #[test]
    fn use_the_same_as_all_displays_removes_the_block() {
        let cur = entry("DP-1", Some("/p/a.png"), Some("fit"), None);
        let p = plan(Some(&cur), "DP-1", Change::Clear).unwrap();
        assert_eq!(
            params(&p),
            json!({ "collection": "wallpaper.output", "op": "remove", "name": "DP-1" })
        );
    }

    #[test]
    fn clearing_the_last_field_of_a_block_removes_it() {
        let cur = entry("DP-1", None, Some("fit"), None);
        assert_eq!(
            plan(Some(&cur), "DP-1", Change::Mode(None)),
            Some(Plan::Remove("DP-1".into()))
        );
    }

    #[test]
    fn a_no_op_change_sends_nothing() {
        let cur = entry("DP-1", None, Some("fit"), None);
        assert_eq!(plan(Some(&cur), "DP-1", Change::Mode(Some("fit".into()))), None);
        assert_eq!(plan(None, "DP-1", Change::Clear), None);
        assert_eq!(plan(None, "DP-1", Change::Path(None)), None);
    }

    #[test]
    fn undo_puts_the_block_back_or_takes_the_new_one_away() {
        let before = entry("DP-1", Some("/p/a.png"), None, None);
        let r = OutputRestore {
            name: "DP-1".into(),
            before: Some(before.clone()),
        };
        assert_eq!(restore_plan(&r), Plan::Upsert(before));
        let none = OutputRestore {
            name: "DP-1".into(),
            before: None,
        };
        assert_eq!(restore_plan(&none), Plan::Remove("DP-1".into()));
    }

    #[test]
    fn the_lock_picture_is_read_from_its_own_key_or_is_unset() {
        assert_eq!(lock_request(), json!({ "path": "wallpaper.lock-path" }));
        let set = json!({ "keys": [{ "path": "wallpaper.lock-path", "value": "/p/lock.png" }] });
        assert_eq!(lock_of(&set), Some("/p/lock.png".to_owned()));
        let null = json!({ "keys": [{ "path": "wallpaper.lock-path", "value": null }] });
        assert_eq!(lock_of(&null), None);
        let empty = json!({ "keys": [{ "path": "wallpaper.lock-path", "value": "" }] });
        assert_eq!(lock_of(&empty), None);
        assert_eq!(lock_of(&json!({ "keys": [] })), None);
        assert_eq!(lock_of(&json!({})), None);
    }

    #[test]
    fn the_lock_picture_is_written_with_set_config_value_and_null_clears_it() {
        assert_eq!(
            lock_params(Some("/p/lock.png")),
            json!({ "path": "wallpaper.lock-path", "value": "/p/lock.png" })
        );
        assert_eq!(
            lock_params(None),
            json!({ "path": "wallpaper.lock-path", "value": null })
        );
    }

    #[test]
    fn choosing_a_lock_picture_writes_it_and_undo_unsets_it() {
        let w = lock_write(None, LockChange::Choose("/p/lock.png".into())).expect("a change");
        assert_eq!(w.params, lock_params(Some("/p/lock.png")));
        assert_eq!(w.undo, Restore::Lock(None));
        assert_eq!(w.note, "lock screen: picture lock.png");
        // The undo's own write is the unset shape.
        let Restore::Lock(before) = w.undo else {
            panic!("a lock undo");
        };
        assert_eq!(lock_params(before.as_deref()), lock_params(None));
    }

    #[test]
    fn clearing_a_lock_picture_writes_null_and_undo_puts_it_back() {
        let w = lock_write(Some("/p/old.png"), LockChange::Clear).expect("a change");
        assert_eq!(w.params, lock_params(None));
        assert_eq!(w.undo, Restore::Lock(Some("/p/old.png".into())));
        assert_eq!(w.note, "lock screen: same as desktop");
    }

    #[test]
    fn a_lock_change_that_changes_nothing_sends_nothing() {
        assert_eq!(lock_write(None, LockChange::Clear), None);
        assert_eq!(
            lock_write(Some("/p/a.png"), LockChange::Choose("/p/a.png".into())),
            None
        );
    }

    #[test]
    fn a_choice_replaces_the_picture_it_had_and_undo_returns_that() {
        let w = lock_write(Some("/p/old.png"), LockChange::Choose("/p/new.png".into())).unwrap();
        assert_eq!(w.params, lock_params(Some("/p/new.png")));
        assert_eq!(w.undo, Restore::Lock(Some("/p/old.png".into())));
    }

    #[test]
    fn a_picture_with_a_png_or_jpeg_header_is_accepted() {
        let mut png = Cursor::new(png(1920, 1080));
        assert_eq!(check_header(&mut png, "lock.png"), Ok(()));
        let mut jpg = Cursor::new(jpeg(1080, 1920));
        assert_eq!(check_header(&mut jpg, "lock.jpg"), Ok(()));
    }

    #[test]
    fn a_file_the_page_cannot_read_is_refused_by_name_only() {
        let mut text = Cursor::new(b"not a picture at all".to_vec());
        let err = check_header(&mut text, "notes.txt").unwrap_err();
        assert!(err.starts_with("notes.txt is not a PNG or JPEG"), "{err}");
        assert!(err.contains("Nothing was changed"), "{err}");
        // A truncated PNG has no header to read either.
        let whole = png(64, 64);
        assert!(check_header(&mut Cursor::new(whole[..20].to_vec()), "cut.png").is_err());
    }

    #[test]
    fn a_missing_chosen_file_is_refused_before_anything_is_written() {
        let err = check_picture(Path::new("/nonexistent/ec-lock.png")).unwrap_err();
        assert_eq!(err, "ec-lock.png could not be read. Nothing was changed.");
    }

    #[test]
    fn a_thumbnail_is_wanted_for_what_the_lock_draws_until_it_is_held() {
        let mut p = Pane::default();
        assert_eq!(thumb_wanted(&p), None, "nothing shown: nothing to decode");
        // No lock picture of its own: each display's desktop picture is drawn.
        let face = |n: &str, path: &str| Face {
            name: n.into(),
            path: Some(path.into()),
            mode: "fill".into(),
            mode_differs: false,
            color: None,
        };
        p.faces = vec![face("DP-1", "/p/a.png"), face("DP-2", "/p/b.png")];
        assert_eq!(thumb_wanted(&p), Some("/p/a.png"));
        p.lock_busy = Some("/p/a.png".into());
        assert_eq!(thumb_wanted(&p), None, "one decode at a time");
        p.lock_busy = None;
        // A decode that failed is held too: it is not tried again per message.
        p.lock_thumbs.insert("/p/a.png".into(), (Stamp::default(), None));
        assert_eq!(thumb_wanted(&p), Some("/p/b.png"));
        p.lock_thumbs.insert("/p/b.png".into(), (Stamp::default(), None));
        assert_eq!(thumb_wanted(&p), None);
        // The lock's own picture replaces the displays' pictures.
        p.lock = Some("/p/lock.png".into());
        assert_eq!(thumb_wanted(&p), Some("/p/lock.png"));
    }

    #[test]
    fn a_replaced_file_is_decoded_again_but_an_untouched_one_is_not() {
        let dir = std::env::temp_dir().join(format!("ec-wall-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, png(4, 4)).unwrap();
        let path = file.to_string_lossy().into_owned();
        let mut p = Pane {
            lock: Some(path.clone()),
            ..Pane::default()
        };
        assert_eq!(thumb_wanted(&p), Some(path.as_str()));
        p.lock_thumbs.insert(path.clone(), (Stamp::of(&path), None));
        assert_eq!(thumb_wanted(&p), None, "held at this stamp");
        // The same name, different contents (a different length).
        std::fs::write(&file, png(40, 40)).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap()
            .write_all(b"x")
            .unwrap();
        assert_eq!(thumb_wanted(&p), Some(path.as_str()), "replaced: wanted again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_connected_display_shows_its_own_resolved_picture_behind_the_lock() {
        let entries = vec![
            entry("HDMI-A-1", Some("/p/own.png"), Some("fit"), None),
            entry("DP-9", Some("/p/gone.png"), None, None),
        ];
        let l = listed(&["eDP-1", "HDMI-A-1"], &entries);
        let g = Globals {
            path: Some("/p/all.png".into()),
            mode: Some("fill".into()),
            color: Some("#0b0906".into()),
        };
        let got = faces(&l, &entries, &g);
        assert_eq!(got.len(), 2, "an unplugged override is not drawn");
        assert_eq!(got[0].name, "eDP-1");
        assert_eq!(got[0].path.as_deref(), Some("/p/all.png"));
        assert!(!got[0].mode_differs);
        assert_eq!(got[1].path.as_deref(), Some("/p/own.png"));
        assert_eq!((got[1].mode.as_str(), got[1].mode_differs), ("fit", true));
        assert_eq!(got[1].color.as_deref(), Some("#0b0906"));
        // No global picture and no override: the colour alone.
        let bare = faces(&listed(&["eDP-1"], &[]), &[], &Globals::default());
        assert_eq!(bare[0].path, None);
        assert_eq!(bare[0].mode, "fill");
    }

    #[test]
    fn a_lock_file_name_drops_the_directory() {
        assert_eq!(file_name("/home/me/Pictures/lock.png"), "lock.png");
        assert_eq!(file_name("lock.png"), "lock.png");
    }

    #[test]
    fn the_collection_is_read_by_either_spelling_of_the_connector() {
        let reply = json!({
            "wallpaper.output": [
                { "name": "DP-1", "path": "/a.png", "mode": null, "color": "#112233aa" },
                { "output": "HDMI-A-2", "path": null, "mode": "fit", "color": null },
                { "path": "/orphan.png" },
            ]
        });
        let got = parse(&reply);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], entry("DP-1", Some("/a.png"), None, Some("#112233aa")));
        assert_eq!(got[1], entry("HDMI-A-2", None, Some("fit"), None));
        assert!(parse(&json!({})).is_empty());
    }

    #[test]
    fn the_list_is_connected_displays_then_unplugged_overrides() {
        let entries = vec![
            entry("HDMI-A-2", Some("/b.png"), None, None),
            entry("DP-1", Some("/a.png"), None, None),
            entry("DP-9", None, Some("fit"), None),
        ];
        let got = listed(&["DP-1", "eDP-1"], &entries);
        let names: Vec<(&str, bool)> = got.iter().map(|l| (l.name.as_str(), l.connected)).collect();
        assert_eq!(
            names,
            vec![
                ("DP-1", true),
                ("eDP-1", true),
                ("HDMI-A-2", false),
                ("DP-9", false),
            ]
        );
    }

    #[test]
    fn a_display_with_no_override_and_no_output_is_not_listed() {
        assert!(listed(&[], &[]).is_empty());
        let got = listed(&["DP-1"], &[]);
        assert_eq!(
            got,
            vec![Listed {
                name: "DP-1".into(),
                connected: true
            }]
        );
    }

    #[test]
    fn a_connected_display_with_an_override_is_listed_once() {
        let entries = vec![entry("DP-1", Some("/a.png"), None, None)];
        let got = listed(&["DP-1"], &entries);
        assert_eq!(
            got,
            vec![Listed {
                name: "DP-1".into(),
                connected: true
            }]
        );
    }

    fn globals(path: Option<&str>, mode: &str, color: &str) -> Globals {
        Globals {
            path: path.map(Into::into),
            mode: Some(mode.into()),
            color: Some(color.into()),
        }
    }

    #[test]
    fn all_displays_writes_the_global_key_and_touches_no_override() {
        let g = globals(Some("/p/a.png"), "fill", "#0b0906");
        let w = global_write(&g, &Change::Path(Some("/p/b.png".into())), None).unwrap();
        assert_eq!(
            w.set,
            Some(json!({ "path": "wallpaper.path", "value": "/p/b.png" }))
        );
        assert_eq!(w.remove, None);
        assert_eq!(w.undo.global, Some(("wallpaper.path", Some("/p/a.png".into()))));
        assert_eq!(w.undo.output, None);
        let m = global_write(&g, &Change::Mode(Some("fit".into())), None).unwrap();
        assert_eq!(m.set, Some(json!({ "path": "wallpaper.mode", "value": "fit" })));
        let c = global_write(&g, &Change::Color(Some("#112233".into())), None).unwrap();
        assert_eq!(
            c.set,
            Some(json!({ "path": "wallpaper.color", "value": "#112233" }))
        );
        assert_eq!(c.undo.global, Some(("wallpaper.color", Some("#0b0906".into()))));
    }

    #[test]
    fn a_single_display_clears_its_stale_override_in_the_same_write() {
        let g = globals(Some("/p/a.png"), "fill", "#0b0906");
        let stale = entry("HDMI-A-1", Some("/p/old.png"), Some("fit"), None);
        let w = global_write(&g, &Change::Path(Some("/p/b.png".into())), Some(&stale)).unwrap();
        assert_eq!(
            w.set,
            Some(json!({ "path": "wallpaper.path", "value": "/p/b.png" }))
        );
        assert_eq!(w.remove, Some(Plan::Remove("HDMI-A-1".into())));
        assert_eq!(
            params(w.remove.as_ref().unwrap()),
            json!({ "collection": "wallpaper.output", "op": "remove", "name": "HDMI-A-1" })
        );
        // One undo restores both the key and the override block.
        assert_eq!(w.undo.global, Some(("wallpaper.path", Some("/p/a.png".into()))));
        let o = w.undo.output.expect("the override comes back");
        assert_eq!(restore_plan(&o), Plan::Upsert(stale));
    }

    #[test]
    fn picking_the_same_global_value_still_clears_a_stale_override() {
        let g = globals(Some("/p/a.png"), "fill", "#0b0906");
        let stale = entry("HDMI-A-1", Some("/p/old.png"), None, None);
        let w = global_write(&g, &Change::Path(Some("/p/a.png".into())), Some(&stale)).unwrap();
        assert_eq!(w.set, None);
        assert_eq!(w.undo.global, None);
        assert_eq!(w.remove, Some(Plan::Remove("HDMI-A-1".into())));
        assert_eq!(
            global_write(&g, &Change::Path(Some("/p/a.png".into())), None),
            None
        );
    }

    #[test]
    fn the_global_picture_can_be_unset_but_sizing_and_colour_cannot() {
        let g = globals(Some("/p/a.png"), "fill", "#0b0906");
        let w = global_write(&g, &Change::Path(None), None).unwrap();
        assert_eq!(w.set, Some(json!({ "path": "wallpaper.path", "value": null })));
        assert_eq!(global_write(&g, &Change::Mode(None), None), None);
        assert_eq!(global_write(&g, &Change::Color(None), None), None);
        assert_eq!(global_write(&g, &Change::Clear, None), None);
    }

    fn listed_pane(connected: &[&str], entries: Vec<Entry>) -> Pane {
        Pane {
            listed: listed(connected, &entries),
            entries,
            ..Pane::default()
        }
    }

    #[test]
    fn exactly_one_connected_display_has_only_the_global_card() {
        let one = listed_pane(
            &["HDMI-A-1"],
            vec![entry("HDMI-A-1", Some("/p/x.png"), None, None)],
        );
        assert_eq!(one.single(), Some("HDMI-A-1"));
        let mut sel = Pane {
            selected: Some("HDMI-A-1".into()),
            ..one
        };
        assert_eq!(sel.card_target(), None, "its card is the global one");
        assert_eq!(sel.target_key(), ALL);
        // An unplugged override is still its own card, and does not make two.
        sel.entries.push(entry("DP-9", Some("/p/y.png"), None, None));
        sel.listed = listed(&["HDMI-A-1"], &sel.entries);
        assert_eq!(sel.single(), Some("HDMI-A-1"));
        sel.selected = Some("DP-9".into());
        assert_eq!(sel.card_target(), Some("DP-9"));
    }

    #[test]
    fn with_several_displays_each_has_a_card_and_all_displays_is_the_default() {
        let mut p = listed_pane(&["DP-1", "eDP-1"], vec![]);
        assert_eq!(p.single(), None);
        assert_eq!(p.card_target(), None);
        assert_eq!(p.target_key(), ALL);
        p.selected = Some("eDP-1".into());
        assert_eq!(p.card_target(), Some("eDP-1"));
        assert_eq!(p.target_key(), "eDP-1");
        assert_eq!(listed_pane(&[], vec![]).single(), None);
    }

    #[test]
    fn one_display_write_still_goes_through_its_override_block() {
        let cur = entry("DP-1", Some("/p/a.png"), None, None);
        let p = plan(Some(&cur), "DP-1", Change::Mode(Some("fit".into()))).unwrap();
        assert!(matches!(p, Plan::Upsert(ref e) if e.mode.as_deref() == Some("fit")));
    }

    #[test]
    fn the_card_only_follows_a_listed_display() {
        let mut p = Pane {
            listed: listed(&["DP-1"], &[entry("HDMI-A-2", Some("/b.png"), None, None)]),
            selected: Some("HDMI-A-2".into()),
            ..Pane::default()
        };
        assert_eq!(p.card_for(), Some("HDMI-A-2"));
        p.selected = Some("GONE-1".into());
        assert_eq!(p.card_for(), None);
        p.selected = None;
        assert_eq!(p.card_for(), None);
    }
}
