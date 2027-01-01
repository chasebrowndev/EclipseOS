// SPDX-License-Identifier: AGPL-3.0-only
//! The declarative description of every config key (COMP-13 §1.4, F-01 §4).
//!
//! F-01 §4 requires every setting to be reachable without a text editor. A GUI
//! cannot generate a control for a key it does not know the type, range and
//! owning file of — so that knowledge has to exist as data, in one place, and
//! it has to be impossible for the parser and the table to drift apart.
//!
//! This is a static table, deliberately, not a derive macro: `abyss` carries no
//! proc-macro dependency, and a macro would hide ~50 rows that a human reviewer
//! needs to read one by one — the `owner` column decides which keys live in the
//! file the control socket may never write.
//!
//! Drift is caught from three sides, in `tests` below:
//! 1. schema → parser: every key in [`TABLE`] is accepted by `Config::apply`.
//! 2. parser → schema: the parser's `unknown …` fallthrough consults the table,
//!    so a key the parser handles but the table omits is reported as a bug.
//! 3. schema → defaults: [`get`] on a default `Config` returns exactly the
//!    `default` column for every row.

use super::{
    AnnotationColors, BarPopupAnchor, BarPosition, BarWeekStart, Config, FloatingPlacement, LayoutKind,
};

pub use ec_config_schema::{Dv, Key, Owner, Reload, Ty, Value};

const fn k(path: &'static str, ty: Ty, default: Dv, owner: Owner, reload: Reload, doc: &'static str) -> Key {
    Key {
        path,
        ty,
        default,
        owner,
        reload,
        doc,
    }
}

use Dv::*;
use Owner::{Abyss, Policy};
use Reload::{Live, NeedsRestart};

const PCT: Ty = Ty::Float { min: 0.0, max: 1.0 };
const fn int(min: i64, max: i64) -> Ty {
    Ty::Int { min, max }
}

/// The setup profiles (COMP-17 §2.1), in the order the installer shows them.
pub const SETUP_PROFILES: &[&str] = &["minimal", "standard", "full", "agentic"];

/// `mode` values (COMP-17 §2, ADR 0062).
pub const MODES: &[&str] = &["wm", "hybrid", "de"];

/// `night-light.schedule` values (ADR 0142).
pub const NIGHT_LIGHT_SCHEDULES: &[&str] = &["off", "custom"];

/// Component-slot catalog (COMP-17 §2.2). An id outside the slot's list is a
/// parse error naming the key. Mirrors the root-owned catalog of D-07 §4.1.
pub const COMPONENT_BARS: &[&str] = &["ec-hyperion-bar", "waybar", "quickshell", "none"];
pub const COMPONENT_LAUNCHERS: &[&str] = &["ec-launcher", "fuzzel", "none"];
pub const COMPONENT_NOTIFICATIONS: &[&str] = &["ec-toasts", "mako", "none"];

/// Pre-`ec-` component ids (ADR 0070), still accepted on read for one release
/// so an existing `abyss.kdl` keeps loading. Reads normalise to the new id.
pub const LEGACY_COMPONENT_IDS: &[(&str, &str)] = &[
    ("hyperion", "ec-hyperion-bar"),
    ("eclipse-launcher", "ec-launcher"),
    ("eclipse-toasts", "ec-toasts"),
];

/// `wallpaper.mode` values (the compositor and `ec-wallpaper` agree on them).
pub const WALLPAPER_MODES: &[&str] = &["fill", "fit", "center"];
/// `wallpaper.color` default, `#0b0906`.
pub const WALLPAPER_DEFAULT_COLOR: [f32; 4] = [11.0 / 255.0, 9.0 / 255.0, 6.0 / 255.0, 1.0];

/// Every scalar key `abyss` understands.
///
/// `xwayland.enable` is `Abyss` and not `Policy` even though disabling X11 is
/// the strongest isolation available (ADR 0026): splitting one two-key block
/// across two files costs more in confusion than it buys, and the X11 trust
/// domain is already clamped per-window by the `app-trust`/`seat-compat`
/// actions, which *are* policy-owned. Stated so the choice is visible rather
/// than inferred.
pub const TABLE: &[Key] = &[
    // interaction mode and component slots (COMP-17 §2, §2.2, ADR 0062)
    k(
        "mode",
        Ty::Enum(MODES),
        Str("hybrid"),
        Abyss,
        Live,
        "Interaction mode (COMP-17 §2): `wm` tiling, workspaces, tray and clock; \
       `hybrid` adds window chips; `de` is a stacking desktop \
       in the KDE manner, with titlebars, maximize, Quick Tile, snapping and \
       desktop icons (COMP-05 §7.1). Selects defaults that explicit \
       configuration overrides (binds, `general.focus-follows-mouse`); how \
       windows stack and their chrome follow the mode. Under `de` nothing is \
       tiled: new windows float, a `tile` rule and the tile binds \
       (`toggle-floating` into tiling, `toggle-layout`, `priority-up` and \
       `priority-down`, Super-held tile-on-drop) do nothing, and `Alt+F4` \
       closes the focused window unless you bind that chord yourself. Windows \
       can be maximized (a client request, or `Super+PageUp` / \
       `toggle-maximize`): the window takes a lone tile's frame (the usable \
       area inset by `gaps-out`, with its border, rounded corners, shadow and \
       titlebar), and restores its old rectangle; under `wm` and \
       `hybrid` maximize requests are declined. Under `de` a titlebar drags \
       its window (a drag on a maximized window restores it under the \
       pointer), a double-click on it toggles maximize, a right press opens \
       the window menu (minimize, maximize, shade, keep above, keep below, on \
       all desktops, move to desktop, close), and a server-side-decorated \
       window can be resized from a band just outside its frame. Keep \
       above/below, shade and on-all-desktops are `de` only and are forgotten \
       when the mode is left. Quick Tile is a floating placement, not a \
       layout: `Super+Left/Right/Up/Down` (`tile-left` and the rest) step the \
       focused window one zone toward that direction, Left then Up being the \
       top-left quarter and the opposite direction stepping back, out of the \
       last tile to the old rectangle; dragging a titlebar to the top edge \
       maximizes, to a side a half or quarter (`general.edge-tile`); moved \
       and resized windows snap to the screen and to each other \
       (`general.snap`, Shift disables). A tiled window fills its zone of the \
       usable area, square and without a border, and tells its client the \
       tiled edges. The `Super+arrows` take the place of `focus-*` on those \
       chords under `de`. The ten workspaces are the desktops, laid out as a \
       grid (`general.desktop-rows`): `Ctrl+Super+arrows` (`desktop-left` and \
       the rest) switch along it and `Ctrl+Shift+Super+arrows` \
       (`move-to-desktop-left` and the rest) take the focused window along. \
       `Alt+Tab` and `Alt+Shift+Tab` (`switch-windows`) open a window \
       switcher in recent-use order across every desktop, minimized windows \
       last: releasing Alt activates the selection, Escape cancels. `Super+W` \
       (`toggle-overview`) shows this desktop's windows as thumbnails with \
       the desktops as a strip, and the screen corners can do the same \
       (`general.hot-corners.*`). Thumbnails are drawn by the compositor and \
       never leave it; a window redacted from capture is a placeholder card \
       with a padlock and no title, and one hidden from capture altogether \
       has no card. The taskbar's group list gets live thumbnails of its \
       windows the same way (`show_window_thumbs` / `hide_window_thumbs`: the \
       bar names a slot per window and a scroll clip, the compositor draws \
       each window into its slot above the bar, takes no input, redacts as \
       above, and drops them after 30 s unless the bar renews them). \
       Entering `de` floats every tiled window where it is; \
       leaving re-tiles them where they were. Under `de` the taskbar follows \
       the KDE task manager: window chips group by application (a group shows \
       the app and its window count; a click on a group of one acts as on any \
       chip, on several it rolls a glass drawer of cards out under the chip, one \
       per window with its icon, title and a live thumbnail the compositor \
       draws (a protected window shows its icon instead), and a card brings \
       that window forward; the arrow keys move between cards, Enter raises, \
       Delete closes, Escape dismisses; a pinned app merges with its group, \
       and a `secret` window is never grouped nor named in a card), a right \
       click on a chip or a card opens the compositor's own window menu at the pointer, the \
       pager is the desktop grid (`general.desktop-rows`) cut to the desktops \
       with windows on them and the active one, which is marked, a click on \
       a tile switches to it and the wheel over \
       the grid steps through the desktops, resting the pointer on a window's \
       chip for about 400 ms shows that window's hover preview (drawn by the \
       compositor; a group of several windows shows live thumbnails in its \
       drawer instead), and the widget area \
       gains a bell that opens the notification history (newest first, \
       dismiss per entry, Clear all, and the action buttons of a notification \
       still on screen; a dot means unseen history). `wm` and `hybrid` keep \
       one chip per window, the taskbar's own chip menu, the workspace row, \
       and no bell. Under `de` abyss also runs `ec-desktop` \
       (`ec-desktop.service`, a user unit with no `[Install]`): it starts \
       with a `--session` that begins in `de` or a reload that enters it, and \
       stops on a reload that leaves it; it keeps one bottom-layer surface \
       per output (above the wallpaper however the two start, below windows), \
       inside the bar's exclusive zone, and shows the folder \
       `$XDG_DESKTOP_DIR` (else `user-dirs.dirs`, else `~/Desktop`) as icons \
       whose grid positions are saved per output in \
       `$XDG_STATE_HOME/eclipse/desktop-layout`. Deleting there moves to the \
       trash (`$XDG_DATA_HOME/Trash`), nothing is overwritten (a taken name \
       becomes `name (2)`), and a `.desktop` file launches only once its \
       owner-execute bit is set (the human's \"allow launching\"), and a \
       symlink to a folder is not a drop target. Icons sit in a grid of cells \
       per output, drawn from the icon theme (a lettered placeholder when it \
       has none) with the name under them cut to two lines. A click selects, \
       Ctrl+click toggles, and a drag on empty space rubber-bands a \
       selection; selected icons are a brighter glass cell with a crisp rim. \
       A double-click or Enter opens (a launcher without the execute bit \
       instead asks \"Allow launching?\" and runs only after you allow it), \
       dragging moves icons to another cell, and dropping on a folder moves \
       them into it. Arrows move the selection, F2 renames in place, Delete \
       moves to the trash, Escape clears. A right click on empty space offers \
       New Folder, New File, Open Terminal Here (in `misc.terminal-command`), \
       Sort By (name, kind, modified) and Desktop Settings; on an icon, Open, \
       Rename, Copy (a duplicate beside it), Move to Trash and, for a \
       launcher not yet allowed, Allow Launching. An operation that fails \
       shows one small note in the corner that goes on a click or after a few \
       seconds. The surface asks for the keyboard only while something is \
       selected, a menu or prompt is open, or a name is being edited. Applies \
       on hot reload.",
    ),
    k(
        "components.bar",
        Ty::Enum(COMPONENT_BARS),
        Str("ec-hyperion-bar"),
        Abyss,
        Live,
        "Which bar `abyss-session` runs (COMP-17 §2.2). A change on hot reload \
       stops the old candidate and starts the new one.",
    ),
    k(
        "components.launcher",
        Ty::Enum(COMPONENT_LAUNCHERS),
        Str("ec-launcher"),
        Abyss,
        Live,
        "Which launcher `abyss-session` runs (COMP-17 §2.2).",
    ),
    k(
        "components.notifications",
        Ty::Enum(COMPONENT_NOTIFICATIONS),
        Str("ec-toasts"),
        Abyss,
        Live,
        "Which notification daemon `abyss-session` runs (COMP-17 §2.2).",
    ),
    // wallpaper: drawn by the compositor (ADR 0104); `ec-wallpaper` reads the same keys
    k(
        "wallpaper.path",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "PNG or JPEG file the compositor draws behind all windows, on every output. Unset, unreadable or not a PNG/JPEG falls back to color; while it loads the output shows the color.",
    ),
    k(
        "wallpaper.lock-path",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "PNG or JPEG file drawn behind the lock screen while the session is locked, on every output, in place of `wallpaper.path`. Unset (or empty) keeps the desktop picture. Its `mode` and `color` are the desktop's. Only the picture changes: the lock's glass blurs it and nothing else. A file that is missing, unreadable or not a PNG/JPEG falls back to the desktop picture, and to the colour if that fails too.",
    ),
    k(
        "wallpaper.mode",
        Ty::Enum(WALLPAPER_MODES),
        Str("fill"),
        Abyss,
        Live,
        "How the image is sized: `fill` covers the output and crops, `fit` \
       letterboxes, `center` draws it at native size.",
    ),
    k(
        "wallpaper.color",
        Ty::Color,
        Color(WALLPAPER_DEFAULT_COLOR),
        Abyss,
        Live,
        "Solid background, and letterbox fill.",
    ),
    // annotation HUD colours (COMP-18 §1.3). Drawn by the compositor; the
    // add-on that sends the text cannot restyle any of them.
    k(
        "annotations.accent",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.accent),
        Abyss,
        Live,
        "Annotation HUD: the pick tab and rim, the region selector's band and \
       the live Oracle Eyes taskbar eye.",
    ),
    k(
        "annotations.accent-text",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.accent_text),
        Abyss,
        Live,
        "Annotation HUD: the pick letter inside the panel.",
    ),
    k(
        "annotations.text",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.text),
        Abyss,
        Live,
        "Annotation HUD: title and body text.",
    ),
    k(
        "annotations.panel-tint",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.panel_tint),
        Abyss,
        Live,
        "Annotation HUD: the panel's fill over its blurred backdrop. An alpha \
       below 0.5 (`80`) is raised to 0.5 so the text stays legible over a \
       white page.",
    ),
    k(
        "annotations.panel-rim",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.panel_rim),
        Abyss,
        Live,
        "Annotation HUD: the panel's 1px rim.",
    ),
    k(
        "annotations.hairline",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.hairline),
        Abyss,
        Live,
        "Annotation HUD: the rule between the title and the body.",
    ),
    k(
        "annotations.region-outline",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.region_outline),
        Abyss,
        Live,
        "Annotation HUD: the rounded rim around the region an answer is about.",
    ),
    k(
        "annotations.leader",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.leader),
        Abyss,
        Live,
        "Annotation HUD: the line from a panel to its region.",
    ),
    k(
        "annotations.selection-dim",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.selection_dim),
        Abyss,
        Live,
        "Region selector: the dim over the screen around the selection.",
    ),
    k(
        "annotations.danger",
        Ty::Color,
        Color(AnnotationColors::DEFAULT.danger),
        Abyss,
        Live,
        "Annotation HUD: the dot before the title of an error.",
    ),
    // Oracle Eyes add-on settings (ADR 0066). Stored and served; the daemon
    // reads them over `get_config`.
    k(
        "oracle-eyes.model-command",
        Ty::StrList,
        List(crate::ORACLE_EYES_MODEL_COMMAND),
        Abyss,
        Live,
        "Oracle Eyes: the model command, program then arguments. The daemon \
       always adds its own locked flags (no tools, one turn, the answer \
       schema). A command other than the default runs only once you approve \
       it in the compositor-drawn prompt (ADR 0067); until then `get_config` \
       serves `null` for it, with `approval: \"pending\"` on this row \
       (`\"approved\"` otherwise). Any later edit asks again.",
    ),
    k(
        "oracle-eyes.timeout-ms",
        int(
            crate::ORACLE_EYES_TIMEOUT_MS.0 as i64,
            crate::ORACLE_EYES_TIMEOUT_MS.1 as i64,
        ),
        Int(30_000),
        Abyss,
        Live,
        "Oracle Eyes: how long one model call may take before it is abandoned.",
    ),
    k(
        "oracle-eyes.auto-interval-ms",
        int(
            crate::ORACLE_EYES_AUTO_INTERVAL_MS.0 as i64,
            crate::ORACLE_EYES_AUTO_INTERVAL_MS.1 as i64,
        ),
        Int(3000),
        Abyss,
        Live,
        "Oracle Eyes: in automatic mode, the least time between two questions.",
    ),
    k(
        "oracle-eyes.hold-ms",
        int(
            crate::ORACLE_EYES_HOLD_MS.0 as i64,
            crate::ORACLE_EYES_HOLD_MS.1 as i64,
        ),
        Int(4000),
        Abyss,
        Live,
        "Oracle Eyes: the least time an answer stays on screen; longer \
       answers stay longer.",
    ),
    k(
        "oracle-eyes.debug",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Oracle Eyes debug mode: the taskbar eye turns red and is shown in \
       screen captures, and the daemon writes a debug log.",
    ),
    k(
        "oracle-eyes.models",
        Ty::StrList,
        EmptyList,
        Abyss,
        Live,
        "Oracle Eyes: model names for the model-switch chord, in the order it cycles, e.g. `models \"haiku\" \"sonnet\" \"opus\"`. Empty (the default) runs the model command with its own default model.",
    ),
    k(
        "oracle-eyes.image-mode",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Oracle Eyes: send the frame to the model as an image as well as OCR text. Off by default, since the pixels leave the redaction filter; the image-toggle chord changes it for the session.",
    ),
    k(
        "oracle-eyes.image-auto-escalate",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Oracle Eyes: when an answer is weak (low confidence or poor OCR), retry once with the next model and/or image mode. Off by default.",
    ),
    k(
        "oracle-eyes.bind.select",
        Ty::Str,
        Str("Super+grave"),
        Abyss,
        Live,
        "Chord for annotation-select: draw a rectangle for Oracle Eyes to read, like `Super+Shift+A`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    k(
        "oracle-eyes.bind.dismiss",
        Ty::Str,
        Str("Super+Alt+Down"),
        Abyss,
        Live,
        "Chord for annotation-dismiss: dismiss the answer on screen, like `Super+Shift+A`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    k(
        "oracle-eyes.bind.expand",
        Ty::Str,
        Str("Super+Alt+Up"),
        Abyss,
        Live,
        "Chord for annotation-expand: expand the answer on screen, like `Super+Shift+A`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    k(
        "oracle-eyes.bind.auto-toggle",
        Ty::Str,
        Str("Super+a"),
        Abyss,
        Live,
        "Chord for annotation-auto-toggle: turn automatic mode on or off, like `Super+Shift+A`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    k(
        "oracle-eyes.bind.model-switch",
        Ty::Str,
        Str("Super+Alt+Right"),
        Abyss,
        Live,
        "Chord for annotation-model-switch: move to the next model in `oracle-eyes.models`, like `Super+Shift+M`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    k(
        "oracle-eyes.bind.image-toggle",
        Ty::Str,
        Str("Super+Alt+Left"),
        Abyss,
        Live,
        "Chord for annotation-image-toggle: turn image mode on or off for this session, like `Super+Shift+I`; `none` leaves it unbound. A `bind` block on the same chord wins.",
    ),
    // general
    k(
        "general.gaps-in",
        int(0, 512),
        Int(5),
        Abyss,
        Live,
        "Gap between tiled windows, logical px.",
    ),
    k(
        "general.gaps-out",
        int(0, 512),
        Int(3),
        Abyss,
        Live,
        "Gap between the tiling area and the screen edge, logical px.",
    ),
    k(
        "general.gaps-in-vertical",
        int(0, 512),
        Int(3),
        Abyss,
        Live,
        "Gap between tiled windows stacked one above the other, logical px. \
       Ships at 3 (C-16), independent of `general.gaps-in`.",
    ),
    k(
        "general.gaps-out-vertical",
        int(0, 512),
        Int(7),
        Abyss,
        Live,
        "Gap between the tiling area and the screen's top/bottom edge, \
       logical px. Ships at 7 (C-16), independent of `general.gaps-out`.",
    ),
    k(
        "general.border-size",
        int(0, 512),
        Int(1),
        Abyss,
        Live,
        "Window border thickness, logical px. 0 disables borders.",
    ),
    k(
        "general.layout",
        Ty::Enum(&["radiant", "dwindle", "master"]),
        Str("radiant"),
        Abyss,
        Live,
        "Default tiling layout for workspaces without their own. `radiant` is a weighted tree with drag-to-tile drop zones and per-window priority; `dwindle` is classic dwindle; `master` puts the first window on the left.",
    ),
    k(
        "general.floating-placement",
        Ty::Enum(&["centered", "pointer", "cascade"]),
        Str("centered"),
        Abyss,
        Live,
        "Where a new floating window lands when no window rule places it. \
       Under `mode \"de\"` it defaults to `cascade`, so stacked windows do not \
       all open on the same centre; a value written here wins. `get_config` \
       serves the mode's default as `default` and `source` null until a file \
       writes the key.",
    ),
    k(
        "general.focus-follows-mouse",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Move keyboard focus to the window under the pointer. Under `mode \"de\"` it defaults to off; a value written here wins. \
       `get_config` serves the mode's default as `default` and `source` null \
       until a file writes the key.",
    ),
    k(
        "general.maximize-first-window",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Under `mode \"de\"`, a window that opens on an empty workspace opens maximized. Dialogs and windows a rule sizes or places are left alone; `wm` and `hybrid` already fill a lone tile.",
    ),
    k(
        "general.maximize-first-window-exempt",
        Ty::StrList,
        List(&["foot", "org.eclipseos.Apotheosis"]),
        Abyss,
        Live,
        "app_ids that never open maximized under `general.maximize-first-window`. Matched case-insensitively against the window's app_id (X11 class).",
    ),
    k(
        "general.focus-follows-mouse-across-outputs",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Let pointer motion move focus to another output. Off keeps focus on the current output until you click.",
    ),
    k(
        "general.cursor-follows-moved-window",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Move the pointer onto a window when a keybind moves it, instead of leaving the cursor behind.",
    ),
    k(
        "general.follow-window-to-workspace",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Follow a window sent to another workspace or display, instead of staying where you are.",
    ),
    k(
        "general.unfocus-on-empty-workspace",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Clear keyboard focus when the pointer enters an output whose workspace has no focusable window. Off keeps the previous focus.",
    ),
    k(
        "general.refocus-on-scene-change",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Re-evaluate focus when windows appear or disappear under a stationary pointer.",
    ),
    k(
        "general.col-active-border",
        Ty::Color,
        Color(ec_style_tokens::accent::rgba(
                ec_style_tokens::accent::FILL,
                crate::general::COL_ACTIVE_ALPHA,
            )),
        Abyss,
        Live,
        "Border colour of the focused window.",
    ),
    k(
        "general.col-inactive-border",
        Ty::Color,
        Color([1.0, 1.0, 1.0, 26.0 / 255.0]),
        Abyss,
        Live,
        "Border colour of every unfocused window.",
    ),
    k(
        "general.drop-guides",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Draw the drop zones and a ghost of where a dragged window will land (radiant layout).",
    ),
    k(
        "general.drop-guide-color",
        Ty::Color,
        Color(ec_style_tokens::accent::rgba(ec_style_tokens::accent::FILL, 1.0)),
        Abyss,
        Live,
        "Colour of the drop guides. Follows the accent unless set.",
    ),
    k(
        "general.drop-edge-band",
        int(0, 512),
        Int(40),
        Abyss,
        Live,
        "Width of the edge strip a dragged window's centre aims at to drop it as a full-height column or full-width row, logical px. 0 disables edge drops.",
    ),
    k(
        "general.snap",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Under `mode \"de\"`, snap a window being moved or resized to the usable-area edges and to the frames of other visible windows on the same output and workspace. Hold Shift to move or resize without snapping.",
    ),
    k(
        "general.snap-distance",
        int(0, 512),
        Int(10),
        Abyss,
        Live,
        "How close, logical px, an edge must come to another edge to snap to it (KDE's border and window snap zones are both 10). 0 disables snapping.",
    ),
    k(
        "general.edge-tile",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Under `mode \"de\"`, dragging a titlebar to a screen edge shows a preview and tiles on release: the top edge maximizes, the left and right edges tile a half (a quarter near a corner). Tiles use `gaps-in`/`gaps-out`, the border and `decoration.rounding`, and a half tile sends a maximized window behind it to the opposite half. Only an outer edge of the output layout counts, never an edge shared with another output.",
    ),
    k(
        "general.edge-tile-distance",
        int(0, 512),
        Int(20),
        Abyss,
        Live,
        "How close to a screen edge, logical px, the pointer must be to show the edge-tile preview (KDE's side zone is 20). 0 disables edge tiling.",
    ),
    k(
        "general.desktop-rows",
        int(1, 10),
        Int(2),
        Abyss,
        Live,
        "Under `mode \"de\"`, the rows of the desktop grid laid over the ten workspaces (COMP-05 §7.1). Columns follow: ten divided by the rows, rounded up (2 rows give 5 columns, 1 row gives a single row of ten). The directional desktop binds and `switch_desktop_direction` move over this grid.",
    ),
    k(
        "general.desktop-wrap",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Under `mode \"de\"`, stepping past an edge of the desktop grid comes round to the other side. Off stops at the edge.",
    ),
    k(
        "general.hot-corners.top-left",
        Ty::Enum(HOT_CORNER_ACTIONS),
        Str("auto"),
        Abyss,
        Live,
        "Under `mode \"de\"`, what pushing the pointer into the top-left corner of an output does (COMP-05 §7.1): `toggle-overview`, `switch-windows` (open the window switcher; it stays open until Enter, a click or Escape) or `off`. `auto` takes the mode's default, which is `toggle-overview` under `de` and `off` elsewhere. Nothing fires during fullscreen, a grab, the session lock, or while a button is held.",
    ),
    k(
        "general.hot-corners.top-right",
        Ty::Enum(HOT_CORNER_ACTIONS),
        Str("auto"),
        Abyss,
        Live,
        "The top-right corner (see `general.hot-corners.top-left`). `auto` is `off`.",
    ),
    k(
        "general.hot-corners.bottom-left",
        Ty::Enum(HOT_CORNER_ACTIONS),
        Str("auto"),
        Abyss,
        Live,
        "The bottom-left corner (see `general.hot-corners.top-left`). `auto` is `off`.",
    ),
    k(
        "general.hot-corners.bottom-right",
        Ty::Enum(HOT_CORNER_ACTIONS),
        Str("auto"),
        Abyss,
        Live,
        "The bottom-right corner (see `general.hot-corners.top-left`). `auto` is `off`.",
    ),
    k(
        "general.hot-corner-dwell",
        int(0, 2000),
        Int(150),
        Abyss,
        Live,
        "How long, ms, the pointer must stay in a hot corner before its action fires (KDE's activation delay). It never blocks: a timer waits it out and a pointer that left cancels it.",
    ),
    k(
        "general.hot-corner-cooldown",
        int(0, 10000),
        Int(750),
        Abyss,
        Live,
        "After a hot corner fires, the time in ms before any hot corner can fire again, so a pointer resting in the corner does not open and close the overview in a loop.",
    ),
    // themes (ADR 0084)
    k(
        "general.color-scheme",
        Ty::Enum(crate::COLOR_SCHEMES),
        Str("dark"),
        Abyss,
        Live,
        "Colour scheme of the whole desktop (ADR 0084): `dark`, `light`, or `auto`, which follows the `light-from` / `dark-from` schedule in local time. Compositor-drawn material, every shell pane and client apps (the `org.freedesktop.appearance` hint) follow it, live.",
    ),
    k(
        "general.accent",
        Ty::Str,
        Str(""),
        Abyss,
        Live,
        "The one accent colour every Eclipse surface follows, `#rrggbb` (opaque), live. Empty (the default) keeps the active theme's own accent (gold `#f2c33c` in the built-in themes). When set it replaces the theme's `accent` seed and its accent text is re-derived from it (lighter on a dark theme, darker on a light one, always at least 4.5:1 on the base), so the override can never fail the theme contrast rule. `get_theme` returns the effective `accent` and `accent_text`; the `theme` event announces a change. `annotations { accent }` follows it unless set explicitly. The built-in pointer arrow is filled with it too (lifted toward white if too dark to see; the outline stays black).",
    ),
    k(
        "general.theme-dark",
        Ty::Str,
        Str("dark"),
        Abyss,
        Live,
        "Name of the theme used while the scheme is dark: the built-in `dark` or a `theme` block. It must be a dark theme (its `base` is dark); a light theme is refused.",
    ),
    k(
        "general.theme-light",
        Ty::Str,
        Str("light"),
        Abyss,
        Live,
        "Name of the theme used while the scheme is light: the built-in `light` or a `theme` block. It must be a light theme; a dark theme is refused.",
    ),
    k(
        "general.light-from",
        Ty::Str,
        Str("07:00"),
        Abyss,
        Live,
        "With `color-scheme \"auto\"`: the local time of day, `HH:MM`, the light scheme starts. A fixed schedule, not sunrise: no location is used.",
    ),
    k(
        "general.dark-from",
        Ty::Str,
        Str("19:00"),
        Abyss,
        Live,
        "With `color-scheme \"auto\"`: the local time of day, `HH:MM`, the dark scheme starts. Must differ from `light-from`.",
    ),
    // render
    k(
        "render.direct-scanout",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Let the DRM backend hand buffers straight to a KMS plane. Composition \
       is forced anyway for any frame holding a sensitive surface.",
    ),
    // bar
    k(
        "bar.fold-when-inactive",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Fold the taskbar on outputs the pointer is not on.",
    ),
    k(
        "bar.fold-style",
        Ty::Enum(BAR_FOLD_STYLES),
        Str("slide"),
        Abyss,
        Live,
        "What a folded taskbar does: slide moves it fully off the screen and gives \
       its space to windows; strip shrinks it to a thin line.",
    ),
    k(
        "bar.fold-height",
        int(2, 16),
        Int(4),
        Abyss,
        Live,
        "Height in logical pixels of the folded taskbar with fold-style strip.",
    ),
    k(
        "bar.fold-when-idle",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Also fold the taskbar once the session has been idle. Independent of \
       fold-when-inactive: either one folds the bar, and any input unfolds it.",
    ),
    k(
        "bar.idle-seconds",
        int(5, 600),
        Int(30),
        Abyss,
        Live,
        "Seconds without any human input, pointer motion included, before the \
       taskbar folds when fold-when-idle is on.",
    ),
    k(
        "bar.fold-duration-ms",
        int(0, 1000),
        Int(350),
        Abyss,
        Live,
        "How long the taskbar takes to fold or unfold. The exclusive zone animates \
       with it, so tiled windows reflow alongside. Zero snaps.",
    ),
    k(
        "bar.fold-curve",
        Ty::Enum(BAR_FOLD_CURVES),
        Str("spring"),
        Abyss,
        Live,
        "Motion of the taskbar's fold. spring overshoots by fold-bounce.",
    ),
    k(
        "bar.fold-bounce",
        int(0, 100),
        Int(30),
        Abyss,
        Live,
        "How springy the fold is with fold-curve spring: 0 settles without \
       overshoot, 100 bounces the most. The strip style never overshoots.",
    ),
    k(
        "bar.position",
        Ty::Enum(&["top", "bottom"]),
        Str("top"),
        Abyss,
        Live,
        "Which edge of every output the taskbar is anchored to.",
    ),
    k(
        "bar.tray.pinned",
        Ty::StrList,
        Null,
        Abyss,
        Live,
        "StatusNotifierItem ids shown on the taskbar itself, in this order; an \
       app goes by its own id. Unset means the taskbar's built-in order; an \
       empty list pins nothing. Anything neither pinned nor hidden sits in \
       the overflow drawer. The built-in applets are widgets now \
       (`bar.widgets.order`): their old ids here (network, bluetooth, \
       battery, volume) still load, with a deprecation warning, and \
       `ec-ctl config migrate` moves them.",
    ),
    k(
        "bar.pinned-apps",
        Ty::StrList,
        EmptyList,
        Abyss,
        Live,
        "Apps pinned to the taskbar as launchers, in this order, each a \
       desktop-entry id: the `.desktop` file's name without the suffix, \
       e.g. `firefox`. A pinned app with no window launches on click; with \
       a window, it is that window's chip. An id with no installed entry is \
       skipped by the bar and kept here. Empty pins nothing; a duplicate, \
       an empty id, a path or a `.desktop` suffix is refused.",
    ),
    k(
        "bar.tray.hidden",
        Ty::StrList,
        EmptyList,
        Abyss,
        Live,
        "StatusNotifierItem ids never shown, on the taskbar or in its \
       overflow drawer. Hidden wins over pinned when an id is in both. A \
       built-in applet id here is deprecated the same way as in `pinned`: \
       leave it out of `bar.widgets.order` instead.",
    ),
    k(
        "bar.rounding",
        int(0, 64),
        Int(20),
        Abyss,
        Live,
        "Corner radius in logical px for the taskbar's own blur backdrop, \
       and the width of the curved fillets where a shaped layer's boxes meet.",
    ),
    k(
        "bar.clock.hour-12",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show the taskbar clock in 12-hour time with AM/PM; off is 24-hour.",
    ),
    k(
        "bar.clock.date-mdy",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Write the taskbar date month/day/year; off is ISO year-month-day \
       (2026-09-23).",
    ),
    k(
        "bar.clock.week-start",
        Ty::Enum(&["auto", "monday", "sunday"]),
        Str("auto"),
        Abyss,
        Live,
        "First weekday of the calendar that opens from the taskbar clock; \
       auto follows the locale.",
    ),
    k(
        "bar.clock.week-numbers",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Show ISO week numbers beside the calendar's weeks.",
    ),
    k(
        "bar.popup-anchor",
        Ty::Enum(&["cell", "pointer"]),
        Str("cell"),
        Abyss,
        Live,
        "Where taskbar popups (tray menus, the tray overflow) open: under the \
       cell that was clicked, or at the pointer. The wifi and bluetooth \
       drawers are not popups: they unroll from the bar under their own \
       cell, like the start menu.",
    ),
    k(
        "bar.eye",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show the Oracle-Eyes status eye on the taskbar's eclipse mark. The \
       compositor only stores this; the taskbar reads Oracle-Eyes' own status \
       socket (ADR 0055).",
    ),
    k(
        "bar.widgets.order",
        Ty::StrList,
        List(BAR_WIDGET_DEFAULT_ORDER),
        Abyss,
        Live,
        "Widgets drawn after the task strip, left to right (ADR 0065). \
       Built-in ids: now-playing, system-usage, volume, network, bluetooth, \
       battery, quick-actions (the one-tap action grid: zero width until an \
       `action` block exists), tray (the StatusNotifierItems and their overflow \
       drawer), progress (zero width while nothing is in flight; the jobs of \
       `ec-ctl progress`, and the scan of `/proc`), power (the session actions \
       and the pending Eclipse update, ADR 0085) and clock; `custom:<name>` \
       names a `widget` block in `bar`. A widget left out is not drawn. An \
       unknown id, a repeated one, or a `custom:` naming no `widget` block is \
       refused. `ec-ctl config migrate` appends a built-in id that a pinned \
       order lacks, once; an id it has offered is never added again.",
    ),
    k(
        "bar.widgets.important",
        Ty::StrList,
        List(BAR_WIDGET_DEFAULT_IMPORTANT),
        Abyss,
        Live,
        "Widgets that never compress: when the bar runs short of room they \
       keep their full size and everything else gives way first. Same ids \
       as `bar.widgets.order`.",
    ),
    k(
        "bar.widgets.rounding",
        int(0, 17),
        Int(17),
        Abyss,
        Live,
        "Corner radius in logical px for each taskbar widget's glass cell. \
       17 is a full capsule; 0 is square. Window chips and the bar's own \
       sheet (`bar.rounding`) are unaffected.",
    ),
    k(
        "bar.widgets.now-playing.art",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show album art in the Now Playing widget. Art the player keeps on \
       this machine is read from disk; `https` art is fetched only while \
       `bar.widgets.now-playing.remote-art` is on.",
    ),
    k(
        "bar.widgets.now-playing.visualizer",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Draw the audio visualizer in Now Playing. While media plays and the \
       widget is on screen it reads the default output's monitor, reduced to \
       levels in memory and never stored, logged or sent. Off closes the \
       stream.",
    ),
    k(
        "bar.widgets.now-playing.remote-art",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Fetch Now Playing cover art the player publishes as an `https` URL, \
       over https via `curl`. This reveals the playing track to the image \
       host. Off shows the fallback glyph instead; `http` is never fetched.",
    ),
    k(
        "bar.widgets.system-usage.interval-ms",
        int(250, 10_000),
        Int(1000),
        Abyss,
        Live,
        "How often System Usage samples CPU, memory, GPU and disk, in ms.",
    ),
    k(
        "bar.widgets.system-usage.gpu",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show GPU load in System Usage, where the driver reports it.",
    ),
    k(
        "bar.widgets.system-usage.disk",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show how full a disk is in System Usage.",
    ),
    k(
        "bar.widgets.system-usage.disk-path",
        Ty::Str,
        Str("/"),
        Abyss,
        Live,
        "Absolute path on the filesystem whose fill level System Usage shows.",
    ),
    k(
        "bar.widgets.volume.step",
        int(1, 25),
        Int(5),
        Abyss,
        Live,
        "Percent the volume moves per scroll notch on the Volume widget.",
    ),
    k(
        "bar.widgets.volume.scroll",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Scrolling over the Volume widget changes the volume.",
    ),
    k(
        "bar.widgets.volume.max-percent",
        int(100, 150),
        Int(100),
        Abyss,
        Live,
        "Highest volume the Volume widget's slider and scroll reach. Above \
       100 boosts past the output's nominal level.",
    ),
    k(
        "bar.motion.enabled",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Animate the taskbar's chips and widgets to their new place, width \
       and opacity. Off snaps.",
    ),
    k(
        "bar.motion.duration-ms",
        int(0, 2000),
        Int(220),
        Abyss,
        Live,
        "How long a taskbar movement takes; with `spring`, roughly how long \
       the spring takes to settle. Zero snaps.",
    ),
    k(
        "bar.motion.curve",
        Ty::Enum(BAR_MOTION_CURVES),
        Str("spring"),
        Abyss,
        Live,
        "Curve for taskbar movement: one of the `animations` curves. `spring` \
       carries its speed through an interrupted move instead of jumping.",
    ),
    // decoration
    k(
        "decoration.profile",
        Ty::Enum(crate::gfx::ProfileSetting::NAMES),
        Str("auto"),
        Abyss,
        Live,
        "Graphics profile: the defaults of the rounding, blur, shadow and animation \
       keys below. `auto` picks one for this PC at startup (software rendering, \
       virtual machines, little RAM or an old integrated GPU get a lighter one); \
       `minimal`, `low`, `balanced` and `full` fix it. A key written in this file \
       always wins over the profile. Nothing is written back to the file.",
    ),
    k(
        "decoration.profile-governor",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "With `profile \"auto\"`: after sustained missed frames, drop one profile \
       for the rest of the session (`full` to `balanced` to `low`). Never raises \
       it and never writes the config. A fixed profile is never changed.",
    ),
    k(
        "decoration.rounding",
        int(0, 64),
        Int(9),
        Abyss,
        Live,
        "Corner radius in logical px; 0 disables. Also rounds the blur backdrop \
       behind a layer-shell surface, except one that spans an output edge to \
       edge (three anchors, or two opposite ones, with no positive exclusive \
       zone), which stays square; the taskbar uses `bar.rounding`.",
    ),
    k(
        "decoration.titlebar-height",
        int(16, 64),
        Int(32),
        Abyss,
        Live,
        "Height in logical px of the titlebar drawn above a server-side-decorated \
       window under `mode \"de\"` (COMP-05 §7.1). `wm` and `hybrid` draw no titlebar \
       and ignore it.",
    ),
    k(
        "decoration.active-opacity",
        PCT,
        Float(1.0),
        Abyss,
        Live,
        "Alpha applied to the focused window.",
    ),
    k(
        "decoration.inactive-opacity",
        PCT,
        Float(1.0),
        Abyss,
        Live,
        "Alpha applied to every unfocused window.",
    ),
    k(
        "decoration.dim-inactive",
        PCT,
        Float(0.0),
        Abyss,
        Live,
        "Strength of the darkening overlay on unfocused windows.",
    ),
    k(
        "decoration.blur.mode",
        Ty::Enum(crate::BlurMode::NAMES),
        Str("glass"),
        Abyss,
        Live,
        "What is drawn behind translucent windows and layer-shell surfaces: \
       `off`, a plain dual-Kawase `blur`, `frost` (blur with a tint and fine \
       grain) or `glass` (a saturated, smoked blur whose edge band gently \
       bends the blurred backdrop, under a neutral hairline rim). A window or \
       layer blurs when it is drawn below full opacity or its opaque region \
       leaves it uncovered. A layer's glass follows its input region: two to \
       four boxes are blurred as their union, joined by curved fillets \
       `bar.rounding` wide. Replaces the old `enabled` bool, which still loads (`#false` is `off`).",
    ),
    k(
        "decoration.blur.size",
        int(1, 64),
        Int(8),
        Abyss,
        Live,
        "Blur kernel offset. Larger is softer and costs more.",
    ),
    k(
        "decoration.blur.passes",
        int(1, 6),
        Int(4),
        Abyss,
        Live,
        "Down/up-sample pairs in the blur chain.",
    ),
    k(
        "decoration.blur.glass.refraction",
        Ty::Float { min: 0.0, max: 64.0 },
        Float(1.5),
        Abyss,
        Live,
        "`glass`: how far the bevel bends the blurred backdrop, logical px at \
       the outer edge. The centre is never bent; 0 is flat glass.",
    ),
    k(
        "decoration.blur.glass.bevel",
        int(1, 128),
        Int(16),
        Abyss,
        Live,
        "`glass`: width of the edge band the backdrop rolls off in, logical px \
       in from the edge.",
    ),
    k(
        "decoration.blur.glass.dispersion",
        PCT,
        Float(0.0),
        Abyss,
        Live,
        "`glass`: colour fringing in the bevel; 0 (the default) is none.",
    ),
    k(
        "decoration.blur.glass.rim",
        PCT,
        Float(0.5),
        Abyss,
        Live,
        "`glass`: strength of the neutral hairline rim, brightest along the \
       top-left edges with a weaker lobe at the bottom-right.",
    ),
    k(
        "decoration.blur.glass.lens.refraction",
        Ty::Float { min: 0.0, max: 96.0 },
        Float(28.0),
        Abyss,
        Live,
        "`glass` lens (small controls: shaped layer glass, glass panes): how far \
       the rim pulls the backdrop, logical px. The rim magnifies what lies just \
       inside the shape, so the bend is held to a quarter of the bevel; the \
       centre is never bent.",
    ),
    k(
        "decoration.blur.glass.lens.rim",
        PCT,
        Float(0.7),
        Abyss,
        Live,
        "`glass` lens: strength of the hairline rim.",
    ),
    k(
        "decoration.blur.glass.lens.bevel",
        int(1, 128),
        Int(40),
        Abyss,
        Live,
        "`glass` lens: widest the bevel band may be, logical px in from the \
       edge; a small shape takes at most 40% of its shorter side. This is \
       the base for each `eclipse_glass_v1` surface: its `set_bevel_scale` \
       (0.0..=4.0, default 1.0, ADR 0141) multiplies it for that surface's \
       lens panes, then the 40% rule applies. Refraction, rim and dispersion \
       are not scaled.",
    ),
    k(
        "decoration.blur.glass.lens.dispersion",
        PCT,
        Float(0.7),
        Abyss,
        Live,
        "`glass` lens: colour fringing across the bevel, following the local \
       bend; 0 is none.",
    ),
    k(
        "decoration.blur.adaptive.enabled",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Adaptive glass (ADR 0092): the backdrop's tint follows the brightness of \
       what is behind it, so text stays readable. In a dark scheme a bright \
       backdrop darkens the glass; in a light scheme a dark one lightens it. \
       Measured on the GPU; nothing is read back.",
    ),
    k(
        "decoration.blur.adaptive.strength",
        PCT,
        Float(0.3),
        Abyss,
        Live,
        "How far adaptive glass may move the tint; 0 keeps the fixed tint.",
    ),
    k(
        "decoration.blur.frost.tint",
        Ty::Color,
        Color(crate::FROST_TINT),
        Abyss,
        Live,
        "`frost`: colour mixed over the blurred backdrop; its alpha is how much.",
    ),
    k(
        "decoration.surface.tint",
        PCT,
        Float(0.70),
        Abyss,
        Live,
        "Window tint opacity over the glass. sRGB-intent; clients convert.",
    ),
    k(
        "decoration.surface.card-fill",
        Ty::Float { min: 0.0, max: 0.30 },
        Float(0.035),
        Abyss,
        Live,
        "Alpha of a hairline card's white fill. sRGB-intent; clients convert.",
    ),
    k(
        "decoration.surface.inset-fill",
        Ty::Float { min: 0.0, max: 0.30 },
        Float(0.05),
        Abyss,
        Live,
        "Alpha of an inset group's white fill. sRGB-intent; clients convert.",
    ),
    k(
        "decoration.shadow.enabled",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Drop shadow behind windows.",
    ),
    k(
        "decoration.shadow.range",
        int(0, 128),
        Int(16),
        Abyss,
        Live,
        "Shadow falloff distance, logical px.",
    ),
    k(
        "decoration.glow.enabled",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Glow around windows in their border colour.",
    ),
    k(
        "decoration.glow.active",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Glow on the focused window.",
    ),
    k(
        "decoration.glow.inactive",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Glow on unfocused windows.",
    ),
    k(
        "decoration.glow.strength",
        int(0, 100),
        Int(60),
        Abyss,
        Live,
        "Glow peak intensity, percent.",
    ),
    // animations
    k(
        "animations.preset",
        Ty::Enum(ANIMATION_PRESETS),
        Str("smooth"),
        Abyss,
        Live,
        "Animation preset: `off`, `subtle` (short fades), `smooth` (springs, \
       about 200-250ms) or `lively` (bounce, a little slower). Each event's own \
       keys below override it.",
    ),
    k(
        "animations.speed",
        Ty::Float {
            min: ANIMATION_MIN_SPEED,
            max: ANIMATION_MAX_SPEED,
        },
        Float(1.0),
        Abyss,
        Live,
        "Speed multiplier: every animation's duration is divided by it.",
    ),
    k(
        "animations.reduce-motion",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Replace motion with a short fade (at most 100ms), or with nothing \
       for window moves and workspace changes.",
    ),
    k(
        "animations.window-open.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window opening: `pop`, `fade`, `slide`, `zoom`, `rise` (in from below the screen), `drop` (from above), `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.window-open.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window opening, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.window-open.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window opening. Unset follows the preset.",
    ),
    k(
        "animations.window-close.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window closing: `pop`, `fade`, `slide`, `swipe-down` (off the bottom of the screen), `swipe-up` (off the top), `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.window-close.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window closing, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.window-close.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window closing. Unset follows the preset.",
    ),
    k(
        "animations.window-move.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window moving or resizing to its new place: `glide`, `morph`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.window-move.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window moving or resizing to its new place, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.window-move.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window moving or resizing to its new place. Unset follows the preset.",
    ),
    k(
        "animations.workspace-switch.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for switching workspace: `slide`, `slide-vertical`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.workspace-switch.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of switching workspace, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.workspace-switch.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for switching workspace. Unset follows the preset.",
    ),
    k(
        "animations.window-to-workspace.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window sent to another workspace: `carry`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.window-to-workspace.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window sent to another workspace, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.window-to-workspace.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window sent to another workspace. Unset follows the preset.",
    ),
    k(
        "animations.minimize.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window minimizing to the taskbar: `shrink`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.minimize.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window minimizing to the taskbar, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.minimize.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window minimizing to the taskbar. Unset follows the preset.",
    ),
    k(
        "animations.unminimize.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window restoring from the taskbar: `shrink`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.unminimize.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window restoring from the taskbar, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.unminimize.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window restoring from the taskbar. Unset follows the preset.",
    ),
    k(
        "animations.fullscreen.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a window entering or leaving fullscreen: `morph`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.fullscreen.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a window entering or leaving fullscreen, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.fullscreen.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a window entering or leaving fullscreen. Unset follows the preset.",
    ),
    k(
        "animations.layer-open.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a panel (layer surface) opening: `slide`, `fade`, `pop`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.layer-open.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a panel (layer surface) opening, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.layer-open.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a panel (layer surface) opening. Unset follows the preset.",
    ),
    k(
        "animations.layer-close.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a panel (layer surface) closing: `slide`, `fade`, `pop`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.layer-close.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a panel (layer surface) closing, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.layer-close.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a panel (layer surface) closing. Unset follows the preset.",
    ),
    k(
        "animations.focus.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a border changing colour as focus moves: `crossfade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.focus.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a border changing colour as focus moves, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.focus.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a border changing colour as focus moves. Unset follows the preset.",
    ),
    k(
        "animations.chip-add.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a taskbar chip appearing: `grow`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.chip-add.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a taskbar chip appearing, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.chip-add.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a taskbar chip appearing. Unset follows the preset.",
    ),
    k(
        "animations.chip-remove.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a taskbar chip leaving: `grow`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.chip-remove.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a taskbar chip leaving, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.chip-remove.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a taskbar chip leaving. Unset follows the preset.",
    ),
    k(
        "animations.bar-layout.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for taskbar chips and widgets moving to their new place: `glide`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.bar-layout.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of taskbar chips and widgets moving to their new place, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.bar-layout.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for taskbar chips and widgets moving to their new place. Unset follows the preset.",
    ),
    k(
        "animations.toast.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a notification toast arriving or leaving: `slide`, `fade`, `none`, or an add-on style `pack:style`. Unset \
       follows the preset.",
    ),
    k(
        "animations.toast.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a notification toast arriving or leaving, in ms before `speed`; 0 is off. Unset follows \
       the preset.",
    ),
    k(
        "animations.toast.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a notification toast arriving or leaving. Unset follows the preset.",
    ),
    k(
        "animations.prompt-open.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a prompt appearing (the password prompt, portal dialogs, compositor prompts): `rise`, `drop`, `pop`, `fade`, `none`, or an add-on style `pack:style`. Unset follows the preset.",
    ),
    k(
        "animations.prompt-open.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a prompt appearing, in ms before `speed`; 0 is off. Unset follows the preset.",
    ),
    k(
        "animations.prompt-open.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a prompt appearing. Unset follows the preset.",
    ),
    k(
        "animations.prompt-close.style",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Style for a prompt closing: `swipe-down`, `swipe-up`, `pop`, `fade`, `none`, or an add-on style `pack:style`. Unset follows the preset.",
    ),
    k(
        "animations.prompt-close.duration-ms",
        int(0, ANIMATION_MAX_MS as i64),
        Null,
        Abyss,
        Live,
        "Duration of a prompt closing, in ms before `speed`; 0 is off. Unset follows the preset.",
    ),
    k(
        "animations.prompt-close.curve",
        Ty::Enum(ANIMATION_CURVES),
        Null,
        Abyss,
        Live,
        "Curve for a prompt closing. Unset follows the preset.",
    ),
    // xwayland
    k(
        "xwayland.enable",
        Ty::Bool,
        Bool(true),
        Abyss,
        NeedsRestart,
        "Run an X server. Off is the strongest isolation available (ADR 0026).",
    ),
    k(
        "xwayland.scaling",
        Ty::Enum(&["compositor", "client"]),
        Str("client"),
        Abyss,
        NeedsRestart,
        "`client` maps X11 pixels 1:1 to physical pixels: games and DPI-aware \
       apps render sharp; old non-DPI-aware X apps render small. `compositor` \
       upscales X11 clients: blurry but always the right size. Default changed \
       by ADR 0078. In `client` mode X cursors are `XCURSOR_SIZE` (24 if \
       unset) times the scale, published as XSETTINGS `Gtk/CursorThemeSize` \
       and root `RESOURCE_MANAGER` `Xcursor.size`.",
    ),
    // idle
    k(
        "idle.dpms-timeout-seconds",
        int(0, 86_400),
        Null,
        Abyss,
        Live,
        "Inactivity before outputs power off. Unset or 0 disables.",
    ),
    k(
        "idle.lock-timeout-seconds",
        int(0, 86_400),
        Null,
        Abyss,
        Live,
        "Inactivity before `idle.lock-command` runs. Unset or 0 disables.",
    ),
    k(
        "idle.lock-command",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Locker to spawn on the lock timeout, `ec-ctl lock`, and to relaunch \
       (with backoff) if it dies while the session is locked. Without one the \
       lock timeout is inert.",
    ),
    k(
        "idle.suspend-timeout-seconds",
        int(0, 86_400),
        Null,
        Abyss,
        Live,
        "Inactivity before the machine suspends (`systemctl suspend`). Unset or 0 \
       never suspends on idle, the default. Idle inhibitors hold it off like \
       the other stages (ADR 0099).",
    ),
    k(
        "idle.lock-before-suspend",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Run `idle.lock-command` before an idle suspend and suspend only once the \
       session reports locked. A session that does not lock within 10 s is not \
       suspended (ADR 0099).",
    ),
    // night light (ADR 0142): read by the `ec-nightlight` user unit, not the compositor
    k(
        "night-light.enabled",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Master switch for night light. With `night-light.schedule` `off` the screen is warm all the time; with `custom` only inside the scheduled window. Changes fade over a few seconds. `ec-nightlight` (a user unit) applies it through `wlr_gamma_control`; it has no effect on a nested or headless session, which refuses gamma control.",
    ),
    k(
        "night-light.temperature",
        int(1900, 6500),
        Int(3400),
        Abyss,
        Live,
        "Colour temperature in Kelvin while night light is on. 6500 is the display's own white point (no change); lower is warmer.",
    ),
    k(
        "night-light.dim",
        int(0, 70),
        Int(0),
        Abyss,
        Live,
        "Percent the screen is dimmed while night light is on, on top of the colour temperature: 0 is no dimming, 70 is the most (the screen never goes near black). Independent of `night-light.temperature`: dim only (temperature 6500), warm only (dim 0) or both. It scales the gamma ramp, which lowers contrast and brightness on the display's own output; it is not the backlight.",
    ),
    k(
        "night-light.schedule",
        Ty::Enum(NIGHT_LIGHT_SCHEDULES),
        Str("off"),
        Abyss,
        Live,
        "`off`: warm whenever `night-light.enabled` is on. `custom`: warm only between `night-light.from` and `night-light.to` in local time, and only while enabled. There is no sunrise or sunset mode: night light never uses your location (ADR 0084).",
    ),
    k(
        "night-light.from",
        Ty::Str,
        Str("21:00"),
        Abyss,
        Live,
        "Local time (24-hour `HH:MM`) the `custom` schedule starts warming. A window that ends before it starts wraps past midnight; equal times mean an empty window.",
    ),
    k(
        "night-light.to",
        Ty::Str,
        Str("07:00"),
        Abyss,
        Live,
        "Local time (24-hour `HH:MM`) the `custom` schedule stops warming.",
    ),
    // input
    k("input.kb-layout", Ty::Str, Str("us"), Abyss, Live, "XKB layout."),
    k("input.kb-variant", Ty::Str, Str(""), Abyss, Live, "XKB variant."),
    k(
        "input.kb-options",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "XKB options string.",
    ),
    k(
        "input.repeat-rate",
        int(0, 255),
        Int(40),
        Abyss,
        Live,
        "Key repeats per second.",
    ),
    k(
        "input.repeat-delay",
        int(0, 5_000),
        Int(300),
        Abyss,
        Live,
        "Milliseconds held before a key starts repeating.",
    ),
    k(
        "input.accel-profile",
        Ty::Enum(&["adaptive", "flat"]),
        Str("adaptive"),
        Abyss,
        Live,
        "Pointer acceleration profile.",
    ),
    k(
        "input.accel-speed",
        Ty::Float { min: -1.0, max: 1.0 },
        Float(0.0),
        Abyss,
        Live,
        "Pointer speed, -1 slowest to 1 fastest; 0 is the device's default.",
    ),
    k(
        "input.scroll-method",
        Ty::Enum(&["default", "none", "on-button-down"]),
        Str("default"),
        Abyss,
        Live,
        "Scroll method for mice and trackpoints (touchpads have their own): \
       `on-button-down` scrolls by moving while the middle button is held, \
       `default` keeps each device's own.",
    ),
    k(
        "input.touchpad.natural-scroll",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Invert touchpad scroll direction.",
    ),
    k(
        "input.touchpad.tap-to-click",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Treat a tap as a click: one finger is a left click, two fingers a right click, three a middle click.",
    ),
    k(
        "input.touchpad.dwt",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Disable the touchpad while typing.",
    ),
    k(
        "input.touchpad.click-method",
        Ty::Enum(&["clickfinger", "button-areas"]),
        Str("clickfinger"),
        Abyss,
        Live,
        "Touchpad click method: finger count or bottom-corner button areas.",
    ),
    k(
        "input.touchpad.tap-and-drag",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Tap, then tap and hold, to drag.",
    ),
    k(
        "input.touchpad.scroll-method",
        Ty::Enum(&["two-finger", "edge", "none"]),
        Str("two-finger"),
        Abyss,
        Live,
        "Touchpad scrolling: two fingers, one finger along the edge, or off.",
    ),
    // launcher: the centred sheet and the bar's start menu (COMP-13)
    k(
        "launcher.style",
        Ty::Enum(&["centered", "menu"]),
        Str("centered"),
        Abyss,
        Live,
        "Which launcher the eclipse button and the launcher keybinds open: \
       the centred sheet, or a start menu that grows out of the bar. \
       Replaces `bar.launcher-style`, which still loads.",
    ),
    k(
        "launcher.centered.width",
        int(360, 1200),
        Int(540),
        Abyss,
        Live,
        "Width of the centred launcher, in logical pixels. Read when the \
       launcher opens.",
    ),
    k(
        "launcher.centered.max-rows",
        int(3, 16),
        Int(6),
        Abyss,
        Live,
        "How many results the centred launcher shows before it scrolls.",
    ),
    k(
        "launcher.centered.anchor",
        Ty::Enum(LAUNCHER_ANCHORS),
        Str("center"),
        Abyss,
        Live,
        "Where the centred launcher sits on the output: the middle, or near \
       the top or bottom edge.",
    ),
    k(
        "launcher.menu.max-rows",
        int(3, 16),
        Int(8),
        Abyss,
        Live,
        "How many results the start menu shows before it scrolls.",
    ),
    k(
        "launcher.search.path-binaries",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Also find the programs on PATH by name. They answer a typed query \
       only, never the empty list.",
    ),
    k(
        "launcher.search.terminal-apps",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "List `Terminal=true` applications. Needs `misc.terminal-command`; \
       without one they are never listed.",
    ),
    k(
        "launcher.search.match-descriptions",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Let a query match an application's description as well as its \
       name and keywords.",
    ),
    k(
        "launcher.search.frecency",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Rank the applications you launch most and most recently first, \
       and remember launches (a count and a time per application, never \
       what you typed).",
    ),
    k(
        "launcher.bind.open",
        Ty::Str,
        Str("Super+E"),
        Abyss,
        Live,
        "Chord that opens the launcher, like `Super+E`; `none` unbinds it. \
       A `bind` block on the same chord wins.",
    ),
    k(
        "launcher.bind.run",
        Ty::Str,
        Str("Super+R"),
        Abyss,
        Live,
        "Second chord that opens the launcher, like `Super+R`; `none` \
       unbinds it.",
    ),
    // fog: Fog's keyboard shortcuts (FOG §UI and navigation); see `fog_keys`
    k(
        "fog.bind.down",
        Ty::Str,
        Str("j down"),
        Abyss,
        Live,
        "Chords for Fog's `down` action, space-separated like `j`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.up",
        Ty::Str,
        Str("k up"),
        Abyss,
        Live,
        "Chords for Fog's `up` action, space-separated like `k`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.open",
        Ty::Str,
        Str("l enter right"),
        Abyss,
        Live,
        "Chords for Fog's `open` action, space-separated like `l`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.parent",
        Ty::Str,
        Str("h left alt+up"),
        Abyss,
        Live,
        "Chords for Fog's `parent` action, space-separated like `h`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.back",
        Ty::Str,
        Str("backspace alt+left"),
        Abyss,
        Live,
        "Chords for Fog's `back` action, space-separated like `backspace`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.forward",
        Ty::Str,
        Str("alt+right"),
        Abyss,
        Live,
        "Chords for Fog's `forward` action, space-separated like `alt+right`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.top",
        Ty::Str,
        Str("g home"),
        Abyss,
        Live,
        "Chords for Fog's `top` action, space-separated like `g`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.bottom",
        Ty::Str,
        Str("G end"),
        Abyss,
        Live,
        "Chords for Fog's `bottom` action, space-separated like `G`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.palette",
        Ty::Str,
        Str("ctrl+p :"),
        Abyss,
        Live,
        "Chords for Fog's `palette` action, space-separated like `ctrl+p`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.quick-look",
        Ty::Str,
        Str("space"),
        Abyss,
        Live,
        "Chords for Fog's `quick-look` action, space-separated like `space`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.visual",
        Ty::Str,
        Str("v"),
        Abyss,
        Live,
        "Chords for Fog's `visual` action, space-separated like `v`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.select-all",
        Ty::Str,
        Str("ctrl+a"),
        Abyss,
        Live,
        "Chords for Fog's `select-all` action, space-separated like `ctrl+a`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.path-edit",
        Ty::Str,
        Str("ctrl+l"),
        Abyss,
        Live,
        "Chords for Fog's `path-edit` action, space-separated like `ctrl+l`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.copy",
        Ty::Str,
        Str("ctrl+c"),
        Abyss,
        Live,
        "Chords for Fog's `copy` action, space-separated like `ctrl+c`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.cut",
        Ty::Str,
        Str("ctrl+x"),
        Abyss,
        Live,
        "Chords for Fog's `cut` action, space-separated like `ctrl+x`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.paste",
        Ty::Str,
        Str("ctrl+v"),
        Abyss,
        Live,
        "Chords for Fog's `paste` action, space-separated like `ctrl+v`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.rename",
        Ty::Str,
        Str("f2"),
        Abyss,
        Live,
        "Chords for Fog's `rename` action, space-separated like `f2`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.trash",
        Ty::Str,
        Str("delete"),
        Abyss,
        Live,
        "Chords for Fog's `trash` action, space-separated like `delete`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.delete",
        Ty::Str,
        Str("shift+delete"),
        Abyss,
        Live,
        "Chords for Fog's `delete` action, space-separated like `shift+delete`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.undo",
        Ty::Str,
        Str("ctrl+z"),
        Abyss,
        Live,
        "Chords for Fog's `undo` action, space-separated like `ctrl+z`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.new-folder",
        Ty::Str,
        Str("ctrl+shift+n"),
        Abyss,
        Live,
        "Chords for Fog's `new-folder` action, space-separated like `ctrl+shift+n`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.new-file",
        Ty::Str,
        Str("ctrl+alt+n"),
        Abyss,
        Live,
        "Chords for Fog's `new-file` action, space-separated like `ctrl+alt+n`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.restore",
        Ty::Str,
        Str("ctrl+r"),
        Abyss,
        Live,
        "Chords for Fog's `restore` action, space-separated like `ctrl+r`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.toggle-hidden",
        Ty::Str,
        Str("ctrl+h"),
        Abyss,
        Live,
        "Chords for Fog's `toggle-hidden` action, space-separated like `ctrl+h`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.new-tab",
        Ty::Str,
        Str("ctrl+t"),
        Abyss,
        Live,
        "Chords for Fog's `new-tab` action, space-separated like `ctrl+t`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.close-tab",
        Ty::Str,
        Str("ctrl+w"),
        Abyss,
        Live,
        "Chords for Fog's `close-tab` action, space-separated like `ctrl+w`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.split-toggle",
        Ty::Str,
        Str("ctrl+backslash"),
        Abyss,
        Live,
        "Chords for Fog's `split-toggle` action, space-separated like `ctrl+backslash`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.next-tab",
        Ty::Str,
        Str("ctrl+tab"),
        Abyss,
        Live,
        "Chords for Fog's `next-tab` action, space-separated like `ctrl+tab`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.prev-tab",
        Ty::Str,
        Str("ctrl+shift+tab"),
        Abyss,
        Live,
        "Chords for Fog's `prev-tab` action, space-separated like `ctrl+shift+tab`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.toggle-sidebar",
        Ty::Str,
        Str("ctrl+b"),
        Abyss,
        Live,
        "Chords for Fog's `toggle-sidebar` action, space-separated like `ctrl+b`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.focus-places",
        Ty::Str,
        Str("tab"),
        Abyss,
        Live,
        "Chords for Fog's `focus-places` action, space-separated like `tab`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.focus-jobs",
        Ty::Str,
        Str("ctrl+j"),
        Abyss,
        Live,
        "Chords for Fog's `focus-jobs` action, space-separated like `ctrl+j`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-name",
        Ty::Str,
        Str("alt+1"),
        Abyss,
        Live,
        "Chords for Fog's `sort-name` action, space-separated like `alt+1`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-size",
        Ty::Str,
        Str("alt+2"),
        Abyss,
        Live,
        "Chords for Fog's `sort-size` action, space-separated like `alt+2`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-modified",
        Ty::Str,
        Str("alt+3"),
        Abyss,
        Live,
        "Chords for Fog's `sort-modified` action, space-separated like `alt+3`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-type",
        Ty::Str,
        Str("alt+4"),
        Abyss,
        Live,
        "Chords for Fog's `sort-type` action, space-separated like `alt+4`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-reverse",
        Ty::Str,
        Str("alt+r"),
        Abyss,
        Live,
        "Chords for Fog's `sort-reverse` action, space-separated like `alt+r`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.sort-dirs-first",
        Ty::Str,
        Str("alt+d"),
        Abyss,
        Live,
        "Chords for Fog's `sort-dirs-first` action, space-separated like `alt+d`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.search",
        Ty::Str,
        Str("ctrl+f"),
        Abyss,
        Live,
        "Chords for Fog's `search` action, space-separated like `ctrl+f`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.reveal",
        Ty::Str,
        Str("ctrl+enter"),
        Abyss,
        Live,
        "Chords for Fog's `reveal` action, space-separated like `ctrl+enter`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.view-list",
        Ty::Str,
        Str("ctrl+1"),
        Abyss,
        Live,
        "Chords for Fog's `view-list` action, space-separated like `ctrl+1`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.view-grid",
        Ty::Str,
        Str("ctrl+2"),
        Abyss,
        Live,
        "Chords for Fog's `view-grid` action, space-separated like `ctrl+2`; `none` unbinds it. Fog reads it live.",
    ),
    k(
        "fog.bind.context-menu",
        Ty::Str,
        Str("menu shift+f10"),
        Abyss,
        Live,
        "Chords for Fog's `context-menu` action, space-separated like `menu`; `none` unbinds it. Fog reads it live.",
    ),
    // ui: shared by the shell's own surfaces
    k(
        "ui.show-key-hints",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show the keyboard control hints in the launcher and the start menu.",
    ),
    k(
        "ui.capture-toasts",
        Ty::Enum(crate::CaptureToasts::NAMES),
        Str("redact"),
        Abyss,
        Live,
        "What notification toasts do while a screen is being shared or \
       recorded (ADR 0106). `redact` covers the toast in the shared image \
       with a \"Private: Redacted\" card and shows it to you normally; \
       `hold` keeps toasts back until the share ends; `history` sends them \
       straight to the notification history; `show` shares them like any \
       other window. Only `show` can put a toast's text in a share.",
    ),
    k(
        "ui.toasts-over-fullscreen",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Show notification toasts over a fullscreen window (ADR 0127). Off \
       suppresses them while something is fullscreen and keeps them in the \
       history as unread; a system question waits until fullscreen ends.",
    ),
    k(
        "ui.restore-offer-in-quiet",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Show the session-restore offer (\"Eclipse ended unexpectedly\") once \
       even in Quiet or Do Not Disturb (ADR 0131); the mode applies again \
       afterwards. Off drops the offer in those modes.",
    ),
    k(
        "ui.capture-indicator-color",
        Ty::Color,
        Color(crate::bar::CAPTURE_INDICATOR_COLOR),
        Abyss,
        Live,
        "Pupil colour of the capture indicator, the taskbar's eclipse eye \
       the compositor draws while a client captures the screen. Alpha is \
       ignored: the indicator is always opaque.",
    ),
    k(
        "ui.remote-shell-indicator-color",
        Ty::Color,
        Color(crate::bar::REMOTE_SHELL_INDICATOR_COLOR),
        Abyss,
        Live,
        "Colour of the remote-shell light in the eclipse eye the compositor \
       draws while the remote-shell add-on has a lease running or a phone \
       attached (the pupil: still while a shell could be opened, moving while \
       one is attached; the iris ring while a capture owns the pupil). \
       Alpha is ignored: the indicator is always opaque.",
    ),
    // settings: the settings app's own preferences
    k(
        "settings.search.frecency",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Nudge the settings search results you open often up among \
       near ties, and remember which results you opened (never what \
       you typed).",
    ),
    // power
    k(
        "power.smart",
        Ty::Bool,
        Bool(true),
        Abyss,
        Live,
        "Switches power profile automatically: by game, and on low battery.",
    ),
    k(
        "power.gaming-profile",
        Ty::Enum(crate::PowerChoice::NAMES),
        Str("performance"),
        Abyss,
        Live,
        "The power profile to use while a game window is open.",
    ),
    k(
        "power.idle-profile",
        Ty::Enum(crate::PowerChoice::NAMES),
        Str("balanced"),
        Abyss,
        Live,
        "The power profile to return to when no game is open and the battery is not low.",
    ),
    k(
        "power.low-battery-percent",
        int(5, 50),
        Int(25),
        Abyss,
        Live,
        "Battery percentage at or below which the low battery profile applies. Applies while unplugged.",
    ),
    k(
        "power.low-battery-profile",
        Ty::Enum(crate::PowerChoice::NAMES),
        Str("power-saver"),
        Abyss,
        Live,
        "The power profile to use on low battery. Outranks the gaming profile.",
    ),
    // misc
    k(
        "misc.render-device",
        Ty::Str,
        Null,
        Abyss,
        NeedsRestart,
        "`auto`, a /dev/dri/… path, or `pci:DDDD:BB:DD.F`. The CLI flag and \
       ECLIPSE_RENDER_DEVICE both override it.",
    ),
    k(
        "misc.gpu-mode",
        Ty::Enum(crate::GpuMode::NAMES),
        Str("hybrid"),
        Abyss,
        NeedsRestart,
        "Which GPUs are used on a hybrid-graphics machine. `integrated` never \
       opens the discrete GPU (its outputs stay dark, it can power off); \
       `hybrid` renders on the primary GPU (copying to outputs wired to the \
       other GPU unless `misc.secondary-compositing` is on) and runs opted-in \
       apps on the discrete GPU; `dedicated` renders everything on the \
       discrete GPU. `misc.render-device`, when set, still pins the primary.",
    ),
    k(
        "misc.secondary-compositing",
        Ty::Bool,
        Bool(false),
        Abyss,
        NeedsRestart,
        "Composite outputs wired to a secondary GPU on that GPU (needs it to \
       sample the primary GPU's client buffers). Off by default: the \
       primary GPU renders every output and the secondary's screen receives \
       a copy, as other compositors do. Ignored in `dedicated`, which always \
       copies.",
    ),
    k(
        "misc.discrete-gpu-apps",
        Ty::StrList,
        EmptyList,
        Abyss,
        Live,
        "Desktop-entry ids (the `.desktop` file's name without the suffix) \
       always launched on the discrete GPU in `hybrid` mode, on top of the \
       entries that ask for it themselves (`PrefersNonDefaultGPU`).",
    ),
    k(
        "updates.notify",
        Ty::Enum(crate::UpdateNotify::NAMES),
        Str("weekly"),
        Abyss,
        Live,
        "How often the taskbar reminds you that updates are waiting. A new EclipseOS \
       release or a security fix is announced at once; `off` silences both.",
    ),
    k(
        "misc.terminal-command",
        Ty::Str,
        Null,
        Abyss,
        Live,
        "Terminal emulator used to launch `Terminal=true` .desktop entries \
       (`$term -e <argv>`). Unset: those entries are dropped from the app \
       index rather than shown and refused, whatever \
       `launcher.search.terminal-apps` says.",
    ),
    // setup: recorded by ec-setup (D-07 §4), read by nothing at runtime
    k(
        "setup.profile",
        Ty::Enum(SETUP_PROFILES),
        Str("standard"),
        Abyss,
        Live,
        "Setup profile chosen in ec-setup (COMP-17 §2.1). A record for \
       reference only: nothing reads it at runtime, and changing it does not \
       change any other value.",
    ),
    k(
        "setup.complete",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "Set when ec-setup applies (D-07 §4). `ec-ctl setup reset` \
       clears it so setup runs again.",
    ),
    k(
        "setup.pending-preset",
        Ty::Bool,
        Bool(false),
        Abyss,
        Live,
        "The Agentic curated policy preset was chosen in setup and is not \
       loaded yet. A nudge only: the preset is loaded through the policy \
       editor on the installed system (D-07 §4.5).",
    ),
    // --- policy-owned: the security surface -------------------------------
    k(
        "misc.scripted-input",
        Ty::Bool,
        Bool(false),
        Policy,
        Live,
        "Let the control socket synthesise human input (COMP-13 §2.2).",
    ),
    k(
        "clipboard.data-control-allow",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "Executables allowed to bind zwlr_data_control_manager_v1 (ADR 0094). \
       Empty denies everyone — data control reads every selection.",
    ),
    k(
        "capture.allow",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "Executables allowed to bind zwlr_screencopy_manager_v1 and \
       ext_image_copy_capture_manager_v1 (ADR 0094). Empty denies everyone.",
    ),
    k(
        "capture.redact-app-id",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "app_ids whose windows are `secret`: never composited into a capture \
       target, only a solid placeholder (COMP-02 §7).",
    ),
    k(
        "capture.hide-layer",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "exe:namespace pairs whose layer surfaces are omitted from every \
       capture: shown on screen, absent from screenshots and screen shares, \
       with whatever is beneath showing instead. Only surfaces up to 64x64 \
       logical px qualify (ADR 0056). Empty hides nothing.",
    ),
    k(
        "input-method.allow",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "Executables allowed to bind zwp_input_method_manager_v2 and act as \
       the input method (ADR 0094). Empty denies everyone; the image's \
       policy.kdl lists the common IME daemons.",
    ),
    k(
        "virtual-pointer.allow",
        Ty::StrList,
        EmptyList,
        Policy,
        Live,
        "Executables allowed to bind zwlr_virtual_pointer_manager_v1 and \
       inject pointer input (COMP-06 §2, ADR 0094). Empty denies everyone.",
    ),
];

/// Owner of a whole top-level node, when every key under it agrees.
///
/// `None` means either "not in the schema" or "mixed" — `misc` holds
/// `render-device` (abyss) beside `scripted-input` (policy), and `windowrule`
/// is decided per action. Both are checked one key at a time instead.
pub fn node_owner(node: &str) -> Option<Owner> {
    if let Some(c) = COLLECTIONS.iter().find(|c| c.node == node) {
        // windowrule's owner is its action's; see RULE_ACTIONS.
        return if c.node == "windowrule" {
            None
        } else {
            Some(c.owner)
        };
    }
    // A top-level scalar (`mode`) is its own node.
    if let Some(k) = get_key(node) {
        return Some(k.owner);
    }
    let prefix = format!("{node}.");
    let mut owners = TABLE
        .iter()
        .filter(|k| k.path.starts_with(&prefix))
        .map(|k| k.owner);
    let first = owners.next()?;
    owners.all(|o| o == first).then_some(first)
}

pub fn get_key(path: &str) -> Option<&'static Key> {
    TABLE.iter().find(|k| k.path == path)
}

/// A UI-only hint on top of an `Int` key's validation `max`: the top of a
/// comfortable mouse-drag span for a Settings slider, for a key whose
/// validation range is wide relative to its meaningful precision. Purely
/// additive — [`Ty::Int`]'s `max` stays the real, enforced bound; this never
/// tightens or loosens it, and a key absent here carries no hint at all.
/// Sourced from this table rather than a [`Key`] field so the ~90 unrelated
/// rows in [`TABLE`] don't all take a new column.
pub const DRAG_MAX: &[(&str, i64)] = &[
    ("general.gaps-in", 64),
    ("general.gaps-in-vertical", 64),
    ("general.gaps-out", 64),
    ("general.gaps-out-vertical", 64),
    ("general.border-size", 24),
    // Edge-drop strip width (COMP-05 §3); default 40, so 200 is a 5x drag span.
    ("general.drop-edge-band", 200),
    // Matches `bar.rounding`'s own range (`int(0, 64)`).
    ("decoration.rounding", 64),
    ("idle.dpms-timeout-seconds", 3600),
    ("idle.lock-timeout-seconds", 3600),
    ("idle.suspend-timeout-seconds", 3600),
    ("input.repeat-delay", 1000),
];

/// The drag-max hint for `path`, if any. See [`DRAG_MAX`].
pub fn drag_max(path: &str) -> Option<i64> {
    DRAG_MAX.iter().find(|(p, _)| *p == path).map(|(_, v)| *v)
}

/// A repeating construct: several nodes of the same name, each with its own
/// identity. These are not settable through `set_config_value` v1 — editing one
/// means naming *which* one, which is list-identity semantics and its own work
/// item — so they are listed here for the GUI to render and for
/// `ci/gui-coverage-exceptions.txt` to point at.
#[derive(Debug, Clone, Copy)]
pub struct Collection {
    pub node: &'static str,
    pub owner: Owner,
    pub doc: &'static str,
}

pub const COLLECTIONS: &[Collection] = &[
    Collection { node: "bind", owner: Abyss, doc: "A key binding: `bind [\"<modifiers>\"] \"<keysym>\" { <action>; }`, e.g. `bind \"SUPER SHIFT\" \"Return\" { spawn \"apotheosis\"; }`. `Super+Escape`, `Super+Shift+Escape` and `Super+space` are reserved and cannot be bound." },
    Collection { node: "gesture", owner: Abyss, doc: "A touchpad swipe binding: `gesture \"swipe\" <fingers> \"<direction>\" { <action>; }`. `fingers` is 3 or 4, `direction` is `left`, `right`, `up` or `down`, and the action is anything `bind` accepts. A bound finger count is the compositor's for the whole swipe; unbound swipes, pinches and holds reach the app. Defaults: 3-finger `left` runs `workspace-next`, 3-finger `right` runs `workspace-prev`. A `gesture` for the same fingers and direction replaces the default. A touchpad window drag: `gesture \"drag\" <fingers> \"<modifiers>\" { move-window; }`. `fingers` is 2, 3 or 4 and at least one modifier is required. With exactly those modifiers held when the fingers start moving, the drag moves the window under the pointer the way a `mousebind` move does, and none of it reaches the app; without them two-finger scrolling is untouched. A finger count cannot be both swiped and dragged. Default: `gesture \"drag\" 2 \"Super\" { move-window; }`. A drag for the same fingers replaces the default; `gesture \"drag\" <fingers> { none; }` switches it off." },
    Collection { node: "mousebind", owner: Abyss, doc: "A modifier + mouse-button binding: `mousebind \"<modifiers>\" \"<button>\" { <action>; }`. `button` is `left`, `right` or `middle`, and the action is `move-window` or `resize-window`. With exactly those modifiers held, pressing the button over a window drags it (move) or drags its nearest corner (resize). Under the `radiant` layout a moved tile drags over its placeholder and lands on the drop the guides show; under the other layouts, and for a resize, a tiled window is floated first. The press never reaches the client. At least one modifier is required. Defaults: `Alt` + `left` runs `move-window`, `Alt` + `right` runs `resize-window`. A `mousebind` for the same modifiers and button replaces the default." },
    Collection { node: "output", owner: Abyss, doc: "Per-output settings: `output \"<glob>\" { … }`. The glob (`*` only) matches the connector name or the persistent identity; later blocks override earlier ones key by key." },
    Collection { node: "workspace", owner: Abyss, doc: "Per-workspace layout override." },
    Collection { node: "widget", owner: Abyss, doc: "A custom taskbar widget, written inside `bar { }` (ADR 0065): `widget \"<name>\" { exec \"<argv0>\" \"<arg>\"…; interval-ms <ms>; }`; or `stream #true` instead of `interval-ms`, for a command that keeps running and prints one update per line; or `source \"<source>\"` with a `format` instead of `exec`. `bar.widgets.order` draws it as `custom:<name>`. Commands run argv-exec, never through a shell, off the draw path, with a timeout and a 4 KiB line cap, and are killed on reload or removal. A line of output is plain text or JSON `{text, detail, tooltip, state}`; it is shown as plain text, never markup, and never logged. A command has exactly your authority and gains nothing from the taskbar. A later block with the same name replaces an earlier one. `get_config` lists every block, in file order, under `collections.widget` as `{\"name\", \"kind\": \"exec\" | \"stream\" | \"source\", \"exec\": [argv] | null, \"interval-ms\": int | null, \"source\": string | null, \"format\": string | null, \"icon\": string | null, \"on-click\": [argv] | null, \"on-scroll-up\": [argv] | null, \"on-scroll-down\": [argv] | null, \"approval\": \"approved\", \"premade\": bool}`, every field always present: `exec` is set for `exec` and `stream`, `interval-ms` for `exec` only, `source` and `format` for `source` only; `premade` is true when the block is identical to the catalog block of the same name. Widgets are an add-on hook (ADR 0066): unless an installed add-on (the taskbar) turns on `taskbar-widgets`, `widget` blocks are ignored rather than refused, their `custom:` ids are dropped from `bar.widgets.*`, `collections.widget` is empty and `set_config_collection` for `widget` is refused. With the hook on, the premade catalog (`/usr/share/eclipse/widgets/*.kdl`, each file only `bar { widget … }`) is the lowest config layer, below `/etc/eclipse/abyss.kdl`, so `custom:<premade>` works with no block of your own and a block of the same name replaces it. Command widgets need your approval (ADR 0067): an `exec` or `stream` widget runs only if it is an unedited catalog block or you approved exactly this definition (name, argv, interval or stream, and actions) in the compositor-drawn prompt. Anything else, an edited premade or a new command, is withheld: it does not run, its `custom:` id stays and draws nothing, and `collections.widget` lists it as `{\"name\", \"approval\": \"pending\", \"premade\": false, \"altered\": bool}` with no command fields (`altered` is true for an edited premade). Any later edit withholds it again. Not now lasts for the session; the control-socket method `review_widget {\"name\"}` (owner only) brings the prompt back, returns `{\"name\", \"queued\": bool}`, never shows two prompts for one widget, and cannot approve anything itself. `approval`, `premade` and `altered` are ignored on write." },
    Collection { node: "action", owner: Abyss, doc: "A one-tap quick action on the taskbar, written inside `bar { }`: `action \"<id>\" { label \"Mute\"; icon \"audio-volume-muted\"; exec \"pactl\" \"set-sink-mute\" \"@DEFAULT_SINK@\" \"toggle\"; }`, or `app \"<desktop-id>\"` instead of `exec`. Exactly one of `exec` and `app`, and `label` is required. A later block with the same id replaces an earlier one. At most 12. `exec` is argv-exec, never through a shell, and it runs only once you approve exactly this command (ADR 0067), the same approval a command widget needs: until then the button does nothing. `app` launches a desktop entry the way the launcher does and needs no approval. Ids are `[A-Za-z0-9_-]`, at most 32 characters. The control socket cannot write this collection and does not serve it through `get_config`." },
    Collection { node: "windowrule", owner: Abyss, doc: "A rule matched against windows at map time. Placement actions apply once, at map; property actions re-apply on every commit and on a float toggle (COMP-05 §4, C-22). Its *action* decides the owning file." },
    Collection { node: "theme", owner: Abyss, doc: "A user theme (ADR 0084): `theme \"<name>\" { inherit \"dark\"; base \"#0b0906\"; ink \"#ffffff\"; accent \"#f2c33c\"; accent-text \"#f5cf5c\"; frost-tint \"#17140f\"; rim 0.2; }`. Any subset of the keys; an unset seed is inherited from `inherit`, a built-in (`dark`, `light`) or an earlier theme, and `inherit` defaults to `dark`. Colours are `#rrggbb`, opaque; `rim` is 0.0 to 1.0. A theme is selected with `general.theme-dark` / `general.theme-light`; whether it counts as dark or light follows its `base` luminance. It is refused, and the last good config kept, if text or accent text on its `base` is under 4.5:1, secondary text under 3:1, a seed does not parse, `inherit` names no earlier theme (so no cycles), or the name is `dark` or `light` (built in) or already defined. An explicit `blur { frost { tint } }`, `blur { glass { rim } }` or `annotations { }` key still wins over the theme. KDL-only: not settable over the socket and not listed by `get_config`; `get_theme` returns the active one." },
    Collection { node: "input.device", owner: Abyss, doc: "Per-device pointer settings, written inside `input { }`: `device \"<name>\" { accel-profile \"flat\"; accel-speed -0.3; scroll-method \"on-button-down\"; touchpad { tap-to-click #true; scroll-method \"edge\"; } calibration 1 0 0 0 1 0; }`. `<name>` is the libinput device name, matched exactly (`libinput list-devices` prints it); every device of that name gets the block. Any subset of `accel-profile`, `accel-speed`, `scroll-method` and a `touchpad { }` with any of the `input.touchpad.*` keys, each validated as its global key is; a key left out inherits the global one, and a key set here wins over it. `touchpad` keys reach only a touchpad, `scroll-method` only a device that is not one. `calibration a b c d e f` is libinput's 2x3 calibration matrix for a touchscreen or tablet, row-major, six numbers; it is only allowed in a device block, and a device without one keeps its default matrix. A later block for the same name overrides an earlier one key by key. KDL-only: not settable over the socket, and not listed by `get_config`." },
    Collection { node: "wallpaper.output", owner: Abyss, doc: "A per-output wallpaper override, written inside `wallpaper { }`: `output \"<name>\" { path \"…\"; mode \"fit\"; color \"#rrggbb\"; }`, any subset of the three keys, each validated as its `wallpaper.*` key is; a key left out inherits the global one. `<name>` is the connector name (`DP-1`). A later block for the same name overrides an earlier one key by key. Settable over the socket: `set_config_collection` with `collection` `\"wallpaper.output\"`, `op` `\"upsert\"` (an `entry` of any subset of `path`, `mode`, `color`; a key absent or `null` inherits) or `\"remove\"`; `upsert` replaces the whole block and `remove` deletes every block of that name. `get_config` lists them, in file order, under `collections.\"wallpaper.output\"` as `{\"output\", \"path\": string | null, \"mode\": string | null, \"color\": \"#rrggbbaa\" | null}`, every field always present; `null` means inherited." },
];

/// `windowrule` is the one construct whose criticality is mixed: `float` is
/// cosmetic, `sensitivity` is the redaction class. So ownership is per-action
/// data rather than per-node, and `apply_windowrule` refuses in both directions.
///
/// `no-agent` is policy-owned: it decides whether an agent can see a window at
/// all, which is the same kind of decision as `sensitivity`.
///
/// `irreversible-capable` is policy-owned too: `false` takes an app out of the
/// S-06 §3.3 app-capable prompt fallback, which is a security decision.
pub const RULE_ACTIONS: &[(&str, Owner)] = &[
    ("float", Abyss),
    ("tile", Abyss),
    ("fullscreen", Abyss),
    ("size", Abyss),
    ("position", Abyss),
    ("output", Abyss),
    ("opacity", Abyss),
    ("translucent-region", Abyss),
    ("blur", Abyss),
    ("workspace", Abyss),
    ("no-focus-steal", Abyss),
    ("idle-inhibit", Abyss),
    ("sensitivity", Policy),
    ("app-trust", Policy),
    ("seat-compat", Policy),
    ("no-agent", Policy),
    ("irreversible-capable", Policy),
];

pub fn rule_owner(action: &str) -> Option<Owner> {
    RULE_ACTIONS.iter().find(|(a, _)| *a == action).map(|(_, o)| *o)
}

/// One sub-node or argument form a construct accepts. `names[0]` is canonical,
/// the rest are aliases; `args` is the argument syntax as a human writes it;
/// every entry in `examples` is fed through `Config::apply` by the tests below,
/// so the syntax `docs/CONFIG.md` shows is syntax the parser takes.
///
/// The parser looks a name up here before dispatching on it, so a form it
/// handles but this list omits is refused rather than silently undocumented.
#[derive(Debug, Clone, Copy)]
pub struct Form {
    pub names: &'static [&'static str],
    pub args: &'static str,
    pub examples: &'static [&'static str],
    pub doc: &'static str,
}

const fn form(
    names: &'static [&'static str],
    args: &'static str,
    examples: &'static [&'static str],
    doc: &'static str,
) -> Form {
    Form {
        names,
        args,
        examples,
        doc,
    }
}

/// The form in `forms` answering to `name`, alias or not.
pub fn find(forms: &'static [Form], name: &str) -> Option<&'static Form> {
    forms.iter().find(|f| f.names.contains(&name))
}

/// `bar.fold-style`.
pub const BAR_FOLD_STYLES: &[&str] = &["slide", "strip"];
/// `bar.fold-curve`: the easings plus `spring`.
pub const BAR_FOLD_CURVES: &[&str] = &["linear", "ease-in", "ease-out", "ease-in-out", "spring"];
/// Plain easings: the legacy `animation` node.
pub const EASING_CURVES: &[&str] = &["linear", "ease-in", "ease-out", "ease-in-out"];
/// Every animation curve: the easings plus `spring` and `bounce`. In
/// [`crate::animations::Curve`] order; a test pins the two together.
pub const ANIMATION_CURVES: &[&str] = &["linear", "ease-in", "ease-out", "ease-in-out", "spring", "bounce"];
/// `animations.preset`, in [`crate::animations::Preset`] order.
pub const ANIMATION_PRESETS: &[&str] = &["off", "subtle", "smooth", "lively"];
pub const ANIMATION_MIN_SPEED: f64 = 0.25;
pub const ANIMATION_MAX_SPEED: f64 = 4.0;
/// The legacy `animation` node's defaults.
pub const ANIMATION_DEFAULT_CURVE: &str = "ease-out";
pub const ANIMATION_DEFAULT_MS: u32 = 150;
/// A longer duration is refused, not clamped.
pub const ANIMATION_MAX_MS: u32 = 10_000;

/// `bar.motion.curve`: the same curves as `animations`.
pub const BAR_MOTION_CURVES: &[&str] = ANIMATION_CURVES;

/// Built-in taskbar widget ids (ADR 0065). `custom:<name>` names a `widget`
/// block instead.
pub const BAR_WIDGET_IDS: &[&str] = &[
    "now-playing",
    "system-usage",
    "volume",
    "network",
    "bluetooth",
    "battery",
    "quick-actions",
    "tray",
    "progress",
    "power",
    "clock",
];
/// The prefix a custom widget's id carries in `bar.widgets.order`.
pub const BAR_WIDGET_CUSTOM_PREFIX: &str = "custom:";
pub const BAR_WIDGET_DEFAULT_ORDER: &[&str] = &[
    "now-playing",
    "volume",
    "network",
    "bluetooth",
    "battery",
    "quick-actions",
    "tray",
    "progress",
    "power",
    "clock",
];
pub const BAR_WIDGET_DEFAULT_IMPORTANT: &[&str] = &["clock", "battery"];
/// Built-in applet ids `bar.tray.pinned`/`hidden` carried before they became
/// widgets. Still accepted there, with a deprecation warning;
/// `ec-ctl config migrate` moves them to `bar.widgets.order`.
pub const LEGACY_TRAY_BUILTINS: &[&str] = &["network", "bluetooth", "battery", "volume"];

/// Shipped data sources a declarative `widget { source … }` can show. The
/// taskbar resolves them from its own feeds; `{}` in `format` becomes the
/// value (a whole percent for `usage.*` and `audio.volume`, text for
/// `media.*`).
/// `launcher.centered.anchor`'s values, shared by the table and the parser's
/// error message.
pub const LAUNCHER_ANCHORS: &[&str] = &["center", "top", "bottom"];

pub const WIDGET_SOURCES: &[&str] = &[
    "usage.cpu",
    "usage.mem",
    "usage.gpu",
    "usage.disk",
    "audio.volume",
    "media.title",
    "media.artist",
];
/// `widget { interval-ms … }`: default and bounds.
pub const WIDGET_DEFAULT_INTERVAL_MS: u32 = 5_000;
pub const WIDGET_MIN_INTERVAL_MS: u32 = 250;
pub const WIDGET_MAX_INTERVAL_MS: u32 = 86_400_000;

/// Sub-nodes of `bar { widget "<name>" { … } }` (ADR 0065). Exactly one of
/// `exec` and `source`.
pub const WIDGET_KEYS: &[Form] = &[
    form(
        &["exec"],
        "\"<argv0>\" [\"<arg>\"…]",
        &[r#"exec "curl" "-s" "wttr.in/?format=1""#],
        "Run this command, argv-exec with no shell. Each run's output is one update: a line of plain text, or JSON `{text, detail, tooltip, state}`.",
    ),
    form(
        &["interval-ms"],
        "<250..86400000>",
        &["interval-ms 600000", r#"interval-ms "10m""#],
        "How often the `exec` command runs: milliseconds, or a string with a unit. Default 5000. Not with `stream`.",
    ),
    form(
        &["stream"],
        "[<bool>]",
        &["stream #true", "stream"],
        "Run the `exec` command once and keep it running; every line it prints is one update. Bare means `#true`.",
    ),
    form(
        &["source"],
        "\"<source>\"",
        &[r#"source "usage.cpu""#],
        "Show a shipped data source instead of running a command.",
    ),
    form(
        &["format"],
        "\"<text>\"",
        &[r#"format "{}%""#],
        "How a `source` value is shown; `{}` becomes the value. Default `{}`.",
    ),
    form(
        &["icon"],
        "\"<icon name or path>\"",
        &[r#"icon "weather-clear""#],
        "Icon drawn before the text.",
    ),
    form(
        &["on-click"],
        "\"<argv0>\" [\"<arg>\"…]",
        &[r#"on-click "xdg-open" "https://wttr.in""#],
        "Command run on a click, argv-exec.",
    ),
    form(
        &["on-scroll-up"],
        "\"<argv0>\" [\"<arg>\"…]",
        &[r#"on-scroll-up "brightnessctl" "set" "+5%""#],
        "Command run on a scroll up, argv-exec.",
    ),
    form(
        &["on-scroll-down"],
        "\"<argv0>\" [\"<arg>\"…]",
        &[r#"on-scroll-down "brightnessctl" "set" "5%-""#],
        "Command run on a scroll down, argv-exec.",
    ),
];

/// `bar { action "<id>" { … } }`: at most this many quick actions.
pub const QUICK_ACTION_MAX: usize = 12;
/// Longest quick-action id, in characters.
pub const QUICK_ACTION_ID_MAX: usize = 32;
/// Longest quick-action label, in characters.
pub const QUICK_ACTION_LABEL_MAX: usize = 40;

/// Sub-nodes of `bar { action "<id>" { … } }`. Exactly one of `exec` and
/// `app`, and `label` always.
pub const ACTION_KEYS: &[Form] = &[
    form(
        &["label"],
        "\"<text>\"",
        &[r#"label "Mute""#],
        "The text on the button. Required; plain text, at most 40 characters.",
    ),
    form(
        &["icon"],
        "\"<icon name>\"",
        &[r#"icon "audio-volume-muted""#],
        "A freedesktop icon name, never a path. Optional.",
    ),
    form(
        &["exec"],
        "\"<argv0>\" [\"<arg>\"…]",
        &[r#"exec "pactl" "set-sink-mute" "@DEFAULT_SINK@" "toggle""#],
        "Run this command, argv-exec with no shell. Needs your approval (ADR 0067): until you approve exactly this command, the button does nothing.",
    ),
    form(
        &["app"],
        "\"<desktop-id>\"",
        &[r#"app "firefox""#],
        "Launch this desktop entry, the way the launcher does. A desktop-entry id without `.desktop`, never a path.",
    ),
];

/// The legacy `animations { enabled #true; animation "<name>" duration=… curve=… }`
/// (COMP-02 §9), still read beside `enabled #true` and rewritten by
/// `ec-ctl config migrate`. Each stands for a full override of one event:
/// see [`LEGACY_ANIMATION_MAP`]. An unknown name drops its node.
pub const LEGACY_ANIMATIONS: &[Form] = &[
    form(
        &["windows"],
        "",
        &[r#"animation "windows" duration="150ms" curve="ease-out""#],
        "`window-move` with style `glide`.",
    ),
    form(
        &["workspaces"],
        "",
        &[r#"animation "workspaces" duration=200"#],
        "`workspace-switch` with style `slide`.",
    ),
    form(
        &["fade"],
        "",
        &[r#"animation "fade" duration="1s" curve="linear""#],
        "`window-open` with style `fade`.",
    ),
    form(
        &["border"],
        "",
        &[r#"animation "border" curve="ease-in-out""#],
        "`focus` with style `crossfade`.",
    ),
];

/// Legacy `animation` name → (event, style) it overrides.
pub const LEGACY_ANIMATION_MAP: &[(&str, &str, &str)] = &[
    ("windows", "window-move", "glide"),
    ("workspaces", "workspace-switch", "slide"),
    ("fade", "window-open", "fade"),
    ("border", "focus", "crossfade"),
];

/// `windowrule` matchers (COMP-05 §4). All given matchers must match; a rule
/// with none is refused, since it would hit every window.
pub const RULE_MATCHERS: &[Form] = &[
    form(
        &["app-id"],
        "\"<regex>\"",
        &[r#"app-id "pavucontrol|org.gnome.Calculator""#],
        "Regex against the xdg-shell app id, or the WM_CLASS class for an X11 window.",
    ),
    form(
        &["title"],
        "\"<regex>\"",
        &[r#"title "^Picture-in-Picture$""#],
        "Regex against the window title.",
    ),
    form(
        &["pid"],
        "<int>",
        &["pid 4242"],
        "The client's process id, positive.",
    ),
    form(
        &["xwayland"],
        "[<bool>]",
        &["xwayland", "xwayland #false"],
        "Whether the window is an X11 client. Bare means `#true`.",
    ),
    form(
        &["floating"],
        "[<bool>]",
        &["floating", "floating #false"],
        "Whether the window is floating right now. Write `#true` or `#false` \
       (bare means `#true`; the quoted strings `\"true\"`/`\"false\"` are accepted too, bare `true` is a KDL syntax error). Re-read \
       on every evaluation, so it follows tile/float toggles; a fullscreen \
       window (held floating) counts as floating. Only property actions \
       (`opacity`, `blur`, `translucent-region`, …) follow a toggle; `float`, \
       `tile`, `size` and the other placement actions apply once, at map.",
    ),
    form(
        &["output"],
        "\"<glob>\"",
        &[r#"output "DP-*""#],
        "Glob (`*` only) against the connector or persistent identity of the output the window is on.",
    ),
    form(
        &["cgroup"],
        "\"<regex>\"",
        &[r#"cgroup "app-firefox""#],
        "Regex against the client's cgroup path from `/proc/<pid>/cgroup`.",
    ),
    form(
        &["workspace"],
        "<1..10>",
        &["workspace 3"],
        "The active workspace number of the window's output.",
    ),
];

/// Matchers COMP-05 §4 names that this build refuses, with the reason. The
/// whole rule is dropped, so it never applies to more windows than written.
pub const REFUSED_MATCHERS: &[(&str, &str)] = &[(
    "launching-principal",
    "needs COMP-08 launch tracking, which does not exist yet",
)];

/// Argument syntax of every [`RULE_ACTIONS`] entry. The action and its argument
/// are one string: `windowrule "size 800x600" { … }`.
pub const RULE_ACTION_FORMS: &[Form] = &[
    form(&["float"], "", &["float"], "Map floating."),
    form(
        &["tile"],
        "",
        &["tile"],
        "Map tiled, overriding the default float of a dialog or fixed-size window.",
    ),
    form(
        &["fullscreen"],
        "",
        &["fullscreen"],
        "Map fullscreen, after every other placement rule.",
    ),
    form(
        &["size"],
        "<W>x<H>",
        &["size 800x600"],
        "Floating size in logical px. Implies `float`.",
    ),
    form(
        &["position"],
        "<X>,<Y>",
        &["position 100,-40"],
        "Floating position in logical px. Implies `float`.",
    ),
    form(
        &["output"],
        "<glob>",
        &["output HDMI-A-1"],
        "Map on the output whose connector or identity matches.",
    ),
    form(
        &["opacity"],
        "<0.0..1.0>",
        &["opacity 0.85"],
        "Alpha for this window, replacing `decoration.active-opacity`/`inactive-opacity`.",
    ),
    form(
        &["translucent-region"],
        "top=<px> opacity=<0.0..1.0> [key=#rrggbb]",
        &[
            "translucent-region top=84 opacity=0.6",
            "translucent-region top=84 opacity=0.35 key=#1b1b1f",
        ],
        "Draw only the top `top` logical px of the window at `opacity`, with the \
       window's blur mode behind that strip; the rest stays as the client drew \
       it. Multiplies with `opacity`. For clients that submit an opaque buffer. \
       With `key=#rrggbb` only pixels of exactly that colour (within 1/255 per \
       channel) turn translucent; text and images in the strip stay opaque.",
    ),
    form(
        &["blur"],
        "off | blur | frost | glass | true | false",
        &["blur glass", "blur off", "blur true"],
        "This window's blur mode, overriding `decoration.blur.mode`. `true` is \
       the global mode (plain `blur` if that is `off`), `false` is `off`. An \
       opaque window never blurs.",
    ),
    form(
        &["workspace"],
        "<1..10>",
        &["workspace 2"],
        "Map on this workspace.",
    ),
    form(
        &["no-focus-steal"],
        "",
        &["no-focus-steal"],
        "Do not take keyboard focus on map.",
    ),
    form(
        &["idle-inhibit"],
        "",
        &["idle-inhibit"],
        "Hold the idle timers off while the window is mapped.",
    ),
    form(
        &["sensitivity"],
        "secret | normal",
        &["sensitivity secret", "sensitivity normal"],
        "Raise the capture sensitivity class. Raise-only: `public` is refused. \
       `secret` windows are withheld from every capture and shown there as a \
       \"Private: Redacted\" card (ADR 0106); the image ships `secret` rules for \
       common password managers in `/etc/eclipse/policy.kdl`. On an X11 \
       (XWayland) window `secret` only redacts captures: its class stays \
       `normal`, and other X11 clients can still read the window through the X \
       server (COMP-07 §2).",
    ),
    form(
        &["app-trust"],
        "standard | trusted",
        &["app-trust standard", "app-trust trusted"],
        "Trust level (COMP-07 §2). Clamped to `standard` for X11 windows.",
    ),
    form(
        &["seat-compat"],
        "lock | multi",
        &["seat-compat lock", "seat-compat multi"],
        "Seat concurrency (COMP-07 §6). Clamped to `lock` for X11 windows.",
    ),
    form(&["no-agent"], "", &["no-agent"], "Hide the window from agents."),
    form(
        &["irreversible-capable"],
        "true | false",
        &["irreversible-capable true", "irreversible-capable false"],
        "Pin whether the window counts as able to take irreversible actions \
       (S-06 §3.3): coordinate-only or low-confidence agent input to it then \
       prompts. Without a rule it is true for apps whose desktop entry lists \
       `WebBrowser`, `Email`, `TerminalEmulator` or `FileManager`, false \
       otherwise.",
    ),
];

/// Values `output … { lid-close … }` takes.
pub const LID_CLOSE: &[&str] = &["off", "suspend", "ignore"];
/// Values `output … { transform … }` takes; `0` is an alias of `normal`.
pub const OUTPUT_TRANSFORMS: &[&str] = &[
    "normal",
    "90",
    "180",
    "270",
    "flipped",
    "flipped-90",
    "flipped-180",
    "flipped-270",
];

/// Sub-keys of `output "<glob>" { … }` (COMP-03). The glob matches the
/// connector or the persistent identity; later blocks override earlier ones
/// key by key.
pub const OUTPUT_KEYS: &[Form] = &[
    form(&["mode"], "\"<W>x<H>[@<refresh>]\"", &[r#"mode "1920x1080@60""#, r#"mode "2560x1440""#], "Mode to set. Refresh in Hz or mHz."),
    form(&["position"], "<x> <y>", &["position 1920 0"], "Top-left corner in the global layout, logical px."),
    form(&["scale"], "<float>", &["scale 1.5", "scale 2"], "Scale factor, positive."),
    form(&["transform"], "\"<transform>\"", &[r#"transform "90""#, r#"transform "flipped-270""#], "Rotation and flip."),
    form(&["overscan"], "<px> | top= bottom= left= right=", &["overscan 30", "overscan top=20 left=40"], "Per-edge inset in physical px for a panel that crops the signal. Bare applies to all four edges. Wins over saved calibration."),
    form(&["enabled", "disabled"], "[<bool>]", &["enabled", "disabled", "enabled #false"], "Turn the output on or off. Bare `disabled` is off."),
    form(&["lid-close"], "\"<lid-close>\"", &[r#"lid-close "suspend""#, r#"lid-close "ignore""#, r#"lid-close "off""#], "On an internal panel: `off` turns the panel off when another screen is on and suspends otherwise (also when the last other screen goes away with the lid closed), `suspend` always suspends, `ignore` does nothing."),
    form(&["vrr", "adaptive-sync"], "[<bool>]", &["vrr", "adaptive-sync #false"], "Variable refresh rate. Bare means `#true`."),
    form(&["number"], "<1..255>", &["number 2"], "Display number used by `move-to-output` (ADR 0049). Defaults to connection order."),
];

/// Actions a `bind` or `gesture` block accepts (COMP-13 §3).
/// The values a hot corner takes (`general.hot-corners.*`).
pub const HOT_CORNER_ACTIONS: &[&str] = &["auto", "off", "toggle-overview", "switch-windows"];

pub const BIND_ACTIONS: &[Form] = &[
    form(
        &["spawn", "exec"],
        "<command>",
        &[r#"spawn "apotheosis""#],
        "Run a command.",
    ),
    form(
        &["close-window", "killactive"],
        "",
        &["close-window"],
        "Ask the focused window to close.",
    ),
    form(
        &["toggle-floating"],
        "",
        &["toggle-floating"],
        "Float or tile the focused window.",
    ),
    form(
        &["toggle-fullscreen", "fullscreen"],
        "",
        &["toggle-fullscreen"],
        "Fullscreen the focused window, or end its fullscreen.",
    ),
    form(
        &["toggle-maximize", "maximize"],
        "",
        &["toggle-maximize"],
        "Maximize the focused window, or restore it. Only under `mode \"de\"`; does nothing elsewhere.",
    ),
    form(
        &["tile-left"],
        "",
        &["tile-left"],
        "Quick Tile the focused window one step left. Only under `mode \"de\"`; does nothing elsewhere. Left then up is the top-left quarter; the opposite direction steps back, and out of the last tile to floating.",
    ),
    form(
        &["tile-right"],
        "",
        &["tile-right"],
        "Quick Tile the focused window one step right (see `tile-left`).",
    ),
    form(
        &["tile-up"],
        "",
        &["tile-up"],
        "Quick Tile the focused window one step up: from floating, the top half (see `tile-left`).",
    ),
    form(
        &["tile-down"],
        "",
        &["tile-down"],
        "Quick Tile the focused window one step down: from floating, the bottom half (see `tile-left`).",
    ),
    form(
        &["desktop-left"],
        "",
        &["desktop-left"],
        "Switch to the desktop (workspace) left of this one on the desktop grid (`general.desktop-rows`). Only under `mode \"de\"`; does nothing elsewhere. Wraps per `general.desktop-wrap`. Sticky windows and focus behave as for `switch_workspace`.",
    ),
    form(
        &["desktop-right"],
        "",
        &["desktop-right"],
        "Switch to the desktop right of this one (see `desktop-left`).",
    ),
    form(
        &["desktop-up"],
        "",
        &["desktop-up"],
        "Switch to the desktop above this one (see `desktop-left`).",
    ),
    form(
        &["desktop-down"],
        "",
        &["desktop-down"],
        "Switch to the desktop below this one (see `desktop-left`).",
    ),
    form(
        &["move-to-desktop-left"],
        "",
        &["move-to-desktop-left"],
        "Move the focused window to the desktop left of this one and go there with it (see `desktop-left`). Only under `mode \"de\"`.",
    ),
    form(
        &["move-to-desktop-right"],
        "",
        &["move-to-desktop-right"],
        "Move the focused window to the desktop right of this one and go there with it (see `move-to-desktop-left`).",
    ),
    form(
        &["move-to-desktop-up"],
        "",
        &["move-to-desktop-up"],
        "Move the focused window to the desktop above this one and go there with it (see `move-to-desktop-left`).",
    ),
    form(
        &["move-to-desktop-down"],
        "",
        &["move-to-desktop-down"],
        "Move the focused window to the desktop below this one and go there with it (see `move-to-desktop-left`).",
    ),
    form(
        &["switch-windows"],
        "",
        &["switch-windows"],
        "Open the window switcher on the next window in recent-use order, or step it forward. Only under `mode \"de\"`; does nothing elsewhere. Releasing the modifiers of the chord activates the selection (its desktop, unminimized, focused); Escape cancels; the arrow keys also step and a click on a card activates it. A window whose content is redacted from capture shows as a placeholder card with a padlock and no title.",
    ),
    form(
        &["switch-windows-reverse"],
        "",
        &["switch-windows-reverse"],
        "As `switch-windows`, but opens on the least recently used window and steps backwards.",
    ),
    form(
        &["toggle-overview"],
        "",
        &["toggle-overview"],
        "Open the overview of this desktop's windows with the desktop strip, or close it. Only under `mode \"de\"`; does nothing elsewhere. Typing filters the cards by title, a click on a card focuses it, a middle click closes its window, a click on a desktop switches to it, and dragging a card onto a desktop moves the window there. Escape closes it.",
    ),
    form(&["minimize"], "", &["minimize"], "Send the focused window away."),
    form(
        &["unminimize", "restore"],
        "",
        &["unminimize"],
        "Bring back the last window sent away on the active workspace.",
    ),
    form(
        &["toggle-layout"],
        "",
        &["toggle-layout"],
        "Cycle the workspace layout: radiant, dwindle, master.",
    ),
    form(
        &["focus-left"],
        "",
        &["focus-left"],
        "Focus the neighbour to the left.",
    ),
    form(
        &["focus-right"],
        "",
        &["focus-right"],
        "Focus the neighbour to the right.",
    ),
    form(&["focus-up"], "", &["focus-up"], "Focus the neighbour above."),
    form(&["focus-down"], "", &["focus-down"], "Focus the neighbour below."),
    form(
        &["move-left"],
        "",
        &["move-left"],
        "Swap with the neighbour to the left (tiled windows only).",
    ),
    form(
        &["move-right"],
        "",
        &["move-right"],
        "Swap with the neighbour to the right.",
    ),
    form(&["move-up"], "", &["move-up"], "Swap with the neighbour above."),
    form(
        &["move-down"],
        "",
        &["move-down"],
        "Swap with the neighbour below.",
    ),
    form(
        &["priority-up"],
        "",
        &["priority-up"],
        "Give the focused tiled window a bigger share of its row or column (radiant layout).",
    ),
    form(
        &["priority-down"],
        "",
        &["priority-down"],
        "Give the focused tiled window a smaller share of its row or column (radiant layout).",
    ),
    form(
        &["workspace"],
        "<1..10>",
        &["workspace 3"],
        "Switch to a workspace.",
    ),
    form(
        &["workspace-next"],
        "",
        &["workspace-next"],
        "The workspace after the active one on the focused output.",
    ),
    form(
        &["workspace-prev"],
        "",
        &["workspace-prev"],
        "The workspace before the active one on the focused output.",
    ),
    form(
        &["move-to-workspace"],
        "<1..10>",
        &["move-to-workspace 3"],
        "Send the focused window to a workspace.",
    ),
    form(
        &["move-to-output"],
        "<1..255>",
        &["move-to-output 2"],
        "Send the focused window to display `number`'s active workspace.",
    ),
    form(
        &["agent-override"],
        "",
        &["agent-override"],
        "The reserved override chord (COMP-04 §6): pauses every agent (the emergency panel follows with COMP-10).",
    ),
    form(
        &["agent-terminate"],
        "",
        &["agent-terminate"],
        "The second reserved chord (COMP-04 §6): pauses every agent and terminates them via `policyd`.",
    ),
    form(
        &["agent-attention"],
        "",
        &["agent-attention"],
        "The pending-decision-queue chord (COMP-10 §3.10). The queue arrives with the trusted UI.",
    ),
    form(
        &["annotation-select"],
        "",
        &["annotation-select"],
        "Start a region selection (COMP-18 §1.3).",
    ),
    form(
        &["screenshot"],
        "",
        &["screenshot"],
        "Screenshot the output under the pointer as composed, redaction applied (ADR 0093). PNG in `~/Pictures/Screenshots`, and on the clipboard. Default `Print`.",
    ),
    form(
        &["screenshot-region"],
        "",
        &["screenshot-region"],
        "Freeze the output under the pointer now, drag a rectangle, release to save it; Esc or the same chord cancels. Default `Shift+Print`.",
    ),
    form(
        &["annotation-dismiss"],
        "",
        &["annotation-dismiss"],
        "Forwarded to the annotation addon on the `keybind` event stream.",
    ),
    form(
        &["annotation-expand"],
        "",
        &["annotation-expand"],
        "Forwarded to the annotation addon.",
    ),
    form(
        &["annotation-auto-toggle"],
        "",
        &["annotation-auto-toggle"],
        "Forwarded to the annotation addon.",
    ),
    form(
        &["annotation-model-switch"],
        "",
        &["annotation-model-switch"],
        "Forwarded to the annotation addon: the next model in `oracle-eyes.models`.",
    ),
    form(
        &["annotation-image-toggle"],
        "",
        &["annotation-image-toggle"],
        "Forwarded to the annotation addon: image mode on or off for this session.",
    ),
    form(&["quit", "exit"], "", &["quit"], "Exit the compositor."),
];

/// Read a key back out of a live `Config`. `None` means the path is not in the
/// schema at all; `Some(Value::Null)` means it is a key that is currently unset.
///
/// This is the other half of the write path: `get_config` answers with it, and
/// the drift test below asserts it agrees with the `default` column on a
/// default `Config` for every single row.
/// Widen an f32 setting through its shortest decimal form, so `0.35` reads
/// back as `0.35` rather than `0.3499999940395355`.
fn widen(x: f32) -> f64 {
    x.to_string().parse().unwrap_or(x as f64)
}

pub fn get(c: &Config, path: &str) -> Option<Value> {
    use Value as V;
    if let Some(v) = animation_event_get(c, path) {
        return Some(v);
    }
    let s = |o: &Option<String>| o.clone().map_or(V::Null, V::Str);
    let n = |o: &Option<u64>| o.map_or(V::Null, |v| V::Int(v as i64));
    let list = |v: &[String]| V::List(v.to_vec());
    Some(match path {
        "mode" => V::Str(c.mode.name().into()),
        "components.bar" => V::Str(c.components.bar.clone()),
        "components.launcher" => V::Str(c.components.launcher.clone()),
        "components.notifications" => V::Str(c.components.notifications.clone()),
        "wallpaper.path" => s(&c.wallpaper.path),
        "wallpaper.lock-path" => s(&c.wallpaper.lock_path),
        "wallpaper.mode" => V::Str(c.wallpaper.mode.clone()),
        "wallpaper.color" => V::Color(c.wallpaper.color),
        "annotations.accent" => V::Color(c.annotations.accent),
        "annotations.accent-text" => V::Color(c.annotations.accent_text),
        "annotations.text" => V::Color(c.annotations.text),
        "annotations.panel-tint" => V::Color(c.annotations.panel_tint),
        "annotations.panel-rim" => V::Color(c.annotations.panel_rim),
        "annotations.hairline" => V::Color(c.annotations.hairline),
        "annotations.region-outline" => V::Color(c.annotations.region_outline),
        "annotations.leader" => V::Color(c.annotations.leader),
        "annotations.selection-dim" => V::Color(c.annotations.selection_dim),
        "annotations.danger" => V::Color(c.annotations.danger),
        // `None` while withheld (ADR 0067): served as null, never as argv.
        "oracle-eyes.model-command" => c.oracle_eyes.model_command.as_deref().map_or(V::Null, list),
        "oracle-eyes.timeout-ms" => V::Int(c.oracle_eyes.timeout_ms as i64),
        "oracle-eyes.auto-interval-ms" => V::Int(c.oracle_eyes.auto_interval_ms as i64),
        "oracle-eyes.hold-ms" => V::Int(c.oracle_eyes.hold_ms as i64),
        "oracle-eyes.debug" => V::Bool(c.oracle_eyes.debug),
        "oracle-eyes.models" => V::List(c.oracle_eyes.models.clone()),
        "oracle-eyes.image-mode" => V::Bool(c.oracle_eyes.image_mode),
        "oracle-eyes.image-auto-escalate" => V::Bool(c.oracle_eyes.image_auto_escalate),
        "general.gaps-in" => V::Int(c.general.gaps_in as i64),
        "general.gaps-out" => V::Int(c.general.gaps_out as i64),
        "general.gaps-in-vertical" => c.general.gaps_in_vertical.map_or(V::Null, |v| V::Int(v as i64)),
        "general.gaps-out-vertical" => c.general.gaps_out_vertical.map_or(V::Null, |v| V::Int(v as i64)),
        "general.border-size" => V::Int(c.general.border_size as i64),
        "general.layout" => V::Str(layout_name(c.general.layout).into()),
        "general.floating-placement" => V::Str(floating_placement_name(c.general.floating_placement).into()),
        "general.focus-follows-mouse" => V::Bool(c.general.focus_follows_mouse),
        "general.maximize-first-window" => V::Bool(c.general.maximize_first_window),
        "general.maximize-first-window-exempt" => list(&c.general.maximize_first_window_exempt),
        "general.focus-follows-mouse-across-outputs" => V::Bool(c.general.focus_follows_mouse_across_outputs),
        "general.cursor-follows-moved-window" => V::Bool(c.general.cursor_follows_moved_window),
        "general.follow-window-to-workspace" => V::Bool(c.general.follow_window_to_workspace),
        "general.unfocus-on-empty-workspace" => V::Bool(c.general.unfocus_on_empty_workspace),
        "general.refocus-on-scene-change" => V::Bool(c.general.refocus_on_scene_change),
        "general.col-active-border" => V::Color(c.general.col_active),
        "general.col-inactive-border" => V::Color(c.general.col_inactive),
        "general.drop-guides" => V::Bool(c.general.drop_guides),
        "general.drop-guide-color" => V::Color(c.general.drop_guide_color),
        "general.drop-edge-band" => V::Int(c.general.drop_edge_band as i64),
        "general.snap" => V::Bool(c.general.snap),
        "general.snap-distance" => V::Int(c.general.snap_distance as i64),
        "general.edge-tile" => V::Bool(c.general.edge_tile),
        "general.edge-tile-distance" => V::Int(c.general.edge_tile_distance as i64),
        "general.desktop-rows" => V::Int(c.general.desktop_rows as i64),
        "general.desktop-wrap" => V::Bool(c.general.desktop_wrap),
        "general.hot-corners.top-left" => V::Str(c.general.hot_corners[0].name().into()),
        "general.hot-corners.top-right" => V::Str(c.general.hot_corners[1].name().into()),
        "general.hot-corners.bottom-left" => V::Str(c.general.hot_corners[2].name().into()),
        "general.hot-corners.bottom-right" => V::Str(c.general.hot_corners[3].name().into()),
        "general.hot-corner-dwell" => V::Int(c.general.hot_corner_dwell_ms as i64),
        "general.hot-corner-cooldown" => V::Int(c.general.hot_corner_cooldown_ms as i64),
        "general.color-scheme" => V::Str(c.general.color_scheme.name().into()),
        "general.accent" => V::Str(c.general.accent.map(crate::hex_rgb).unwrap_or_default()),
        "general.theme-dark" => V::Str(c.general.theme_dark.clone()),
        "general.theme-light" => V::Str(c.general.theme_light.clone()),
        "general.light-from" => V::Str(crate::fmt_hhmm(c.general.light_from)),
        "general.dark-from" => V::Str(crate::fmt_hhmm(c.general.dark_from)),
        "render.direct-scanout" => V::Bool(c.render.direct_scanout),
        "bar.fold-when-inactive" => V::Bool(c.bar.fold_when_inactive),
        "bar.fold-style" => V::Str(c.bar.fold_style.clone()),
        "bar.fold-height" => V::Int(c.bar.fold_height as i64),
        "bar.fold-when-idle" => V::Bool(c.bar.fold_when_idle),
        "bar.idle-seconds" => V::Int(c.bar.idle_seconds as i64),
        "bar.fold-duration-ms" => V::Int(c.bar.fold_duration_ms as i64),
        "bar.fold-curve" => V::Str(c.bar.fold_curve.clone()),
        "bar.fold-bounce" => V::Int(c.bar.fold_bounce as i64),
        "bar.position" => V::Str(position_name(c.bar.position).into()),
        "bar.tray.pinned" => c.bar.tray.pinned.as_deref().map_or(V::Null, list),
        "bar.pinned-apps" => list(&c.bar.pinned_apps),
        "bar.tray.hidden" => list(&c.bar.tray.hidden),
        "bar.rounding" => V::Int(c.bar.rounding as i64),
        "bar.clock.hour-12" => V::Bool(c.bar.clock.hour_12),
        "bar.clock.date-mdy" => V::Bool(c.bar.clock.date_mdy),
        "bar.clock.week-start" => V::Str(
            match c.bar.clock.week_start {
                BarWeekStart::Auto => "auto",
                BarWeekStart::Monday => "monday",
                BarWeekStart::Sunday => "sunday",
            }
            .into(),
        ),
        "bar.clock.week-numbers" => V::Bool(c.bar.clock.week_numbers),
        "bar.eye" => V::Bool(c.bar.eye),
        "bar.widgets.order" => list(&c.bar.widgets.order),
        "bar.widgets.important" => list(&c.bar.widgets.important),
        "bar.widgets.now-playing.art" => V::Bool(c.bar.widgets.now_playing.art),
        "bar.widgets.now-playing.visualizer" => V::Bool(c.bar.widgets.now_playing.visualizer),
        "bar.widgets.now-playing.remote-art" => V::Bool(c.bar.widgets.now_playing.remote_art),
        "bar.widgets.system-usage.interval-ms" => V::Int(c.bar.widgets.system_usage.interval_ms as i64),
        "bar.widgets.system-usage.gpu" => V::Bool(c.bar.widgets.system_usage.gpu),
        "bar.widgets.system-usage.disk" => V::Bool(c.bar.widgets.system_usage.disk),
        "bar.widgets.system-usage.disk-path" => V::Str(c.bar.widgets.system_usage.disk_path.clone()),
        "bar.widgets.volume.step" => V::Int(c.bar.widgets.volume.step as i64),
        "bar.widgets.volume.scroll" => V::Bool(c.bar.widgets.volume.scroll),
        "bar.widgets.volume.max-percent" => V::Int(c.bar.widgets.volume.max_percent as i64),
        "bar.widgets.rounding" => V::Int(c.bar.widgets.rounding as i64),
        "bar.motion.enabled" => V::Bool(c.bar.motion.enabled),
        "bar.motion.duration-ms" => V::Int(c.bar.motion.duration_ms as i64),
        "bar.motion.curve" => V::Str(c.bar.motion.curve.clone()),
        "bar.popup-anchor" => V::Str(
            match c.bar.popup_anchor {
                BarPopupAnchor::Cell => "cell",
                BarPopupAnchor::Pointer => "pointer",
            }
            .into(),
        ),
        "launcher.style" => V::Str(c.launcher.style.name().into()),
        "launcher.centered.width" => V::Int(c.launcher.centered.width as i64),
        "launcher.centered.max-rows" => V::Int(c.launcher.centered.max_rows as i64),
        "launcher.centered.anchor" => V::Str(c.launcher.centered.anchor.name().into()),
        "launcher.menu.max-rows" => V::Int(c.launcher.menu.max_rows as i64),
        "launcher.search.path-binaries" => V::Bool(c.launcher.search.path_binaries),
        "launcher.search.terminal-apps" => V::Bool(c.launcher.search.terminal_apps),
        "launcher.search.match-descriptions" => V::Bool(c.launcher.search.match_descriptions),
        "launcher.search.frecency" => V::Bool(c.launcher.search.frecency),
        "launcher.bind.open" => V::Str(c.launcher.bind.open.text.clone()),
        "oracle-eyes.bind.select" => V::Str(c.oracle_eyes.bind.select.text.clone()),
        "oracle-eyes.bind.dismiss" => V::Str(c.oracle_eyes.bind.dismiss.text.clone()),
        "oracle-eyes.bind.expand" => V::Str(c.oracle_eyes.bind.expand.text.clone()),
        "oracle-eyes.bind.auto-toggle" => V::Str(c.oracle_eyes.bind.auto_toggle.text.clone()),
        "oracle-eyes.bind.model-switch" => V::Str(c.oracle_eyes.bind.model_switch.text.clone()),
        "oracle-eyes.bind.image-toggle" => V::Str(c.oracle_eyes.bind.image_toggle.text.clone()),
        "launcher.bind.run" => V::Str(c.launcher.bind.run.text.clone()),
        p if p.starts_with("fog.bind.") => V::Str(
            c.fog
                .bind
                .get(&p["fog.bind.".len()..])
                .cloned()
                .unwrap_or_default(),
        ),
        "ui.show-key-hints" => V::Bool(c.ui.show_key_hints),
        "ui.capture-toasts" => V::Str(c.ui.capture_toasts.name().into()),
        "ui.toasts-over-fullscreen" => V::Bool(c.ui.toasts_over_fullscreen),
        "ui.restore-offer-in-quiet" => V::Bool(c.ui.restore_offer_in_quiet),
        "ui.capture-indicator-color" => V::Color(c.ui.capture_indicator_color),
        "ui.remote-shell-indicator-color" => V::Color(c.ui.remote_shell_indicator_color),
        "settings.search.frecency" => V::Bool(c.settings.search_frecency),
        "power.smart" => V::Bool(c.power.smart),
        "power.gaming-profile" => V::Str(c.power.gaming_profile.name().into()),
        "power.idle-profile" => V::Str(c.power.idle_profile.name().into()),
        "power.low-battery-percent" => V::Int(c.power.low_battery_percent as i64),
        "power.low-battery-profile" => V::Str(c.power.low_battery_profile.name().into()),
        "decoration.profile" => V::Str(c.gfx.setting.name().into()),
        "decoration.profile-governor" => V::Bool(c.gfx.governor),
        "decoration.rounding" => V::Int(c.decoration.rounding as i64),
        "decoration.titlebar-height" => V::Int(c.decoration.titlebar_height as i64),
        "decoration.active-opacity" => V::Float(widen(c.decoration.active_opacity)),
        "decoration.inactive-opacity" => V::Float(widen(c.decoration.inactive_opacity)),
        "decoration.dim-inactive" => V::Float(widen(c.decoration.dim_inactive)),
        "decoration.blur.mode" => V::Str(c.decoration.blur.mode.name().into()),
        "decoration.blur.glass.refraction" => V::Float(widen(c.decoration.blur.glass.refraction)),
        "decoration.blur.glass.bevel" => V::Int(c.decoration.blur.glass.bevel as i64),
        "decoration.blur.glass.dispersion" => V::Float(widen(c.decoration.blur.glass.dispersion)),
        "decoration.blur.glass.rim" => V::Float(widen(c.decoration.blur.glass.rim)),
        "decoration.blur.glass.lens.refraction" => V::Float(widen(c.decoration.blur.glass.lens.refraction)),
        "decoration.blur.glass.lens.bevel" => V::Int(c.decoration.blur.glass.lens.bevel as i64),
        "decoration.blur.glass.lens.dispersion" => V::Float(widen(c.decoration.blur.glass.lens.dispersion)),
        "decoration.blur.glass.lens.rim" => V::Float(widen(c.decoration.blur.glass.lens.rim)),
        "decoration.blur.adaptive.enabled" => V::Bool(c.decoration.blur.adaptive.enabled),
        "decoration.blur.adaptive.strength" => V::Float(widen(c.decoration.blur.adaptive.strength)),
        "decoration.blur.frost.tint" => V::Color(c.decoration.blur.frost.tint),
        "decoration.blur.size" => V::Int(c.decoration.blur.size as i64),
        "decoration.blur.passes" => V::Int(c.decoration.blur.passes as i64),
        "decoration.surface.tint" => V::Float(widen(c.decoration.surface.tint)),
        "decoration.surface.card-fill" => V::Float(widen(c.decoration.surface.card_fill)),
        "decoration.surface.inset-fill" => V::Float(widen(c.decoration.surface.inset_fill)),
        "decoration.shadow.enabled" => V::Bool(c.decoration.shadow.enabled),
        "decoration.shadow.range" => V::Int(c.decoration.shadow.range as i64),
        "decoration.glow.enabled" => V::Bool(c.decoration.glow.enabled),
        "decoration.glow.active" => V::Bool(c.decoration.glow.active),
        "decoration.glow.inactive" => V::Bool(c.decoration.glow.inactive),
        "decoration.glow.strength" => V::Int(c.decoration.glow.strength as i64),
        "animations.preset" => V::Str(c.animations.preset.key().into()),
        "animations.speed" => V::Float(c.animations.speed),
        "animations.reduce-motion" => V::Bool(c.animations.reduce_motion),
        "xwayland.enable" => V::Bool(c.xwayland.enable),
        "xwayland.scaling" => V::Str(
            if c.xwayland.scaling_client {
                "client"
            } else {
                "compositor"
            }
            .into(),
        ),
        "idle.dpms-timeout-seconds" => n(&c.idle.dpms_timeout),
        "idle.lock-timeout-seconds" => n(&c.idle.lock_timeout),
        "idle.lock-command" => s(&c.idle.lock_command),
        "idle.suspend-timeout-seconds" => n(&c.idle.suspend_timeout),
        "idle.lock-before-suspend" => V::Bool(c.idle.lock_before_suspend),
        "night-light.enabled" => V::Bool(c.night_light.enabled),
        "night-light.temperature" => V::Int(i64::from(c.night_light.temperature)),
        "night-light.dim" => V::Int(i64::from(c.night_light.dim)),
        "night-light.schedule" => V::Str(c.night_light.schedule.key().into()),
        "night-light.from" => V::Str(crate::nightlight::format_hhmm(c.night_light.from)),
        "night-light.to" => V::Str(crate::nightlight::format_hhmm(c.night_light.to)),
        "input.kb-layout" => V::Str(c.input.kb_layout.clone()),
        "input.kb-variant" => V::Str(c.input.kb_variant.clone()),
        "input.kb-options" => s(&c.input.kb_options),
        "input.repeat-rate" => V::Int(c.input.repeat_rate as i64),
        "input.repeat-delay" => V::Int(c.input.repeat_delay as i64),
        "input.accel-profile" => V::Str(c.input.accel_profile.clone()),
        "input.touchpad.natural-scroll" => V::Bool(c.input.touchpad.natural_scroll),
        "input.touchpad.tap-to-click" => V::Bool(c.input.touchpad.tap_to_click),
        "input.touchpad.dwt" => V::Bool(c.input.touchpad.dwt),
        "input.touchpad.click-method" => V::Str(c.input.touchpad.click_method.clone()),
        "input.touchpad.tap-and-drag" => V::Bool(c.input.touchpad.tap_and_drag),
        "input.touchpad.scroll-method" => V::Str(c.input.touchpad.scroll_method.clone()),
        "input.accel-speed" => V::Float(c.input.accel_speed),
        "input.scroll-method" => V::Str(c.input.scroll_method.clone()),
        "misc.render-device" => s(&c.misc.render_device),
        "misc.gpu-mode" => V::Str(c.misc.gpu_mode.name().into()),
        "updates.notify" => V::Str(c.updates.notify.name().into()),
        "misc.secondary-compositing" => V::Bool(c.misc.secondary_compositing),
        "misc.discrete-gpu-apps" => list(&c.misc.discrete_gpu_apps),
        "misc.terminal-command" => s(&c.misc.terminal_command),
        "misc.scripted-input" => V::Bool(c.misc.scripted_input),
        "setup.profile" => V::Str(c.setup.profile.clone()),
        "setup.complete" => V::Bool(c.setup.complete),
        "setup.pending-preset" => V::Bool(c.setup.pending_preset),
        "clipboard.data-control-allow" => list(&c.clipboard.data_control_allow),
        "capture.allow" => list(&c.capture.allow),
        "input-method.allow" => list(&c.input_method.allow),
        "virtual-pointer.allow" => list(&c.virtual_pointer.allow),
        "capture.redact-app-id" => list(&c.capture.redact_app_id),
        "capture.hide-layer" => V::List(
            c.capture
                .hide_layer
                .iter()
                .map(|(exe, ns)| format!("{exe}:{ns}"))
                .collect(),
        ),
        _ => return None,
    })
}

/// `animations.<event>.{style,duration-ms,curve}`: the override as written,
/// `Null` where the event follows its preset.
fn animation_event_get(c: &Config, path: &str) -> Option<Value> {
    let (ev, field) = path.strip_prefix("animations.")?.split_once('.')?;
    let ev = crate::animations::Event::parse(ev)?;
    let o = c.animations.overrides.get(&ev);
    Some(match field {
        "style" => o.and_then(|o| o.style.clone()).map_or(Value::Null, Value::Str),
        "duration-ms" => o
            .and_then(|o| o.duration_ms)
            .map_or(Value::Null, |v| Value::Int(v as i64)),
        "curve" => o
            .and_then(|o| o.curve)
            .map_or(Value::Null, |v| Value::Str(v.key().into())),
        _ => return None,
    })
}

fn layout_name(l: LayoutKind) -> &'static str {
    match l {
        LayoutKind::Radiant => "radiant",
        LayoutKind::Dwindle => "dwindle",
        LayoutKind::Master => "master",
    }
}

pub fn floating_placement_name(p: FloatingPlacement) -> &'static str {
    match p {
        FloatingPlacement::Centered => "centered",
        FloatingPlacement::Pointer => "pointer",
        FloatingPlacement::Cascade => "cascade",
    }
}

fn position_name(p: BarPosition) -> &'static str {
    match p {
        BarPosition::Top => "top",
        BarPosition::Bottom => "bottom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;
    use kdl::KdlDocument;

    /// Build a config file that sets every scalar key to a value of the right
    /// shape, using the real write path to do it.
    fn synthesised() -> String {
        let mut text = String::new();
        for key in TABLE {
            let Some(v) = sample(key) else { continue };
            text = edit::set_value(&text, key.path, &v).unwrap_or_else(|e| panic!("{}: {e}", key.path));
        }
        text
    }

    /// A legal, non-default value for a key — used to prove the parser accepts
    /// the key *and* that it lands where `get` says it does.
    fn sample(key: &Key) -> Option<kdl::KdlValue> {
        use kdl::KdlValue as K;
        Some(match key.ty {
            Ty::Bool => K::Bool(!matches!(key.default, Dv::Bool(true))),
            Ty::Int { min, max } => K::Integer((min + 1).min(max) as i128),
            Ty::Float { min, max } => K::Float((min + max) / 2.0),
            Ty::Enum(vs) => K::String(vs[vs.len() - 1].to_string()),
            Ty::Color => K::String("#0a0b0c0d".into()),
            Ty::Str => K::String(match key.path {
                // Not free-form: each of these is validated on its own terms.
                // "auto" is normalised to `None` by the parser — it means
                // "ask smithay", which is the unset state, not a value.
                "misc.render-device" => "/dev/dri/card1".into(),
                "input.kb-layout" => "de".into(),
                // Times and theme names: validated on their own terms.
                "general.light-from" => "06:30".into(),
                "general.dark-from" => "20:15".into(),
                "night-light.from" => "22:30".into(),
                "night-light.to" => "06:15".into(),
                "general.accent" => "#1e90ff".into(),
                "general.theme-dark" => "dark".into(),
                "general.theme-light" => "light".into(),
                "bar.widgets.system-usage.disk-path" => "/home".into(),
                // A chord, not free text.
                "launcher.bind.open" => "Super+o".into(),
                "launcher.bind.run" => "Super+F2".into(),
                p if p.starts_with("fog.bind.") => "ctrl+shift+f12".into(),
                "oracle-eyes.bind.select" => "Super+Shift+a".into(),
                "oracle-eyes.bind.dismiss" => "Super+Shift+d".into(),
                "oracle-eyes.bind.expand" => "Super+Shift+x".into(),
                "oracle-eyes.bind.auto-toggle" => "Super+Shift+t".into(),
                "oracle-eyes.bind.model-switch" => "Super+Shift+m".into(),
                "oracle-eyes.bind.image-toggle" => "Super+Shift+i".into(),
                // One of the event's own styles.
                p if p.starts_with("animations.") && p.ends_with(".style") => {
                    let ev = p.split('.').nth(1).and_then(crate::animations::Event::parse)?;
                    ev.styles()[1].to_string()
                }
                _ => "x".to_string(),
            }),
            // A list node is not a scalar assignment; covered by its own row on
            // the GUI-coverage exception list, not by the splice path.
            Ty::StrList => return None,
            // Terminal-only types; abyss's table has none.
            Ty::Font
            | Ty::FontFeatures
            | Ty::KeyChord
            | Ty::Duration { .. }
            | Ty::Path
            | Ty::Palette16
            | Ty::Action
            | Ty::Regex
            | Ty::Template
            | Ty::Bytes { .. }
            | Ty::Argv
            | Ty::CodepointRanges
            | Ty::Match
            | Ty::StringSet
            | Ty::Map { .. }
            | Ty::ThemeRef => return None,
        })
    }

    /// Side 1: every key the schema claims exists is a key the parser accepts.
    /// A typo in `path`, or a key deleted from the parser, fails here.
    #[test]
    fn every_schema_key_is_accepted_by_the_parser() {
        let text = synthesised();
        let doc: KdlDocument = text.parse().expect("synthesised config parses");
        let mut cfg = Config::default();
        cfg.apply(&doc, &mut Vec::new());
        assert!(
            cfg.errors.is_empty(),
            "parser rejected schema-generated config:\n{}\n{:#?}",
            text,
            cfg.errors
        );
    }

    /// …and the value lands in the field `get` reads, so the two halves of the
    /// round trip name the same thing.
    #[test]
    fn a_written_value_reads_back_through_get() {
        let text = synthesised();
        let doc: KdlDocument = text.parse().unwrap();
        let mut cfg = Config::default();
        cfg.apply(&doc, &mut Vec::new());
        for key in TABLE {
            let Some(want) = sample(key) else { continue };
            let got = get(&cfg, key.path).unwrap_or_else(|| panic!("get({}) is None", key.path));
            let ok = match (&got, &want) {
                (Value::Bool(a), kdl::KdlValue::Bool(b)) => a == b,
                (Value::Int(a), kdl::KdlValue::Integer(b)) => *a as i128 == *b,
                (Value::Float(a), kdl::KdlValue::Float(b)) => (a - b).abs() < 1e-6,
                (Value::Str(a), kdl::KdlValue::String(b)) => a == b,
                (Value::Color(_), kdl::KdlValue::String(_)) => true,
                _ => false,
            };
            assert!(ok, "{}: wrote {want}, read back {got:?}", key.path);
        }
    }

    /// Apply a one-key config and return it, errors and all.
    fn with_key(path: &str, v: &kdl::KdlValue) -> Config {
        let text = edit::set_value("", path, v).unwrap_or_else(|e| panic!("{path}: {e}"));
        let doc: KdlDocument = text.parse().unwrap();
        let mut cfg = Config::default();
        cfg.apply(&doc, &mut Vec::new());
        cfg
    }

    /// Both ends of every numeric key's declared range are taken by the
    /// parser as-is: not refused, not clamped. The settings slider and
    /// `config set` are bounded by the schema, so a schema range wider than
    /// the parser's is travel that gets turned down.
    #[test]
    fn numeric_bounds_are_accepted_by_the_parser() {
        use kdl::KdlValue as K;
        let mut drift = Vec::new();
        for key in TABLE.iter() {
            let ends = match key.ty {
                Ty::Int { min, max } => [K::Integer(min as i128), K::Integer(max as i128)],
                Ty::Float { min, max } => [K::Float(min), K::Float(max)],
                _ => continue,
            };
            for v in ends {
                let cfg = with_key(key.path, &v);
                let got = get(&cfg, key.path);
                let same = match (&got, &v) {
                    (Some(Value::Int(a)), K::Integer(b)) => *a as i128 == *b,
                    (Some(Value::Float(a)), K::Float(b)) => (a - b).abs() < 1e-6,
                    // "0 disables" keys normalise 0 to unset.
                    (Some(Value::Null), K::Integer(0)) => key.default == Dv::Null,
                    _ => false,
                };
                if !cfg.errors.is_empty() || !same {
                    drift.push(format!(
                        "{}: wrote {v}, read {got:?}, errors {:?}",
                        key.path, cfg.errors
                    ));
                }
            }
        }
        assert!(
            drift.is_empty(),
            "schema bounds exceed the parser's:\n{}",
            drift.join("\n")
        );
    }

    /// `decoration.rounding` is refused, not clamped, one past its declared
    /// max: the schema's max is exactly the parser's.
    #[test]
    fn decoration_rounding_max_is_the_parsers() {
        let key = TABLE.iter().find(|k| k.path == "decoration.rounding").unwrap();
        let Ty::Int { min, max } = key.ty else {
            panic!("not an int key")
        };
        let refused = |v: i64| {
            !with_key(key.path, &kdl::KdlValue::Integer(v as i128))
                .errors
                .is_empty()
        };
        assert!(!refused(max));
        assert!(refused(max + 1));
        assert!(refused(min - 1));
    }

    /// Side 3: `get` agrees with the `default` column on a default `Config`.
    /// This is what lets `get_config` report `source: null` for a key at its
    /// default without consulting any file.
    #[test]
    fn get_agrees_with_the_default_column() {
        let cfg = Config::default();
        for key in TABLE {
            let got = get(&cfg, key.path).unwrap_or_else(|| panic!("{} missing from get", key.path));
            assert_eq!(got, key.default.as_value(), "default drift at {}", key.path);
        }
    }

    /// Paths are unique, dotted, and never empty-segmented — `get` and the
    /// splice path both index on them.
    #[test]
    fn paths_are_well_formed_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for key in TABLE {
            assert!(seen.insert(key.path), "duplicate path {}", key.path);
            assert!(
                key.path.split('.').all(|s| !s.is_empty()),
                "malformed path {}",
                key.path
            );
        }
        for (a, _) in RULE_ACTIONS {
            assert!(seen.insert(a), "rule action collides with a key path: {a}");
        }
    }

    /// A `drag-max` hint names a real `Int` key and never widens its
    /// validation `max` — it is a UI-only tightening of the slider's drag
    /// span, not a new bound.
    #[test]
    fn drag_max_hints_name_real_int_keys_within_their_range() {
        for (path, dm) in DRAG_MAX {
            let key = get_key(path).unwrap_or_else(|| panic!("drag-max hint for unknown key {path}"));
            let Ty::Int { min, max } = key.ty else {
                panic!("{path} has a drag-max hint but is not Ty::Int");
            };
            assert!(
                *dm >= min && *dm <= max,
                "{path}: drag-max {dm} outside the validated range {min}..={max}"
            );
        }
    }

    fn accepts(text: &str) -> Config {
        let doc: KdlDocument = text.parse().unwrap_or_else(|e| panic!("{text}: {e}"));
        let mut cfg = Config::default();
        let mut binds = Vec::new();
        cfg.apply(&doc, &mut binds);
        assert!(cfg.errors.is_empty(), "parser rejected {text}: {:#?}", cfg.errors);
        cfg
    }

    /// Every documented form is one the parser takes: each example, wrapped in
    /// its construct, parses with no error and produces what it should.
    #[test]
    fn every_documented_form_parses() {
        for f in LEGACY_ANIMATIONS {
            let &(_, ev, style) = LEGACY_ANIMATION_MAP
                .iter()
                .find(|(n, _, _)| *n == f.names[0])
                .expect("every legacy form is mapped");
            let ev = crate::animations::Event::parse(ev).expect("mapped to a real event");
            assert!(ev.is_builtin(style), "{style}");
            for ex in f.examples {
                let cfg = accepts(&format!("animations {{ enabled #true; {ex}; }}"));
                let o = cfg.animations.overrides.get(&ev).expect(ex);
                assert_eq!(o.style.as_deref(), Some(style), "{ex}");
            }
        }
        for f in RULE_MATCHERS {
            for ex in f.examples {
                assert!(ex.starts_with(f.names[0]), "{ex}");
                let cfg = accepts(&format!("windowrule \"float\" {{ {ex}; }}"));
                assert_eq!(cfg.window_rules.len(), 1, "{ex}");
            }
        }
        for f in RULE_ACTION_FORMS {
            for ex in f.examples {
                assert!(ex.starts_with(f.names[0]), "{ex}");
                let cfg = accepts(&format!("windowrule \"{ex}\" {{ app-id \"a\"; }}"));
                assert_eq!(cfg.window_rules.len(), 1, "{ex}");
            }
        }
        for f in OUTPUT_KEYS {
            for ex in f.examples {
                assert!(f.names.iter().any(|n| ex.starts_with(n)), "{ex}");
                let cfg = accepts(&format!("output \"DP-1\" {{ {ex}; }}"));
                assert_eq!(cfg.outputs.len(), 1, "{ex}");
            }
        }
        for t in OUTPUT_TRANSFORMS {
            accepts(&format!("output \"DP-1\" {{ transform \"{t}\"; }}"));
        }
        for v in LID_CLOSE {
            accepts(&format!("output \"DP-1\" {{ lid-close \"{v}\"; }}"));
        }
        for f in BIND_ACTIONS {
            let arg = f.examples[0]
                .strip_prefix(f.names[0])
                .expect("example starts with its name");
            for name in f.names {
                let text = format!("bind \"SUPER\" \"F9\" {{ {name}{arg}; }}");
                let doc: KdlDocument = text.parse().unwrap();
                let mut cfg = Config::default();
                let mut binds = Vec::new();
                cfg.apply(&doc, &mut binds);
                assert!(cfg.errors.is_empty(), "{text}: {:#?}", cfg.errors);
                assert!(
                    binds.iter().any(|b| b.key == xkbcommon::xkb::Keysym::F9),
                    "{text}"
                );
            }
        }
        for f in WIDGET_KEYS {
            // Each example inside a block that is valid around it: exec and
            // source stand alone, format needs a source, the rest an exec.
            let base = match f.names[0] {
                "exec" | "source" => "",
                "format" => "source \"usage.cpu\"; ",
                _ => "exec \"true\"; ",
            };
            for ex in f.examples {
                assert!(ex.starts_with(f.names[0]), "{ex}");
                let cfg = accepts(&format!("bar {{ widget \"w\" {{ {base}{ex}; }} }}"));
                assert_eq!(cfg.bar.custom_widgets.len(), 1, "{ex}");
            }
        }
        for s in WIDGET_SOURCES {
            accepts(&format!("bar {{ widget \"w\" {{ source \"{s}\"; }} }}"));
        }
    }

    /// `bar.motion.curve` and `animations` take the same curves, `spring` and
    /// `bounce` included, and the lists are the enums' own spellings. The
    /// plain easings are their prefix.
    #[test]
    fn curve_and_preset_lists_agree_with_the_enums() {
        use crate::animations::{Curve, Preset};
        assert_eq!(BAR_MOTION_CURVES, ANIMATION_CURVES);
        assert_eq!(ANIMATION_CURVES, Curve::ALL.map(Curve::key));
        assert_eq!(ANIMATION_PRESETS, Preset::ALL.map(Preset::key));
        assert_eq!(&ANIMATION_CURVES[..EASING_CURVES.len()], EASING_CURVES);
    }

    /// Every event has its three keys, and nothing else sits under
    /// `animations.` but the three page-level ones.
    #[test]
    fn every_animation_event_has_its_keys() {
        use crate::animations::Event;
        let mut want = vec![
            "animations.preset".to_string(),
            "animations.speed".to_string(),
            "animations.reduce-motion".to_string(),
        ];
        for ev in Event::ALL {
            for f in ["style", "duration-ms", "curve"] {
                want.push(format!("animations.{}.{f}", ev.key()));
            }
        }
        let have: Vec<String> = TABLE
            .iter()
            .filter(|k| k.path.starts_with("animations."))
            .map(|k| k.path.to_string())
            .collect();
        assert_eq!(have, want);
        assert!(TABLE
            .iter()
            .filter(|k| k.path.starts_with("animations."))
            .all(|k| k.reload == Live && k.owner == Abyss));
    }

    /// A non-empty list default is an ordering, never an allow-list entry.
    #[test]
    fn no_policy_key_has_a_non_empty_default() {
        for key in TABLE {
            if key.owner == Policy {
                assert!(!matches!(key.default, Dv::List(_)), "{}", key.path);
            }
        }
    }

    /// The default order and important set name only built-in widgets.
    #[test]
    fn widget_defaults_are_built_in_ids() {
        for id in BAR_WIDGET_DEFAULT_ORDER
            .iter()
            .chain(BAR_WIDGET_DEFAULT_IMPORTANT)
        {
            assert!(BAR_WIDGET_IDS.contains(id), "{id}");
        }
        for id in LEGACY_TRAY_BUILTINS {
            assert!(BAR_WIDGET_DEFAULT_ORDER.contains(id), "{id}");
        }
    }

    /// Every documented transform name is one the parser accepts. (The other
    /// direction, every smithay `Transform` is documented, is tested in
    /// `ec-abyss`'s `outputs` module.)
    #[test]
    fn output_transforms_are_parseable() {
        for t in OUTPUT_TRANSFORMS {
            assert!(crate::outputs::is_transform_name(t), "{t}");
        }
    }

    /// Every rule action has exactly one syntax entry, in the same order.
    #[test]
    fn rule_action_forms_cover_rule_actions() {
        let forms: Vec<_> = RULE_ACTION_FORMS.iter().map(|f| f.names[0]).collect();
        let actions: Vec<_> = RULE_ACTIONS.iter().map(|(a, _)| *a).collect();
        assert_eq!(forms, actions);
    }

    /// A refused matcher is refused, and says why.
    #[test]
    fn refused_matchers_drop_their_rule_with_the_reason() {
        for (m, why) in REFUSED_MATCHERS {
            assert!(find(RULE_MATCHERS, m).is_none());
            let doc: KdlDocument = format!("windowrule \"float\" {{ {m} \"x\"; }}").parse().unwrap();
            let mut cfg = Config::default();
            cfg.apply(&doc, &mut Vec::new());
            assert!(cfg.window_rules.is_empty());
            assert!(
                cfg.errors.iter().any(|e| e.message.contains(why)),
                "{:#?}",
                cfg.errors
            );
        }
    }

    /// The security surface is small and enumerated. A key moving into or out
    /// of `policy.kdl` is a decision with a review attached, not a diff nobody
    /// notices — so the list is pinned here.
    #[test]
    fn the_policy_owned_set_is_exactly_this() {
        let policy: Vec<_> = TABLE
            .iter()
            .filter(|k| k.owner == Policy)
            .map(|k| k.path)
            .collect();
        assert_eq!(
            policy,
            [
                "misc.scripted-input",
                "clipboard.data-control-allow",
                "capture.allow",
                "capture.redact-app-id",
                "capture.hide-layer",
                "input-method.allow",
                "virtual-pointer.allow",
            ]
        );
        let rules: Vec<_> = RULE_ACTIONS
            .iter()
            .filter(|(_, o)| *o == Policy)
            .map(|(a, _)| *a)
            .collect();
        assert_eq!(
            rules,
            [
                "sensitivity",
                "app-trust",
                "seat-compat",
                "no-agent",
                "irreversible-capable"
            ]
        );
    }
}
