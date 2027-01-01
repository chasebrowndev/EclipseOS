// SPDX-License-Identifier: AGPL-3.0-only

//! Fog's keyboard shortcuts, owned by `abyss.kdl` (FOG §UI and navigation,
//! §Configuration). Every built-in Fog action is a `fog.bind.<action>` key
//! holding one or more chords separated by spaces (`"j down"`), `none`
//! unbinds it, and `fog { bind { custom "<chords>" "<name>" } }` binds a
//! custom action that `fog.kdl` defines.
//!
//! This module also owns the chord grammar (`ctrl+shift+n`, `G`, `:`,
//! `shift+delete`, `f2`), shared by `ec-abyss-config` and `ec-fog-config`, so
//! a chord that one accepts the other accepts too.
//!
//! Resolution: a chord held by two actions is a reported config error. The
//! bindings the file set are reverted to their defaults, and a custom binding
//! that clashes is dropped. Defaults never clash with each other.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use kdl::{KdlDocument, KdlNode};

use crate::errors::ConfigError;
use crate::parse::{arg, args};
use crate::schema::Owner;
use crate::{search_path, Config};

/// Every built-in Fog action, with its default chords. The order is the
/// order `abyss.kdl` documents them in and `ec-ctl config list` shows them.
/// `ec-fog-config`'s `Action` enum must name exactly these (tested there).
pub const ACTIONS: &[(&str, &str)] = &[
    ("down", "j down"),
    ("up", "k up"),
    ("open", "l enter right"),
    ("parent", "h left alt+up"),
    ("back", "backspace alt+left"),
    ("forward", "alt+right"),
    ("top", "g home"),
    ("bottom", "G end"),
    ("palette", "ctrl+p :"),
    ("quick-look", "space"),
    ("visual", "v"),
    ("select-all", "ctrl+a"),
    ("path-edit", "ctrl+l"),
    ("copy", "ctrl+c"),
    ("cut", "ctrl+x"),
    ("paste", "ctrl+v"),
    ("rename", "f2"),
    ("trash", "delete"),
    ("delete", "shift+delete"),
    ("undo", "ctrl+z"),
    ("new-folder", "ctrl+shift+n"),
    ("new-file", "ctrl+alt+n"),
    ("restore", "ctrl+r"),
    ("toggle-hidden", "ctrl+h"),
    ("new-tab", "ctrl+t"),
    ("close-tab", "ctrl+w"),
    ("split-toggle", "ctrl+backslash"),
    ("next-tab", "ctrl+tab"),
    ("prev-tab", "ctrl+shift+tab"),
    ("toggle-sidebar", "ctrl+b"),
    ("focus-places", "tab"),
    ("focus-jobs", "ctrl+j"),
    ("sort-name", "alt+1"),
    ("sort-size", "alt+2"),
    ("sort-modified", "alt+3"),
    ("sort-type", "alt+4"),
    ("sort-reverse", "alt+r"),
    ("sort-dirs-first", "alt+d"),
    ("search", "ctrl+f"),
    ("reveal", "ctrl+enter"),
    ("view-list", "ctrl+1"),
    ("view-grid", "ctrl+2"),
    ("context-menu", "menu shift+f10"),
];

/// The default chords text of a built-in action.
pub fn default_chords(action: &str) -> Option<&'static str> {
    ACTIONS.iter().find(|(n, _)| *n == action).map(|(_, c)| *c)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Space,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// The menu key, which opens a context menu.
    Menu,
    F(u8),
}

/// A normalized key chord. Letters carry Shift as a modifier (`G` is
/// `shift+g`); other characters have it baked in (`:` never has Shift), so
/// the chord a layout produces and the chord config names compare equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    pub mods: Mods,
    pub key: Key,
}

impl Chord {
    pub fn new(mut mods: Mods, key: Key) -> Chord {
        let key = match key {
            Key::Char(' ') => Key::Space,
            Key::Char(c) if c.is_uppercase() => {
                let mut low = c.to_lowercase();
                match (low.next(), low.next()) {
                    (Some(l), None) => {
                        mods.shift = true;
                        Key::Char(l)
                    }
                    _ => Key::Char(c),
                }
            }
            Key::Char(c) => {
                if !c.is_lowercase() {
                    mods.shift = false;
                }
                Key::Char(c)
            }
            k => k,
        };
        Chord { mods, key }
    }

    /// Parse one chord: `ctrl+shift+n`, `G`, `:`, `shift+delete`, `f2`.
    pub fn parse(s: &str) -> Result<Chord, String> {
        let mut parts: Vec<&str> = s.split('+').collect();
        let key = parts.pop().unwrap_or_default();
        let mut mods = Mods::default();
        for m in parts {
            let flag = match m.to_ascii_lowercase().as_str() {
                "ctrl" => &mut mods.ctrl,
                "alt" => &mut mods.alt,
                "shift" => &mut mods.shift,
                "super" => &mut mods.logo,
                "" => return Err(format!("empty key in chord `{s}` (write `plus` for +)")),
                _ => return Err(format!("unknown modifier `{m}` in chord `{s}`")),
            };
            if *flag {
                return Err(format!("modifier `{m}` repeated in chord `{s}`"));
            }
            *flag = true;
        }
        let mut chars = key.chars();
        let key = match (chars.next(), chars.next()) {
            (None, _) => return Err(format!("empty key in chord `{s}` (write `plus` for +)")),
            // Shift turns a digit or symbol into another character (1 to !),
            // so `shift+1` cannot name a key: write the character instead.
            (Some(c), None) if mods.shift && !c.is_alphabetic() => {
                return Err(format!(
                    "shift does not change `{c}` in chord `{s}`: write the character it makes (like `!`)"
                ))
            }
            (Some(c), None) => Key::Char(c),
            _ => match key.to_ascii_lowercase().as_str() {
                "enter" => Key::Enter,
                "backspace" => Key::Backspace,
                "tab" => Key::Tab,
                "space" => Key::Space,
                "delete" => Key::Delete,
                "insert" => Key::Insert,
                "home" => Key::Home,
                "end" => Key::End,
                "pageup" => Key::PageUp,
                "pagedown" => Key::PageDown,
                "up" => Key::Up,
                "down" => Key::Down,
                "left" => Key::Left,
                "right" => Key::Right,
                "menu" => Key::Menu,
                "backslash" => Key::Char('\\'),
                "plus" => Key::Char('+'),
                "esc" | "escape" => return Err("Esc is hard-coded and cannot be bound".into()),
                k => match k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                    Some(n @ 1..=12) => Key::F(n),
                    _ => return Err(format!("unknown key `{key}` in chord `{s}`")),
                },
            },
        };
        Ok(Chord::new(mods, key))
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.mods.ctrl, "ctrl+"),
            (self.mods.alt, "alt+"),
            (self.mods.shift, "shift+"),
            (self.mods.logo, "super+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.key {
            Key::Char('\\') => f.write_str("backslash"),
            Key::Char('+') => f.write_str("plus"),
            Key::Char(c) => write!(f, "{c}"),
            Key::F(n) => write!(f, "f{n}"),
            k => f.write_str(&format!("{k:?}").to_ascii_lowercase()),
        }
    }
}

/// A chords value: space-separated chords, or `none` (or empty) for no chord.
/// Errors name the first chord that does not parse.
pub fn parse_chords(text: &str) -> Result<Vec<Chord>, String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    text.split_whitespace().map(Chord::parse).collect()
}

/// Fog's bindings as `abyss.kdl` states them. `bind` holds the chords text
/// of every built-in action (defaults where the file is silent); `custom`
/// holds `(action name, chords text)` in file order.
#[derive(Debug, Clone)]
pub struct FogKeys {
    pub bind: BTreeMap<String, String>,
    pub custom: Vec<(String, String)>,
    /// Built-in actions whose value the file set (not the default).
    from_file: BTreeSet<String>,
    /// Where each built-in's value was set, for a conflict report.
    bind_origin: BTreeMap<String, ConfigError>,
    /// Where each custom binding was set, index-aligned with `custom`.
    custom_origin: Vec<ConfigError>,
}

impl Default for FogKeys {
    fn default() -> Self {
        FogKeys {
            bind: ACTIONS
                .iter()
                .map(|(n, c)| ((*n).to_owned(), (*c).to_owned()))
                .collect(),
            custom: Vec::new(),
            from_file: BTreeSet::new(),
            bind_origin: BTreeMap::new(),
            custom_origin: Vec::new(),
        }
    }
}

impl FogKeys {
    /// Every binding as `(target, chords)`: the built-ins in [`ACTIONS`]
    /// order, then the custom bindings in file order. A target is a built-in
    /// action name or a custom action's name. This is what Fog is handed.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = ACTIONS
            .iter()
            .map(|(n, _)| {
                let c = self.bind.get(*n).cloned().unwrap_or_default();
                ((*n).to_owned(), c)
            })
            .collect();
        out.extend(self.custom.iter().cloned());
        out
    }

    /// Settle clashes once every `fog` node has been applied. Returns one
    /// error per reverted or dropped binding. Each pass reverts or drops at
    /// least one file-set binding, so this terminates.
    pub(crate) fn resolve(&mut self) -> Vec<ConfigError> {
        let mut out = Vec::new();
        let mut removed = vec![false; self.custom.len()];
        loop {
            // Who holds each chord, in a fixed order, built-ins first.
            let mut owners: BTreeMap<Chord, Vec<Who>> = BTreeMap::new();
            for (name, _) in ACTIONS {
                let text = self.bind.get(*name).map_or("", String::as_str);
                for c in parse_chords(text).unwrap_or_default() {
                    owners.entry(c).or_default().push(Who::Bind((*name).to_owned()));
                }
            }
            for (i, (_, text)) in self.custom.iter().enumerate() {
                if removed[i] {
                    continue;
                }
                for c in parse_chords(text).unwrap_or_default() {
                    owners.entry(c).or_default().push(Who::Custom(i));
                }
            }
            let clash = owners
                .iter()
                .find(|(_, who)| who.len() > 1 && who.iter().any(|w| self.file_set(w, &removed)));
            let Some((chord, who)) = clash else { break };
            let (chord, who) = (*chord, who.clone());
            for w in &who {
                if !self.file_set(w, &removed) {
                    continue;
                }
                let others: Vec<String> = who.iter().filter(|o| *o != w).map(Who::label).collect();
                match w {
                    Who::Bind(name) => {
                        let default = default_chords(name).unwrap_or_default();
                        let text = self.bind.get(name).cloned().unwrap_or_default();
                        let msg = format!(
                            "fog bind {name} \"{text}\": {chord} is also bound to {}; keeping the default \"{default}\"",
                            others.join(", ")
                        );
                        self.bind.insert(name.clone(), default.to_owned());
                        self.from_file.remove(name);
                        if let Some(mut e) = self.bind_origin.remove(name) {
                            e.message = msg;
                            out.push(e);
                        }
                    }
                    Who::Custom(i) => {
                        let (name, text) = self.custom[*i].clone();
                        let msg = format!(
                            "fog bind custom \"{text}\" \"{name}\": {chord} is already bound to {}; not bound",
                            others.join(", ")
                        );
                        removed[*i] = true;
                        let mut e = self.custom_origin[*i].clone();
                        e.message = msg;
                        out.push(e);
                    }
                }
            }
        }
        let mut i = 0;
        self.custom.retain(|_| {
            let keep = !removed[i];
            i += 1;
            keep
        });
        let mut j = 0;
        self.custom_origin.retain(|_| {
            let keep = !removed[j];
            j += 1;
            keep
        });
        self.from_file.clear();
        self.bind_origin.clear();
        self.custom_origin.clear();
        out
    }

    /// Whether `w`'s value came from the file (and so may be reverted).
    fn file_set(&self, w: &Who, removed: &[bool]) -> bool {
        match w {
            Who::Bind(n) => self.from_file.contains(n),
            Who::Custom(i) => !removed[*i],
        }
    }
}

/// A holder of a chord while resolving clashes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Who {
    Bind(String),
    Custom(usize),
}

impl Who {
    fn label(&self) -> String {
        match self {
            Who::Bind(n) => n.clone(),
            Who::Custom(i) => format!("custom #{i}"),
        }
    }
}

impl Config {
    /// Apply one `fog { … }` node. A bad chord is refused and the previous
    /// value stays; a clash is settled later by [`FogKeys::resolve`].
    pub(crate) fn apply_fog(&mut self, node: &KdlNode) {
        let Some(children) = node.children() else { return };
        for n in children.nodes() {
            if n.name().value() != "bind" {
                self.unknown_key(n, "fog", "fog key");
                continue;
            }
            let Some(binds) = n.children() else {
                self.reject(n, "`fog bind` needs one line per action");
                continue;
            };
            for b in binds.nodes() {
                self.apply_fog_bind(b);
            }
        }
    }

    fn apply_fog_bind(&mut self, n: &KdlNode) {
        let name = n.name().value();
        if name == "custom" {
            let a = args(n);
            let [chords, action] = a[..] else {
                self.reject(
                    n,
                    "fog bind custom takes a chord and an action name: custom \"ctrl+t\" \"Name\"",
                );
                return;
            };
            let (Some(chords), Some(action)) = (chords.as_string(), action.as_string()) else {
                self.reject(n, "fog bind custom takes two strings");
                return;
            };
            match parse_chords(chords) {
                Ok(v) if !v.is_empty() && !action.is_empty() => {
                    let origin = self.located(n, format!("fog bind custom \"{chords}\" \"{action}\""));
                    self.fog.custom.push((action.to_owned(), chords.to_owned()));
                    self.fog.custom_origin.push(origin);
                }
                Ok(_) => self.reject(n, "fog bind custom needs a chord and an action name"),
                Err(e) => self.reject(n, format!("fog bind custom \"{action}\": {e}")),
            }
            return;
        }
        if crate::fog_keys::default_chords(name).is_none() {
            self.unknown_key(n, "fog.bind", "fog action");
            return;
        }
        let Some(text) = arg(n).and_then(|v| v.as_string()) else {
            self.reject(
                n,
                format!("fog bind {name} must be a chord string like \"ctrl+1\" or \"none\""),
            );
            return;
        };
        match parse_chords(text) {
            Ok(_) => {
                let origin = self.located(n, format!("fog bind {name}"));
                self.fog.bind.insert(name.to_owned(), text.to_owned());
                self.fog.from_file.insert(name.to_owned());
                self.fog.bind_origin.insert(name.to_owned(), origin);
            }
            Err(e) => self.reject(n, format!("fog bind {name}: {e}")),
        }
    }

    /// Settle Fog's clashes and return the errors they raise.
    pub(crate) fn finish_fog(&mut self) {
        let errs = self.fog.resolve();
        self.errors.extend(errs);
    }
}

/// Fog's bindings from the abyss-owned `files`, read the way the loader reads
/// them: later files win. Only `fog` nodes are applied; the rest of each file
/// is the loader's to judge. Returns the bindings and the clashes or refusals
/// found in them.
pub fn load(files: &[PathBuf]) -> (FogKeys, Vec<ConfigError>) {
    let mut cfg = Config::default();
    for path in files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(doc) = text.parse::<KdlDocument>() else {
            // A syntax error is the loader's to report; keep the last good.
            continue;
        };
        let src = crate::Source {
            path: path.clone(),
            owner: Owner::Abyss,
        };
        apply_fog_nodes(&mut cfg, src, text, &doc);
    }
    cfg.finish_fog();
    (cfg.fog, cfg.errors)
}

/// The abyss-owned config files on the search path, in load order (later
/// wins). Fog reads these for its shortcuts, so it sees what abyss sees.
pub fn files() -> Vec<PathBuf> {
    search_path()
        .into_iter()
        .filter(|s| s.owner == Owner::Abyss)
        .map(|s| s.path)
        .collect()
}

/// Apply the `fog` nodes of one file, with `text` as its source.
pub(crate) fn apply_fog_nodes(cfg: &mut Config, src: crate::Source, text: String, doc: &KdlDocument) {
    cfg.cur = Some((src, text));
    for node in doc.nodes().iter().filter(|n| n.name().value() == "fog") {
        cfg.apply_fog(node);
    }
    cfg.cur = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(s: &str) -> Chord {
        Chord::parse(s).unwrap()
    }

    /// `text` as a whole abyss.kdl, with its `fog` nodes applied.
    fn fog(text: &str) -> (FogKeys, Vec<ConfigError>) {
        let mut cfg = Config::default();
        let doc: KdlDocument = text.parse().unwrap();
        let src = crate::Source {
            path: PathBuf::from("abyss.kdl"),
            owner: Owner::Abyss,
        };
        apply_fog_nodes(&mut cfg, src, text.to_owned(), &doc);
        cfg.finish_fog();
        (cfg.fog, cfg.errors)
    }

    fn bound(keys: &FogKeys, name: &str) -> String {
        keys.bind[name].clone()
    }

    #[test]
    fn chords_normalize() {
        let g = Chord::parse("G").unwrap();
        assert_eq!(g, Chord::parse("shift+g").unwrap());
        assert_eq!(g.to_string(), "shift+g");
        let colon = Chord::parse(":").unwrap();
        let shifted = Chord::new(
            Mods {
                shift: true,
                ..Mods::default()
            },
            Key::Char(':'),
        );
        assert_eq!(colon, shifted);
        assert_eq!(Chord::parse("space").unwrap().key, Key::Space);
        assert_eq!(Chord::parse("ctrl+backslash").unwrap().key, Key::Char('\\'));
        assert_eq!(Chord::parse("F2").unwrap().key, Key::F(2));
        assert_eq!(Chord::parse("menu").unwrap().key, Key::Menu);
        assert_eq!(Chord::parse("shift+f10").unwrap().to_string(), "shift+f10");
        let n = Chord::parse("ctrl+shift+n").unwrap();
        assert!(n.mods.ctrl && n.mods.shift && n.key == Key::Char('n'));
        assert_eq!(n.to_string(), "ctrl+shift+n");
    }

    #[test]
    fn bad_chords() {
        for s in [
            "",
            "ctrl+",
            "ctrl++",
            "hyper+a",
            "ctrl+ctrl+a",
            "esc",
            "f13",
            "nope",
        ] {
            assert!(Chord::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn chords_lists_split_on_spaces() {
        assert_eq!(parse_chords("j down").unwrap().len(), 2);
        assert_eq!(parse_chords("ctrl+p :").unwrap()[1], chord(":"));
        assert!(parse_chords("none").unwrap().is_empty());
        assert!(parse_chords("  ").unwrap().is_empty());
        assert!(parse_chords("j esc").is_err());
        // Shift on a digit or symbol is refused, not silently dropped.
        assert!(Chord::parse("ctrl+shift+1").is_err());
        assert!(Chord::parse("shift+:").is_err());
        assert_eq!(Chord::parse("ctrl+!").unwrap().to_string(), "ctrl+!");
        assert!(parse_chords("j hyper+x").is_err());
    }

    #[test]
    fn defaults_are_todays_bindings_and_never_clash() {
        let d = FogKeys::default();
        assert_eq!(d.bind.len(), ACTIONS.len());
        assert_eq!(bound(&d, "view-list"), "ctrl+1");
        assert_eq!(bound(&d, "view-grid"), "ctrl+2");
        assert_eq!(bound(&d, "context-menu"), "menu shift+f10");
        assert_eq!(bound(&d, "search"), "ctrl+f");
        assert_eq!(bound(&d, "reveal"), "ctrl+enter");
        assert!(!d.bind.contains_key("toggle-view"));
        let mut seen = BTreeSet::new();
        for (name, _) in ACTIONS {
            for c in parse_chords(&bound(&d, name)).unwrap() {
                assert!(seen.insert(c), "{name} clashes on {c}");
            }
        }
        let (k, errs) = fog("");
        assert!(errs.is_empty());
        assert_eq!(k.pairs().len(), ACTIONS.len());
    }

    #[test]
    fn rebinding_and_unbinding() {
        let (k, errs) = fog("fog {\n  bind {\n    view-list \"ctrl+alt+1\"\n    quick-look \"none\"\n    down \"j down ctrl+n\"\n  }\n}\n");
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(bound(&k, "view-list"), "ctrl+alt+1");
        assert_eq!(bound(&k, "quick-look"), "none");
        assert_eq!(bound(&k, "down"), "j down ctrl+n");
        // Untouched actions keep their defaults.
        assert_eq!(bound(&k, "view-grid"), "ctrl+2");
    }

    #[test]
    fn custom_bindings_from_the_file() {
        let (k, errs) = fog("fog { bind { custom \"alt+t\" \"Term\"; custom \"ctrl+alt+t\" \"Term\" } }");
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(
            k.custom,
            [
                ("Term".into(), "alt+t".into()),
                ("Term".into(), "ctrl+alt+t".into())
            ]
        );
        assert_eq!(k.pairs().last().unwrap(), &("Term".into(), "ctrl+alt+t".into()));
    }

    #[test]
    fn bad_chords_keep_the_default_and_report() {
        let (k, errs) = fog("fog { bind { view-list \"hyper+1\"; nope \"x\"; search \"ctrl+\" } }");
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert_eq!(bound(&k, "view-list"), "ctrl+1");
        assert_eq!(bound(&k, "search"), "ctrl+f");
        assert!(errs[0].message.contains("view-list"), "{}", errs[0].message);
        assert!(errs[1].message.contains("nope"), "{}", errs[1].message);
        let (_, errs) = fog("fog { bind { custom \"ctrl+\" \"Term\" } }");
        assert_eq!(errs.len(), 1);
        let (_, errs) = fog("fog { bind { custom \"ctrl+t\" } }");
        assert_eq!(errs.len(), 1);
    }

    #[test]
    fn a_clash_reverts_the_file_setting_and_reports_it() {
        // view-list takes ctrl+2, which view-grid holds by default.
        let (k, errs) = fog("fog { bind { view-list \"ctrl+2\" } }");
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].message.contains("view-grid"), "{}", errs[0].message);
        assert_eq!(bound(&k, "view-list"), "ctrl+1");
        assert_eq!(bound(&k, "view-grid"), "ctrl+2");
    }

    #[test]
    fn a_swap_is_allowed() {
        // Clashes are judged on the values as they stand, so a swap is fine.
        let (k, errs) = fog("fog { bind { view-list \"ctrl+2\"; view-grid \"ctrl+1\" } }");
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(bound(&k, "view-list"), "ctrl+2");
        assert_eq!(bound(&k, "view-grid"), "ctrl+1");
    }

    #[test]
    fn a_custom_clash_is_dropped() {
        let (k, errs) = fog("fog { bind { custom \"ctrl+f\" \"Find\"; custom \"alt+t\" \"Term\" } }");
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].message.contains("search"), "{}", errs[0].message);
        assert_eq!(k.custom, [("Term".into(), "alt+t".into())]);
        assert_eq!(bound(&k, "search"), "ctrl+f");
    }

    #[test]
    fn a_later_file_can_undo_an_earlier_rebinding() {
        let mut cfg = Config::default();
        for text in [
            "fog { bind { view-list \"ctrl+alt+1\" } }",
            "fog { bind { view-list \"ctrl+1\" } }",
        ] {
            let doc: KdlDocument = text.parse().unwrap();
            let src = crate::Source {
                path: PathBuf::from("abyss.kdl"),
                owner: Owner::Abyss,
            };
            apply_fog_nodes(&mut cfg, src, text.to_owned(), &doc);
        }
        cfg.finish_fog();
        assert!(cfg.errors.is_empty());
        assert_eq!(bound(&cfg.fog, "view-list"), "ctrl+1");
    }
}
