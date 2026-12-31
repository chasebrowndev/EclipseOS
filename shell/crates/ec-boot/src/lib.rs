// SPDX-License-Identifier: AGPL-3.0-only
//! What the machine shows between power-on and the greeter.
//!
//! Three switches, all off or warm by default: `menu` (Limine's menu), `messages`
//! (kernel and systemd text) and `palette` (the accent/orange/red console colours
//! used whenever text *is* shown); `accent` is the desktop accent they are drawn
//! in, carried here because neither Limine nor the root helper can read it. The choice lives in `/etc/eclipse/boot.conf`,
//! world-readable, because the ESP is not; `ec-boot-apply` is the only writer and
//! rewrites `limine.conf` to match. Nothing else in `limine.conf` is touched.

use ec_style_tokens::accent;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The choice, as the helper's stdin and `boot.conf` spell it.
pub const CONF: &str = "etc/eclipse/boot.conf";
/// Where `ec-boot-apply` is installed; the polkit action's exec path.
pub const HELPER: &str = "/usr/lib/eclipse/ec-boot-apply";
/// The helper reads at most this much stdin.
pub const MAX_INPUT: u64 = 256;

const SEAL: &str = "usr/bin/eclipseos-sb-seal";

/// Where archinstall and the installers put `limine.conf`, relative to the root.
pub const LIMINE_CONFS: [&str; 4] = [
    "boot/limine.conf",
    "boot/limine/limine.conf",
    "boot/EFI/limine/limine.conf",
    "boot/EFI/BOOT/limine.conf",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootConfig {
    /// Show Limine's menu for a few seconds. Off: hidden, any key reveals it.
    pub menu: bool,
    /// Show kernel and systemd messages. Off: `quiet`, and only failures surface.
    pub messages: bool,
    /// Accent/orange/red console colours instead of the stock VT palette.
    pub palette: bool,
    /// `0xrrggbb`, the accent at the time of the last change.
    pub accent: u32,
}

impl Default for BootConfig {
    fn default() -> Self {
        Self {
            menu: false,
            messages: false,
            palette: true,
            accent: accent::FILL,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The input is not `menu=…`, `messages=…`, `palette=…` with `on` or `off`,
    /// plus an optional `accent=rrggbb`.
    Invalid(String),
    Io(String),
    /// No `limine.conf` where any installer puts one.
    NoLimine,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(s) => write!(f, "invalid boot config: {s}"),
            Error::Io(s) => write!(f, "{s}"),
            Error::NoLimine => f.write_str("no limine.conf found"),
        }
    }
}

impl BootConfig {
    /// Strict: three switches, each once, each `on` or `off`, and at most one
    /// `accent` of exactly six hex digits; blank lines ok.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut out = [None; 3];
        let mut colour = None;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| Error::Invalid(format!("no `=` in {line:?}")))?;
            if k == "accent" {
                let c = (v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                    .then(|| u32::from_str_radix(v, 16).ok())
                    .flatten()
                    .ok_or_else(|| Error::Invalid("accent must be rrggbb".into()))?;
                if colour.replace(c).is_some() {
                    return Err(Error::Invalid("accent twice".into()));
                }
                continue;
            }
            let i = match k {
                "menu" => 0,
                "messages" => 1,
                "palette" => 2,
                _ => return Err(Error::Invalid(format!("unknown key {k:?}"))),
            };
            let on = match v {
                "on" => true,
                "off" => false,
                _ => return Err(Error::Invalid(format!("{k} must be on or off"))),
            };
            if out[i].replace(on).is_some() {
                return Err(Error::Invalid(format!("{k} twice")));
            }
        }
        let [Some(menu), Some(messages), Some(palette)] = out else {
            return Err(Error::Invalid(
                "menu, messages and palette are all required".into(),
            ));
        };
        Ok(Self {
            menu,
            messages,
            palette,
            accent: colour.unwrap_or(accent::FILL),
        })
    }

    pub fn render(&self) -> String {
        let f = |b| if b { "on" } else { "off" };
        let mut out = format!(
            "menu={}\nmessages={}\npalette={}\n",
            f(self.menu),
            f(self.messages),
            f(self.palette)
        );
        if self.accent != accent::FILL {
            out.push_str(&format!("accent={:06x}\n", self.accent));
        }
        out
    }

    /// The 16 VT colours, ANSI order (black, red, green, yellow, blue, magenta,
    /// cyan, white, then bright). Green, the colour of `[ OK ]`, is the accent;
    /// yellow is the orange of a warning, red the failure; the background is the
    /// session's `#0b0906`.
    pub fn vt_palette(&self) -> [[u8; 3]; 16] {
        let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
        let mut p = VT_PALETTE;
        if self.accent != accent::FILL {
            p[2] = rgb(self.accent);
            let bright =
                ec_theme::accent_text_for(ec_theme::Rgba::rgb(self.accent), ec_theme::DARK_SEEDS.base);
            p[10] = [0, 1, 2].map(|i| (bright.0[i] * 255.0).round() as u8);
        }
        p
    }

    /// The saved choice under `root`; the default when the file is missing or
    /// unreadable, which is what a machine that never changed it runs.
    pub fn read(root: &Path) -> Self {
        fs::read_to_string(root.join(CONF))
            .ok()
            .and_then(|t| Self::parse(&t).ok())
            .unwrap_or_default()
    }

    /// Kernel command line tokens this choice owns.
    fn cmdline(&self) -> Vec<String> {
        let mut t = Vec::new();
        if !self.messages {
            t.extend(
                [
                    "quiet",
                    "loglevel=3",
                    "systemd.show_status=auto",
                    "rd.udev.log_level=3",
                    "vt.global_cursor_default=0",
                ]
                .map(String::from),
            );
        }
        if self.palette {
            for (name, ch) in [("red", 0), ("grn", 1), ("blu", 2)] {
                let v: Vec<String> = self.vt_palette().iter().map(|c| c[ch].to_string()).collect();
                t.push(format!("vt.default_{name}={}", v.join(",")));
            }
        }
        t
    }

    /// Limine global options this choice owns.
    fn globals(&self) -> Vec<String> {
        let mut g = Vec::new();
        if self.menu {
            g.push("timeout: 5".to_string());
        } else {
            // Hidden, but a key during the second reveals it: recovery stays one key away.
            g.push("timeout: 1".into());
            g.push("quiet: yes".into());
        }
        if self.palette {
            let vt = self.vt_palette();
            let hex = |r: std::ops::Range<usize>| {
                vt[r]
                    .iter()
                    .map(|c| format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]))
                    .collect::<Vec<_>>()
                    .join(";")
            };
            g.push(format!("term_palette: {}", hex(0..8)));
            g.push(format!("term_palette_bright: {}", hex(8..16)));
            g.push("term_background: 000b0906".into());
            g.push("term_foreground: d9cdb8".into());
            g.push(format!("interface_branding_colour: {:06x}", self.accent));
        }
        g
    }
}

/// The palette under the default accent; [`BootConfig::vt_palette`] applies the
/// desktop's.
pub const VT_PALETTE: [[u8; 3]; 16] = [
    [0x0b, 0x09, 0x06],
    [0xe0, 0x45, 0x2b],
    [
        (accent::FILL >> 16) as u8,
        (accent::FILL >> 8) as u8,
        accent::FILL as u8,
    ],
    [0xf2, 0x9a, 0x2e],
    [0xb5, 0x53, 0x2a],
    [0xc2, 0x39, 0x2f],
    [0xe8, 0xa9, 0x4a],
    [0xd9, 0xcd, 0xb8],
    [0x3a, 0x33, 0x2a],
    [0xff, 0x6a, 0x4d],
    [0xff, 0xd4, 0x5c],
    [0xff, 0xb3, 0x47],
    [0xd9, 0x70, 0x3a],
    [0xff, 0x5a, 0x5a],
    [0xff, 0xc6, 0x6b],
    [0xff, 0xf1, 0xd6],
];

const GLOBAL_KEYS: [&str; 8] = [
    "timeout",
    "quiet",
    "term_palette",
    "term_palette_bright",
    "term_background",
    "term_foreground",
    "interface_branding_colour",
    "interface_branding_color",
];

const CMDLINE_KEYS: [&str; 8] = [
    "quiet",
    "loglevel",
    "systemd.show_status",
    "rd.udev.log_level",
    "vt.global_cursor_default",
    "vt.default_red",
    "vt.default_grn",
    "vt.default_blu",
];

fn key_of(line: &str) -> &str {
    line.trim_start().split(':').next().unwrap_or("").trim()
}

/// `conf` with this choice's options in place of any earlier ones. Idempotent;
/// every other line, comment and entry is returned as it came.
pub fn rewrite(conf: &str, cfg: &BootConfig) -> String {
    let mut globals = cfg.globals();
    let tokens = cfg.cmdline();
    let mut out = String::with_capacity(conf.len() + 512);
    let mut in_entries = false;
    let mut rest = Vec::new();
    for line in conf.lines() {
        if line.trim_start().starts_with('/') {
            in_entries = true;
        }
        if !in_entries {
            // Also keeps a `key=value` (pre-colon syntax) line out of the managed set.
            if line.contains(':') && GLOBAL_KEYS.contains(&key_of(line)) {
                continue;
            }
            rest.push(line.to_string());
        } else if key_of(line) == "cmdline" {
            let (head, value) = line.split_once(':').unwrap_or((line, ""));
            let kept: Vec<&str> = value
                .split_whitespace()
                .filter(|w| !CMDLINE_KEYS.contains(&w.split('=').next().unwrap_or("")))
                .collect();
            let mut words: Vec<String> = kept.iter().map(|s| s.to_string()).collect();
            words.extend(tokens.iter().cloned());
            rest.push(format!("{head}: {}", words.join(" ")));
        } else {
            rest.push(line.to_string());
        }
    }
    globals.append(&mut rest);
    for l in globals {
        out.push_str(&l);
        out.push('\n');
    }
    out
}

fn io(what: &str, e: std::io::Error) -> Error {
    Error::Io(format!("{what}: {e}"))
}

/// Write `bytes` to `path` via a sibling temp file and rename, so a power cut
/// leaves the old file or the new one, never half of either.
fn replace(path: &Path, bytes: &[u8], mode: u32) -> Result<(), Error> {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp: PathBuf = path.with_extension("ec-boot-tmp");
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)
        .map_err(|e| io("open temp", e))?;
    f.write_all(bytes).map_err(|e| io("write", e))?;
    f.sync_all().map_err(|e| io("sync", e))?;
    fs::rename(&tmp, path).map_err(|e| io("rename", e))
}

/// Under Secure Boot (ADR 0144) Limine carries a hash of its config and refuses
/// to boot after an unsealed edit. A no-op where the seal tool is not installed.
fn seal(root: &Path) -> Result<(), Error> {
    let tool = root.join(SEAL);
    if !tool.exists() {
        return Ok(());
    }
    let status = Command::new(&tool)
        .env_clear()
        .env("PATH", "/usr/bin")
        .status()
        .map_err(|e| io("run seal", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Io(format!("eclipseos-sb-seal: {status}")))
    }
}

/// Rewrite every `limine.conf` under `root`, then record the choice. Limine
/// first: the saved file never claims a state the bootloader is not in.
pub fn apply(root: &Path, cfg: &BootConfig) -> Result<(), Error> {
    let mut old = Vec::new();
    for rel in LIMINE_CONFS {
        let p = root.join(rel);
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        replace(&p, rewrite(&text, cfg).as_bytes(), 0o755)?;
        old.push((p, text));
    }
    if old.is_empty() {
        return Err(Error::NoLimine);
    }
    if let Err(e) = seal(root) {
        // The signed Limine still matches the old text, so put that back.
        for (p, text) in &old {
            replace(p, text.as_bytes(), 0o755)?;
        }
        return Err(e);
    }
    let conf = root.join(CONF);
    if let Some(dir) = conf.parent() {
        fs::create_dir_all(dir).map_err(|e| io("create dir", e))?;
    }
    replace(&conf, cfg.render().as_bytes(), 0o644)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF_IN: &str = "# keep me\ntimeout: 2\n\n/EclipseOS\n    protocol: linux\n    cmdline: root=UUID=u rw quiet loglevel=7 amd_pstate=active\n    module_path: boot():/initramfs-linux.img\n";

    #[test]
    fn parse_round_trips_and_is_strict() {
        for b in 0..8u8 {
            let c = BootConfig {
                menu: b & 1 != 0,
                messages: b & 2 != 0,
                palette: b & 4 != 0,
                accent: if b & 1 != 0 { 0x4f9fe0 } else { accent::FILL },
            };
            assert_eq!(BootConfig::parse(&c.render()), Ok(c));
        }
        for bad in [
            "",
            "menu=on\nmessages=off\n",
            "menu=yes\nmessages=off\npalette=on",
            "x=on\nmenu=on\nmessages=on\npalette=on",
            "menu=on\nmenu=on\nmessages=on\npalette=on",
            "menu on",
            "menu=on\nmessages=on\npalette=on\naccent=#4f9fe0",
            "menu=on\nmessages=on\npalette=on\naccent=+f9fe0",
        ] {
            assert!(
                matches!(BootConfig::parse(bad), Err(Error::Invalid(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn default_is_hidden_and_warm() {
        let out = rewrite(CONF_IN, &BootConfig::default());
        assert!(out.starts_with("timeout: 1\nquiet: yes\nterm_palette: 0b0906;e0452b;f2c33c;"));
        assert_eq!(out.matches("timeout:").count(), 1);
        assert!(out.contains("# keep me\n"));
        let cmd = out.lines().find(|l| l.contains("cmdline:")).unwrap();
        assert!(cmd.starts_with("    cmdline: root=UUID=u rw amd_pstate=active quiet loglevel=3 "));
        assert_eq!(
            cmd.matches("quiet").count(),
            1,
            "old quiet/loglevel replaced, not stacked"
        );
        assert!(cmd.contains("vt.default_red=11,224,242,242,181,194,232,217,58,255,255,255,217,255,255,255"));
        assert!(out.contains("    module_path: boot():/initramfs-linux.img\n"));
    }

    #[test]
    fn the_accent_colours_the_menu_and_console_but_not_the_warnings() {
        let c = BootConfig {
            accent: 0x4f9fe0,
            ..BootConfig::default()
        };
        let out = rewrite(CONF_IN, &c);
        assert!(out.contains("term_palette: 0b0906;e0452b;4f9fe0;f29a2e;"));
        assert!(out.contains("interface_branding_colour: 4f9fe0\n"));
        assert!(!out.contains("f2c33c"));
        assert_eq!(c.vt_palette()[11], VT_PALETTE[11]);
    }

    #[test]
    fn menu_and_messages_overrides() {
        let c = BootConfig {
            menu: true,
            messages: true,
            palette: false,
            ..BootConfig::default()
        };
        let out = rewrite(CONF_IN, &c);
        assert!(out.starts_with("timeout: 5\n# keep me\n"));
        assert!(!out.contains("quiet") && !out.contains("vt.default") && !out.contains("term_palette"));
        assert!(out.contains("cmdline: root=UUID=u rw amd_pstate=active\n"));
    }

    #[test]
    fn rewrite_is_idempotent_and_reversible() {
        let a = BootConfig::default();
        let once = rewrite(CONF_IN, &a);
        assert_eq!(rewrite(&once, &a), once);
        let b = BootConfig {
            menu: true,
            messages: true,
            palette: false,
            ..BootConfig::default()
        };
        assert_eq!(rewrite(&rewrite(&once, &b), &a), once);
    }

    #[test]
    fn apply_writes_limine_then_state() {
        let d = std::env::temp_dir().join(format!("ec-boot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        assert_eq!(apply(&d, &BootConfig::default()), Err(Error::NoLimine));
        fs::create_dir_all(d.join("boot")).unwrap();
        fs::write(d.join("boot/limine.conf"), CONF_IN).unwrap();
        let c = BootConfig {
            menu: true,
            messages: false,
            palette: true,
            accent: 0x4f9fe0,
        };
        apply(&d, &c).unwrap();
        assert_eq!(BootConfig::read(&d), c);
        assert!(fs::read_to_string(d.join("boot/limine.conf"))
            .unwrap()
            .starts_with("timeout: 5\n"));
        assert_eq!(BootConfig::read(&d.join("nowhere")), BootConfig::default());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_seal_puts_the_old_config_back() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("ec-boot-seal-{}", std::process::id()));
        fs::create_dir_all(d.join("boot")).unwrap();
        fs::create_dir_all(d.join("usr/bin")).unwrap();
        fs::write(d.join("boot/limine.conf"), CONF_IN).unwrap();
        fs::write(d.join(SEAL), "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(d.join(SEAL), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(apply(&d, &BootConfig::default()).is_err());
        assert_eq!(fs::read_to_string(d.join("boot/limine.conf")).unwrap(), CONF_IN);
        assert!(!d.join(CONF).exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
