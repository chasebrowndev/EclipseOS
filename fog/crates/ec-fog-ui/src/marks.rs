// SPDX-License-Identifier: AGPL-3.0-only

//! The file marks: which picture a row, a place or a drag ghost shows, and
//! how it is drawn (FOG §Visual design, "Icons").
//!
//! Two halves. [`entry`] and [`place`] are pure: a name, a kind, a mode or a
//! place's kind and path in, a [`Mark`] out, with no filesystem access, so
//! they run inside `view` and are unit-tested here. [`draw`] is the widget:
//! the marks are an original, embedded SVG set (`assets/marks`, 24-unit line
//! art, no system icon theme), tinted the way ec-ui's `glyph` tints a themed
//! SVG, through iced's colour filter. Each file is parsed once into a cached
//! handle, so a scrolling list hands iced the same handle every frame.
//!
//! Not the app icons: an application's own `Icon=` belongs to it and is not
//! drawn here.

use std::sync::OnceLock;

use ec_fog_proto::{Kind, PlaceKind};
use iced::widget::{stack, svg};
use iced::{Color, Element, Length, Theme};

/// One picture a row or a place can show. The order is [`Mark::ALL`]'s, and
/// the cache is indexed by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Folder,
    Home,
    Trash,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Drive,
    Eject,
    File,
    Text,
    Document,
    Code,
    Image,
    Audio,
    Video,
    Pdf,
    Spreadsheet,
    Presentation,
    Archive,
    Executable,
}

impl Mark {
    /// Every mark, in declaration order.
    pub const ALL: [Mark; 23] = [
        Mark::Folder,
        Mark::Home,
        Mark::Trash,
        Mark::Desktop,
        Mark::Documents,
        Mark::Downloads,
        Mark::Pictures,
        Mark::Music,
        Mark::Videos,
        Mark::Drive,
        Mark::Eject,
        Mark::File,
        Mark::Text,
        Mark::Document,
        Mark::Code,
        Mark::Image,
        Mark::Audio,
        Mark::Video,
        Mark::Pdf,
        Mark::Spreadsheet,
        Mark::Presentation,
        Mark::Archive,
        Mark::Executable,
    ];

    /// The embedded art for this mark.
    fn bytes(self) -> &'static [u8] {
        match self {
            Mark::Folder => include_bytes!("../assets/marks/folder.svg"),
            Mark::Home => include_bytes!("../assets/marks/home.svg"),
            Mark::Trash => include_bytes!("../assets/marks/trash.svg"),
            Mark::Desktop => include_bytes!("../assets/marks/desktop.svg"),
            Mark::Documents => include_bytes!("../assets/marks/documents.svg"),
            Mark::Downloads => include_bytes!("../assets/marks/downloads.svg"),
            Mark::Pictures => include_bytes!("../assets/marks/pictures.svg"),
            Mark::Music => include_bytes!("../assets/marks/music.svg"),
            Mark::Videos => include_bytes!("../assets/marks/videos.svg"),
            Mark::Drive => include_bytes!("../assets/marks/drive.svg"),
            Mark::Eject => include_bytes!("../assets/marks/eject.svg"),
            Mark::File => include_bytes!("../assets/marks/file.svg"),
            Mark::Text => include_bytes!("../assets/marks/text.svg"),
            Mark::Document => include_bytes!("../assets/marks/document.svg"),
            Mark::Code => include_bytes!("../assets/marks/code.svg"),
            Mark::Image => include_bytes!("../assets/marks/image.svg"),
            Mark::Audio => include_bytes!("../assets/marks/audio.svg"),
            Mark::Video => include_bytes!("../assets/marks/video.svg"),
            Mark::Pdf => include_bytes!("../assets/marks/pdf.svg"),
            Mark::Spreadsheet => include_bytes!("../assets/marks/spreadsheet.svg"),
            Mark::Presentation => include_bytes!("../assets/marks/presentation.svg"),
            Mark::Archive => include_bytes!("../assets/marks/archive.svg"),
            Mark::Executable => include_bytes!("../assets/marks/executable.svg"),
        }
    }

    /// Whether the mark is a folder's shape. Folders take the warm neutral;
    /// everything else takes the secondary ink.
    fn is_folder(self) -> bool {
        matches!(
            self,
            Mark::Folder
                | Mark::Documents
                | Mark::Downloads
                | Mark::Pictures
                | Mark::Music
                | Mark::Videos
        )
    }
}

/// What a row shows: its mark, and whether a symlink arrow sits over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub mark: Mark,
    pub link: bool,
}

impl Pick {
    /// A mark with no symlink arrow.
    pub fn plain(mark: Mark) -> Pick {
        Pick { mark, link: false }
    }
}

/// The mark for a listing entry. `name` is the raw file name, `mode` the
/// `st_mode` once phase 2 has it (an executable with no known extension is
/// an [`Mark::Executable`]). A symlink takes its name's mark with the arrow
/// over it: the target is not known here, and the UI never stats.
pub fn entry(kind: Kind, name: &[u8], mode: Option<u32>) -> Pick {
    match kind {
        Kind::Dir => Pick::plain(Mark::Folder),
        Kind::Symlink => Pick {
            mark: by_name(name, mode),
            link: true,
        },
        Kind::File | Kind::Other | Kind::Unknown => Pick::plain(by_name(name, mode)),
    }
}

/// The mark for a sidebar place. An XDG user directory is named by its
/// directory (`Documents`, `Pictures`, ...); a name that is not one of the
/// standard six, a bookmark or a recent-files entry is a plain folder.
pub fn place(kind: PlaceKind, path: &[u8]) -> Mark {
    match kind {
        PlaceKind::Home => Mark::Home,
        PlaceKind::Trash => Mark::Trash,
        PlaceKind::Mount => Mark::Drive,
        PlaceKind::UserDir => match last_component(path) {
            b"Desktop" => Mark::Desktop,
            b"Documents" => Mark::Documents,
            b"Downloads" => Mark::Downloads,
            b"Pictures" => Mark::Pictures,
            b"Music" => Mark::Music,
            b"Videos" => Mark::Videos,
            _ => Mark::Folder,
        },
        PlaceKind::Bookmark | PlaceKind::Recent => Mark::Folder,
    }
}

/// The last path component, without trailing slashes.
fn last_component(path: &[u8]) -> &[u8] {
    let trimmed = match path.iter().rposition(|&b| b != b'/') {
        Some(end) => &path[..=end],
        None => &path[..0],
    };
    match trimmed.iter().rposition(|&b| b == b'/') {
        Some(i) => &trimmed[i + 1..],
        None => trimmed,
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

/// A file's mark from its name, then its executable bit.
fn by_name(name: &[u8], mode: Option<u32>) -> Mark {
    if let Some(m) = extension(name).as_deref().and_then(by_extension) {
        return m;
    }
    if mode.is_some_and(|m| m & 0o111 != 0) {
        return Mark::Executable;
    }
    Mark::File
}

/// The mark a lower-cased extension stands for, if it names a kind.
fn by_extension(ext: &str) -> Option<Mark> {
    Some(match ext {
        "pdf" => Mark::Pdf,
        "doc" | "docx" | "odt" | "ott" | "rtf" | "pages" | "epub" => Mark::Document,
        "txt" | "md" | "rst" | "log" | "nfo" | "text" => Mark::Text,
        "csv" | "tsv" | "xls" | "xlsx" | "ods" | "numbers" => Mark::Spreadsheet,
        "ppt" | "pptx" | "odp" | "key" => Mark::Presentation,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "tbz2" | "zst" | "7z" | "rar"
        | "lz" | "lzma" | "iso" | "deb" | "rpm" | "cab" => Mark::Archive,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "avif"
        | "heic" | "ico" | "xcf" | "raw" | "jxl" => Mark::Image,
        "mp3" | "flac" | "ogg" | "oga" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff"
        | "mid" | "midi" => Mark::Audio,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ogv" | "wmv" | "flv" => Mark::Video,
        "rs" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "py" | "js" | "mjs" | "ts" | "tsx"
        | "jsx" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "nix" | "sh" | "bash"
        | "zsh" | "fish" | "pl" | "hs" | "ml" | "ex" | "exs" | "zig" | "cs" | "vue" | "html"
        | "htm" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "kdl" | "ini"
        | "conf" | "cfg" => Mark::Code,
        "appimage" | "exe" | "msi" | "bin" | "run" | "com" => Mark::Executable,
        _ => return None,
    })
}

/// Index of the symlink arrow in the cache, after every mark.
const LINK: usize = Mark::ALL.len();

/// The parsed handles: one per [`Mark`] in order, then the link arrow. Built
/// on first use and shared, so no frame parses an SVG.
fn cache() -> &'static [svg::Handle] {
    static CACHE: OnceLock<Vec<svg::Handle>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mark::ALL
            .iter()
            .map(|m| svg::Handle::from_memory(m.bytes()))
            .chain(std::iter::once(svg::Handle::from_memory(
                &include_bytes!("../assets/marks/link.svg")[..],
            )))
            .collect()
    })
}

/// A file or place mark at `side` px square, inked in `tint` (its alpha
/// kept, its colour replaced: the art is line work in `currentColor`). A
/// symlink draws the arrow over the mark's corner.
///
/// A widget and not a styled container because the picture is vector art,
/// tinted the way ec-ui's `glyph` tints a themed SVG (iced's colour filter,
/// alpha through `opacity`). Pure drawing: no filesystem work here.
pub fn draw<'a, Message: 'a>(pick: Pick, side: f32, tint: Color) -> Element<'a, Message, Theme> {
    let base = tinted(cache()[pick.mark as usize].clone(), side, tint);
    if pick.link {
        stack![base, tinted(cache()[LINK].clone(), side, tint)]
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .into()
    } else {
        base
    }
}

/// The ink a mark is drawn in: folders the warm neutral, the rest the
/// secondary ink. Passed in by the caller so the theme stays in `theme.rs`.
pub fn ink(pick: Pick, folder: Color, other: Color) -> Color {
    if pick.mark.is_folder() {
        folder
    } else {
        other
    }
}

fn tinted<'a, Message: 'a>(
    handle: svg::Handle,
    side: f32,
    tint: Color,
) -> Element<'a, Message, Theme> {
    // iced's svg colour filter replaces each pixel's RGB and keeps the art's
    // alpha, so the tint's alpha goes through `opacity` (as ec-ui's `glyph`).
    svg(handle)
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .opacity(tint.a)
        .style(move |_t: &Theme, _s: svg::Status| svg::Style {
            color: Some(Color::from_rgb(tint.r, tint.g, tint.b)),
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Mark {
        entry(Kind::File, name.as_bytes(), None).mark
    }

    #[test]
    fn extensions_pick_their_kind_whatever_the_case() {
        assert_eq!(file("report-2026.pdf"), Mark::Pdf);
        assert_eq!(file("PHOTO.JPG"), Mark::Image);
        assert_eq!(file("song.Flac"), Mark::Audio);
        assert_eq!(file("clip.mkv"), Mark::Video);
        assert_eq!(file("notes.md"), Mark::Text);
        assert_eq!(file("letter.docx"), Mark::Document);
        assert_eq!(file("budget.ods"), Mark::Spreadsheet);
        assert_eq!(file("slides.odp"), Mark::Presentation);
        assert_eq!(file("setup.tar.gz"), Mark::Archive);
        assert_eq!(file("main.rs"), Mark::Code);
        assert_eq!(file("design.svg"), Mark::Image);
    }

    #[test]
    fn no_extension_is_a_plain_file() {
        assert_eq!(file("Makefile"), Mark::File);
        assert_eq!(file(".bashrc"), Mark::File);
        assert_eq!(file("trailing."), Mark::File);
    }

    #[test]
    fn an_executable_bit_marks_an_unknown_name_only() {
        let exec = |n: &str| entry(Kind::File, n.as_bytes(), Some(0o100755)).mark;
        assert_eq!(exec("tool"), Mark::Executable);
        assert_eq!(exec("build.sh"), Mark::Code, "a known extension wins");
        assert_eq!(entry(Kind::File, b"data", Some(0o100644)).mark, Mark::File);
    }

    #[test]
    fn a_folder_is_a_folder_whatever_its_name() {
        assert_eq!(
            entry(Kind::Dir, b"photo.png", None),
            Pick::plain(Mark::Folder)
        );
    }

    #[test]
    fn a_symlink_keeps_its_names_mark_and_takes_the_arrow() {
        assert_eq!(
            entry(Kind::Symlink, b"latest.png", None),
            Pick {
                mark: Mark::Image,
                link: true
            }
        );
        assert_eq!(
            entry(Kind::Symlink, b"current", None),
            Pick {
                mark: Mark::File,
                link: true
            }
        );
    }

    #[test]
    fn an_unknown_kind_reads_by_name() {
        assert_eq!(entry(Kind::Unknown, b"a.pdf", None).mark, Mark::Pdf);
    }

    #[test]
    fn places_by_kind_and_user_dir_name() {
        assert_eq!(place(PlaceKind::Home, b"/home/x"), Mark::Home);
        assert_eq!(place(PlaceKind::Trash, b"/home/x/.trash"), Mark::Trash);
        assert_eq!(place(PlaceKind::Mount, b"/run/media/usb"), Mark::Drive);
        assert_eq!(place(PlaceKind::Bookmark, b"/srv/shared"), Mark::Folder);
        assert_eq!(place(PlaceKind::Recent, b"recent:///"), Mark::Folder);
    }

    #[test]
    fn user_dirs_take_their_own_mark() {
        let dir = |p: &[u8]| place(PlaceKind::UserDir, p);
        assert_eq!(dir(b"/home/x/Desktop"), Mark::Desktop);
        assert_eq!(dir(b"/home/x/Documents"), Mark::Documents);
        assert_eq!(dir(b"/home/x/Downloads/"), Mark::Downloads);
        assert_eq!(dir(b"/home/x/Pictures"), Mark::Pictures);
        assert_eq!(dir(b"/home/x/Music"), Mark::Music);
        assert_eq!(dir(b"/home/x/Videos"), Mark::Videos);
        assert_eq!(dir(b"/home/x/Templates"), Mark::Folder);
        assert_eq!(dir(b"/"), Mark::Folder);
    }

    #[test]
    fn the_cache_follows_the_mark_order_and_every_file_is_art() {
        for (i, m) in Mark::ALL.iter().enumerate() {
            assert_eq!(*m as usize, i, "{m:?} is out of order");
            let text = std::str::from_utf8(m.bytes()).expect("svg is text");
            assert!(text.contains("viewBox=\"0 0 24 24\""), "{m:?}");
        }
        assert_eq!(cache().len(), Mark::ALL.len() + 1);
    }

    #[test]
    fn folder_shapes_take_the_neutral_ink() {
        let (f, o) = (
            Color::from_rgb(1.0, 0.0, 0.0),
            Color::from_rgb(0.0, 1.0, 0.0),
        );
        let folder = Pick::plain(Mark::Documents);
        assert_eq!(ink(folder, f, o), f);
        assert_eq!(ink(Pick::plain(Mark::Pdf), f, o), o);
        assert_eq!(ink(Pick::plain(Mark::Drive), f, o), o);
    }
}
