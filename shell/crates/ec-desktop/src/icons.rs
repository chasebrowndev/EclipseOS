// SPDX-License-Identifier: AGPL-3.0-only
//! An entry's picture: a drawn file-type icon, or, for a launcher that names
//! one, the application's own icon file from the freedesktop icon theme.
//!
//! The drawn icons ([`ec_ui::icons`]) cost nothing to find: [`drawn`] is a pure
//! function of the entry. Only a launcher's own `Icon=` touches the disk
//! ([`for_entry`], hicolor and absolute paths), so callers do it once per entry
//! when a scan arrives (cache it on the model), never from the view.

use std::path::{Path, PathBuf};

use ec_ui::icons::Icon;

use crate::scan::{Entry, Kind};

/// The theme the lookup starts from; the crate follows `Inherits=`.
const THEME: &str = "hicolor";
/// The nominal size asked of the theme for a launcher's own icon.
pub const LOOKUP: u16 = 64;

/// The drawn icon for `entry`: folders, a launcher with no icon of its own,
/// a broken link, and files by what their mime type says they are.
pub fn drawn(entry: &Entry) -> Icon {
    match entry.kind {
        Kind::Launcher => Icon::Executable,
        Kind::Dir => Icon::Folder,
        Kind::Symlink if entry.to_dir => Icon::Folder,
        Kind::Symlink if entry.broken => Icon::Warning,
        _ => for_mime(entry.mime),
    }
}

/// The drawn icon for a mime type (a file, or a link to one).
pub fn for_mime(mime: Option<&str>) -> Icon {
    let Some(m) = mime else {
        return Icon::File;
    };
    let (family, kind) = m.split_once('/').unwrap_or((m, ""));
    match family {
        "text" => Icon::FileText,
        "image" => Icon::FileImage,
        "audio" => Icon::FileAudio,
        "video" => Icon::FileVideo,
        _ => match kind {
            "zip" | "gzip" | "x-xz" | "zstd" | "x-tar" | "x-7z-compressed" | "x-cd-image" => {
                Icon::FileArchive
            }
            "pdf" | "msword" | "json" | "xml" | "toml" | "x-shellscript" => Icon::FileText,
            k if k.starts_with("vnd.") => Icon::FileText,
            _ => Icon::File,
        },
    }
}

/// A launcher's own icon file (its `Icon=`, a theme name or an absolute
/// path) at about [`LOOKUP`] px. `None` for everything else, and for a name
/// the theme does not have: the view then draws [`drawn`].
pub fn for_entry(entry: &Entry) -> Option<PathBuf> {
    let name = entry.launcher.as_ref()?.icon.as_deref()?;
    resolve(name, LOOKUP)
}

/// The file for one icon name (or an absolute path) at about `size` px.
pub fn resolve(name: &str, size: u16) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let direct = Path::new(name);
    if direct.is_absolute() {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    freedesktop_icons::lookup(name)
        .with_size(size)
        .with_theme(THEME)
        .with_cache()
        .find()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime;
    use crate::scan::parse_launcher;

    fn base(name: &str, kind: Kind) -> Entry {
        Entry {
            name: name.into(),
            path: PathBuf::from("/d").join(name),
            kind,
            mime: mime::of(name),
            modified: None,
            size: 0,
            to_dir: false,
            broken: false,
            launcher: None,
        }
    }

    #[test]
    fn files_are_drawn_by_what_they_are() {
        assert_eq!(drawn(&base("d", Kind::Dir)), Icon::Folder);
        assert_eq!(drawn(&base("a.png", Kind::File)), Icon::FileImage);
        assert_eq!(drawn(&base("a.flac", Kind::File)), Icon::FileAudio);
        assert_eq!(drawn(&base("a.mkv", Kind::File)), Icon::FileVideo);
        assert_eq!(drawn(&base("a.txt", Kind::File)), Icon::FileText);
        assert_eq!(drawn(&base("a.zip", Kind::File)), Icon::FileArchive);
        assert_eq!(drawn(&base("a.tar", Kind::File)), Icon::FileArchive);
        assert_eq!(drawn(&base("a.pdf", Kind::File)), Icon::FileText);
        assert_eq!(drawn(&base("a.odt", Kind::File)), Icon::FileText);
        assert_eq!(drawn(&base("noext", Kind::File)), Icon::File);
        assert_eq!(drawn(&base("a.desktop", Kind::Launcher)), Icon::Executable);
        let mut dead = base("l", Kind::Symlink);
        dead.broken = true;
        assert_eq!(drawn(&dead), Icon::Warning);
        let mut dir = base("l", Kind::Symlink);
        dir.to_dir = true;
        assert_eq!(drawn(&dir), Icon::Folder);
    }

    #[test]
    fn only_a_launcher_names_an_icon_file() {
        let mut l = base("a.desktop", Kind::Launcher);
        l.launcher = Some(parse_launcher(
            "a.desktop",
            "[Desktop Entry]\nName=A\nIcon=ec-no-such-icon-anywhere\n",
            0o755,
            None,
        ));
        assert_eq!(for_entry(&l), None);
        assert_eq!(for_entry(&base("a.png", Kind::File)), None);
    }

    #[test]
    fn an_absolute_icon_must_exist_and_junk_is_none() {
        let d = crate::tmp("icons");
        let f = d.join("i.png");
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(resolve(f.to_str().unwrap(), 48), Some(f));
        assert_eq!(resolve("/nonexistent/ec-desktop.png", 48), None);
        assert_eq!(resolve("", 48), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
