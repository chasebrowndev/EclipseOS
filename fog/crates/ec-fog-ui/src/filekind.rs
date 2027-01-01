// SPDX-License-Identifier: AGPL-3.0-only

//! Which picture a row, a place or a drag ghost shows (FOG §Visual design,
//! "Icons").
//!
//! Pure: a name, a kind, a mode or a place's kind and path in, a [`Pick`] out,
//! with no filesystem access, so it runs inside `view` and is unit-tested
//! here. The pictures are the shared drawn set (`ec_ui::icons`, docs/ICONS.md);
//! the widget that draws one is [`crate::parts::mark`]. Application icons
//! (an app's own `Icon=`) are not chosen here.

use ec_fog_proto::{Kind, PlaceKind};
use ec_ui::icons::Icon;
use iced::Color;

/// What a row shows: its picture, and whether the link emblem sits over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub icon: Icon,
    pub link: bool,
}

impl Pick {
    /// A picture with no link emblem.
    pub fn plain(icon: Icon) -> Pick {
        Pick { icon, link: false }
    }
}

/// The picture for a listing entry. `name` is the raw file name, `mode` the
/// `st_mode` once phase 2 has it (an executable with no known extension is
/// an [`Icon::Executable`]). A symlink takes its name's picture with the link
/// emblem: the target is not known here, and the UI never stats.
pub fn entry(kind: Kind, name: &[u8], mode: Option<u32>) -> Pick {
    match kind {
        Kind::Dir => Pick::plain(Icon::Folder),
        Kind::Symlink => Pick {
            icon: by_name(name, mode),
            link: true,
        },
        Kind::File | Kind::Other | Kind::Unknown => Pick::plain(by_name(name, mode)),
    }
}

/// The picture for a sidebar place. The home folder is a house, the trash its
/// bin, a mounted volume a drive; every folder (the XDG user directories,
/// bookmarks, recent files) is the folder picture.
pub fn place(kind: PlaceKind) -> Icon {
    match kind {
        PlaceKind::Home => Icon::UserHome,
        PlaceKind::Trash => Icon::Trash,
        PlaceKind::Mount => Icon::DriveHarddisk,
        PlaceKind::UserDir | PlaceKind::Bookmark | PlaceKind::Recent => Icon::Folder,
    }
}

/// The ink a picture is drawn in: the folder picture the warm neutral, the
/// rest the secondary ink. Passed in by the caller so the theme stays in
/// `theme.rs`.
pub fn ink(pick: Pick, folder: Color, other: Color) -> Color {
    if pick.icon == Icon::Folder {
        folder
    } else {
        other
    }
}

/// The lower-cased extension of a file name: `None` for no dot, a leading
/// dot only (`.bashrc`), or a trailing one.
fn extension(name: &[u8]) -> Option<String> {
    let i = name.iter().rposition(|&b| b == b'.')?;
    if i == 0 || i + 1 == name.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&name[i + 1..]).to_ascii_lowercase())
}

/// A file's picture from its name, then its executable bit.
fn by_name(name: &[u8], mode: Option<u32>) -> Icon {
    if let Some(i) = extension(name).as_deref().and_then(by_extension) {
        return i;
    }
    if mode.is_some_and(|m| m & 0o111 != 0) {
        return Icon::Executable;
    }
    Icon::File
}

/// The picture a lower-cased extension stands for, if it names a kind.
fn by_extension(ext: &str) -> Option<Icon> {
    Some(match ext {
        "pdf" | "doc" | "docx" | "odt" | "ott" | "rtf" | "pages" | "epub" | "txt" | "md"
        | "rst" | "log" | "nfo" | "text" => Icon::FileText,
        "csv" | "tsv" | "xls" | "xlsx" | "ods" | "numbers" => Icon::FileSpreadsheet,
        "ppt" | "pptx" | "odp" | "key" => Icon::FilePresentation,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "tbz2" | "zst" | "7z" | "rar"
        | "lz" | "lzma" | "iso" | "deb" | "rpm" | "cab" => Icon::FileArchive,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "avif"
        | "heic" | "ico" | "xcf" | "raw" | "jxl" => Icon::FileImage,
        "mp3" | "flac" | "ogg" | "oga" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff"
        | "mid" | "midi" => Icon::FileAudio,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ogv" | "wmv" | "flv" => Icon::FileVideo,
        "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "py" | "js" | "mjs" | "ts" | "tsx"
        | "jsx" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "nix" | "sh" | "bash"
        | "zsh" | "fish" | "pl" | "hs" | "ml" | "ex" | "exs" | "zig" | "cs" | "vue" | "html"
        | "htm" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "kdl" | "ini"
        | "conf" | "cfg" => Icon::FileCode,
        "appimage" | "exe" | "msi" | "bin" | "run" | "com" => Icon::Executable,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Icon {
        entry(Kind::File, name.as_bytes(), None).icon
    }

    #[test]
    fn extensions_pick_their_kind_whatever_the_case() {
        assert_eq!(file("report-2026.pdf"), Icon::FileText);
        assert_eq!(file("PHOTO.JPG"), Icon::FileImage);
        assert_eq!(file("song.Flac"), Icon::FileAudio);
        assert_eq!(file("clip.mkv"), Icon::FileVideo);
        assert_eq!(file("notes.md"), Icon::FileText);
        assert_eq!(file("letter.docx"), Icon::FileText);
        assert_eq!(file("budget.ods"), Icon::FileSpreadsheet);
        assert_eq!(file("slides.odp"), Icon::FilePresentation);
        assert_eq!(file("setup.tar.gz"), Icon::FileArchive);
        assert_eq!(file("main.rs"), Icon::FileCode);
        assert_eq!(file("design.svg"), Icon::FileImage);
    }

    #[test]
    fn no_extension_is_a_plain_file() {
        assert_eq!(file("Makefile"), Icon::File);
        assert_eq!(file(".bashrc"), Icon::File);
        assert_eq!(file("trailing."), Icon::File);
    }

    #[test]
    fn an_executable_bit_marks_an_unknown_name_only() {
        let exec = |n: &str| entry(Kind::File, n.as_bytes(), Some(0o100755)).icon;
        assert_eq!(exec("tool"), Icon::Executable);
        assert_eq!(exec("build.sh"), Icon::FileCode, "a known extension wins");
        assert_eq!(entry(Kind::File, b"data", Some(0o100644)).icon, Icon::File);
    }

    #[test]
    fn a_folder_is_a_folder_whatever_its_name() {
        assert_eq!(
            entry(Kind::Dir, b"photo.png", None),
            Pick::plain(Icon::Folder)
        );
    }

    #[test]
    fn a_symlink_keeps_its_names_picture_and_takes_the_emblem() {
        assert_eq!(
            entry(Kind::Symlink, b"latest.png", None),
            Pick {
                icon: Icon::FileImage,
                link: true
            }
        );
        assert_eq!(
            entry(Kind::Symlink, b"current", None),
            Pick {
                icon: Icon::File,
                link: true
            }
        );
    }

    #[test]
    fn an_unknown_kind_reads_by_name() {
        assert_eq!(entry(Kind::Unknown, b"a.pdf", None).icon, Icon::FileText);
    }

    #[test]
    fn places_by_kind() {
        assert_eq!(place(PlaceKind::Home), Icon::UserHome);
        assert_eq!(place(PlaceKind::Trash), Icon::Trash);
        assert_eq!(place(PlaceKind::Mount), Icon::DriveHarddisk);
        assert_eq!(place(PlaceKind::Bookmark), Icon::Folder);
        assert_eq!(place(PlaceKind::Recent), Icon::Folder);
    }

    #[test]
    fn user_dirs_are_folders() {
        assert_eq!(place(PlaceKind::UserDir), Icon::Folder);
    }

    #[test]
    fn folder_pictures_take_the_neutral_ink() {
        let (f, o) = (
            Color::from_rgb(1.0, 0.0, 0.0),
            Color::from_rgb(0.0, 1.0, 0.0),
        );
        assert_eq!(ink(Pick::plain(Icon::Folder), f, o), f);
        assert_eq!(ink(Pick::plain(Icon::FileText), f, o), o);
        assert_eq!(ink(Pick::plain(Icon::DriveHarddisk), f, o), o);
    }
}
