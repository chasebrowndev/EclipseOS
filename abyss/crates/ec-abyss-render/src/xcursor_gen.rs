// SPDX-License-Identifier: AGPL-3.0-only
//! An accent-following xcursor theme ("Eclipse") generated from the built-in
//! Nib art (COMP-02 §2).
//!
//! [`write_theme`] is a pure function of `(accent, target dir)`: it renders every
//! standard cursor name at [`sizes`], encodes the Xcursor binary format
//! itself (no `xcursorgen`), and publishes the result atomically. Nothing in
//! the compositor calls it; the caller decides when to run it (and must do so
//! off the calloop thread). Nothing here reads the disk except to replace the
//! previous generation.
//!
//! Layout written into `dir`:
//!
//! ```text
//! dir/index.theme            [Icon Theme] Name=Eclipse
//! dir/cursors -> .cursors-<nonce>      (symlink, swapped atomically)
//! dir/.cursors-<nonce>/<name>          real files, plus relative symlink aliases
//! ```
//!
//! Readers (any xcursor loader) always see either the whole old or the whole
//! new set: a generation is written under a temp name, then `cursors` is
//! repointed with a rename, which is atomic on POSIX, and the old generation
//! is removed afterwards.

use std::{
    fs, io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use crate::{
    cursor::fill_for,
    cursor_anim::{Pose, SPIN_STEPS, SPIN_STEP_MS},
    nib::{render_posed, unit_px_for_nominal, Image, Shape},
};

/// Nominal xcursor sizes written, px: every integer from 16 to 72 and every
/// fourth from 76 to 128. A client asks for `XCURSOR_SIZE * scale` (the
/// compositor publishes `24 * scale` to X), which is almost never one of a
/// handful of round sizes, and libXcursor and `wl_cursor` take the nearest
/// frame without resampling; with a frame at every size that is `n` exactly up
/// to 72 (output scale 3) and within 3% above, so an X client draws the same
/// pixels the compositor's own pointer does.
pub fn sizes() -> Vec<u32> {
    (16..=72).chain((76..=128).step_by(4)).collect()
}

/// The theme name written to `index.theme`.
pub const THEME_NAME: &str = "Eclipse";

/// `(file name, shape, aliases)`. A name appears once as a real file; its
/// aliases are symlinks to it. Shapes the art has no glyph for (help, copy,
/// zoom ...) are aliases of the default arrow.
pub const FILES: &[(&str, Shape, &[&str])] = &[
    (
        "default",
        Shape::Default,
        &[
            "left_ptr",
            "arrow",
            "top_left_arrow",
            "context-menu",
            "help",
            "question_arrow",
            "whats_this",
            "alias",
            "copy",
            "dnd-link",
            "dnd-copy",
            "zoom-in",
            "zoom-out",
        ],
    ),
    ("pointer", Shape::Clickable, &["hand2", "hand1", "pointing_hand"]),
    ("text", Shape::Beam, &["xterm", "ibeam", "vertical-text"]),
    ("grab", Shape::Grab, &["openhand"]),
    ("grabbing", Shape::Grabbing, &["closedhand", "dnd-none"]),
    ("move", Shape::Move, &["fleur", "all-scroll"]),
    // One file for both: an animated cursor is the largest thing written.
    (
        "wait",
        Shape::Busy,
        &["watch", "progress", "left_ptr_watch", "half-busy"],
    ),
    (
        "not-allowed",
        Shape::NotAllowed,
        &["no-drop", "dnd-no-drop", "crossed_circle", "forbidden"],
    ),
    (
        "crosshair",
        Shape::Crosshair,
        &["cross", "tcross", "cell", "plus"],
    ),
    (
        "ew-resize",
        Shape::ResizeH,
        &[
            "sb_h_double_arrow",
            "h_double_arrow",
            "size_hor",
            "e-resize",
            "w-resize",
            "col-resize",
            "split_h",
            "right_side",
            "left_side",
        ],
    ),
    (
        "ns-resize",
        Shape::ResizeV,
        &[
            "sb_v_double_arrow",
            "v_double_arrow",
            "size_ver",
            "n-resize",
            "s-resize",
            "row-resize",
            "split_v",
            "top_side",
            "bottom_side",
        ],
    ),
    (
        "nwse-resize",
        Shape::ResizeNwse,
        &[
            "bd_double_arrow",
            "size_fdiag",
            "nw-resize",
            "se-resize",
            "top_left_corner",
            "bottom_right_corner",
        ],
    ),
    (
        "nesw-resize",
        Shape::ResizeNesw,
        &[
            "fd_double_arrow",
            "size_bdiag",
            "ne-resize",
            "sw-resize",
            "top_right_corner",
            "bottom_left_corner",
        ],
    ),
];

/// One image of a cursor file.
pub struct Frame {
    pub nominal: u32,
    /// Milliseconds this image shows before the next of its size; 0 if static.
    pub delay: u32,
    pub image: Image,
}

/// The images of one size: one, or a turn of the busy star (half a turn, which
/// looks like a whole one). The first is the resting pointer.
fn steps(shape: Shape) -> (u8, u32) {
    match shape {
        Shape::Busy => (SPIN_STEPS, SPIN_STEP_MS),
        _ => (1, 0),
    }
}

/// Every size of `shape` in `accent` (`0xRRGGBB`, before the legibility floor).
/// Nominal `n` is drawn at `unit_px_for_nominal(n)`: the pixels the compositor
/// draws at output scale `n / 24`.
pub fn frames(shape: Shape, accent: u32) -> Vec<Frame> {
    let fill = fill_rgb(accent);
    let (count, delay) = steps(shape);
    sizes()
        .into_iter()
        .flat_map(|n| {
            (0..count).map(move |spin| Frame {
                nominal: n,
                delay,
                image: render_posed(shape, unit_px_for_nominal(n), fill, Pose { spin, ..Pose::REST }),
            })
        })
        .collect()
}

fn fill_rgb(accent: u32) -> u32 {
    let [b, g, r, _] = fill_for(accent);
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

const XCUR_MAGIC: &[u8; 4] = b"Xcur";
const FILE_HEADER_LEN: u32 = 16;
const FILE_VERSION: u32 = 0x0001_0000;
const IMAGE_TYPE: u32 = 0xfffd_0002;
const IMAGE_HEADER_LEN: u32 = 36;
const IMAGE_VERSION: u32 = 1;

/// The Xcursor binary encoding of `frames` (all little-endian u32; pixels are
/// premultiplied ARGB, which is exactly our B,G,R,A byte order read as LE).
pub fn encode(frames: &[Frame]) -> Vec<u8> {
    let toc_len = 12 * frames.len() as u32;
    let mut out = Vec::new();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(XCUR_MAGIC);
    put(&mut out, FILE_HEADER_LEN);
    put(&mut out, FILE_VERSION);
    put(&mut out, frames.len() as u32);
    let mut pos = FILE_HEADER_LEN + toc_len;
    for f in frames {
        put(&mut out, IMAGE_TYPE);
        put(&mut out, f.nominal);
        put(&mut out, pos);
        pos += IMAGE_HEADER_LEN + f.image.width * f.image.height * 4;
    }
    for f in frames {
        let i = &f.image;
        put(&mut out, IMAGE_HEADER_LEN);
        put(&mut out, IMAGE_TYPE);
        put(&mut out, f.nominal);
        put(&mut out, IMAGE_VERSION);
        put(&mut out, i.width);
        put(&mut out, i.height);
        put(&mut out, i.hot.0);
        put(&mut out, i.hot.1);
        put(&mut out, f.delay);
        out.extend_from_slice(&i.bgra);
    }
    out
}

fn index_theme() -> String {
    format!("[Icon Theme]\nName={THEME_NAME}\nComment=Eclipse pointer, follows the accent\n")
}

/// Marker file inside each generation: the accent it was rendered for, as
/// `rrggbb`, and the art revision, as `rrggbb vN`. Written with the generation,
/// so it is swapped in atomically with the files it describes.
const MARKER: &str = ".accent";

/// Bump when the pixels or the set of sizes change for the same accent (the
/// rasteriser, the art, [`sizes`]), so `sync_theme` rewrites a generation an
/// older build left on disk instead of trusting its accent alone.
const ART_REVISION: u32 = 4;

fn marker_text(accent: u32) -> String {
    format!("{:06x} v{ART_REVISION}", accent & 0xff_ffff)
}

/// Render the whole theme for `accent` into `dir` (created if missing),
/// atomically. Blocking; call it from a worker, never from the compositor
/// loop. `dir` may hold a previous generation; anything else named `cursors`
/// (a real directory, a file) is refused before anything is written.
pub fn write_theme(dir: &Path, accent: u32) -> io::Result<()> {
    // Refuse first: a refusal must leave the directory untouched.
    let old = current_generation(dir)?;
    fs::create_dir_all(dir)?;
    let nonce = format!("{}-{}", std::process::id(), nonce());
    let gen_name = format!(".cursors-{nonce}");
    let gen_dir = dir.join(&gen_name);
    let result = write_generation(&gen_dir, accent).and_then(|()| publish(dir, &gen_name, &nonce, old));
    if result.is_err() {
        let _ = fs::remove_dir_all(&gen_dir);
    }
    result
}

/// [`write_theme`] unless `dir` already carries a generation rendered for the
/// same `accent` (read back from the marker). `Ok(true)` when it wrote.
pub fn sync_theme(dir: &Path, accent: u32) -> io::Result<bool> {
    let want = marker_text(accent);
    let have = fs::read_to_string(dir.join("cursors").join(MARKER)).unwrap_or_default();
    if have.trim() == want && dir.join("index.theme").is_file() {
        return Ok(false);
    }
    write_theme(dir, accent)?;
    Ok(true)
}

/// A previous generation's directory name: `.cursors-` then only ASCII
/// alphanumerics and `-`. Anything with a separator or `..` is never removed.
fn is_plain_generation(name: &str) -> bool {
    name.strip_prefix(".cursors-")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// What `dir/cursors` currently points at: `Ok(None)` when absent, the link
/// target when it is a symlink, an error when it is anything else.
fn current_generation(dir: &Path) -> io::Result<Option<PathBuf>> {
    let link = dir.join("cursors");
    match fs::symlink_metadata(&link) {
        Ok(m) if m.file_type().is_symlink() => Ok(fs::read_link(&link).ok()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "cursors exists and is not a symlink written by this generator",
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn nonce() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn write_generation(gen_dir: &Path, accent: u32) -> io::Result<()> {
    fs::create_dir(gen_dir)?;
    fs::write(gen_dir.join(MARKER), format!("{}\n", marker_text(accent)))?;
    for (name, shape, aliases) in FILES {
        fs::write(gen_dir.join(name), encode(&frames(*shape, accent)))?;
        for alias in *aliases {
            symlink(name, gen_dir.join(alias))?;
        }
    }
    Ok(())
}

fn publish(dir: &Path, gen_name: &str, nonce: &str, old: Option<PathBuf>) -> io::Result<()> {
    let link = dir.join("cursors");
    let link_tmp: PathBuf = dir.join(format!(".cursors-link-{nonce}"));
    symlink(gen_name, &link_tmp)?;
    let index_tmp = dir.join(format!(".index.theme-{nonce}"));
    let staged = fs::write(&index_tmp, index_theme())
        .and_then(|()| fs::rename(&index_tmp, dir.join("index.theme")))
        .and_then(|()| fs::rename(&link_tmp, &link));
    if let Err(e) = staged {
        let _ = fs::remove_file(&index_tmp);
        let _ = fs::remove_file(&link_tmp);
        return Err(e);
    }
    // Only ever remove a previous generation of ours, by its plain name.
    if let Some(old) = old {
        if let Some(name) = old.to_str().filter(|n| is_plain_generation(n) && *n != gen_name) {
            let _ = fs::remove_dir_all(dir.join(name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor_theme::{xcursor_names, Env, Theme};
    use crate::nib::render;
    use smithay::input::pointer::CursorIcon;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ec-xcgen-{tag}-{}-{}", std::process::id(), nonce()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn u32_at(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    #[test]
    fn encoding_has_a_valid_header_toc_and_chunks() {
        let f = frames(Shape::Default, 0xf2c33c);
        assert_eq!(f.len(), sizes().len());
        let b = encode(&f);
        assert_eq!(&b[..4], b"Xcur");
        assert_eq!(u32_at(&b, 4), 16);
        assert_eq!(u32_at(&b, 12) as usize, sizes().len());
        for (i, fr) in f.iter().enumerate() {
            let toc = 16 + 12 * i;
            assert_eq!(u32_at(&b, toc), 0xfffd_0002);
            assert_eq!(u32_at(&b, toc + 4), fr.nominal);
            let pos = u32_at(&b, toc + 8) as usize;
            assert_eq!(u32_at(&b, pos), 36);
            assert_eq!(u32_at(&b, pos + 8), fr.nominal);
            assert_eq!(u32_at(&b, pos + 16), fr.image.width);
            assert_eq!(u32_at(&b, pos + 24), fr.image.hot.0);
            let end = pos + 36 + (fr.image.width * fr.image.height * 4) as usize;
            assert!(end <= b.len());
        }
        assert_eq!(b.len() as u32, {
            let last = f.last().unwrap();
            u32_at(&b, 16 + 12 * (f.len() - 1) + 8) + 36 + last.image.width * last.image.height * 4
        });
    }

    #[test]
    fn a_client_asking_for_24_times_the_scale_gets_the_compositors_own_pixels() {
        use crate::cursor_theme::{nearest, Frame as ThemeFrame};
        use crate::nib::{nominal_for_scale, unit_px_for_nominal, NOMINAL_1X};
        let mut scales: Vec<f32> = (8..=24).map(|i| i as f32 / 8.0).collect();
        scales.extend([1.898_438, 1.25, 1.75, 2.25, 1.333_333]);
        for shape in Shape::ALL {
            let set: Vec<ThemeFrame> = frames(shape, 0xf2c33c)
                .into_iter()
                .map(|f| ThemeFrame {
                    size: f.nominal,
                    width: f.image.width as i32,
                    height: f.image.height as i32,
                    hot: (f.image.hot.0 as i32, f.image.hot.1 as i32),
                    bgra: f.image.bgra,
                })
                .collect();
            for &scale in &scales {
                // What the compositor publishes to X clients and what a
                // `wl_cursor` client asks for.
                let want = nominal_for_scale(NOMINAL_1X, scale);
                let got = nearest(&set, want).unwrap();
                assert_eq!(got.size, want, "{shape:?} at {scale}: a frame at the exact size");
                // The compositor's own pointer at this scale is that nominal
                // size drawn the same way: identical pixels and hotspot.
                let native = render(shape, unit_px_for_nominal(want), 0xf2c33c);
                assert_eq!(
                    (got.width, got.height, got.hot),
                    (
                        native.width as i32,
                        native.height as i32,
                        (native.hot.0 as i32, native.hot.1 as i32)
                    ),
                    "{shape:?} at {scale}"
                );
                assert_eq!(got.bgra, native.bgra, "{shape:?} at {scale}: pixels");
            }
        }
    }

    #[test]
    fn the_nominal_sizes_are_dense_where_clients_ask() {
        let s = sizes();
        assert!(s.windows(2).all(|w| w[0] < w[1]), "sorted, unique");
        // Every integer a client asks for between scale 0.67 and 3.0.
        for want in 16..=72 {
            assert!(s.contains(&want), "{want}");
        }
        assert!(s.contains(&24) && s.contains(&48) && s.contains(&96));
        // Beyond that, never more than 2 px of nominal size away.
        for want in 73..=130 {
            let d = s.iter().map(|n| n.abs_diff(want)).min().unwrap();
            assert!(d <= 2, "{want}");
        }
    }

    #[test]
    fn writes_a_loadable_theme_atomically_and_replaces_it() {
        let dir = tmp("write");
        write_theme(&dir, 0xf2c33c).unwrap();
        let index = fs::read_to_string(dir.join("index.theme")).unwrap();
        assert!(index.contains("Name=Eclipse"));
        for (name, _, aliases) in FILES {
            assert!(dir.join("cursors").join(name).is_file(), "{name}");
            for a in *aliases {
                assert!(dir.join("cursors").join(a).is_file(), "alias {a}");
            }
        }
        let first = fs::read(dir.join("cursors/default")).unwrap();
        // The existing loader decodes our files (under another name: it never reads "Eclipse" back).
        // `Theme::load` looks for `<path>/<theme>/cursors`; give it that layout.
        let root = tmp("root");
        fs::create_dir_all(&root).unwrap();
        symlink(&dir, root.join("EclipseGen")).unwrap();
        let env = Env {
            theme: Some("EclipseGen".into()),
            size: Some("32".into()),
            path: Some(root.to_string_lossy().into_owned()),
            ..Env::default()
        };
        let theme = Theme::load(&env);
        let frame = theme.frame(CursorIcon::Default, 1.0).expect("default decodes");
        assert_eq!(frame.size, 32);
        for icon in [
            CursorIcon::Pointer,
            CursorIcon::Text,
            CursorIcon::EwResize,
            CursorIcon::NwResize,
        ] {
            assert!(theme.frame(icon, 1.0).is_some(), "{icon:?}");
        }

        // Regenerating in another accent swaps the set; no stray generations.
        write_theme(&dir, 0x4da3ff).unwrap();
        assert_ne!(first, fs::read(dir.join("cursors/default")).unwrap());
        let gens = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".cursors-"))
            .count();
        assert_eq!(gens, 1, "the old generation is removed");
        assert!(fs::read_dir(&dir).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("tmp")));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_to_clobber_a_real_cursors_directory() {
        let dir = tmp("clobber");
        fs::create_dir_all(dir.join("cursors")).unwrap();
        fs::write(dir.join("cursors/keep"), b"x").unwrap();
        assert!(write_theme(&dir, 0xf2c33c).is_err());
        assert!(dir.join("cursors/keep").is_file());
        assert_eq!(
            fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with(".cursors-"))
                .count(),
            0,
            "the failed generation is cleaned up"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refusal_leaves_the_directory_untouched() {
        let dir = tmp("untouched");
        fs::create_dir_all(dir.join("cursors")).unwrap();
        let list = |d: &Path| {
            let mut v: Vec<_> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name()).collect();
            v.sort();
            v
        };
        let before = list(&dir);
        assert!(write_theme(&dir, 0xf2c33c).is_err());
        assert_eq!(before, list(&dir), "no index.theme, no generation, no temp");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_plain_generation_names_are_ever_removed() {
        for ok in [".cursors-1-2", ".cursors-abc-123"] {
            assert!(is_plain_generation(ok), "{ok}");
        }
        for bad in [
            "",
            ".cursors-",
            "cursors-1",
            ".cursors-../x",
            "../.cursors-1",
            ".cursors-1/..",
            ".cursors-a/b",
            "/tmp",
            ".cursors-..",
        ] {
            assert!(!is_plain_generation(bad), "{bad}");
        }
        // A hostile link is replaced, but its target is not deleted.
        let dir = tmp("hostile");
        fs::create_dir_all(&dir).unwrap();
        let victim = tmp("victim");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("keep"), b"x").unwrap();
        symlink(&victim, dir.join("cursors")).unwrap();
        write_theme(&dir, 0xf2c33c).unwrap();
        assert!(victim.join("keep").is_file());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&victim);
    }

    #[test]
    fn sync_skips_when_the_accent_is_unchanged_and_rewrites_when_it_differs() {
        let dir = tmp("sync");
        assert!(sync_theme(&dir, 0xf2c33c).unwrap(), "first run writes");
        let target = fs::read_link(dir.join("cursors")).unwrap();
        assert!(!sync_theme(&dir, 0xf2c33c).unwrap(), "same accent is skipped");
        assert_eq!(fs::read_link(dir.join("cursors")).unwrap(), target);
        assert!(sync_theme(&dir, 0x4da3ff).unwrap(), "a new accent rewrites");
        assert_ne!(fs::read_link(dir.join("cursors")).unwrap(), target);
        assert_eq!(
            fs::read_to_string(dir.join("cursors/.accent")).unwrap().trim(),
            "4da3ff v4"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_generation_from_an_older_art_revision_is_rewritten_for_the_same_accent() {
        let dir = tmp("revision");
        assert!(sync_theme(&dir, 0xf2c33c).unwrap());
        // What a build before the revision marker left behind: accent only.
        fs::write(dir.join("cursors/.accent"), "f2c33c\n").unwrap();
        assert!(sync_theme(&dir, 0xf2c33c).unwrap(), "stale revision is rewritten");
        assert!(!sync_theme(&dir, 0xf2c33c).unwrap(), "and then current");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_theme_directory_is_a_plain_fallback_to_the_builtins() {
        // First login before the worker has written anything: XCURSOR_THEME
        // names a theme that is not on disk, the loader yields an empty
        // theme, and `Fallback` then draws the built-in shapes.
        let root = tmp("absent");
        fs::create_dir_all(&root).unwrap();
        let env = Env {
            theme: Some("Absent".into()),
            path: Some(root.to_string_lossy().into_owned()),
            ..Env::default()
        };
        assert!(Theme::load(&env).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_name_the_compositor_asks_for_is_provided() {
        let have = |n: &str| FILES.iter().any(|(f, _, a)| *f == n || a.contains(&n));
        for icon in [
            CursorIcon::Default,
            CursorIcon::Pointer,
            CursorIcon::Text,
            CursorIcon::Grab,
            CursorIcon::Grabbing,
            CursorIcon::Move,
            CursorIcon::Wait,
            CursorIcon::Progress,
            CursorIcon::NotAllowed,
            CursorIcon::Crosshair,
            CursorIcon::EResize,
            CursorIcon::NResize,
            CursorIcon::NeResize,
            CursorIcon::NwResize,
            CursorIcon::SResize,
            CursorIcon::SeResize,
            CursorIcon::SwResize,
            CursorIcon::WResize,
            CursorIcon::EwResize,
            CursorIcon::NsResize,
            CursorIcon::NeswResize,
            CursorIcon::NwseResize,
            CursorIcon::ColResize,
            CursorIcon::RowResize,
            CursorIcon::Help,
            CursorIcon::Alias,
            CursorIcon::Copy,
        ] {
            assert!(xcursor_names(icon).iter().any(|n| have(n)), "{icon:?}");
        }
        for n in [
            "left_ptr",
            "pointer",
            "hand2",
            "text",
            "xterm",
            "grab",
            "grabbing",
            "fleur",
            "wait",
            "watch",
            "progress",
            "not-allowed",
            "crosshair",
            "sb_h_double_arrow",
            "sb_v_double_arrow",
        ] {
            assert!(have(n), "{n}");
        }
    }

    #[test]
    fn busy_is_animated_with_delays_and_everything_else_is_static() {
        for shape in Shape::ALL {
            let f = frames(shape, 0xf2c33c);
            let per_size = f.iter().filter(|f| f.nominal == 24).count();
            if shape == Shape::Busy {
                assert_eq!(per_size, usize::from(SPIN_STEPS));
                assert!(f.iter().all(|f| f.delay == SPIN_STEP_MS));
                let turn = u32::from(SPIN_STEPS) * 2 * SPIN_STEP_MS;
                assert!((1000..=1200).contains(&turn), "{turn} ms a turn");
                let b = encode(&f);
                assert!(b.len() < 8 << 20, "{} bytes", b.len());
                let pos = u32_at(&b, 16 + 8) as usize;
                assert_eq!(u32_at(&b, pos + 32), SPIN_STEP_MS);
            } else {
                assert_eq!(per_size, 1, "{shape:?}");
                assert!(f.iter().all(|f| f.delay == 0), "{shape:?}");
            }
        }
    }
}
