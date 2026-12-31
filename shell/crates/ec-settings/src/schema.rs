// SPDX-License-Identifier: AGPL-3.0-only
//! The schema as it arrives on the wire, and the control each type maps to.
//!
//! Everything here is driven by `get_config {schema: true}` (COMP-13 §2).
//! There is deliberately no hand-written list of config keys in this crate —
//! a key the compositor grows shows up here on the next connect, and
//! `tests/coverage.rs` fails if this module has nothing to render it with.

use std::borrow::Cow;

use serde_json::Value;

/// Which file owns a key. The wire has no `owner` field; the `"file"` string
/// is the owner, and `policy` means this app may display but never write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum File {
    Abyss,
    Policy,
}

impl File {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "abyss" => Some(Self::Abyss),
            "policy" => Some(Self::Policy),
            _ => None,
        }
    }
}

/// The widget a key is edited with. Chosen from the declared type alone, so
/// the mapping is total over the schema and testable without a compositor.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// `bool`
    Toggle,
    /// `int` / `float` with bounds. `drag_max` is the slider's own drag span
    /// — absent for every key but the handful whose true `max` is far wider
    /// than its meaningful precision (`general.gaps-in`, `decoration.rounding`,
    /// `idle.dpms-timeout-seconds`, …), where it keeps a drag fine-grained
    /// while a typed value still reaches `max`. `None` falls back to `max`.
    Slider {
        min: f64,
        max: f64,
        integral: bool,
        drag_max: Option<f64>,
    },
    /// `enum` with few enough variants to lay out side by side
    Segmented(Vec<String>),
    /// `enum` with too many variants for pills
    Dropdown(Vec<String>),
    /// `string` / `color` — validated per keystroke, written on commit
    Text { color: bool },
    /// `string-list` — shown, not edited. `set_config_value` v1 writes one
    /// scalar at a dotted path, so a list needs the node editor that the
    /// bind/windowrule work brings. Displayed read-only rather than hidden:
    /// never hide that a setting exists.
    List,
}

/// Above this many variants an enum gets a dropdown instead of pills.
const MAX_PILLS: usize = 4;

/// The one type-to-widget mapping in the app. Keyed on the wire spelling from
/// `ty_json` (`config_rpc.rs`) so the runtime path and the coverage test agree
/// by construction instead of by a comment asking them to.
pub fn control_for(ty: &str, constraints: &Value) -> Option<Control> {
    let num = |integral: bool| {
        let min = constraints.get("min")?.as_f64()?;
        let max = constraints.get("max")?.as_f64()?;
        let drag_max = constraints.get("drag-max").and_then(Value::as_f64);
        Some(Control::Slider {
            min,
            max,
            integral,
            drag_max,
        })
    };
    match ty {
        "bool" => Some(Control::Toggle),
        "int" => num(true),
        "float" => num(false),
        "string" => Some(Control::Text { color: false }),
        "color" => Some(Control::Text { color: true }),
        "string-list" => Some(Control::List),
        "enum" => {
            let values: Vec<String> = constraints
                .get("values")?
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<_>>()?;
            if values.is_empty() {
                None
            } else if values.len() <= MAX_PILLS {
                Some(Control::Segmented(values))
            } else {
                Some(Control::Dropdown(values))
            }
        }
        _ => None,
    }
}

/// How an enum value reads on its pill. The wire spelling is a config token
/// (`cell`), right for `abyss.kdl` and wrong for a person, so the few that do
/// not read as themselves get a display form here. Keyed on the value, not on
/// a key path: this is not a key list, and a value with no entry — every value
/// the compositor grows later — reads as itself.
pub fn value_label(value: &str) -> &str {
    match value {
        // `bar.popup-anchor`: the chip is what the user clicked, so "cell"
        // is named after it. `pointer` reads the same way for
        // `floating-placement`, which shares the spelling.
        "cell" => "below chip",
        "pointer" => "at pointer",
        // `general.layout`: radiant is the default, dwindle the classic
        // tiler it replaced. The wire still carries the bare token.
        "radiant" => "Radiant (Default)",
        "dwindle" => "Dwindle Classic",
        "master" => "Master",
        // `mode`: what each level adds, in the words COMP-17 §2 uses.
        "wm" => "WM",
        "hybrid" => "Hybrid",
        // `misc.gpu-mode`, which shares `hybrid` with `mode`.
        "integrated" => "Integrated",
        "dedicated" => "Dedicated",
        "de" => "Desktop",
        // Component slots: the ids are program names and read as themselves;
        // only the opt-out needs a word.
        "none" => "None",
        // `launcher.style`: `menu` is the bar's start menu. `centered`
        // is left as itself — `floating-placement` spells it the same.
        "menu" => "start menu",
        // `decoration.blur.mode`: what is drawn behind translucency. `glass`
        // is the refracting bevel, which people know by its product name.
        "off" => "Off",
        "blur" => "Blur",
        "frost" => "Frost",
        "glass" => "Liquid Glass",
        // `updates.notify`.
        "daily" => "Daily",
        "weekly" => "Weekly",
        "monthly" => "Monthly",
        other => other,
    }
}

/// `general.color-scheme`, the one key whose values are sentence-cased on the
/// pills: Dark, Light, Auto.
pub const COLOR_SCHEME: &str = "general.color-scheme";

/// The auto schedule's two times: they apply only while the scheme is `auto`.
pub const SCHEDULE: [&str; 2] = ["general.light-from", "general.dark-from"];

/// The `theme-dark` / `theme-light` names.
pub const THEMES: [&str; 2] = ["general.theme-dark", "general.theme-light"];

/// A scheme value as its pill reads.
pub fn scheme_label(value: &str) -> &str {
    match value {
        "dark" => "Dark",
        "light" => "Light",
        "auto" => "Auto",
        other => other,
    }
}

/// What the scheme setting does, shown beneath it.
pub fn scheme_blurb(value: &str) -> &'static str {
    match value {
        "dark" => "The warm-black desktop, always.",
        "light" => "The bright frosted desktop, always.",
        _ => "Dark and light by the time of day, at the hours set in Blur & glass. No location is used.",
    }
}

/// What an interaction mode gives you, in plain words, shown beneath the
/// `mode` control. The pills stay short; the meaning lives here.
pub fn mode_blurb(value: &str) -> Option<&'static str> {
    match value {
        "wm" => Some("Tiling with a workspaces bar only."),
        "hybrid" => Some("The bar also shows window chips, the tray and the clock."),
        "de" => Some("Hybrid, plus desktop icons, window titlebars, snapping and the Overview."),
        _ => None,
    }
}

/// What each blur mode draws, shown beneath `decoration.blur.mode`. Which of
/// the rows beneath apply is said by dimming the rest (`moded`), not here.
pub fn blur_blurb(value: &str) -> Option<&'static str> {
    match value {
        "off" => Some("Translucent surfaces show the desktop behind them unblurred."),
        "blur" => Some("A plain blur of whatever is behind."),
        "frost" => Some("Blur with a tint and fine grain."),
        "glass" => Some("Blur bent through a rounded bevel, with a rim light."),
        _ => None,
    }
}

/// The node whose `mode` key decides which of its other keys apply.
pub const BLUR: &str = "decoration.blur";

/// The `decoration.blur` sub-node that tints glass against its backdrop.
const ADAPTIVE: &str = "adaptive";

/// Its switch and its strength: the strength is dimmed while the switch is off.
pub const ADAPTIVE_ENABLED: &str = "decoration.blur.adaptive.enabled";
pub const ADAPTIVE_STRENGTH: &str = "decoration.blur.adaptive.strength";

/// The fixed line shown beneath a key's row, from the compositor's
/// presentation table (`ec_abyss_config::meta`). Value-dependent lines
/// ([`mode_blurb`], [`blur_blurb`], …) are not data and stay here.
pub fn caption(path: &str) -> Option<&'static str> {
    ec_abyss_config::meta::get(path).and_then(|m| m.caption)
}

/// A group name as a card's title: its first letter up (`colour scheme` is
/// "Colour scheme"). `None` for an unnamed group.
pub fn group_title(group: &str) -> Option<String> {
    let mut chars = group.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// The card a key sits in: its group, unless this page splits that group
/// further. The Layout page's one group of fourteen settings is three topics
/// to a person (how windows tile, the desktops, the corners), and a long card
/// with no break is what a settings list reads as at its worst.
pub fn card(path: &str, group: &'static str) -> &'static str {
    match path {
        "general.layout"
        | "general.floating-placement"
        | "general.snap"
        | "general.snap-distance"
        | "general.edge-tile"
        | "general.edge-tile-distance" => "tiling & snapping",
        "general.desktop-rows" | "general.desktop-wrap" => "desktops",
        p if p.starts_with("general.hot-corner") => "hot corners",
        _ => group,
    }
}

/// The one line under a group's title when its page shows several cards.
/// Keyed by the page's path and the group, because a group name repeats
/// across pages (`keybinds`, `search`). Presentation only: a missing row is a
/// card with no caption, never a missing setting.
pub fn group_caption(page: &str, group: &str) -> Option<&'static str> {
    Some(match (page, group) {
        ("effects/blur-glass", "colour scheme") => {
            "Light, dark or automatic, and the accent every app shares."
        }
        ("effects/blur-glass", "blur") => "The material drawn behind translucent windows.",
        ("effects/blur-glass", "surface") => "How much tint windows and their cards carry.",
        ("effects/shadow-glow", "shadow") => "Depth under windows.",
        ("effects/shadow-glow", "glow") => "The light on the active window.",
        ("windows/layout", "tiling & snapping") => "How windows tile, snap to edges and open when floating.",
        ("windows/layout", "desktops") => "The grid of desktops, and whether it wraps around.",
        ("windows/layout", "hot corners") => "What a corner of the screen does when the pointer rests in it.",
        ("windows/focus-guides", "focus") => "Which window takes the keys, and where the pointer goes.",
        ("windows/focus-guides", "new windows") => "What a window does when it opens.",
        ("windows/focus-guides", "drag guides") => "The outlines shown while a window is dragged.",
        ("system/rendering", "graphics") => "Which GPU draws which apps.",
        ("system/rendering", "rendering") => "The render device, and how frames reach the screen.",
        ("system/general", "general") => "Hints and behaviour across the desktop.",
        ("system/general", "search") => "What Settings search remembers about you.",
        ("privacy", "capture") => "Who may record the screen, and how you are told.",
        ("privacy", "clipboard") => "Apps that may read the clipboard in the background.",
        ("privacy", "input method") => "Apps that may act as an input method.",
        ("privacy", "input scripting") => "Whether programs may type for you.",
        ("privacy", "virtual pointer") => "Apps that may move the pointer.",
        ("oracle-eyes/model-capture", "model") => "The command that answers.",
        ("oracle-eyes/model-capture", "timing") => "How long it waits, and how long answers stay.",
        ("oracle-eyes/model-capture", "keybinds") => "Keys while an answer is open.",
        ("oracle-eyes/model-capture", "debug") => "Diagnostics for the add-on's author.",
        _ => return None,
    })
}

/// Settings most people never change: tucked behind a page's "Advanced"
/// expander, still searchable, and opened by a search jump or when the page
/// holds nothing else. Presentation only; the keys and their pages are the
/// compositor's (`ec_abyss_config::meta`).
pub const ADVANCED: &[&str] = &[
    "general.edge-tile-distance",
    "general.hot-corner-dwell",
    "general.hot-corner-cooldown",
    "general.drop-edge-band",
    "decoration.blur.passes",
    "misc.render-device",
    "render.direct-scanout",
    "misc.secondary-compositing",
    "input.kb-options",
    "idle.lock-command",
    "oracle-eyes.timeout-ms",
    "oracle-eyes.auto-interval-ms",
    "oracle-eyes.hold-ms",
    "oracle-eyes.debug",
    "setup.complete",
    "setup.pending-preset",
];

pub fn is_advanced(path: &str) -> bool {
    ADVANCED.contains(&path)
}

/// The value of a node's `mode` key that turns the node off: nothing under
/// it applies.
const MODE_OFF: &str = "off";

/// Which of a moded node's `modes` the key at `path` applies to, or `None`
/// for a key outside `node` and for the `mode` key itself.
///
/// Read from the path alone: a key in a sub-node named for a mode
/// (`decoration.blur.frost.tint`) tunes that mode only, and a key directly
/// under the node (`decoration.blur.size`) tunes every mode but off. A key the
/// compositor grows in either place is placed and dimmed with no change here.
pub fn moded<'m>(node: &str, path: &str, modes: &'m [String]) -> Option<Vec<&'m str>> {
    let rest = path.strip_prefix(node)?.strip_prefix('.')?;
    if rest == "mode" {
        return None;
    }
    // Adaptive glass reads the backdrop under any blurred material, so it is
    // tuned like a key directly under the node, not like a mode's own.
    let sub = rest
        .split_once('.')
        .map(|(sub, _)| sub)
        .filter(|sub| *sub != ADAPTIVE);
    Some(
        modes
            .iter()
            .map(String::as_str)
            .filter(|m| match sub {
                Some(sub) => *m == sub,
                None => *m != MODE_OFF,
            })
            .collect(),
    )
}

/// The idle keys in the order the stages happen to a person: the screen
/// locks, the display goes dark, the machine suspends, then the two keys
/// that say how locking is done. The schema lists them in the order they were
/// added. A path with no place here (an `idle.*` key the compositor grows
/// later) sorts after these, in schema order.
pub const IDLE_ORDER: [&str; 5] = [
    IDLE_LOCK,
    IDLE_DPMS,
    IDLE_SUSPEND,
    IDLE_LOCK_FIRST,
    IDLE_LOCK_COMMAND,
];
pub const IDLE_LOCK: &str = "idle.lock-timeout-seconds";
pub const IDLE_DPMS: &str = "idle.dpms-timeout-seconds";
pub const IDLE_SUSPEND: &str = "idle.suspend-timeout-seconds";
pub const IDLE_LOCK_FIRST: &str = "idle.lock-before-suspend";
pub const IDLE_LOCK_COMMAND: &str = "idle.lock-command";

/// Where an `idle.*` key sorts within its group (see [`IDLE_ORDER`]), or
/// `None` for a key outside `idle`.
pub fn idle_rank(path: &str) -> Option<usize> {
    path.starts_with("idle.").then(|| {
        IDLE_ORDER
            .iter()
            .position(|p| *p == path)
            .unwrap_or(IDLE_ORDER.len())
    })
}

/// Seconds as a person reads a wait: `45 s`, `5 min`, `1 h 30 min`.
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h} h"));
    }
    if m > 0 {
        parts.push(format!("{m} min"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(format!("{s} s"));
    }
    parts.join(" ")
}

/// What the idle setting at `path` amounts to now, shown beneath its row.
/// `secs` is the row's own timeout (unset reads 0), `lock_first` is
/// `idle.lock-before-suspend` and `has_locker` whether `idle.lock-command`
/// is set. A timeout of 0 says "never" in words, since the field shows 0.
pub fn idle_blurb(path: &str, secs: u64, lock_first: bool, has_locker: bool) -> Option<String> {
    let after = duration(secs);
    Some(match path {
        IDLE_LOCK if secs == 0 => "Never: the screen does not lock on its own.".into(),
        IDLE_LOCK if !has_locker => {
            format!("Would lock after {after} without input, but no lock command is set below.")
        }
        IDLE_LOCK => format!("Locks after {after} without input."),
        IDLE_DPMS if secs == 0 => "Never: the screen stays on.".into(),
        IDLE_DPMS => format!("Turns the screen off after {after} without input."),
        IDLE_SUSPEND if secs == 0 => "Never: the machine does not suspend on its own.".into(),
        IDLE_SUSPEND if lock_first && !has_locker => {
            "Never: suspending waits for the screen to lock, and no lock command is set.".into()
        }
        IDLE_SUSPEND if lock_first => {
            format!("Suspends after {after} without input, once the screen has locked.")
        }
        IDLE_SUSPEND => format!("Suspends after {after} without input, without locking first."),
        IDLE_LOCK_FIRST => "Suspend waits for the screen to lock. If it has not locked within 10 s, \
             the machine stays awake."
            .into(),
        IDLE_LOCK_COMMAND => {
            "Runs at the lock timeout and before an idle suspend. Without one, nothing locks.".into()
        }
        _ => return None,
    })
}

/// A `color` value as the wire spells it — `#rrggbb` or `#rrggbbaa` — as
/// red, green, blue and alpha bytes. Anything else is `None`: the swatch is
/// then left out, and the field beside it still says what is wrong.
pub fn rgba(value: &str) -> Option<[u8; 4]> {
    let hex = value.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([
        byte(0)?,
        byte(2)?,
        byte(4)?,
        if hex.len() == 8 { byte(6)? } else { 255 },
    ])
}

/// The inverse of [`rgba`]: `#rrggbb`, or `#rrggbbaa` when `alpha` — the
/// spelling the compositor takes back. Lower-case, as the config writes it.
pub fn hex(rgba: [u8; 4], alpha: bool) -> String {
    let [r, g, b, a] = rgba;
    if alpha {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// A kebab-case config token as a person reads it: hyphens become spaces and
/// the first letter is capitalised. Nothing else changes, so `gaps-in` is
/// "Gaps in" and an acronym the token already spells in capitals keeps them.
pub fn sentence_case(token: &str) -> String {
    let spaced = token.replace('-', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => spaced,
    }
}

/// One row of `{"keys": [...]}`.
#[derive(Debug, Clone)]
pub struct Row {
    pub path: String,
    pub file: File,
    pub value: Value,
    pub default: Value,
    pub source: Option<String>,
    pub readable: bool,
    pub writable: bool,
    pub doc: String,
    /// True when a change only takes effect after a compositor restart.
    pub needs_restart: bool,
    /// `"pending"` or `"approved"` on a key the compositor withholds until
    /// the owner approves a change (`oracle-eyes.model-command`); `None` on
    /// every other key.
    pub approval: Option<String>,
    pub control: Control,
}

impl Row {
    /// Parse one row of a `schema: true` reply. Returns `None` for a row this
    /// build has no control for, so an older settings app talking to a newer
    /// compositor degrades to "that key is missing" rather than panicking.
    pub fn parse(v: &Value) -> Option<Self> {
        let ty = v.get("type")?.as_str()?;
        let constraints = v.get("constraints").unwrap_or(&Value::Null);
        let path = v.get("path")?.as_str()?.to_owned();
        Some(Row {
            path: path.clone(),
            file: File::parse(v.get("file")?.as_str()?)?,
            value: v.get("value").cloned().unwrap_or(Value::Null),
            default: v.get("default").cloned().unwrap_or(Value::Null),
            source: v.get("source").and_then(Value::as_str).map(str::to_owned),
            readable: v.get("readable").and_then(Value::as_bool).unwrap_or(false),
            writable: v.get("writable").and_then(Value::as_bool).unwrap_or(false),
            doc: v
                .get("doc")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            needs_restart: v.get("reload").and_then(Value::as_str) == Some("restart"),
            approval: v.get("approval").and_then(Value::as_str).map(str::to_owned),
            // The accent is a string on the wire but a colour to a person:
            // swatch, picker, hex field.
            control: if path == crate::accent::KEY {
                Control::Text { color: true }
            } else {
                control_for(ty, constraints)?
            },
        })
    }

    /// The row label: the key's own in the compositor's presentation table
    /// (`ec_abyss_config::meta`), or, for a key that table does not know (one
    /// a newer compositor grew), the last segment of the path in sentence case
    /// (`focus-follows-mouse` reads "Focus follows mouse").
    pub fn label(&self) -> Cow<'_, str> {
        match ec_abyss_config::meta::get(&self.path) {
            Some(m) => Cow::Borrowed(m.label),
            None => Cow::Owned(sentence_case(self.path.rsplit('.').next().unwrap_or(&self.path))),
        }
    }

    /// Policy-owned keys are read-only here by construction, not by a check at
    /// the point of writing: editing them requires the policy editor.
    pub fn locked(&self) -> bool {
        self.file == File::Policy || !self.writable
    }

    /// The value as a display string.
    pub fn display(&self) -> String {
        match &self.value {
            Value::Null => "—".into(),
            Value::Bool(b) => b.to_string(),
            Value::String(s) => s.clone(),
            Value::Array(a) => {
                if a.is_empty() {
                    "—".into()
                } else {
                    a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
                }
            }
            other => other.to_string(),
        }
    }

    /// The value as a text field holds it: an unset or empty value is an
    /// empty field, never [`Row::display`]'s dash, which would be typed into.
    pub fn text(&self) -> String {
        match &self.value {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            _ => self.display(),
        }
    }

    /// A string list as one line to edit, words split on spaces — or `None`
    /// if any word holds whitespace itself, which a space-split field could
    /// not give back. Such a list stays read-only rather than be mangled.
    pub fn argv_text(&self) -> Option<String> {
        argv_text(&self.value)
    }

    pub fn as_bool(&self) -> bool {
        self.value.as_bool().unwrap_or(false)
    }

    pub fn as_f64(&self) -> f64 {
        self.value.as_f64().unwrap_or(0.0)
    }

    /// The key this one follows while unset: `general.gaps-in-vertical`
    /// mirrors `general.gaps-in` until it is given a value of its own. Read
    /// from the shape the schema gives such a key (an `-vertical` twin whose
    /// default is unset), not from a list kept here.
    pub fn mirror_of(&self) -> Option<&str> {
        self.path
            .strip_suffix("-vertical")
            .filter(|_| self.default.is_null())
    }

    /// The unit a number is in, when its doc names one. Every length in the
    /// compositor's schema is documented as "logical px".
    pub fn unit(&self) -> Option<&'static str> {
        match self.path.as_str() {
            "night-light.temperature" => return Some("K"),
            "night-light.dim" => return Some("%"),
            _ => {}
        }
        self.doc.contains("logical px").then_some("px")
    }
}

/// See [`Row::argv_text`]. `null` (unset, or withheld until approved) is an
/// empty line.
pub fn argv_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => Some(String::new()),
        Value::Array(a) => {
            let words = a.iter().map(Value::as_str).collect::<Option<Vec<&str>>>()?;
            if words
                .iter()
                .any(|w| w.is_empty() || w.chars().any(char::is_whitespace))
            {
                return None;
            }
            Some(words.join(" "))
        }
        _ => None,
    }
}

/// A typed argv line as the JSON array `set_config_value` takes for a
/// string-list key.
pub fn argv_value(text: &str) -> Value {
    Value::Array(
        text.split_whitespace()
            .map(|w| Value::String(w.to_owned()))
            .collect(),
    )
}

/// Parse a whole `get_config` reply, dropping rows this build cannot render.
pub fn parse_keys(reply: &Value) -> Vec<Row> {
    reply
        .get("keys")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(Row::parse).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_argv_round_trips_through_its_line_unless_a_word_has_a_space() {
        let v = json!(["claude", "--model", "sonnet"]);
        let line = argv_text(&v).expect("editable");
        assert_eq!(line, "claude --model sonnet");
        assert_eq!(argv_value(&line), v);
        assert_eq!(argv_text(&json!(["sh", "-c", "a b"])), None);
        assert_eq!(argv_text(&Value::Null).as_deref(), Some(""));
    }

    #[test]
    fn enum_width_picks_pills_or_dropdown() {
        let pills = control_for("enum", &json!({"values": ["a", "b"]}));
        assert!(matches!(pills, Some(Control::Segmented(_))));
        let many: Vec<String> = (0..MAX_PILLS + 1).map(|i| i.to_string()).collect();
        assert!(matches!(
            control_for("enum", &json!({ "values": many })),
            Some(Control::Dropdown(_))
        ));
    }

    #[test]
    fn an_unset_vertical_twin_mirrors_its_key_and_lengths_are_px() {
        let row = |path: &str, default: Value, doc: &str| {
            Row::parse(&json!({
                "path": path, "file": "abyss", "type": "int",
                "constraints": { "min": 0, "max": 512 },
                "value": null, "default": default, "doc": doc,
            }))
            .expect("an int row parses")
        };
        let v = row("general.gaps-out-vertical", Value::Null, "Gap, logical px.");
        assert_eq!(v.mirror_of(), Some("general.gaps-out"));
        assert_eq!(v.unit(), Some("px"));
        let plain = row("general.gaps-out", json!(10), "Gap, logical px.");
        assert_eq!(plain.mirror_of(), None);
        assert_eq!(row("input.repeat-rate", json!(25), "Per second.").unit(), None);
    }

    #[test]
    fn a_label_is_the_last_segment_unless_it_names_a_thing() {
        let row = |path: &str| {
            Row::parse(&json!({
                "path": path, "file": "abyss", "type": "bool", "value": true,
            }))
            .expect("a bool row parses")
        };
        assert_eq!(row("bar.fold-when-idle").label(), "Fold when idle");
        assert_eq!(
            row("input.focus-follows-mouse-across-outputs").label(),
            "Focus follows mouse across outputs"
        );
        assert_eq!(row("general.gaps-in").label(), "Between windows");
        assert_eq!(row("bar.eye").label(), "Eye indicator");
        assert_eq!(row("mode").label(), "Interaction mode");
        assert_eq!(row("components.notifications").label(), "Notifications");
        assert_eq!(row("decoration.blur.glass.rim").label(), "Glass rim light");
        assert_eq!(
            row("decoration.blur.glass.lens.refraction").label(),
            "Lens strength"
        );
        assert_eq!(row("decoration.blur.glass.lens.rim").label(), "Lens rim light");
        assert_eq!(
            row("decoration.blur.glass.lens.bevel").label(),
            "Lens bevel width"
        );
        assert_eq!(
            row("decoration.blur.glass.lens.dispersion").label(),
            "Lens colour fringing"
        );
        assert_eq!(row("decoration.blur.frost.tint").label(), "Frost tint");
        assert_eq!(row("general.col-active-border").label(), "Active border colour");
        assert_eq!(row("input.repeat-rate").label(), "Key repeat rate");
    }

    #[test]
    fn a_label_comes_from_the_presentation_table_else_the_path() {
        let row =
            |path: &str| Row::parse(&json!({"path": path, "file": "abyss", "type": "bool"})).expect("parses");
        for m in ec_abyss_config::meta::META {
            assert_eq!(row(m.path).label(), m.label, "{}", m.path);
        }
        assert_eq!(
            row("bar.some-key-from-a-newer-abyss").label(),
            "Some key from a newer abyss"
        );
    }

    /// The fixed captions moved into the presentation table unchanged.
    #[test]
    fn fixed_captions_read_from_the_presentation_table() {
        let frecency =
            "History stays on this device and stores no search text, only what was opened and when.";
        for (path, want) in [
            (
                "decoration.surface.card-fill",
                "Hairline cards, with blur off or blur. Glass and frost keep their glass panel.",
            ),
            (
                "misc.secondary-compositing",
                "Advanced. Off: the main GPU draws every screen and copies to the other GPU's. On: that GPU draws its own.",
            ),
            ("ui.show-key-hints", "Keyboard hints in the launcher and start menu"),
            (
                "ui.toasts-over-fullscreen",
                "Off keeps them in the history until fullscreen ends",
            ),
            (
                "ui.restore-offer-in-quiet",
                "Show the restore offer once, even in Quiet or Do Not Disturb",
            ),
            ("launcher.search.frecency", frecency),
            ("settings.search.frecency", frecency),
            ("launcher.search.terminal-apps", "Opened in the terminal command above."),
            (
                "oracle-eyes.bind.select",
                "A chord like Super+A. \"none\" leaves an action unbound.",
            ),
            (
                "oracle-eyes.debug",
                "While on, the taskbar eye turns red and shows in screen captures.",
            ),
            (
                ADAPTIVE_ENABLED,
                "Darkens or lightens glass so text stays readable over bright or dark backgrounds.",
            ),
        ] {
            assert_eq!(caption(path), Some(want), "{path}");
        }
        for path in [
            "decoration.blur.glass.lens.refraction",
            "decoration.blur.glass.lens.rim",
            "decoration.blur.glass.lens.bevel",
            "decoration.blur.glass.lens.dispersion",
        ] {
            let c = caption(path).unwrap_or_else(|| panic!("{path} has a caption"));
            assert!(
                c.starts_with(char::is_uppercase) && c.ends_with('.'),
                "{path}: {c:?}"
            );
        }
        assert_eq!(caption("general.layout"), None);
    }

    #[test]
    fn every_label_starts_with_a_capital() {
        for path in [
            "decoration.blur.glass.refraction",
            "decoration.blur.glass.bevel",
            "decoration.blur.glass.dispersion",
            "decoration.blur.glass.rim",
            "decoration.blur.glass.lens.refraction",
            "decoration.blur.glass.lens.bevel",
            "decoration.blur.glass.lens.dispersion",
            "decoration.blur.glass.lens.rim",
            "decoration.blur.frost.tint",
            "general.col-inactive-border",
            "decoration.dim-inactive",
        ] {
            let row = Row::parse(&json!({"path": path, "file": "abyss", "type": "bool"})).expect("parses");
            let label = row.label();
            assert!(label.starts_with(char::is_uppercase), "{path} reads {label:?}");
        }
    }

    #[test]
    fn a_moded_key_applies_by_its_sub_node() {
        let modes: Vec<String> = ["off", "blur", "frost", "glass"].map(String::from).into();
        assert_eq!(moded(BLUR, "decoration.blur.mode", &modes), None);
        assert_eq!(moded(BLUR, "decoration.rounding", &modes), None);
        assert_eq!(
            moded(BLUR, "decoration.blur.size", &modes),
            Some(vec!["blur", "frost", "glass"])
        );
        assert_eq!(
            moded(BLUR, "decoration.blur.frost.tint", &modes),
            Some(vec!["frost"])
        );
        assert_eq!(
            moded(BLUR, "decoration.blur.glass.rim", &modes),
            Some(vec!["glass"])
        );
        for lens in ["refraction", "rim", "bevel", "dispersion"] {
            assert_eq!(
                moded(BLUR, &format!("decoration.blur.glass.lens.{lens}"), &modes),
                Some(vec!["glass"]),
                "{lens}"
            );
        }
        // A sub-node no mode is named for applies to no mode, and says so by
        // being dimmed under every one of them rather than by vanishing.
        assert_eq!(moded(BLUR, "decoration.blur.smoke.depth", &modes), Some(vec![]));
        assert_eq!(
            moded(BLUR, ADAPTIVE_STRENGTH, &modes),
            Some(vec!["blur", "frost", "glass"])
        );
    }

    #[test]
    fn idle_keys_sort_in_the_order_the_stages_happen() {
        let mut paths = vec![
            IDLE_DPMS,
            IDLE_LOCK,
            IDLE_LOCK_COMMAND,
            "idle.future-key",
            IDLE_SUSPEND,
            IDLE_LOCK_FIRST,
        ];
        paths.sort_by_key(|p| idle_rank(p));
        assert_eq!(
            paths,
            [
                IDLE_LOCK,
                IDLE_DPMS,
                IDLE_SUSPEND,
                IDLE_LOCK_FIRST,
                IDLE_LOCK_COMMAND,
                "idle.future-key"
            ]
        );
        assert_eq!(idle_rank("bar.idle-seconds"), None);
    }

    #[test]
    fn an_unset_idle_timeout_reads_never_and_a_set_one_reads_as_time() {
        assert_eq!(duration(45), "45 s");
        assert_eq!(duration(300), "5 min");
        assert_eq!(duration(5400), "1 h 30 min");
        assert_eq!(duration(0), "0 s");
        for path in [IDLE_LOCK, IDLE_DPMS, IDLE_SUSPEND] {
            let b = idle_blurb(path, 0, true, true).expect("an idle stage has a caption");
            assert!(b.starts_with("Never"), "{path}: {b}");
        }
        let suspend = |first, locker| idle_blurb(IDLE_SUSPEND, 900, first, locker).unwrap();
        assert!(suspend(true, true).contains("once the screen has locked"));
        assert!(suspend(true, false).starts_with("Never"));
        assert!(suspend(false, false).contains("15 min"));
        assert!(idle_blurb(IDLE_LOCK_FIRST, 0, true, true)
            .unwrap()
            .contains("waits for the screen to lock"));
    }

    #[test]
    fn enum_values_read_as_words_or_as_themselves() {
        assert_eq!(value_label("cell"), "below chip");
        assert_eq!(value_label("pointer"), "at pointer");
        assert_eq!(value_label("ease-out"), "ease-out");
        assert_eq!(value_label("radiant"), "Radiant (Default)");
        assert_eq!(value_label("dwindle"), "Dwindle Classic");
        assert_eq!(value_label("de"), "Desktop");
        let blur: Vec<&str> = ["off", "blur", "frost", "glass"]
            .into_iter()
            .map(value_label)
            .collect();
        assert_eq!(blur, ["Off", "Blur", "Frost", "Liquid Glass"]);
    }

    #[test]
    fn a_colour_parses_with_or_without_alpha() {
        assert_eq!(rgba("#e8a33dff"), Some([0xe8, 0xa3, 0x3d, 0xff]));
        assert_eq!(rgba("#e8a33d"), Some([0xe8, 0xa3, 0x3d, 0xff]));
        assert_eq!(rgba("#e8a33d8"), None);
        let c = [0xe8, 0xa3, 0x3d, 0x80];
        assert_eq!(hex(c, true), "#e8a33d80");
        assert_eq!(hex(c, false), "#e8a33d");
        assert_eq!(rgba(&hex(c, true)), Some(c));
        assert_eq!(rgba(&hex([1, 2, 3, 255], false)), Some([1, 2, 3, 255]));
        assert_eq!(rgba("e8a33dff"), None);
        assert_eq!(rgba("#zz0000"), None);
    }

    #[test]
    fn a_number_without_bounds_has_no_slider() {
        assert_eq!(control_for("int", &Value::Null), None);
    }

    #[test]
    fn drag_max_is_optional_and_falls_back_to_max() {
        let plain = control_for("int", &json!({"min": 0, "max": 512}));
        assert_eq!(
            plain,
            Some(Control::Slider {
                min: 0.0,
                max: 512.0,
                integral: true,
                drag_max: None
            })
        );
        let narrowed = control_for("int", &json!({"min": 0, "max": 512, "drag-max": 32}));
        assert_eq!(
            narrowed,
            Some(Control::Slider {
                min: 0.0,
                max: 512.0,
                integral: true,
                drag_max: Some(32.0)
            })
        );
    }

    #[test]
    fn policy_rows_are_locked_even_though_they_parse() {
        let row = Row::parse(&json!({
            "path": "misc.scripted-input", "file": "policy", "value": null,
            "default": false, "source": null, "readable": false, "writable": false,
            "type": "bool", "constraints": null, "doc": "d", "reload": "live"
        }))
        .expect("policy rows are rendered, not dropped");
        assert!(row.locked());
        assert_eq!(row.control, Control::Toggle);
    }

    /// An unset text key is an empty field: the dash a read-only display
    /// shows would otherwise be typed into, and saved as "—foo".
    #[test]
    fn an_unset_text_key_is_an_empty_field() {
        let row = |value: Value| {
            Row::parse(&json!({
                "path": "misc.terminal-command", "file": "abyss", "value": value,
                "default": null, "source": null, "readable": true, "writable": true,
                "type": "string", "constraints": null, "doc": "d", "reload": "live"
            }))
            .expect("a string row parses")
        };
        assert_eq!(row(Value::Null).text(), "");
        assert_eq!(row(Value::Null).display(), "—");
        assert_eq!(row(json!("foot")).text(), "foot");
    }
}
