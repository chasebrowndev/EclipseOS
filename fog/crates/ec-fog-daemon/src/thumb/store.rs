// SPDX-License-Identifier: AGPL-3.0-only

//! The freedesktop thumbnail cache (Thumbnail Managing Standard): where
//! thumbnails live, how they are named, and how a cached PNG proves it
//! belongs to a file. Shared with every other app that reads
//! `~/.cache/thumbnails`, so the layout is the spec's, not ours.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ec_fog_proto::{ThumbFailure, ThumbSize};
use md5::{Digest, Md5};

/// Subdirectory for the `fail/` records, named for this writer.
pub(crate) const FAIL_APP: &str = "ec-fogd";

/// PNG signature (RFC 2083 §12.11.2).
const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Chunks read before giving up on the text metadata.
const MAX_CHUNKS: usize = 64;

/// Largest `tEXt` chunk read; ours are a few hundred bytes.
const MAX_TEXT: u32 = 4096;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// The thumbnail cache root, or none when there is no usable home.
#[derive(Debug, Clone, Default)]
pub struct Store {
    root: Option<PathBuf>,
}

/// `$XDG_CACHE_HOME`, else `$HOME/.cache`. Relative values are ignored, as the
/// XDG base directory spec requires. `None` when there is no usable home.
pub(crate) fn cache_home() -> Option<PathBuf> {
    let abs = |v: Option<std::ffi::OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    abs(std::env::var_os("XDG_CACHE_HOME"))
        .or_else(|| abs(std::env::var_os("HOME")).map(|h| h.join(".cache")))
}

impl Store {
    /// `$XDG_CACHE_HOME/thumbnails`, else `$HOME/.cache/thumbnails`.
    pub fn from_env() -> Self {
        Self {
            root: cache_home().map(|c| c.join("thumbnails")),
        }
    }

    /// A cache rooted at `root` (tests, or an explicit configuration).
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
        }
    }

    /// No cache: every thumbnail request is refused.
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }
}

/// The directory of finished thumbnails of `size`.
pub(crate) fn size_dir(root: &Path, size: ThumbSize) -> PathBuf {
    root.join(match size {
        ThumbSize::Normal => "normal",
        ThumbSize::Large => "large",
    })
}

/// The directory of failure records written by this app.
pub(crate) fn fail_dir(root: &Path) -> PathBuf {
    root.join("fail").join(FAIL_APP)
}

/// `file://` URI of the absolute path `raw`. Escapes what GLib's
/// `g_filename_to_uri` escapes, since the spec's MD5 names are computed
/// over that exact string.
pub(crate) fn file_uri(raw: &[u8]) -> String {
    let mut s = String::with_capacity(raw.len() + 7);
    s.push_str("file://");
    for &b in raw {
        if needs_escape(b) {
            s.push_str(&format!("%{b:02X}"));
        } else {
            s.push(char::from(b));
        }
    }
    s
}

fn needs_escape(b: u8) -> bool {
    b <= 0x20
        || b >= 0x7f
        || matches!(
            b,
            b'"' | b'#'
                | b'%'
                | b'<'
                | b'>'
                | b'?'
                | b'['
                | b'\\'
                | b']'
                | b'^'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
        )
}

/// Lowercase hex MD5 of `uri`: the cache file's stem.
pub(crate) fn md5_hex(uri: &str) -> String {
    format!("{:x}", Md5::digest(uri.as_bytes()))
}

/// Keyword and text of every `tEXt` chunk before the image data. A file
/// that is missing or not a PNG has none.
pub(crate) fn text_chunks(path: &Path) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    let mut sig = [0u8; 8];
    if f.read_exact(&mut sig).is_err() || sig != SIGNATURE {
        return Ok(out);
    }
    for _ in 0..MAX_CHUNKS {
        let mut head = [0u8; 8];
        if f.read_exact(&mut head).is_err() {
            break;
        }
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = &head[4..8];
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        if kind == b"tEXt" && len <= MAX_TEXT {
            let mut data = vec![0u8; len as usize];
            f.read_exact(&mut data)?;
            if let Some(nul) = data.iter().position(|&b| b == 0) {
                out.push((data[..nul].to_vec(), data[nul + 1..].to_vec()));
            }
        } else {
            f.seek(SeekFrom::Current(i64::from(len)))?;
        }
        // The chunk's CRC.
        f.seek(SeekFrom::Current(4))?;
    }
    Ok(out)
}

fn text<'a>(chunks: &'a [(Vec<u8>, Vec<u8>)], key: &str) -> Option<&'a [u8]> {
    chunks
        .iter()
        .find(|(k, _)| k == key.as_bytes())
        .map(|(_, v)| v.as_slice())
}

/// Whether the PNG at `path` is a thumbnail of `uri` taken from a file whose
/// mtime is `mtime` (the spec's validity rule: both must match).
pub(crate) fn is_current(path: &Path, uri: &str, mtime: i64) -> io::Result<bool> {
    let chunks = text_chunks(path)?;
    Ok(text(&chunks, "Thumb::URI") == Some(uri.as_bytes())
        && text(&chunks, "Thumb::MTime") == Some(mtime.to_string().as_bytes()))
}

/// The cached failure for `uri` at `mtime`, if this app recorded one.
pub(crate) fn recorded_failure(
    path: &Path,
    uri: &str,
    mtime: i64,
) -> io::Result<Option<ThumbFailure>> {
    let chunks = text_chunks(path)?;
    if text(&chunks, "Thumb::URI") != Some(uri.as_bytes())
        || text(&chunks, "Thumb::MTime") != Some(mtime.to_string().as_bytes())
    {
        return Ok(None);
    }
    Ok(match text(&chunks, "Fog::Failure") {
        Some(b"unsupported") => Some(ThumbFailure::Unsupported),
        Some(b"too-large") => Some(ThumbFailure::TooLarge),
        Some(b"corrupt") => Some(ThumbFailure::Corrupt),
        _ => None,
    })
}

/// The name a failure is recorded under, or `None` for failures that are
/// not a property of the file (I/O, refusals) and so are never cached.
pub(crate) fn failure_name(reason: ThumbFailure) -> Option<&'static str> {
    match reason {
        ThumbFailure::Unsupported => Some("unsupported"),
        ThumbFailure::TooLarge => Some("too-large"),
        ThumbFailure::Corrupt => Some("corrupt"),
        _ => None,
    }
}

/// Write `bytes` as `dir/name` atomically: a private temporary file (mode
/// 0600) in `dir`, then a rename over the destination. Creates `dir` (0700)
/// if needed. Returns the destination.
pub(crate) fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let dst = dir.join(name);
    let tmp = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let res = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        drop(f);
        fs::rename(&tmp, &dst)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map(|()| dst)
}

/// Bytes of an absolute path, for replies.
pub(crate) fn path_bytes(p: PathBuf) -> Vec<u8> {
    p.into_os_string().into_vec()
}

/// Owner of a file's mtime, as the spec's `Thumb::MTime` integer seconds.
pub(crate) fn mtime_secs(meta: &fs::Metadata) -> i64 {
    meta.mtime()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_escapes_like_glib() {
        assert_eq!(
            file_uri(b"/usr/share/icons/micro.svg"),
            "file:///usr/share/icons/micro.svg"
        );
        assert_eq!(file_uri(b"/a b#c%?.png"), "file:///a%20b%23c%25%3F.png");
        assert_eq!(file_uri(b"/x/\xff"), "file:///x/%FF");
        assert_eq!(file_uri(b"/a(b)~!*'"), "file:///a(b)~!*'");
    }

    #[test]
    fn md5_names_match_the_spec_vector() {
        // Same name a real thumbnailer wrote for this icon.
        assert_eq!(
            md5_hex("file:///usr/share/icons/hicolor/scalable/apps/micro.svg"),
            "b8fb2ad4d43ef322c355a6fa9289b9ee"
        );
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
    }

    #[test]
    fn store_paths_and_disabled_root() {
        // `from_env` reads the process environment, so it is not unit-tested
        // here; the explicit constructors are.
        assert!(Store::disabled().root().is_none());
        assert_eq!(Store::at("/t").root(), Some(Path::new("/t")));
        assert_eq!(
            size_dir(Path::new("/c/thumbnails"), ThumbSize::Large),
            Path::new("/c/thumbnails/large")
        );
        assert_eq!(
            fail_dir(Path::new("/c/thumbnails")),
            Path::new("/c/thumbnails/fail/ec-fogd")
        );
    }

    #[test]
    fn failure_names_cover_only_file_properties() {
        assert_eq!(failure_name(ThumbFailure::Corrupt), Some("corrupt"));
        assert_eq!(failure_name(ThumbFailure::TooLarge), Some("too-large"));
        assert_eq!(failure_name(ThumbFailure::Unsupported), Some("unsupported"));
        assert_eq!(failure_name(ThumbFailure::Io { errno: 5 }), None);
        assert_eq!(failure_name(ThumbFailure::Refused), None);
    }

    #[test]
    fn non_png_and_missing_files_have_no_text() {
        let d = tempfile::tempdir().unwrap();
        assert!(text_chunks(&d.path().join("missing")).unwrap().is_empty());
        let junk = d.path().join("junk.png");
        fs::write(&junk, b"not a png at all").unwrap();
        assert!(text_chunks(&junk).unwrap().is_empty());
    }

    #[test]
    fn atomic_write_is_private_and_leaves_no_temporary() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("normal");
        let dst = write_atomic(&dir, "x.png", b"abc").unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"abc");
        let mode = fs::metadata(&dst).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(mode.mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("x.png")]);
    }
}
