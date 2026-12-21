// SPDX-License-Identifier: AGPL-3.0-only
//! The xcursor theme behind named pointer shapes (COMP-02 §2). A theme is used
//! only when `XCURSOR_THEME` names one: with it unset the pointer is the
//! built-in arrow, never whatever `default` resolves to on the host. A named
//! theme is resolved the usual way (`XCURSOR_SIZE`, `XCURSOR_PATH`, the
//! `Inherits` chain, then `default`) and every shape is decoded **once**, at
//! startup, into plain owned structs. Nothing here touches the disk after
//! [`Theme::load`], so the render path never blocks on a filesystem.
//!
//! Fail-soft by construction: a missing theme, a missing name or an unreadable
//! file just leaves that shape out, and [`crate::cursor`] draws the built-in
//! arrow for anything the theme does not provide.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use smithay::input::pointer::CursorIcon;

/// `XCURSOR_SIZE` when unset or unparsable, in logical px.
pub const DEFAULT_SIZE: u32 = 24;
/// Sanity bounds on a requested size and on a decoded image edge.
const MIN_SIZE: u32 = 8;
const MAX_SIZE: u32 = 256;
const MAX_EDGE: u32 = 512;
/// A cursor file bigger than this is not a cursor.
const MAX_FILE: u64 = 8 << 20;
/// Longest `Inherits` chain followed.
const MAX_CHAIN: usize = 16;

/// Every shape the theme is asked for.
const SHAPES: [CursorIcon; 34] = {
    use CursorIcon as I;
    [
        I::Default,
        I::ContextMenu,
        I::Help,
        I::Pointer,
        I::Progress,
        I::Wait,
        I::Cell,
        I::Crosshair,
        I::Text,
        I::VerticalText,
        I::Alias,
        I::Copy,
        I::Move,
        I::NoDrop,
        I::NotAllowed,
        I::Grab,
        I::Grabbing,
        I::EResize,
        I::NResize,
        I::NeResize,
        I::NwResize,
        I::SResize,
        I::SeResize,
        I::SwResize,
        I::WResize,
        I::EwResize,
        I::NsResize,
        I::NeswResize,
        I::NwseResize,
        I::ColResize,
        I::RowResize,
        I::AllScroll,
        I::ZoomIn,
        I::ZoomOut,
    ]
};

/// The xcursor file names to try for `icon`, best first: the name the theme
/// most likely ships, then the classic X11 and KDE names. Empty for a shape
/// with no usual xcursor equivalent (it gets the built-in arrow).
pub fn xcursor_names(icon: CursorIcon) -> &'static [&'static str] {
    use CursorIcon as I;
    match icon {
        I::Default => &["left_ptr", "default", "arrow"],
        I::ContextMenu => &["context-menu", "left_ptr"],
        I::Help => &["help", "question_arrow", "whats_this"],
        I::Pointer => &["pointer", "hand2", "pointing_hand", "hand1"],
        I::Progress => &["progress", "left_ptr_watch", "half-busy"],
        I::Wait => &["wait", "watch"],
        I::Cell => &["cell", "plus", "crosshair"],
        I::Crosshair => &["crosshair", "cross"],
        I::Text => &["text", "xterm", "ibeam"],
        I::VerticalText => &["vertical-text"],
        I::Alias => &["alias", "dnd-link"],
        I::Copy => &["copy", "dnd-copy"],
        I::Move => &["move", "fleur", "all-scroll"],
        I::NoDrop => &["no-drop", "dnd-no-drop", "crossed_circle"],
        I::NotAllowed => &["not-allowed", "crossed_circle", "forbidden"],
        I::Grab => &["grab", "openhand", "hand1"],
        I::Grabbing => &["grabbing", "closedhand", "dnd-none"],
        I::EResize => &["e-resize", "right_side"],
        I::NResize => &["n-resize", "top_side"],
        I::NeResize => &["ne-resize", "top_right_corner"],
        I::NwResize => &["nw-resize", "top_left_corner"],
        I::SResize => &["s-resize", "bottom_side"],
        I::SeResize => &["se-resize", "bottom_right_corner"],
        I::SwResize => &["sw-resize", "bottom_left_corner"],
        I::WResize => &["w-resize", "left_side"],
        I::EwResize => &["ew-resize", "sb_h_double_arrow", "h_double_arrow", "size_hor"],
        I::NsResize => &["ns-resize", "sb_v_double_arrow", "v_double_arrow", "size_ver"],
        I::NeswResize => &["nesw-resize", "fd_double_arrow", "size_bdiag"],
        I::NwseResize => &["nwse-resize", "bd_double_arrow", "size_fdiag"],
        I::ColResize => &["col-resize", "sb_h_double_arrow", "split_h"],
        I::RowResize => &["row-resize", "sb_v_double_arrow", "split_v"],
        I::AllScroll => &["all-scroll", "fleur"],
        I::ZoomIn => &["zoom-in"],
        I::ZoomOut => &["zoom-out"],
        _ => &[],
    }
}

/// The inputs theme resolution reads, gathered once so tests can fake them.
#[derive(Debug, Default, Clone)]
pub struct Env {
    pub theme: Option<String>,
    pub size: Option<String>,
    /// `XCURSOR_PATH`, colon separated.
    pub path: Option<String>,
    pub home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub xdg_data_dirs: Option<String>,
}

impl Env {
    /// The process environment.
    pub fn from_process() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            theme: var("XCURSOR_THEME"),
            size: var("XCURSOR_SIZE"),
            path: var("XCURSOR_PATH"),
            home: var("HOME").map(PathBuf::from),
            xdg_data_home: var("XDG_DATA_HOME").map(PathBuf::from),
            xdg_data_dirs: var("XDG_DATA_DIRS"),
        }
    }

    /// The requested logical size: `XCURSOR_SIZE`, clamped, else 24.
    pub fn base_size(&self) -> u32 {
        self.size
            .as_deref()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|s| *s > 0)
            .map_or(DEFAULT_SIZE, |s| s.clamp(MIN_SIZE, MAX_SIZE))
    }

    /// Directories holding theme directories, highest priority first.
    /// `XCURSOR_PATH` replaces the defaults, as libXcursor does.
    pub fn search_dirs(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut push = |p: PathBuf| {
            if !p.as_os_str().is_empty() && !out.contains(&p) {
                out.push(p);
            }
        };
        if let Some(path) = &self.path {
            path.split(':').for_each(|p| push(PathBuf::from(p)));
            return out;
        }
        match (&self.xdg_data_home, &self.home) {
            (Some(d), _) => push(d.join("icons")),
            (None, Some(h)) => push(h.join(".local/share/icons")),
            _ => {}
        }
        if let Some(h) = &self.home {
            push(h.join(".icons"));
        }
        if let Some(dirs) = &self.xdg_data_dirs {
            dirs.split(':').for_each(|d| push(Path::new(d).join("icons")));
        }
        push("/usr/share/icons".into());
        out
    }
}

/// One decoded image, premultiplied Argb8888 (little-endian: B, G, R, A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The nominal size the theme author gave it.
    pub size: u32,
    pub width: i32,
    pub height: i32,
    /// Hotspot, in this image's pixels.
    pub hot: (i32, i32),
    pub bgra: Vec<u8>,
}

/// A decoded theme: every available shape, at every size the theme ships.
#[derive(Debug, Default)]
pub struct Theme {
    /// Logical size requested (`XCURSOR_SIZE`).
    base: u32,
    shapes: HashMap<CursorIcon, Vec<Frame>>,
}

/// The theme the backend loaded at startup, set once. Screen capture builds a
/// fresh [`crate::cursor::Fallback`] per copy, so it reads the theme from here
/// instead of the disk (`render/capture.rs`).
static SHARED: OnceLock<Arc<Theme>> = OnceLock::new();

/// Make `theme` the shared theme. The first call wins; later calls (a second
/// backend in one process, as in tests) get the one already installed.
pub fn install(theme: Theme) -> Arc<Theme> {
    SHARED.get_or_init(|| Arc::new(theme)).clone()
}

/// The shared theme, if a backend installed one.
pub fn shared() -> Option<Arc<Theme>> {
    SHARED.get().cloned()
}

impl Theme {
    /// Resolve and decode the theme `env` names. Blocking disk work: call at
    /// startup only. Never fails: a theme with nothing in it is just empty.
    pub fn load(env: &Env) -> Self {
        // No theme named: the built-in arrow is the pointer. A host's
        // `default` theme (often Adwaita) is far larger than the arrow, so it
        // is opt-in, not a fallback.
        let Some(name) = env.theme.clone() else {
            tracing::info!("no XCURSOR_THEME set, using the built-in pointer");
            return Self {
                base: env.base_size(),
                shapes: HashMap::new(),
            };
        };
        // The generated Eclipse theme is this compositor's own art written to
        // disk for clients. It is a snapshot of one accent, so reading it back
        // would freeze the pointer on that accent; the built-in shapes draw the
        // same images live.
        if name == crate::xcursor_gen::THEME_NAME {
            tracing::info!("XCURSOR_THEME is the generated Eclipse theme, drawing the built-in pointer");
            return Self {
                base: env.base_size(),
                shapes: HashMap::new(),
            };
        }
        let dirs = env.search_dirs();
        let chain = inherit_chain(&dirs, &name);
        let mut shapes = HashMap::new();
        for icon in SHAPES {
            if let Some(frames) = xcursor_names(icon)
                .iter()
                .find_map(|n| find_cursor(&dirs, &chain, n))
            {
                shapes.insert(icon, frames);
            }
        }
        let theme = Self {
            base: env.base_size(),
            shapes,
        };
        if theme.is_empty() {
            tracing::warn!(theme = %name, "no xcursor theme found, using the built-in pointer");
        } else {
            tracing::info!(
                theme = %name,
                size = theme.base,
                shapes = theme.shapes.len(),
                "xcursor theme loaded"
            );
        }
        theme
    }

    /// The logical size requested (`XCURSOR_SIZE`, default 24). The built-in
    /// shapes scale by `base / 24` so they honour it like a theme would.
    pub fn base_size(&self) -> u32 {
        self.base
    }

    /// No shape was found; everything draws the built-in arrow.
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// The image for `icon` nearest `base size * scale`, or `None` when the
    /// theme lacks the shape. No allocation, no I/O.
    pub fn frame(&self, icon: CursorIcon, scale: f64) -> Option<&Frame> {
        let target = (f64::from(self.base) * scale).round().max(1.0) as u32;
        nearest(self.shapes.get(&icon)?, target)
    }
}

/// The frame whose nominal size is nearest `target`; a tie goes to the larger
/// (a downscale-free pointer is better than a blurry one).
pub fn nearest(frames: &[Frame], target: u32) -> Option<&Frame> {
    frames
        .iter()
        .min_by_key(|f| (f.size.abs_diff(target), std::cmp::Reverse(f.size)))
}

/// `name`, then its `Inherits`, depth first, then `default`; no repeats.
fn inherit_chain(dirs: &[PathBuf], name: &str) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut todo = vec![name.to_string()];
    while let Some(t) = todo.pop() {
        if chain.len() >= MAX_CHAIN {
            break;
        }
        // Reject anything that could leave the icon directory.
        if t.is_empty() || t.contains('/') || t.starts_with('.') || chain.contains(&t) {
            continue;
        }
        let parents = dirs
            .iter()
            .find_map(|d| std::fs::read_to_string(d.join(&t).join("index.theme")).ok())
            .map(|s| inherits(&s))
            .unwrap_or_default();
        chain.push(t);
        // Reverse, so the first listed parent is popped (tried) first.
        todo.extend(parents.into_iter().rev());
    }
    if !chain.iter().any(|c| c == "default") {
        chain.push("default".into());
    }
    chain
}

/// The `Inherits=` list of an `index.theme`.
fn inherits(index: &str) -> Vec<String> {
    index
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Inherits"))
        .filter_map(|l| l.trim_start().strip_prefix('='))
        .flat_map(|v| v.split([',', ';']))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Decode the first readable `cursors/<name>` along the chain.
fn find_cursor(dirs: &[PathBuf], chain: &[String], name: &str) -> Option<Vec<Frame>> {
    for theme in chain {
        for dir in dirs {
            let path = dir.join(theme).join("cursors").join(name);
            if let Some(frames) = read_frames(&path) {
                return Some(frames);
            }
        }
    }
    None
}

/// Decode one xcursor file, keeping the first frame of each size (animation is
/// not played). `None` for a missing, oversized or malformed file.
fn read_frames(path: &Path) -> Option<Vec<Frame>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let images = xcursor::parser::parse_xcursor(&std::fs::read(path).ok()?)?;
    let mut out: Vec<Frame> = Vec::new();
    for img in images {
        if img.width == 0
            || img.height == 0
            || img.width > MAX_EDGE
            || img.height > MAX_EDGE
            || out.iter().any(|f| f.size == img.size)
        {
            continue;
        }
        // Xcursor pixels are premultiplied ARGB32 words, stored little-endian
        // (B, G, R, A in memory): exactly Argb8888. The parser's `pixels_rgba`
        // is those bytes untouched, despite its name.
        let bgra = img.pixels_rgba;
        out.push(Frame {
            size: img.size,
            width: img.width as i32,
            height: img.height as i32,
            hot: (
                img.xhot.min(img.width - 1) as i32,
                img.yhot.min(img.height - 1) as i32,
            ),
            bgra,
        });
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_eclipse_theme_is_never_read_back() {
        let root = std::env::temp_dir().join(format!("ec-noreadback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::xcursor_gen::write_theme(&root.join("Eclipse"), 0xf2c33c).unwrap();
        let env = Env {
            theme: Some("Eclipse".into()),
            path: Some(root.to_string_lossy().into_owned()),
            ..Env::default()
        };
        assert!(Theme::load(&env).is_empty(), "built-ins draw it live instead");
        let _ = std::fs::remove_dir_all(&root);
    }
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A scratch directory removed on drop.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!(
                "ec-cursor-theme-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A minimal xcursor file: one `size` x `size` image per entry of `sizes`,
    /// every pixel the 32-bit value `argb`, hotspot (1, 2).
    fn xcursor_file(sizes: &[u32], argb: u32) -> Vec<u8> {
        let le = |v: u32| v.to_le_bytes();
        let mut out = b"Xcur".to_vec();
        out.extend(le(16));
        out.extend(le(0x1_0000));
        out.extend(le(sizes.len() as u32));
        let mut pos = 16 + 12 * sizes.len() as u32;
        let mut chunks = Vec::new();
        for &s in sizes {
            out.extend(le(0xfffd_0002));
            out.extend(le(s));
            out.extend(le(pos));
            let mut c = Vec::new();
            for v in [36, 0xfffd_0002, s, 1, s, s, 1, 2, 0] {
                c.extend(le(v));
            }
            for _ in 0..s * s {
                c.extend(le(argb));
            }
            pos += c.len() as u32;
            chunks.extend(c);
        }
        out.extend(chunks);
        out
    }

    fn put(root: &Path, theme: &str, name: &str, sizes: &[u32], argb: u32) {
        let dir = root.join(theme).join("cursors");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), xcursor_file(sizes, argb)).unwrap();
    }

    fn env_for(root: &Path, theme: Option<&str>) -> Env {
        Env {
            theme: theme.map(Into::into),
            path: Some(root.display().to_string()),
            ..Env::default()
        }
    }

    #[test]
    fn names_map_with_the_usual_fallbacks() {
        assert_eq!(xcursor_names(CursorIcon::Default)[0], "left_ptr");
        assert!(xcursor_names(CursorIcon::Pointer).contains(&"hand2"));
        assert!(xcursor_names(CursorIcon::Pointer).contains(&"pointing_hand"));
        assert!(xcursor_names(CursorIcon::Text).contains(&"xterm"));
        assert!(xcursor_names(CursorIcon::EwResize).contains(&"sb_h_double_arrow"));
        assert!(xcursor_names(CursorIcon::NwseResize).contains(&"bd_double_arrow"));
        assert!(xcursor_names(CursorIcon::Wait).contains(&"watch"));
        for icon in SHAPES {
            assert!(!xcursor_names(icon).is_empty(), "{icon:?} has no name");
        }
    }

    #[test]
    fn size_comes_from_the_env_clamped() {
        let size = |s: Option<&str>| {
            Env {
                size: s.map(Into::into),
                ..Env::default()
            }
            .base_size()
        };
        assert_eq!(size(None), 24);
        assert_eq!(size(Some("32")), 32);
        assert_eq!(size(Some("junk")), 24);
        assert_eq!(size(Some("0")), 24, "zero is not a size");
        assert_eq!(size(Some("1")), 8);
        assert_eq!(size(Some("99999")), 256);
    }

    #[test]
    fn nearest_size_prefers_the_closest_then_the_larger() {
        let f = |size| Frame {
            size,
            width: 1,
            height: 1,
            hot: (0, 0),
            bgra: vec![0; 4],
        };
        let set = [f(24), f(32), f(48)];
        assert_eq!(nearest(&set, 24).unwrap().size, 24);
        assert_eq!(nearest(&set, 30).unwrap().size, 32);
        assert_eq!(nearest(&set, 40).unwrap().size, 48, "a tie goes up");
        assert_eq!(nearest(&set, 1000).unwrap().size, 48);
        assert_eq!(nearest(&set, 1).unwrap().size, 24);
        assert!(nearest(&[], 24).is_none());
    }

    #[test]
    fn search_dirs_follow_xdg_and_xcursor_path_replaces_them() {
        let env = Env {
            home: Some("/home/u".into()),
            xdg_data_dirs: Some("/opt/share:/usr/share".into()),
            ..Env::default()
        };
        let dirs = env.search_dirs();
        assert_eq!(dirs[0], Path::new("/home/u/.local/share/icons"));
        assert_eq!(dirs[1], Path::new("/home/u/.icons"));
        assert!(dirs.contains(&PathBuf::from("/opt/share/icons")));
        assert_eq!(
            dirs.iter()
                .filter(|d| *d == Path::new("/usr/share/icons"))
                .count(),
            1
        );
        let env = Env {
            path: Some("/a:/b".into()),
            ..env
        };
        assert_eq!(env.search_dirs(), [PathBuf::from("/a"), PathBuf::from("/b")]);
    }

    #[test]
    fn inherits_parses_commas_and_semicolons() {
        let idx = "[Icon Theme]\nName=X\nInherits = a, b;c\n";
        assert_eq!(inherits(idx), ["a", "b", "c"]);
        assert!(inherits("[Icon Theme]\nName=X\n").is_empty());
    }

    #[test]
    fn a_theme_loads_and_scales_to_the_nearest_size() {
        let tmp = Tmp::new();
        put(&tmp.0, "fake", "left_ptr", &[24, 48], 0xff11_2233);
        let theme = Theme::load(&env_for(&tmp.0, Some("fake")));
        assert!(!theme.is_empty());
        let one = theme.frame(CursorIcon::Default, 1.0).unwrap();
        assert_eq!((one.size, one.width, one.hot), (24, 24, (1, 2)));
        assert_eq!(&one.bgra[..4], &[0x33, 0x22, 0x11, 0xff], "B, G, R, A");
        assert_eq!(theme.frame(CursorIcon::Default, 2.0).unwrap().size, 48);
        assert_eq!(theme.frame(CursorIcon::Default, 1.5).unwrap().size, 48);
    }

    #[test]
    fn a_missing_shape_is_none_so_the_builtin_arrow_draws() {
        let tmp = Tmp::new();
        put(&tmp.0, "fake", "left_ptr", &[24], 0xffff_ffff);
        let theme = Theme::load(&env_for(&tmp.0, Some("fake")));
        assert!(theme.frame(CursorIcon::Pointer, 1.0).is_none());
        assert!(theme.frame(CursorIcon::Default, 1.0).is_some());
    }

    #[test]
    fn later_names_and_inherited_themes_fill_the_gaps() {
        let tmp = Tmp::new();
        // `pointer` only exists under its classic name, `text` only in the parent.
        put(&tmp.0, "child", "hand2", &[24], 0xff00_0001);
        put(&tmp.0, "parent", "xterm", &[24], 0xff00_0002);
        put(&tmp.0, "default", "left_ptr", &[24], 0xff00_0003);
        std::fs::write(tmp.0.join("child/index.theme"), "[Icon Theme]\nInherits=parent\n").unwrap();
        let theme = Theme::load(&env_for(&tmp.0, Some("child")));
        let px = |i| theme.frame(i, 1.0).map(|f| f.bgra[0]);
        assert_eq!(px(CursorIcon::Pointer), Some(1));
        assert_eq!(px(CursorIcon::Text), Some(2), "found through Inherits");
        assert_eq!(px(CursorIcon::Default), Some(3), "found in `default`");
    }

    #[test]
    fn a_theme_wins_over_what_it_inherits() {
        let tmp = Tmp::new();
        put(&tmp.0, "child", "left_ptr", &[24], 0xff00_0001);
        put(&tmp.0, "parent", "left_ptr", &[24], 0xff00_0002);
        std::fs::write(tmp.0.join("child/index.theme"), "Inherits=parent\n").unwrap();
        let theme = Theme::load(&env_for(&tmp.0, Some("child")));
        assert_eq!(theme.frame(CursorIcon::Default, 1.0).unwrap().bgra[0], 1);
    }

    #[test]
    fn inherit_cycles_terminate() {
        let tmp = Tmp::new();
        std::fs::create_dir_all(tmp.0.join("a")).unwrap();
        std::fs::create_dir_all(tmp.0.join("b")).unwrap();
        std::fs::write(tmp.0.join("a/index.theme"), "Inherits=b\n").unwrap();
        std::fs::write(tmp.0.join("b/index.theme"), "Inherits=a\n").unwrap();
        assert_eq!(
            inherit_chain(std::slice::from_ref(&tmp.0), "a"),
            ["a", "b", "default"]
        );
    }

    #[test]
    fn no_named_theme_is_the_builtin_pointer_even_with_a_default_theme_on_disk() {
        let tmp = Tmp::new();
        put(&tmp.0, "default", "left_ptr", &[24, 48], 0xff00_0001);
        let theme = Theme::load(&env_for(&tmp.0, None));
        assert!(theme.is_empty());
        assert!(theme.frame(CursorIcon::Default, 1.0).is_none());
    }

    #[test]
    fn nothing_on_disk_is_an_empty_theme_not_a_panic() {
        let tmp = Tmp::new();
        let theme = Theme::load(&env_for(&tmp.0, Some("nope")));
        assert!(theme.is_empty());
        assert!(theme.frame(CursorIcon::Default, 1.0).is_none());
        // Garbage in the file slot is skipped too.
        std::fs::create_dir_all(tmp.0.join("junk/cursors")).unwrap();
        std::fs::write(tmp.0.join("junk/cursors/left_ptr"), b"not xcursor").unwrap();
        assert!(Theme::load(&env_for(&tmp.0, Some("junk"))).is_empty());
    }

    #[test]
    fn theme_names_cannot_escape_the_icon_directory() {
        let tmp = Tmp::new();
        assert_eq!(
            inherit_chain(std::slice::from_ref(&tmp.0), "../evil"),
            ["default"]
        );
    }

    #[test]
    fn the_installed_theme_is_shared_and_the_first_install_wins() {
        let first = install(Theme::default());
        let again = install(Theme::default());
        assert!(Arc::ptr_eq(&first, &again), "a second install returns the first");
        assert!(Arc::ptr_eq(&first, &shared().expect("installed")));
    }
}
