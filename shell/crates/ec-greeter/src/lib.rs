// SPDX-License-Identifier: AGPL-3.0-only
//! The login screen's customisation (ADR 0089). **TCB.**
//!
//! Settings are parsed strictly and read by the glass greeter, all of it pure. [`apply`] is the root helper's half and writes only what it
//! serialised or encoded itself.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use ec_layout::{Kind, Layout, Tile};
use ec_theme::{Rgba, Seeds};

/// The sessions the greeter may start, from root-owned desktop files only (ADR 0126).
pub mod sessions;
pub mod tty;

/// The machine's choices. Root-owned; `greeter` only reads it (D-01 §4.1).
pub const STATE_DIR: &str = "/var/lib/eclipse/greeter";
pub const SETTINGS_FILE: &str = "settings.toml";
pub const WALLPAPER_FILE: &str = "wallpaper.png";
/// The image the package ships. The compositor draws `WALLPAPER_FILE` behind the
/// glass greeter (ADR 0126), so when nothing custom is chosen it holds a copy of this.
pub const SHIPPED_WALLPAPER: &str = "/usr/share/backgrounds/eclipseos/greeter.png";
/// A shipped image larger than this is not copied.
const MAX_SHIPPED: u64 = 32 << 20;

pub const MAX_GREETING: usize = 80;
pub const MAX_SETTINGS: usize = 4096;
pub const MAX_WIDTH: u32 = 3840;
pub const MAX_HEIGHT: u32 = 2160;

/// What a preset asks of the clock tile: the hour format and whether a date
/// line shows. A missing preset is the shipped default, 12-hour with the date.
/// The greeter, the lock screen and Settings' preview all ask here.
pub fn clock_format(clock: Option<Clock>) -> ec_glance::clock::Format {
    let (twelve, date) = match clock.unwrap_or(Clock::Date12) {
        Clock::Time24 => (false, false),
        Clock::Time12 => (true, false),
        Clock::Date24 => (false, true),
        Clock::Date12 => (true, true),
    };
    ec_glance::clock::Format { twelve, date }
}

/// A preset, never a free format: a bad strftime string could break the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Time24,
    Time12,
    Date24,
    Date12,
}

impl Clock {
    pub const ALL: [Clock; 4] = [Clock::Time24, Clock::Time12, Clock::Date24, Clock::Date12];

    fn name(self) -> &'static str {
        match self {
            Clock::Time24 => "24h",
            Clock::Time12 => "12h",
            Clock::Date24 => "24h-date",
            Clock::Date12 => "12h-date",
        }
    }

    fn from_name(name: &str) -> Option<Clock> {
        Clock::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// Opaque `0xrrggbb` theme colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub base: u32,
    pub ink: u32,
    pub accent: u32,
    pub accent_text: u32,
}

impl Theme {
    fn seeds(self) -> Seeds {
        Seeds {
            base: Rgba::rgb(self.base),
            ink: Rgba::rgb(self.ink),
            accent: Rgba::rgb(self.accent),
            accent_text: Some(Rgba::rgb(self.accent_text)),
            frost_tint: Rgba::rgb(self.base),
            rim: 0.0,
        }
    }
}

/// Everything unset is the shipped look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Show `wallpaper.png` rather than the shipped image.
    pub wallpaper: bool,
    pub theme: Option<Theme>,
    pub greeting: Option<String>,
    pub clock: Option<Clock>,
    /// Where each tile sits. `None` is the built-in default layout. The file
    /// checks the shape only: whether Users may be absent turns on the account
    /// count, which the greeter checks with `ec_layout::validate_for`.
    pub layout: Option<Layout>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The settings file or the helper's input is not what we write.
    Invalid(&'static str),
    /// The shipped file lacks a line rendering needs.
    Shipped(&'static str),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(what) => write!(f, "invalid: {what}"),
            Error::Shipped(what) => write!(f, "shipped file has no {what}"),
            Error::Io(what) => write!(f, "{what}"),
        }
    }
}

fn io(what: &str, e: impl fmt::Display) -> Error {
    Error::Io(format!("{what}: {e}"))
}

fn hex(c: u32) -> String {
    format!("#{c:06x}")
}

fn parse_hex(s: &str) -> Option<u32> {
    let digits = s.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Printable, one line, and short enough for the card.
fn greeting_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_GREETING && !s.chars().any(char::is_control)
}

/// A TOML basic string. `greeting_ok` has ruled out control characters, so `\`
/// and `"` are all that needs escaping.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquote(s: &str) -> Option<String> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => match chars.next()? {
                c @ ('\\' | '"') => out.push(c),
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

impl Settings {
    /// Strict: an unknown or repeated key, or a bad value, fails the whole file.
    pub fn parse(text: &str) -> Result<Settings, Error> {
        if text.len() > MAX_SETTINGS {
            return Err(Error::Invalid("too long"));
        }
        let mut s = Settings::default();
        let (mut wallpaper, mut greeting, mut clock) = (false, false, false);
        let mut tiles: Vec<Tile> = Vec::new();
        let (mut base, mut ink, mut accent, mut accent_text) = (None, None, None, None);
        let colour = |slot: &mut Option<u32>, v: &str| -> Result<(), Error> {
            let c = unquote(v).and_then(|c| parse_hex(&c));
            if slot.is_some() || c.is_none() {
                return Err(Error::Invalid("colour"));
            }
            *slot = c;
            Ok(())
        };
        for line in text.lines() {
            let (key, value) = line.split_once(" = ").ok_or(Error::Invalid("line"))?;
            match key {
                "wallpaper" if !wallpaper => {
                    wallpaper = true;
                    s.wallpaper = match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(Error::Invalid("wallpaper")),
                    };
                }
                "greeting" if !greeting => {
                    greeting = true;
                    let g = unquote(value).filter(|g| greeting_ok(g));
                    s.greeting = Some(g.ok_or(Error::Invalid("greeting"))?);
                }
                "clock" if !clock => {
                    clock = true;
                    let c = unquote(value).and_then(|c| Clock::from_name(&c));
                    s.clock = Some(c.ok_or(Error::Invalid("clock"))?);
                }
                "base" => colour(&mut base, value)?,
                "ink" => colour(&mut ink, value)?,
                "accent" => colour(&mut accent, value)?,
                "accent_text" => colour(&mut accent_text, value)?,
                _ => match key.strip_prefix("tile.").and_then(Kind::from_name) {
                    Some(kind) if !kind.needs_session() && !tiles.iter().any(|t| t.kind == kind) => {
                        // `"x y w h"`, or with a look name after it. An unknown look fails the file.
                        let tile = unquote(value).and_then(|v| Tile::from_value(kind, &v).ok());
                        tiles.push(tile.ok_or(Error::Invalid("tile"))?);
                    }
                    _ => return Err(Error::Invalid("key")),
                },
            }
        }
        if !tiles.is_empty() {
            // The shape only: whether Users may be absent turns on the account
            // count, which the greeter reads from its own list (ec_layout::validate_for).
            let layout = Layout { tiles };
            ec_layout::validate_shape(&layout).map_err(|_| Error::Invalid("layout"))?;
            s.layout = Some(layout);
        }
        s.theme = match (base, ink, accent, accent_text) {
            (None, None, None, None) => None,
            (Some(base), Some(ink), Some(accent), Some(accent_text)) => {
                let theme = Theme {
                    base,
                    ink,
                    accent,
                    accent_text,
                };
                ec_theme::validate(&theme.seeds()).map_err(|_| Error::Invalid("theme contrast"))?;
                Some(theme)
            }
            _ => return Err(Error::Invalid("partial theme")),
        };
        Ok(s)
    }

    /// The canonical form, and the only text root ever writes.
    pub fn to_text(&self) -> String {
        let mut out = format!("wallpaper = {}\n", self.wallpaper);
        if let Some(t) = self.theme {
            out += &format!(
                "base = \"{}\"\nink = \"{}\"\naccent = \"{}\"\naccent_text = \"{}\"\n",
                hex(t.base),
                hex(t.ink),
                hex(t.accent),
                hex(t.accent_text)
            );
        }
        if let Some(g) = &self.greeting {
            out += &format!("greeting = {}\n", quote(g));
        }
        if let Some(c) = self.clock {
            out += &format!("clock = \"{}\"\n", c.name());
        }
        if let Some(l) = &self.layout {
            out += &l.to_lines();
        }
        out
    }
}

/// What the helper reads from stdin: three little-endian `u32`s (settings
/// length, width, height), the settings, then `width * height * 4` bytes of RGBA.
/// A zero width and height means no new image.
#[derive(Debug, PartialEq, Eq)]
pub struct Input {
    pub settings: Settings,
    /// Width, height and pixels.
    pub image: Option<(u32, u32, Vec<u8>)>,
}

const HEADER: usize = 12;

/// The bytes [`Input::parse`] reads, for the process asking.
pub fn frame(settings: &Settings, image: Option<(u32, u32, &[u8])>) -> Vec<u8> {
    let text = settings.to_text();
    let (w, h, rgba) = image.unwrap_or((0, 0, &[]));
    let mut out = Vec::with_capacity(HEADER + text.len() + rgba.len());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(rgba);
    out
}

/// Longest input that can be valid, so the helper can cap its read.
pub const MAX_INPUT: u64 = (HEADER + MAX_SETTINGS) as u64 + (MAX_WIDTH as u64 * MAX_HEIGHT as u64 * 4);

fn le(bytes: &[u8], at: usize) -> Result<u32, Error> {
    let b = bytes.get(at..at + 4).ok_or(Error::Invalid("header"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl Input {
    pub fn parse(mut bytes: Vec<u8>) -> Result<Input, Error> {
        let len = le(&bytes, 0)? as usize;
        let (w, h) = (le(&bytes, 4)?, le(&bytes, 8)?);
        if len > MAX_SETTINGS {
            return Err(Error::Invalid("settings too long"));
        }
        let none = w == 0 && h == 0;
        if !none && (w == 0 || h == 0 || w > MAX_WIDTH || h > MAX_HEIGHT) {
            return Err(Error::Invalid("image size"));
        }
        let pixels = w as usize * h as usize * 4;
        if bytes.len() != HEADER + len + pixels {
            return Err(Error::Invalid("length"));
        }
        let text = std::str::from_utf8(&bytes[HEADER..HEADER + len]).map_err(|_| Error::Invalid("utf-8"))?;
        let settings = Settings::parse(text)?;
        if !settings.wallpaper && !none {
            return Err(Error::Invalid("image without wallpaper"));
        }
        let image = (!none).then(|| (w, h, bytes.split_off(HEADER + len)));
        Ok(Input { settings, image })
    }
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| io("png", e))?;
    writer.write_image_data(rgba).map_err(|e| io("png", e))?;
    writer.finish().map_err(|e| io("png", e))?;
    Ok(out)
}

/// Whether `bytes` is a complete PNG this crate could have written.
pub fn png_ok(bytes: &[u8]) -> bool {
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(bytes)).read_info() else {
        return false;
    };
    let info = reader.info();
    if info.width > MAX_WIDTH || info.height > MAX_HEIGHT {
        return false;
    }
    let Some(size) = reader.output_buffer_size() else {
        return false;
    };
    let mut buf = vec![0; size];
    reader.next_frame(&mut buf).is_ok()
}

/// `dir` must be a real directory owned by `owner`; made if missing.
fn state_dir(dir: &Path, owner: u32) -> Result<(), Error> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(dir)
        .map_err(|e| io("state dir", e))?;
    let meta = fs::symlink_metadata(dir).map_err(|e| io("state dir", e))?;
    if !meta.is_dir() || meta.uid() != owner {
        return Err(Error::Invalid("state dir owner"));
    }
    Ok(())
}

/// Write, sync and rename, never following a link.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let tmp: PathBuf = dir.join(format!(".{name}.{}", std::process::id()));
    // Left by a crash, under a pid that has come round again.
    remove(&tmp)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| io("create", e))?;
    let done = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644)))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, dir.join(name)));
    if let Err(e) = done {
        let _ = fs::remove_file(&tmp);
        return Err(io("write", e));
    }
    Ok(())
}

fn remove(path: &Path) -> Result<(), Error> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io("remove", e)),
    }
}

/// Store `input`. A new image goes before the settings and an old one is removed
/// after them, so settings never name one that is missing. The runner checks it
/// decodes anyway.
pub fn apply(dir: &Path, owner: u32, shipped: &Path, input: &Input) -> Result<(), Error> {
    state_dir(dir, owner)?;
    match &input.image {
        Some((w, h, rgba)) => write_atomic(dir, WALLPAPER_FILE, &encode_png(*w, *h, rgba)?)?,
        None if input.settings.wallpaper => {
            let meta = fs::symlink_metadata(dir.join(WALLPAPER_FILE));
            if !meta.is_ok_and(|m| m.is_file()) {
                return Err(Error::Invalid("no wallpaper stored"));
            }
        }
        None => {}
    }
    write_atomic(dir, SETTINGS_FILE, input.settings.to_text().as_bytes())?;
    if input.settings.wallpaper {
        return Ok(());
    }
    restore_shipped(dir, shipped)
}

/// Put the package's own image where the compositor looks for the wallpaper. Root
/// reads a root-owned file here, never anything a user supplied. With no usable
/// shipped image the file is removed and the compositor shows its plain colour.
fn restore_shipped(dir: &Path, shipped: &Path) -> Result<(), Error> {
    let bytes = fs::symlink_metadata(shipped)
        .ok()
        .filter(|m| m.is_file() && m.len() <= MAX_SHIPPED)
        .and_then(|_| fs::read(shipped).ok());
    match bytes {
        Some(b) => write_atomic(dir, WALLPAPER_FILE, &b),
        None => remove(&dir.join(WALLPAPER_FILE)),
    }
}

/// Back to the shipped look.
pub fn reset(dir: &Path, owner: u32, shipped: &Path) -> Result<(), Error> {
    state_dir(dir, owner)?;
    remove(&dir.join(SETTINGS_FILE))?;
    restore_shipped(dir, shipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: Theme = Theme {
        base: 0x0b0906,
        ink: 0xffffff,
        accent: 0x4ca3ff,
        accent_text: 0x7fbcff,
    };

    fn full() -> Settings {
        Settings {
            wallpaper: true,
            theme: Some(THEME),
            greeting: Some("Hello \"you\" \\ <b>there</b>".into()),
            clock: Some(Clock::Date12),
            layout: Some(Layout::default()),
        }
    }

    fn shipped_file(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ec-greeter-ship-{name}-{}", std::process::id()));
        fs::write(&p, b"shipped").unwrap();
        p
    }

    fn tempdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ec-greeter-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn uid() -> u32 {
        // SAFETY: `getuid` is always safe; it cannot fail and touches no memory.
        unsafe { libc::getuid() }
    }

    fn framed(settings: &str, w: u32, h: u32, pixels: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(settings.len() as u32).to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(settings.as_bytes());
        out.resize(out.len() + pixels, 7);
        out
    }

    #[test]
    fn settings_round_trip() {
        assert_eq!(Settings::parse(&full().to_text()), Ok(full()));
        assert_eq!(
            Settings::parse(&Settings::default().to_text()),
            Ok(Settings::default())
        );
    }

    #[test]
    fn anything_unexpected_fails_the_whole_file() {
        for bad in [
            "nonsense",
            "unknown = \"x\"",
            "wallpaper = maybe",
            "wallpaper = true\nwallpaper = false",
            "clock = \"%H:%M\"",
            "clock = \"24h\"\nclock = \"12h\"",
            "greeting = \"\"",
            "greeting = \"a\tb\"",
            "greeting = \"a\"b\"",
            "greeting = \"a\\nb\"",
            "tile.clock = \"1 2 3\"",
            "tile.clock = \"1 2 3 4 5\"",
            "tile.clock = \"-1 0 4 2\"",
            "tile.clock = \"0 0 4 2\"",
            "tile.bogus = \"0 0 4 2\"",
            "tile.now_playing = \"0 0 6 2\"",
            "tile.users = \"0 0 4 3\"\ntile.password = \"2 2 6 2\"",
            "tile.users = \"0 0 4 3\"\ntile.users = \"0 4 4 3\"",
            "tile.users = \"8 5 8 4 bogus\"",
            "tile.clock = \"8 1 8 3 dropdown\"",
            "tile.users = \"8 5 8 4 dropdown extra\"",
            "base = \"#0b0906\"",
            "base = \"red\"\nink = \"#ffffff\"\naccent = \"#ffffff\"\naccent_text = \"#ffffff\"",
        ] {
            assert!(Settings::parse(bad).is_err(), "{bad}");
        }
        let long = format!("greeting = \"{}\"", "a".repeat(MAX_GREETING + 1));
        assert_eq!(Settings::parse(&long), Err(Error::Invalid("greeting")));
        assert!(Settings::parse(&"a".repeat(MAX_SETTINGS + 1)).is_err());
    }

    #[test]
    fn a_look_and_a_missing_account_picker_round_trip() {
        // One account: the picker may be absent. The file keeps the shape only.
        let mut l = Layout::default();
        assert!(l.remove_for(ec_layout::Kind::Users, 1));
        let s = Settings {
            layout: Some(l),
            ..Settings::default()
        };
        assert_eq!(Settings::parse(&s.to_text()), Ok(s));
        let text = "tile.users = \"8 5 8 2 dropdown\"\ntile.password = \"8 9 8 2\"\n";
        let l = Settings::parse(text).unwrap().layout.unwrap();
        assert_eq!(
            l.variant(ec_layout::Kind::Users),
            Some(ec_layout::Variant::Users(ec_layout::UsersVariant::Dropdown))
        );
        assert!(ec_layout::validate_for(&l, 1).is_ok());
        assert!(ec_layout::validate_for(&l, 2).is_ok());
        // Without a picker and two accounts the file parses, and the greeter refuses the layout.
        let text = "tile.password = \"8 9 8 2\"\ntile.clock = \"8 1 8 3\"\n";
        let l = Settings::parse(text).unwrap().layout.unwrap();
        assert!(ec_layout::validate_for(&l, 2).is_err());
    }

    #[test]
    fn a_theme_that_fails_contrast_is_refused() {
        let same = "base = \"#808080\"\nink = \"#808080\"\naccent = \"#808080\"\naccent_text = \"#808080\"";
        assert_eq!(Settings::parse(same), Err(Error::Invalid("theme contrast")));
    }

    #[test]
    fn a_frame_parses_back_to_what_went_in() {
        let settings = full();
        let input = Input::parse(frame(&settings, Some((2, 1, &[7; 8])))).unwrap();
        assert_eq!(
            input,
            Input {
                settings,
                image: Some((2, 1, vec![7; 8]))
            }
        );
        let input = Input::parse(frame(&full(), None)).unwrap();
        assert_eq!(input.image, None);
    }

    #[test]
    fn the_helpers_input_is_exact() {
        let text = Settings {
            wallpaper: true,
            ..Default::default()
        }
        .to_text();
        let good = framed(&text, 2, 1, 8);
        let input = Input::parse(good.clone()).unwrap();
        assert_eq!(input.image, Some((2, 1, vec![7; 8])));
        let mut extra = good.clone();
        extra.push(0);
        assert!(Input::parse(extra).is_err());
        assert!(Input::parse(good[..good.len() - 1].to_vec()).is_err());
        assert!(Input::parse(framed(&text, 3841, 1, 3841 * 4)).is_err());
        assert!(Input::parse(framed(&text, 1, 2161, 2161 * 4)).is_err());
        assert!(Input::parse(framed(&text, 0, 1, 0)).is_err());
        assert!(Input::parse(framed(&text, u32::MAX, u32::MAX, 0)).is_err());
        assert!(Input::parse(framed("wallpaper = false\n", 1, 1, 4)).is_err());
        assert!(Input::parse(vec![1, 2, 3]).is_err());
    }

    #[test]
    fn apply_refuses_a_wallpaper_it_does_not_have_and_a_foreign_dir() {
        let dir = tempdir("refuse");
        let ship = shipped_file("refuse");
        let input = Input {
            settings: full(),
            image: None,
        };
        assert!(apply(&dir, uid(), &ship, &input).is_err());
        assert!(!dir.join(SETTINGS_FILE).exists());
        assert!(apply(&dir, uid() + 1, &ship, &input).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
