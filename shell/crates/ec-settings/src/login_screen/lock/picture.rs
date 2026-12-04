// SPDX-License-Identifier: AGPL-3.0-only
//! The lock screen's own picture (`wallpaper.lock-path`), as the Lock screen
//! page edits it.
//!
//! The compositor keeps one path, live and per user, in the user's own
//! `abyss.kdl`. Unset or empty means the lock shows the desktop picture, and
//! a file the compositor cannot use falls back to that same picture. The page
//! reads the key with `get_config` and writes it with `set_config_value`; a
//! `null` clears it. Before a write the file is checked here (a regular file,
//! an image extension, an image's first bytes, the size cap) and decoded off
//! the UI thread, so a file that will not decode is said so inline and the
//! value already set is kept.
//!
//! Nothing in this module logs a picture's bytes. The page shows a picture
//! outside the user's home folder by saying so, not by its path.

use std::io::{Cursor, Read};
use std::path::Path;

use iced::widget::image::Handle;
use serde_json::{json, Value};

use crate::conn::Problem;
use ec_ui::tokens::lock_picture::{THUMB_PX_H, THUMB_PX_W};

/// The abyss.kdl key the compositor reads for the lock's picture.
pub const KEY: &str = "wallpaper.lock-path";
/// The largest file the page will read, in bytes.
pub const MAX_BYTES: u64 = 96 * 1024 * 1024;
/// The line the page shows when the compositor has no such key.
pub const UNSUPPORTED: &str = "This compositor predates the lock picture. Update abyss to choose one.";
/// The line the page shows when the compositor cannot be asked at all.
pub const UNREACHABLE: &str =
    "The compositor is not reachable, so the lock picture cannot be read or changed.";
/// What a picture outside the user's home folder is called on the page.
pub const OUTSIDE_HOME: &str = "A picture outside your home folder";

/// What the compositor says the lock's picture is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Held {
    /// Not asked yet.
    #[default]
    Unread,
    /// The compositor answers, but it has no such key: an older compositor.
    Unsupported,
    /// No answer that means anything: no socket, or a failed read.
    Unreachable,
    /// The value. `None` is "Same as desktop".
    Value(Option<String>),
}

/// The page's state for the picture.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    /// What the compositor last said.
    pub read: Held,
    /// The decoded thumbnail of the value, keyed by the path it came from.
    pub thumb: Option<(String, Handle)>,
    /// A chosen file being decoded; its path, until the decode answers.
    pub pending: Option<String>,
    /// The last refusal (a bad file, a failed write), in a sentence.
    pub error: Option<String>,
}

impl Picture {
    /// The value the compositor holds, if it is a picture.
    pub fn path(&self) -> Option<&str> {
        match &self.read {
            Held::Value(Some(p)) => Some(p.as_str()),
            _ => None,
        }
    }

    /// Whether the compositor can take a write right now.
    pub fn writable(&self) -> bool {
        matches!(self.read, Held::Value(_))
    }

    /// Whether the picture is set and the page may clear it.
    pub fn is_set(&self) -> bool {
        self.path().is_some()
    }
}

/// `get_config {path}`: the value, or a read's failure as a [`Held`].
pub fn get_params() -> Value {
    json!({ "path": KEY })
}

/// `set_config_value {path, value}`. `None` clears the key (`null`).
pub fn set_params(value: Option<&str>) -> Value {
    json!({ "path": KEY, "value": value })
}

/// The value in a `get_config` reply. A `null` or an empty string is unset.
pub fn read_reply(reply: &Value) -> Held {
    Held::Value(
        reply
            .get("value")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    )
}

/// A failed read, told apart by what it means. A refusal with the code of
/// an unknown method, parameter or key is an older compositor; anything
/// else (no socket, a dropped one) is one the page cannot reach.
pub fn classify(code: Option<i32>, problem: &Problem) -> Held {
    let unknown_code = matches!(code, Some(-32602 | -32601 | -32001));
    let unknown_text =
        problem.detail().contains("not_found") || problem.detail().contains("unknown config key");
    if code.is_some() && (unknown_code || unknown_text) {
        Held::Unsupported
    } else {
        Held::Unreachable
    }
}

/// Whether a `set_config_value` reply says the write landed. A refusal is
/// the compositor's own words, else a plain sentence.
pub fn applied(reply: &Value) -> Result<(), String> {
    if reply.get("applied").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    Err(reply
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|e| e.first())
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("The compositor did not write it.")
        .to_owned())
}

/// Whether a name ends in an image extension the compositor reads.
pub fn is_image_name(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

/// Whether the first bytes of a file are a PNG, JPEG or WebP signature.
pub fn is_image_head(head: &[u8]) -> bool {
    head.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
        || head.starts_with(&[0xFF, 0xD8, 0xFF])
        || (head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP")
}

/// Whether a file may be chosen as the lock's picture: an absolute path to a
/// regular file with an image extension, of at most [`MAX_BYTES`], that
/// starts like an image. The message is one sentence the page shows.
pub fn check_file(path: &Path) -> Result<(), String> {
    check_file_with(path, MAX_BYTES)
}

fn check_file_with(path: &Path, max: u64) -> Result<(), String> {
    let no = |s: &str| s.to_owned();
    if !path.is_absolute() {
        return Err(no("The picture needs an absolute path."));
    }
    let name = path
        .to_str()
        .ok_or_else(|| no("That file's name is not text, so it cannot be kept."))?;
    if !is_image_name(name) {
        return Err(no("Choose a PNG, JPEG or WebP image."));
    }
    let meta = std::fs::metadata(path).map_err(|_| no("That file could not be read."))?;
    if !meta.is_file() {
        return Err(no("That is not a file."));
    }
    if meta.len() > max {
        return Err(no("That image is larger than 96 MiB."));
    }
    let mut head = Vec::with_capacity(12);
    std::fs::File::open(path)
        .and_then(|f| f.take(12).read_to_end(&mut head))
        .map_err(|_| no("That file could not be read."))?;
    if !is_image_head(&head) {
        return Err(no("That file is not a PNG, JPEG or WebP image."));
    }
    Ok(())
}

/// Held, check and decode a chosen file into its thumbnail. Off the UI
/// thread. The error is a sentence for the page; nothing in it is the image.
pub fn decode(path: &Path) -> Result<Handle, String> {
    check_file(path)?;
    let file = std::fs::File::open(path).map_err(|_| "That file could not be read.".to_owned())?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "That file could not be read.".to_owned())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("That image is larger than 96 MiB.".to_owned());
    }
    thumbnail(&bytes)
}

/// Decode `bytes` and fit them to the thumbnail's pixel size, covering it.
pub fn thumbnail(bytes: &[u8]) -> Result<Handle, String> {
    let bad = || "That image could not be decoded. The lock picture is unchanged.".to_owned();
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| bad())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| bad())?;
    let thumb = img
        .resize_to_fill(THUMB_PX_W, THUMB_PX_H, image::imageops::FilterType::Triangle)
        .to_rgba8();
    Ok(Handle::from_rgba(thumb.width(), thumb.height(), thumb.into_raw()))
}

/// What the page calls a picture's location. The user's own files show from
/// `~`; the shared backgrounds show by name; anything else (another user's
/// folder, a path the page cannot place) is [`OUTSIDE_HOME`] and shows no
/// part of the path.
pub fn label(path: &str, home: Option<&str>) -> String {
    if let Some(h) = home
        .map(|h| h.trim_end_matches('/'))
        .filter(|h| h.starts_with('/'))
    {
        if let Some(rest) = path.strip_prefix(h).and_then(|r| r.strip_prefix('/')) {
            return format!("~/{rest}");
        }
    }
    if let Some(rest) = path.strip_prefix("/usr/share/backgrounds/") {
        if let Some(name) = Path::new(rest).file_name().and_then(|n| n.to_str()) {
            return name.to_owned();
        }
    }
    OUTSIDE_HOME.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ec-settings-lockpic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn the_set_request_sends_null_to_clear() {
        assert_eq!(
            set_params(Some("/home/a/lock.png")),
            json!({ "path": "wallpaper.lock-path", "value": "/home/a/lock.png" })
        );
        assert_eq!(
            set_params(None),
            json!({ "path": "wallpaper.lock-path", "value": null })
        );
        assert_eq!(get_params(), json!({ "path": "wallpaper.lock-path" }));
    }

    #[test]
    fn an_unset_or_empty_value_reads_as_same_as_desktop() {
        assert_eq!(
            read_reply(&json!({ "value": null, "default": null })),
            Held::Value(None)
        );
        assert_eq!(read_reply(&json!({ "value": "" })), Held::Value(None));
        assert_eq!(read_reply(&json!({})), Held::Value(None));
        assert_eq!(
            read_reply(&json!({ "value": "/p/a.png" })),
            Held::Value(Some("/p/a.png".into()))
        );
    }

    #[test]
    fn an_older_compositor_is_unsupported_and_a_dead_socket_is_unreachable() {
        // The tree's own answer for an unknown key, and the contract's name for it.
        let unknown = Problem::Other("unknown config key \"wallpaper.lock-path\"".into());
        assert_eq!(classify(Some(-32602), &unknown), Held::Unsupported);
        let not_found = Problem::Other("not_found".into());
        assert_eq!(classify(Some(-32004), &not_found), Held::Unsupported);
        assert_eq!(
            classify(Some(-32601), &Problem::Other("no such method".into())),
            Held::Unsupported
        );
        // No code: the socket went away or the reply was not JSON-RPC.
        let gone = Problem::Disconnected("connection refused".into());
        assert_eq!(classify(None, &gone), Held::Unreachable);
        assert_eq!(classify(None, &unknown), Held::Unreachable);
        // A code the page does not know about is not called "older".
        assert_eq!(
            classify(Some(-32003), &Problem::Other("boom".into())),
            Held::Unreachable
        );
    }

    #[test]
    fn a_write_refused_by_the_compositor_says_why() {
        assert_eq!(applied(&json!({ "applied": true })), Ok(()));
        let refused = json!({ "applied": false, "errors": [{ "message": "value must be a string" }] });
        assert_eq!(applied(&refused), Err("value must be a string".into()));
        assert_eq!(
            applied(&json!({})),
            Err("The compositor did not write it.".into())
        );
    }

    #[test]
    fn only_image_extensions_are_read_whatever_the_case() {
        assert!(is_image_name("/p/lock.PNG"));
        assert!(is_image_name("/p/lock.jpeg"));
        assert!(is_image_name("/p/lock.webp"));
        assert!(!is_image_name("/p/lock.txt"));
        assert!(!is_image_name("/p/lock"));
        assert!(!is_image_name("/p/lock.png.exe"));
    }

    #[test]
    fn the_first_bytes_must_be_an_image_signature() {
        assert!(is_image_head(&png_bytes(1, 1)[..12]));
        assert!(is_image_head(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(is_image_head(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!is_image_head(b"#!/bin/sh\necho"));
        assert!(!is_image_head(b"RIFF\0\0\0\0WAVE"));
        assert!(!is_image_head(&[]));
    }

    #[test]
    fn a_relative_or_foreign_or_missing_file_is_refused_inline() {
        let d = dir("checks");
        assert!(check_file(Path::new("lock.png"))
            .unwrap_err()
            .contains("absolute"));
        assert!(check_file(&d.join("missing.png"))
            .unwrap_err()
            .contains("could not be read"));
        let dir_named = d.join("folder.png");
        std::fs::create_dir_all(&dir_named).unwrap();
        assert!(check_file(&dir_named).unwrap_err().contains("not a file"));
        let text = d.join("notes.txt");
        std::fs::write(&text, png_bytes(2, 2)).unwrap();
        assert!(check_file(&text).unwrap_err().contains("Choose a PNG"));
        let fake = d.join("fake.png");
        std::fs::write(&fake, "not really a picture").unwrap();
        assert!(check_file(&fake).unwrap_err().contains("not a PNG"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_over_the_cap_is_refused_before_it_is_read() {
        let d = dir("cap");
        let f = d.join("big.png");
        std::fs::write(&f, png_bytes(8, 8)).unwrap();
        assert!(check_file_with(&f, 16)
            .unwrap_err()
            .contains("larger than 96 MiB"));
        assert!(check_file_with(&f, 1 << 20).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_good_picture_decodes_to_a_thumbnail_and_a_bad_one_says_so() {
        let d = dir("decode");
        let good = d.join("good.png");
        std::fs::write(&good, png_bytes(640, 360)).unwrap();
        assert!(decode(&good).is_ok());
        // PNG signature, then nothing decodable.
        let torn = d.join("torn.png");
        let mut bytes = png_bytes(8, 8);
        bytes.truncate(40);
        std::fs::write(&torn, bytes).unwrap();
        let err = decode(&torn).unwrap_err();
        assert!(err.contains("could not be decoded"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_symlink_to_a_picture_is_followed_and_checked() {
        let d = dir("link");
        let real = d.join("real.png");
        std::fs::write(&real, png_bytes(4, 4)).unwrap();
        let link = d.join("link.png");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(check_file(&link).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_picture_in_the_user_home_shows_from_tilde_and_others_show_no_path() {
        assert_eq!(
            label("/home/chase/Pictures/lock.png", Some("/home/chase")),
            "~/Pictures/lock.png"
        );
        assert_eq!(label("/home/chase/x.png", Some("/home/chase/")), "~/x.png");
        assert_eq!(
            label(
                "/usr/share/backgrounds/eclipseos/eclipse-dark.png",
                Some("/home/chase")
            ),
            "eclipse-dark.png"
        );
        // Another user's folder, a relative home, or no home: no path shown.
        for (p, h) in [
            ("/home/other/secret/lock.png", Some("/home/chase")),
            ("/home/chase2/lock.png", Some("/home/chase")),
            ("/home/chase/lock.png", Some("relative")),
            ("/home/chase/lock.png", None),
        ] {
            let got = label(p, h);
            assert_eq!(got, OUTSIDE_HOME, "{p} with {h:?}");
        }
    }

    #[test]
    fn the_picture_is_writable_only_once_the_compositor_has_answered() {
        let mut p = Picture::default();
        assert!(!p.writable());
        p.read = Held::Unsupported;
        assert!(!p.writable());
        p.read = Held::Value(None);
        assert!(p.writable() && !p.is_set());
        p.read = Held::Value(Some("/a.png".into()));
        assert!(p.is_set());
        assert_eq!(p.path(), Some("/a.png"));
    }
}
