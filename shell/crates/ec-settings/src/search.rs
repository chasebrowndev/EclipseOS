// SPDX-License-Identifier: AGPL-3.0-only
//! Settings search: instant, fuzzy, synonym-aware, fully offline.
//!
//! The index is built once per schema reply from the generated rows
//! ([`index`]) plus a handful of hand-written entries for the bespoke panes
//! that are not schema keys ([`bespoke`]). Every field is lowercased and split
//! into words up front, so a keystroke is a pass over a few hundred small
//! word lists and no allocation-heavy work happens per entry.
//!
//! Scoring ([`search`]) runs in tiers — exact, prefix, whole word, word
//! prefix, infix, abbreviation (subsequence), typo — each weighted by the
//! field it hit (label > path > extra terms > breadcrumb > doc). A query word
//! is also tried as each of its [`SYNONYMS`], at a discount, so "mouse speed"
//! finds "Pointer acceleration". Every query word must match something; the
//! words' scores add.
//!
//! Where an entry lives in the UI is the caller's business: [`index`] takes a
//! closure that places a row, so this module does not depend on how panes and
//! sub-pages are laid out.

use crate::schema::{self, Control, Row};
use ec_services::frecency::Store;
use ec_services::fuzzy::{osa, subsequence, typo_budget};

/// Path prefix of a hand-written entry. Its path is not a config key: it
/// names a place in a bespoke pane (`pane:display.scale`), and the prefix is
/// stripped before the path is indexed.
pub const BESPOKE: &str = "pane:";

/// A sensible default for how many results to show.
pub const LIMIT: usize = 8;

/// Where a row is shown: its section in the sidebar, the sub-page inside it,
/// and the group heading on that page. Supplied by the caller of [`index`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub section: String,
    pub page: Option<String>,
    pub group: Option<String>,
}

impl Place {
    /// `section › page › group`, leaving out what is absent.
    pub fn crumb(&self) -> String {
        let mut parts = vec![self.section.as_str()];
        parts.extend(self.page.as_deref());
        parts.extend(self.group.as_deref());
        parts.join(" › ")
    }
}

/// One searchable thing: a schema key or a place in a bespoke pane.
#[derive(Debug, Clone)]
pub struct SearchEntry {
    /// The dotted config path, or a [`BESPOKE`] pseudo-path.
    pub path: String,
    pub label: String,
    /// `section › sub-page › group`.
    pub breadcrumb: String,
    pub doc: String,
    /// Enum values (wire spelling and display form) and, for hand-written
    /// entries, the words people use for the thing.
    pub extra_terms: Vec<String>,
    hay: Hay,
}

impl SearchEntry {
    pub fn new(
        path: String,
        label: String,
        breadcrumb: String,
        doc: String,
        extra_terms: Vec<String>,
    ) -> Self {
        Self::build(path, label, breadcrumb, doc, extra_terms, "")
    }

    /// `more_doc` is searched at doc weight but not shown (enum blurbs).
    fn build(
        path: String,
        label: String,
        breadcrumb: String,
        doc: String,
        extra_terms: Vec<String>,
        more_doc: &str,
    ) -> Self {
        let bare = path.strip_prefix(BESPOKE).unwrap_or(&path);
        let label_f = Field::new(&label);
        let path_f = Field::new(bare);
        let mut direct = vec![(label_f.clone(), LABEL), (path_f.clone(), PATH)];
        direct.extend(extra_terms.iter().map(|t| (Field::new(t), EXTRA)));
        direct.push((Field::new(&breadcrumb), CRUMB));
        direct.push((Field::new(&format!("{doc} {more_doc}")), DOC));
        let abbrev = vec![
            (label_f, LABEL),
            (path_f, PATH),
            (Field::new(&format!("{breadcrumb} {label}")), COMBO),
        ];
        SearchEntry {
            path,
            label,
            breadcrumb,
            doc,
            extra_terms,
            hay: Hay { direct, abbrev },
        }
    }

    /// True for a hand-written entry, whose path is not a config key.
    pub fn is_bespoke(&self) -> bool {
        self.path.starts_with(BESPOKE)
    }
}

/// Index the schema rows, then the bespoke panes. A row the closure does not
/// place is left out: it is not reachable, so there is nowhere to take the
/// user.
pub fn index<F>(rows: &[Row], mut place: F) -> Vec<SearchEntry>
where
    F: FnMut(&Row) -> Option<Place>,
{
    let mut out: Vec<SearchEntry> = rows
        .iter()
        .filter_map(|row| Some(entry_for(row, &place(row)?)))
        .collect();
    out.extend(bespoke());
    out.extend(page_entries());
    out.extend(terminal_entries());
    out
}

/// Path prefix of a page's own entry: `page:effects/blur-glass`, the page's
/// [`crate::pane::Page::path`]. `app::locate` resolves it to that page.
pub const PAGE: &str = "page:";

/// One entry per page, so "wallpaper" or "keyboard" finds the page itself and
/// not only the settings on it. The breadcrumb is the sidebar group and the
/// section; the section's own name, the group's and the page's blurb are what
/// it is found by.
fn page_entries() -> Vec<SearchEntry> {
    crate::pane::Page::all()
        .map(|page| {
            let section = page.section();
            let crumb = match section.group() {
                Some(g) => format!("{} \u{203a} {}", g.title(), section.title()),
                None => section.title().to_owned(),
            };
            let mut words = vec![section.title().to_owned()];
            words.extend(section.group().map(|g| g.title().to_owned()));
            SearchEntry::new(
                format!("{PAGE}{}", page.path()),
                page.title().to_owned(),
                crumb,
                page.subtitle().to_owned(),
                words,
            )
        })
        .collect()
}

/// Path prefix of a Terminal key's entry: `term:font.size`. Not a `BESPOKE`
/// place; `app::locate` resolves it through `terminal::page_of_key`.
pub const TERMINAL: &str = "term:";

/// One entry per `apoth-config` key, from its own presentation row.
fn terminal_entries() -> Vec<SearchEntry> {
    apoth_config::schema::TABLE
        .iter()
        .zip(apoth_config::meta::META.iter())
        .filter_map(|(k, m)| {
            let page = crate::terminal::page_for(m.page)?;
            Some(SearchEntry::new(
                format!("{TERMINAL}{}", k.path),
                m.label.to_owned(),
                format!("Terminal \u{203a} {}", page.title()),
                k.doc.to_owned(),
                m.keywords.iter().map(|w| (*w).to_owned()).collect(),
            ))
        })
        .collect()
}

fn entry_for(row: &Row, place: &Place) -> SearchEntry {
    // The key's own search words, beside its label in `ec_abyss_config::meta`.
    let mut extra: Vec<String> = ec_abyss_config::meta::get(&row.path)
        .map_or(&[][..], |m| m.keywords)
        .iter()
        .map(|k| (*k).to_owned())
        .collect();
    let mut more = String::new();
    if let Control::Segmented(values) | Control::Dropdown(values) = &row.control {
        let blur_mode = format!("{}.mode", schema::BLUR);
        for v in values {
            extra.push(v.clone());
            let shown = schema::value_label(v);
            if shown != v.as_str() {
                extra.push(shown.to_owned());
            }
            let blurb = if row.path == "mode" {
                schema::mode_blurb(v)
            } else if row.path == blur_mode {
                schema::blur_blurb(v)
            } else {
                None
            };
            if let Some(b) = blurb {
                more.push(' ');
                more.push_str(b);
            }
        }
    }
    SearchEntry::build(
        row.path.clone(),
        row.label().into_owned(),
        place.crumb(),
        row.doc.clone(),
        extra,
        &more,
    )
}

/// The bespoke panes' contents, which are not schema keys and so would
/// otherwise be unfindable. Paths are [`BESPOKE`] pseudo-paths.
pub fn bespoke() -> Vec<SearchEntry> {
    const HAND: &[(&str, &str, &str, &str, &[&str])] = &[
        (
            "display.enable",
            "Enable output",
            "Display",
            "Turn a connected monitor on or off.",
            &["disable", "turn off", "monitor on", "outputs", "screen"],
        ),
        (
            "display.mode",
            "Resolution and refresh rate",
            "Display",
            "The mode an output is driven at.",
            &["resolution", "refresh", "hz", "mode", "1080p", "4k"],
        ),
        (
            "display.scale",
            "Scale",
            "Display",
            "How large everything is drawn on an output.",
            &[
                "zoom",
                "dpi",
                "hidpi",
                "scaling",
                "text size",
                "bigger",
                "smaller",
            ],
        ),
        (
            "display.rotation",
            "Rotation",
            "Display",
            "Turn an output's picture to match how the monitor stands.",
            &[
                "rotate",
                "orientation",
                "portrait",
                "landscape",
                "transform",
                "flip",
            ],
        ),
        (
            "desktop.wallpaper",
            "Picture for each display",
            "Desktop",
            "Give one display its own picture, sizing or background.",
            &[
                "per display",
                "per output",
                "each display",
                "second monitor",
                "portrait",
                "monitor picture",
            ],
        ),
        (
            "display.overscan",
            "Overscan",
            "Display",
            "Pull the picture in from edges a TV cuts off.",
            &[
                "calibrate",
                "calibration",
                "underscan",
                "cut off",
                "edges",
                "inset",
                "tv",
            ],
        ),
        (
            "network.wifi",
            "Wi-Fi",
            "Network",
            "The wireless link: scan, connect and disconnect.",
            &[
                "wifi", "wireless", "wlan", "ssid", "connect", "internet", "hotspot",
            ],
        ),
        (
            "network.saved",
            "Saved networks",
            "Network",
            "Networks this machine remembers, and forgetting them.",
            &["known networks", "forget", "profiles", "passwords", "remembered"],
        ),
        (
            "bluetooth",
            "Bluetooth devices",
            "Bluetooth",
            "Pair, connect and forget headphones, controllers and keyboards.",
            &[
                "bluetooth",
                "paired",
                "pair",
                "pair again",
                "headphones",
                "earbuds",
                "speaker",
                "controller",
                "keyboard",
                "forget",
            ],
        ),
        (
            "addons",
            "Add-ons",
            "Add-ons",
            "Optional packages, and the hooks they switch on.",
            &["addons", "extensions", "plugins", "packages", "hooks", "optional"],
        ),
        (
            "desktop.login-screen",
            "Login screen",
            "Desktop",
            "The picture, greeting and clock on this machine's login screen.",
            &[
                "login",
                "greeter",
                "sign in screen",
                "greeting",
                "clock",
                "welcome",
            ],
        ),
        (
            "desktop.lock-screen",
            "Lock screen",
            "Desktop",
            "Where the clock, the account line and the password field sit on your lock screen.",
            &[
                "lock",
                "lock screen",
                "locker",
                "idle",
                "password field",
                "unlock",
                "layout",
            ],
        ),
        (
            "system.startup",
            "Startup",
            "System",
            "What this computer shows between power-on and the login screen.",
            &[
                "boot",
                "boot menu",
                "startup",
                "splash",
                "startup messages",
                "console colours",
                "console colors",
                "grub",
                "limine",
                "bootloader",
                "power on",
                "quiet",
            ],
        ),
        (
            "accounts",
            "Accounts",
            "Accounts",
            "The Claude accounts a task can sign in as: add, sign in again, remove.",
            &[
                "claude",
                "account",
                "sign in",
                "login",
                "api key",
                "token",
                "secret store",
                "unlock",
            ],
        ),
        (
            "taskbar.widgets",
            "Widget editor",
            "Taskbar › Widgets",
            "Add, edit and order the bar's widgets, including your own commands.",
            &[
                "widgets",
                "custom widget",
                "add widget",
                "modules",
                "exec",
                "script",
                "order",
            ],
        ),
    ];
    HAND.iter()
        .map(|(path, label, crumb, doc, extra)| {
            SearchEntry::new(
                format!("{BESPOKE}{path}"),
                (*label).to_owned(),
                (*crumb).to_owned(),
                (*doc).to_owned(),
                extra.iter().map(|t| (*t).to_owned()).collect(),
            )
        })
        .collect()
}

/// Words people search with, and the words the settings use. A query word
/// matching a term on one side is also tried as every term on the other, so
/// the table reads in both directions. Terms are lowercase words joined by
/// single spaces — the same normal form a query is split into (`see through`
/// matches "see-through").
pub const SYNONYMS: &[(&[&str], &[&str])] = &[
    (&["mouse", "cursor"], &["pointer"]),
    (&["trackpad", "touch pad"], &["touchpad"]),
    (
        &[
            "transparent",
            "transparency",
            "translucent",
            "translucency",
            "dark",
            "frosted",
            "see through",
            "alpha",
        ],
        &["opacity", "blur", "glass"],
    ),
    // A screensaver is the lock screen first: "lock screen" is the phrase only
    // the lock timeout's label holds, so it leads that key's siblings.
    (
        &["screensaver", "screen saver", "away", "inactivity", "afk"],
        &["lock screen", "lock", "idle", "screen off"],
    ),
    // Sleep is suspend, which is now a setting of its own
    // (`idle.suspend-timeout-seconds`), not another word for locking.
    (&["sleep", "standby", "hibernate", "suspend to ram"], &["suspend"]),
    (
        &["bar", "panel", "dock", "menubar", "menu bar", "status bar"],
        &["taskbar"],
    ),
    (
        &[
            "start menu",
            "app menu",
            "apps menu",
            "search apps",
            "app search",
            "app launcher",
            "spotlight",
            "rofi",
            "dmenu",
        ],
        &["launcher"],
    ),
    (
        &[
            "wifi", "wi fi", "internet", "wireless", "wlan", "ethernet", "online",
        ],
        &["network"],
    ),
    (
        &[
            "hotkey",
            "hotkeys",
            "shortcut",
            "shortcuts",
            "keybind",
            "keybinds",
            "keybinding",
            "keybindings",
        ],
        &["bind", "binds"],
    ),
    (
        &[
            "resolution",
            "monitor",
            "monitors",
            "screen",
            "screens",
            "refresh rate",
        ],
        &["display", "output"],
    ),
    (
        &["corner", "corners", "radius", "round", "rounded"],
        &["rounding"],
    ),
    (
        &["speed", "fast", "faster", "slow", "slower", "sensitivity"],
        &["rate", "acceleration", "repeat"],
    ),
    (
        &["background", "backdrop", "desktop image", "desktop picture"],
        &["wallpaper"],
    ),
    (
        &["hints", "hint", "legend", "cheatsheet", "cheat sheet"],
        &["show controls", "key hints"],
    ),
    (&["kbd", "keys", "typing"], &["keyboard", "key"]),
    (&["colour", "colours"], &["color", "colors"]),
    (
        &["spacing", "padding", "margin", "margins", "space between"],
        &["gaps"],
    ),
    (&["tiling", "tile", "tiler"], &["layout"]),
    (
        &["transition", "transitions", "movement", "motion"],
        &["animations"],
    ),
    (&["outline", "frame"], &["border"]),
    (&["highlight", "halo"], &["glow"]),
    (&["darken", "fade", "faded"], &["dim"]),
    (
        &["reverse scroll", "invert scroll", "scroll direction", "inverted"],
        &["natural scroll"],
    ),
    (&["tap", "tapping"], &["tap to click"]),
    (&["palm", "palm rejection"], &["disable while typing", "dwt"]),
    (&["language", "keymap", "xkb"], &["keyboard layout", "kb layout"]),
    (
        &[
            "screenshot",
            "screenshots",
            "screen recording",
            "recording",
            "screen share",
            "screenshare",
        ],
        &["capture"],
    ),
    (&["copy paste", "paste", "clipboard manager"], &["clipboard"]),
    (&["x11", "xorg", "x server", "legacy apps"], &["xwayland"]),
    (&["gpu", "graphics card", "video card"], &["render device"]),
    (
        &["blue light", "warm", "evening", "eye strain", "flux"],
        &["night light"],
    ),
    (&["time", "date", "24 hour", "12 hour", "am pm"], &["clock"]),
    (
        &["system tray", "status icons", "applets", "indicators"],
        &["tray"],
    ),
    (&["music", "song", "player", "spotify"], &["now playing", "media"]),
    (&["sound", "audio", "speaker"], &["volume"]),
    (&["cpu", "ram", "memory", "resources"], &["system usage"]),
    (&["toasts", "alerts", "popups"], &["notifications"]),
    (&["quick settings", "action center"], &["control center"]),
    (&["hide", "autohide", "auto hide", "collapse"], &["fold"]),
    (&["extensions", "plugins", "addon"], &["add ons", "addons"]),
    (&["bt", "headphones", "earbuds", "pair"], &["bluetooth"]),
    (&["zoom", "dpi", "hidpi", "bigger"], &["scale"]),
    (&["rotate", "orientation", "portrait"], &["rotation"]),
    (&["calibrate", "underscan", "cut off"], &["overscan"]),
    (&["hover focus", "sloppy focus"], &["focus follows mouse"]),
    (&["window manager"], &["wm"]),
    (&["console", "shell", "terminal emulator"], &["terminal"]),
];

/// Rank `entries` against `query`: `(score, index into entries)`, best
/// first, at most `limit`. An empty query matches nothing.
pub fn search(entries: &[SearchEntry], query: &str, limit: usize) -> Vec<(f32, usize)> {
    search_with(entries, query, limit, &Store::default(), 0)
}

/// The most a frecent entry's score may be raised, as a share of itself. Kept
/// under the smallest gap between two relevance tiers (about 11%: infix to
/// abbreviation), so history settles near ties and never promotes a weaker
/// reading over a clearly better one.
const FRECENCY_BOOST: f32 = 0.05;

/// `search`, with `usage` (as of unix time `at`) nudging near ties. An entry
/// the query does not match is never listed however often it was opened.
pub fn search_with(
    entries: &[SearchEntry],
    query: &str,
    limit: usize,
    usage: &Store,
    at: u64,
) -> Vec<(f32, usize)> {
    let units = expand(&words(query));
    if units.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut hits: Vec<(f32, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let mut total = 0.0;
            for unit in &units {
                let s = unit
                    .iter()
                    .map(|alt| alt.factor * term_score(alt, &e.hay))
                    .fold(0.0, f32::max);
                if s <= 0.0 {
                    return None;
                }
                total += s;
            }
            // Saturating in the score, so the first few opens count most.
            let u = usage.score(&e.path, at);
            let boost = 1.0 + FRECENCY_BOOST * (u / (u + 1.0)) as f32;
            Some((total * boost, i))
        })
        .collect();
    hits.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| entries[a.1].label.len().cmp(&entries[b.1].label.len()))
            .then(a.1.cmp(&b.1))
    });
    // A strong hit makes the stragglers noise: "wifi" finds Wi-Fi, not
    // "WIndows › Focus & guIdes" as a scattered abbreviation.
    let floor = hits.first().map_or(0.0, |h| h.0 * RELATIVE_FLOOR);
    hits.retain(|h| h.0 >= floor);
    hits.truncate(limit);
    hits
}

/// The share of the best hit's score a result needs to be listed at all.
const RELATIVE_FLOOR: f32 = 0.25;

// Field weights.
const LABEL: f32 = 1.0;
const PATH: f32 = 0.85;
const EXTRA: f32 = 0.7;
const CRUMB: f32 = 0.55;
const DOC: f32 = 0.4;
/// Breadcrumb and label run together, for abbreviations only ("kbrep" →
/// "Keyboard › Key repeat rate").
const COMBO: f32 = 0.6;

// Tiers, best first.
const EXACT: f32 = 100.0;
const PREFIX: f32 = 85.0;
const WORD: f32 = 75.0;
const WORD_PREFIX: f32 = 60.0;
const INFIX: f32 = 45.0;
const ABBREV: f32 = 40.0;
const TYPO1: f32 = 32.0;
const TYPO2: f32 = 24.0;

// Synonym discounts: an exact table hit, and a loose one (the word is still
// being typed, a plural, or a typo of the table term).
const SYN: f32 = 0.8;
const SYN_LOOSE: f32 = 0.7;
/// Each later term on a synonym's side costs this much more, so the table's
/// order says which reading wins a tie.
const SYN_STEP: f32 = 0.05;
const SYN_FLOOR: f32 = 0.15;

/// A field, lowercased and split once at index time.
#[derive(Debug, Clone)]
struct Field {
    /// Words joined by single spaces.
    text: String,
    /// `text` with the spaces removed, so "wifi" finds "Wi-Fi".
    squashed: String,
    words: Vec<String>,
}

impl Field {
    fn new(s: &str) -> Self {
        let words = words(s);
        let text = words.join(" ");
        Field {
            squashed: words.concat(),
            text,
            words,
        }
    }
}

#[derive(Debug, Clone)]
struct Hay {
    /// Fields for the exact-to-infix tiers and typos, with their weights.
    direct: Vec<(Field, f32)>,
    /// Fields an abbreviation may be read from.
    abbrev: Vec<(Field, f32)>,
}

/// One way to read one query unit.
#[derive(Debug, Clone)]
struct Alt {
    term: String,
    factor: f32,
    /// Abbreviation and typo tiers apply: only to what the user typed, never
    /// to a synonym, which is already a real word.
    fuzzy: bool,
}

/// Lowercase alphanumeric runs.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn table_has(term: &str) -> bool {
    SYNONYMS
        .iter()
        .any(|(l, r)| l.iter().chain(r.iter()).any(|t| *t == term))
}

/// Group query words into units — a table phrase ("start menu") is one unit —
/// and give each its alternative readings.
fn expand(words: &[String]) -> Vec<Vec<Alt>> {
    let mut units = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let longest = (2..=3.min(words.len() - i))
            .rev()
            .map(|n| (n, words[i..i + n].join(" ")))
            .find(|(_, p)| table_has(p));
        let (n, term) = longest.unwrap_or_else(|| (1, words[i].clone()));
        units.push(alts_for(&term, n == 1));
        i += n;
    }
    units
}

fn alts_for(term: &str, fuzzy: bool) -> Vec<Alt> {
    let mut alts = vec![Alt {
        term: term.to_owned(),
        factor: 1.0,
        fuzzy,
    }];
    let mut add = |side: &[&str], base: f32| {
        for (k, t) in side.iter().enumerate() {
            let factor = (base - SYN_STEP * k as f32).max(base - SYN_FLOOR);
            match alts.iter_mut().find(|a| a.term == *t) {
                Some(a) => a.factor = a.factor.max(factor),
                None => alts.push(Alt {
                    term: (*t).to_owned(),
                    factor,
                    fuzzy: false,
                }),
            }
        }
    };
    // A misspelt or half-typed table term also reads as the term itself,
    // above its synonyms: "keybord" is "keyboard" before it is "typing".
    if fuzzy && term.len() >= 4 && !term.contains(' ') && !table_has(term) {
        for (lhs, rhs) in SYNONYMS {
            for t in lhs.iter().chain(rhs.iter()) {
                if *t != term && !t.contains(' ') && side_match(term, &[t]).is_some() {
                    add(&[t], SYN);
                }
            }
        }
    }
    for (lhs, rhs) in SYNONYMS {
        if let Some(m) = side_match(term, lhs) {
            add(rhs, m);
        }
        if let Some(m) = side_match(term, rhs) {
            add(lhs, m);
        }
    }
    alts
}

/// How well `term` names one of `side`'s terms: exactly, or loosely (still
/// being typed, a plural, a typo).
fn side_match(term: &str, side: &[&str]) -> Option<f32> {
    let mut best: Option<f32> = None;
    for t in side {
        let m = if *t == term {
            Some(SYN)
        } else if term.len() >= 4 && !term.contains(' ') && !t.contains(' ') {
            let typing = t.starts_with(term);
            let plural = t.len() >= 4 && term.starts_with(t) && term.len() - t.len() <= 2;
            let budget = typo_budget(term);
            let typo = budget > 0 && osa(term.as_bytes(), t.as_bytes()) <= budget;
            (typing || plural || typo).then_some(SYN_LOOSE)
        } else {
            None
        };
        best = match (best, m) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
    best
}

fn term_score(alt: &Alt, hay: &Hay) -> f32 {
    if alt.term.contains(' ') {
        phrase_score(&alt.term, hay)
    } else {
        word_score(&alt.term, hay, alt.fuzzy)
    }
}

/// A phrase scores as a whole where a field holds it, else as the mean of its
/// words, all of which must match.
fn phrase_score(phrase: &str, hay: &Hay) -> f32 {
    let whole = hay
        .direct
        .iter()
        .map(|(f, w)| direct(phrase, f) * w)
        .fold(0.0, f32::max);
    let mut sum = 0.0;
    let mut n = 0.0;
    for w in phrase.split(' ') {
        let s = word_score(w, hay, false);
        if s <= 0.0 {
            return whole;
        }
        sum += s;
        n += 1.0;
    }
    whole.max(sum / n)
}

fn word_score(term: &str, hay: &Hay, fuzzy: bool) -> f32 {
    let mut best = hay
        .direct
        .iter()
        .map(|(f, w)| direct(term, f) * w)
        .fold(0.0, f32::max);
    if !fuzzy || best >= ABBREV {
        return best;
    }
    if term.len() >= 3 {
        let a = hay
            .abbrev
            .iter()
            .map(|(f, w)| abbrev(term, f) * w)
            .fold(0.0, f32::max);
        best = best.max(a);
    }
    let budget = typo_budget(term);
    if best >= TYPO1 || budget == 0 {
        return best;
    }
    for (f, w) in &hay.direct {
        for word in &f.words {
            if word.len().abs_diff(term.len()) > budget {
                continue;
            }
            let d = osa(term.as_bytes(), word.as_bytes());
            if d <= budget {
                let tier = if d <= 1 { TYPO1 } else { TYPO2 };
                best = best.max(tier * w);
            }
        }
    }
    best
}

fn direct(term: &str, f: &Field) -> f32 {
    if f.text == term || f.squashed == term {
        EXACT
    } else if f.text.starts_with(term) || f.squashed.starts_with(term) {
        PREFIX
    } else if f.words.iter().any(|w| w == term) {
        WORD
    } else if f.words.iter().any(|w| w.starts_with(term)) {
        WORD_PREFIX
    } else if term.len() >= 3 && f.text.contains(term) {
        INFIX
    } else {
        0.0
    }
}

/// `term` as a subsequence of the field, starting at a word start. Scored up
/// to [`ABBREV`] by how many of its letters land on word starts, so "kbrep"
/// reads "Keyboard › Key repeat rate" over "Keyboard options".
fn abbrev(term: &str, f: &Field) -> f32 {
    let text = f.text.as_bytes();
    let t = term.as_bytes();
    let starts = [true, false]
        .into_iter()
        .filter_map(|prefer| subsequence(text, t, prefer))
        .max();
    match starts {
        Some(s) => ABBREV * (0.6 + 0.4 * s as f32 / t.len() as f32),
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_abyss_config::schema::{Owner, Ty, TABLE};
    use serde_json::{json, Value};

    /// The compositor's real schema, as the wire would deliver it.
    fn rows() -> Vec<Row> {
        TABLE
            .iter()
            .filter_map(|k| {
                let (ty, c) = match k.ty {
                    Ty::Bool => ("bool", Value::Null),
                    Ty::Int { min, max } => ("int", json!({ "min": min, "max": max })),
                    Ty::Float { min, max } => ("float", json!({ "min": min, "max": max })),
                    Ty::Str => ("string", Value::Null),
                    Ty::Enum(values) => ("enum", json!({ "values": values })),
                    Ty::Color => ("color", Value::Null),
                    Ty::StrList => ("string-list", Value::Null),
                    // Terminal-only types: abyss's table has none.
                    _ => ("string", Value::Null),
                };
                let file = match k.owner {
                    Owner::Abyss => "abyss",
                    Owner::Policy => "policy",
                    Owner::Terminal => "terminal",
                };
                Row::parse(&json!({
                    "path": k.path, "type": ty, "constraints": c, "file": file, "doc": k.doc,
                }))
            })
            .collect()
    }

    /// Every key the compositor's table declares and a page claims is a
    /// search result, with the group path in front of its place, and every
    /// page is a result of its own: nothing the sitemap draws is unfindable.
    #[test]
    fn every_placed_key_and_every_page_is_reachable_from_search() {
        let e = entries();
        for row in rows() {
            if crate::pane::place_for(&row.path).is_none() {
                continue;
            }
            let hit = e.iter().find(|x| x.path == row.path);
            let hit = hit.unwrap_or_else(|| panic!("{} is not indexed", row.path));
            assert!(
                crate::app::locate(&hit.path).is_some(),
                "{} is indexed but search cannot take you to it",
                row.path
            );
        }
        for page in crate::pane::Page::all() {
            let want = format!("{PAGE}{}", page.path());
            let hit = e
                .iter()
                .find(|x| x.path == want)
                .unwrap_or_else(|| panic!("{} has no entry of its own", page.path()));
            assert_eq!(crate::app::locate(&hit.path).map(|l| l.page), Some(page));
            // A page's crumb names its sidebar group, so a result says where it lives.
            if let Some(g) = page.section().group() {
                assert!(hit.breadcrumb.starts_with(g.title()), "{}", hit.breadcrumb);
            }
        }
    }

    #[test]
    fn a_page_is_found_by_its_name_and_a_setting_by_its_group_path() {
        let e = entries();
        assert_top3(&e, "wallpaper", "page:desktop/wallpaper");
        assert_top3(&e, "keyboard", "page:input/keyboard");
        let blur = e
            .iter()
            .find(|x| x.path == "decoration.blur.mode")
            .expect("blur mode");
        assert!(blur.breadcrumb.contains("Blur & glass"), "{}", blur.breadcrumb);
        assert!(blur.breadcrumb.ends_with("Blur"), "{}", blur.breadcrumb);
    }

    fn entries() -> Vec<SearchEntry> {
        let mut e = index(&rows(), crate::search_ui::place);
        // These tests rank the compositor's keys; Terminal's have their own.
        e.retain(|x| !x.path.starts_with(TERMINAL));
        e
    }

    #[test]
    fn terminal_keys_are_found() {
        let e = index(&rows(), crate::search_ui::place);
        assert_top3(&e, "scrollback lines", "term:scrollback.lines");
    }

    fn top<'e>(entries: &'e [SearchEntry], q: &str, n: usize) -> Vec<&'e str> {
        search(entries, q, n)
            .into_iter()
            .map(|(_, i)| entries[i].path.as_str())
            .collect()
    }

    fn assert_top3(entries: &[SearchEntry], q: &str, want: &str) {
        let got = top(entries, q, 3);
        assert!(
            got.contains(&want),
            "{q:?} gave {got:?}, wanted {want} in the top 3"
        );
    }

    #[test]
    fn the_brief_queries_find_their_keys() {
        let e = entries();
        assert_top3(&e, "mouse speed", "input.accel-profile");
        assert_top3(&e, "trasnparency", "decoration.active-opacity");
        assert_top3(&e, "start menu", "launcher.style");
        assert_top3(&e, "wallpaper", "wallpaper.path");
        assert_top3(&e, "kbd repeat", "input.repeat-rate");
        assert_top3(&e, "corner radius", "decoration.rounding");
        assert_top3(&e, "wifi", "pane:network.wifi");
        assert!(
            !top(&e, "wifi", LIMIT)
                .iter()
                .any(|p| p.starts_with("general.drop")),
            "{:?}",
            top(&e, "wifi", LIMIT)
        );
        assert_top3(&e, "show controls", "ui.show-key-hints");
    }

    #[test]
    fn wallpaper_fills_the_top_with_wallpaper_keys() {
        let e = entries();
        let got = top(&e, "wallpaper", 3);
        // The page itself leads; the keys on it fill the rest.
        assert_eq!(got[0], "page:desktop/wallpaper", "{got:?}");
        assert!(got[1..].iter().all(|p| p.starts_with("wallpaper.")), "{got:?}");
    }

    #[test]
    fn an_abbreviation_reads_across_the_breadcrumb() {
        let e = entries();
        assert_eq!(top(&e, "kbrep", 1), ["input.repeat-rate"]);
    }

    #[test]
    fn a_misspelt_table_term_beats_its_synonyms() {
        let e = entries();
        // Pages are results too ("Keyboard" leads); the keys are what is ranked.
        let hits: Vec<&str> = top(&e, "keybord", 12)
            .into_iter()
            .filter(|p| !p.starts_with(PAGE))
            .take(3)
            .collect();
        assert!(
            hits.iter()
                .all(|p| p.starts_with("input.") && *p != "input.touchpad.disable-while-typing"),
            "{hits:?}"
        );
    }

    #[test]
    fn typos_are_forgiven_by_word_length() {
        let e = entries();
        // Seven letters or more: two edits.
        assert_top3(&e, "keybaord layout", "input.kb-layout");
        assert_top3(&e, "wallpapre", "wallpaper.path");
        // Four to six: one.
        assert_top3(&e, "gloq", "decoration.glow.active");
        // Under four: none.
        assert!(top(&e, "xqz", 3).is_empty());
    }

    #[test]
    fn exact_beats_prefix_beats_typo() {
        let e = entries();
        let score = |q: &str, path: &str| {
            let i = e.iter().position(|x| x.path == path).unwrap();
            search(&e, q, e.len())
                .into_iter()
                .find(|&(_, j)| j == i)
                .map(|(s, _)| s)
                .unwrap_or(0.0)
        };
        let exact = score("rounding", "decoration.rounding");
        let prefix = score("roun", "decoration.rounding");
        let typo = score("rounidng", "decoration.rounding");
        assert!(
            exact > prefix && prefix > typo && typo > 0.0,
            "{exact} {prefix} {typo}"
        );
    }

    #[test]
    fn every_word_must_match() {
        let e = entries();
        assert!(top(&e, "wifi zzzzzzzz", 3).is_empty());
        assert!(top(&e, "", 3).is_empty());
        assert!(top(&e, "  -- ", 3).is_empty());
    }

    #[test]
    fn synonyms_read_both_ways() {
        let e = entries();
        assert_top3(&e, "trackpad tap", "input.touchpad.tap-to-click");
        // The Lock screen page (layout) is now a match too, ahead of the key: the
        // timeout stays in the first five.
        assert!(top(&e, "screensaver", 5).contains(&"idle.lock-timeout-seconds"));
        assert_top3(&e, "suspend", "idle.suspend-timeout-seconds");
        assert_top3(&e, "sleep", "idle.suspend-timeout-seconds");
        assert_top3(&e, "standby", "idle.suspend-timeout-seconds");
        let dock: Vec<_> = search(&e, "dock", 12)
            .into_iter()
            .filter(|&(_, i)| !e[i].path.starts_with(PAGE))
            .take(3)
            .collect();
        assert!(
            dock.len() == 3 && dock.iter().all(|&(_, i)| e[i].breadcrumb.starts_with("Taskbar")),
            "{:?}",
            dock.iter().map(|&(_, i)| &e[i].path).collect::<Vec<_>>()
        );
        assert_top3(&e, "resolution", "pane:display.mode");
        assert_top3(&e, "background color", "wallpaper.color");
        // The settings word finds the user's word too.
        assert_top3(&e, "hints", "ui.show-key-hints");
    }

    #[test]
    fn enum_values_are_searchable() {
        let e = entries();
        assert_top3(&e, "liquid glass", "decoration.blur.mode");
        assert_top3(&e, "dwindle", "general.layout");
    }

    #[test]
    fn bespoke_entries_are_indexed_once_each() {
        let e = entries();
        let hand: Vec<_> = e.iter().filter(|x| x.is_bespoke()).map(|x| &x.path).collect();
        assert_eq!(hand.len(), bespoke().len());
        assert_top3(&e, "overscan", "pane:display.overscan");
        assert_top3(&e, "bluetooth", "pane:bluetooth");
        assert_top3(&e, "plugins", "pane:addons");
        assert_top3(&e, "custom widget", "pane:taskbar.widgets");
        assert_top3(&e, "api key", "pane:accounts");
    }

    #[test]
    fn synonym_terms_are_in_query_normal_form() {
        for (l, r) in SYNONYMS {
            for t in l.iter().chain(r.iter()) {
                assert_eq!(words(t).join(" "), *t, "table term {t:?} is not normalised");
            }
        }
    }

    /// A key's own keyword that is also a synonym-table term would be read
    /// twice, at two weights, and the table's reading would decide the tie.
    #[test]
    fn key_keywords_are_not_synonym_terms() {
        for m in ec_abyss_config::meta::META {
            for k in m.keywords {
                assert!(!table_has(k), "{}: keyword {k:?} is already in SYNONYMS", m.path);
            }
        }
    }

    /// Every indexed schema row carries the label and keywords the
    /// presentation table gives it.
    #[test]
    fn indexed_rows_read_from_the_presentation_table() {
        let e = entries();
        for m in ec_abyss_config::meta::META {
            let Some(x) = e.iter().find(|x| x.path == m.path) else {
                continue;
            };
            assert_eq!(x.label, m.label, "{}", m.path);
            for k in m.keywords {
                assert!(
                    x.extra_terms.iter().any(|t| t == k),
                    "{}: {k:?} not indexed",
                    m.path
                );
            }
        }
    }

    #[test]
    fn osa_counts_a_transposition_as_one() {
        assert_eq!(osa(b"trasnparency", b"transparency"), 1);
        assert_eq!(osa(b"kitten", b"sitting"), 3);
        assert_eq!(osa(b"", b"abc"), 3);
        assert_eq!(osa(b"same", b"same"), 0);
    }

    /// Per-keystroke cost over the whole index. Generous so a debug build on
    /// a loaded machine passes; a release build runs each keystroke in well
    /// under a millisecond.
    #[test]
    fn a_keystroke_is_cheap() {
        let e = entries();
        let typed = "keybaord repeat rate";
        let start = std::time::Instant::now();
        let mut n = 0u32;
        for _ in 0..5 {
            for end in 1..=typed.len() {
                std::hint::black_box(search(&e, &typed[..end], LIMIT));
                n += 1;
            }
        }
        let per = start.elapsed() / n;
        assert!(
            per < std::time::Duration::from_millis(25),
            "{per:?} per keystroke"
        );
    }

    fn plain(path: &str, label: &str) -> SearchEntry {
        SearchEntry::new(
            path.into(),
            label.into(),
            "Windows".into(),
            String::new(),
            Vec::new(),
        )
    }

    fn order(e: &[SearchEntry], q: &str, usage: &Store) -> Vec<String> {
        search_with(e, q, 8, usage, 0)
            .into_iter()
            .map(|(_, i)| e[i].path.clone())
            .collect()
    }

    #[test]
    fn history_settles_a_near_tie() {
        let e = [
            plain("a.width", "Border width"),
            plain("a.radius", "Border radius"),
        ];
        assert_eq!(order(&e, "border", &Store::default()), ["a.width", "a.radius"]);
        let mut usage = Store::default();
        usage.record_at("a.radius", 0);
        assert_eq!(order(&e, "border", &usage), ["a.radius", "a.width"]);
    }

    #[test]
    fn a_clearly_better_tier_beats_any_history() {
        // "bord" is a prefix of one label and only a word prefix of the other.
        let e = [plain("a.border", "Border"), plain("a.blue", "Blue border")];
        let mut usage = Store::default();
        for _ in 0..10_000 {
            usage.record_at("a.blue", 0);
        }
        assert_eq!(order(&e, "bord", &usage), ["a.border", "a.blue"]);
    }

    #[test]
    fn history_never_adds_a_non_match() {
        let e = [plain("a.width", "Border width"), plain("a.vol", "Volume level")];
        let mut usage = Store::default();
        usage.record_at("a.vol", 0);
        assert_eq!(order(&e, "border", &usage), ["a.width"]);
    }

    #[test]
    fn widget_rounding_is_found_by_its_everyday_names() {
        let e = [
            plain("bar.rounding", "Corner radius"),
            plain("bar.widgets.rounding", "Corner radius"),
        ];
        for q in ["widget corner radius", "widget rounding", "widgets radius"] {
            assert_eq!(
                order(&e, q, &Store::default()).first().map(String::as_str),
                Some("bar.widgets.rounding"),
                "{q}"
            );
        }
    }

    #[test]
    fn the_plain_search_is_the_empty_history_search() {
        let e = entries();
        assert_eq!(
            search(&e, "rounding", 8),
            search_with(&e, "rounding", 8, &Store::default(), 0)
        );
    }
}
