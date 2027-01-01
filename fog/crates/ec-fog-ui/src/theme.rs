// SPDX-License-Identifier: AGPL-3.0-only

//! Every colour, font, radius and motion curve ec-fog-ui draws with (FOG
//! §Visual design). Nothing outside this module names a literal.
//!
//! **Where the values come from.** The palette, the faces and the accent are
//! ec-ui's live theme (ADR 0084): [`color`] names each token Fog uses and
//! reads it at draw time, so a theme event, or a later light scheme, reaches
//! the next frame. The glass is the compositor's. The window is one lens pane
//! (`ec_ui::glass::root_sole(..).lens(..)`) and the floating surfaces are
//! ec-ui's glass panes, exactly as ec-settings draws them. What the desktop
//! sets (the corner rounding, whether its blur is on, its reduce-motion) is
//! read over the control socket into [`Desktop`]. Fog's own `appearance` keys
//! (`reduce-motion`, `reduce-transparency`) sit over that.

use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use ec_fog_config::Appearance;
use ec_fog_widgets::Params;
use iced::{Color, Font};

/// The palette tokens Fog draws, each named for what Fog uses it for. Every
/// function reads the live palette (`ec_ui::tokens::color`), so nothing is
/// cached and a theme change reaches the next frame.
pub mod color {
    use ec_ui::tokens::color as t;
    use iced::Color;

    /// The window's ground: the lens glass draws it, blur off paints it opaque.
    pub fn base() -> Color {
        t::base()
    }
    /// Rules inside the window: the column header's rule, the sidebar's seam.
    pub fn rule() -> Color {
        t::hairline()
    }
    /// An outline round an inset field.
    pub fn border() -> Color {
        t::border()
    }
    pub fn border_strong() -> Color {
        t::border_strong()
    }
    /// A lit rim: a focused field's crisp edge.
    pub fn rim() -> Color {
        t::highlight_strong()
    }
    /// An inset field's fill, one step off the window.
    pub fn field() -> Color {
        t::lift_soft()
    }
    pub fn text() -> Color {
        t::text()
    }
    pub fn text_secondary() -> Color {
        t::text_secondary()
    }
    pub fn text_tertiary() -> Color {
        t::text_tertiary()
    }
    /// The one live value of a region: the cursor of the region that has the
    /// keyboard, and the active tab's marker.
    pub fn accent() -> Color {
        t::accent()
    }
    /// The accent as text, contrast-checked against the ground.
    pub fn accent_text() -> Color {
        t::accent_text()
    }
    pub fn danger() -> Color {
        t::danger()
    }
    pub fn danger_fill() -> Color {
        t::danger_fill()
    }
    /// An unfocused cursor's pill, a marked row, the current place.
    pub fn mark() -> Color {
        t::lift()
    }
    /// A picked button at rest, a step clearer than a mark.
    pub fn lift_strong() -> Color {
        t::lift_strong()
    }
    /// The same button under the pointer.
    pub fn lift_hover() -> Color {
        t::highlight_soft()
    }
    /// The pointer's wash over whatever is clickable: a row, a place, a
    /// crumb, a column label.
    pub fn hover() -> Color {
        t::lift_soft()
    }
    /// A folder's mark, warm neutral (never the accent: the cursor is the
    /// pane's one live value).
    pub fn glyph_folder() -> Color {
        t::neutral()
    }
    /// A progress meter's track, and its done part (neutral, never the accent).
    pub fn track() -> Color {
        t::track()
    }
    pub fn progress() -> Color {
        t::text_secondary()
    }
    /// The focused cursor's wash. Dark: the accent at the palette's selected
    /// fill, flat, no edge. Light: STYLE.md "Light" puts no gold on a ground,
    /// so the selection is the neutral lift (the palette's `cell_focus`, white
    /// at .70) with a crisp ink rim ([`focus_rim`]); the gold stays on the label.
    pub fn focus_fill() -> Color {
        if light() {
            t::cell_focus()
        } else {
            t::accent_fill()
        }
    }
    /// The focused cursor's edge: none on dark, the crisp ink rim on light
    /// (white on white would vanish).
    pub fn focus_rim() -> Color {
        if light() {
            t::highlight_rim()
        } else {
            Color::TRANSPARENT
        }
    }
    /// The light scrim's ink alpha (sRGB intent, STYLE.md "Light" ink steps).
    const SCRIM_LIGHT_ALPHA: f32 = 0.14;
    /// Dims the window under a sheet. Dark: the base veil. Light: the veil
    /// is paper white, which would wash the list out instead of dimming it,
    /// so the scrim is ink at a light wash.
    pub fn scrim() -> Color {
        if light() {
            super::alpha(t::text(), SCRIM_LIGHT_ALPHA)
        } else {
            t::veil()
        }
    }
    /// Whether the live palette is the light scheme (ADR 0084).
    pub fn light() -> bool {
        ec_ui::surface::is_light()
    }
}

/// tokens `font`: Onest for everything, names and data alike. The statics
/// carry tabular digits, which keeps sizes, dates and chords aligned.
pub mod font {
    use iced::font::Family;
    use iced::Font;

    pub use ec_ui::tokens::font::{DATA, UI, UI_MEDIUM, UI_SEMIBOLD};

    /// The terminal's monospace face, JetBrains Mono (the file `apoth-font`
    /// embeds). Only a text preview's body asks for it, so indentation lines
    /// up; the rest of Fog stays Onest. Regular weight only.
    pub const MONO: Font = Font {
        family: Family::Name("JetBrains Mono"),
        ..Font::DEFAULT
    };

    /// The bytes of [`MONO`], for `iced::Application::font`. Loaded by the
    /// application, as Onest is (`ec_ui::FONTS`), so no system package is needed.
    pub const MONO_BYTES: &[u8] =
        include_bytes!("../../../../assets/fonts/JetBrainsMono-Regular.ttf");
}

/// The default font: interface text, names included, is Onest; data (sizes,
/// dates, paths, chords) asks for [`font::DATA`] by name.
pub const DEFAULT_FONT: Font = font::UI;

pub mod size {
    /// Fog's own: row height of the file list, in logical pixels. Compact:
    /// a list you scan, not a settings list.
    pub const ROW_H: f32 = 24.0;
    /// Grid view (FOG §UI, Views): a tile's width, the square box its
    /// thumbnail is fitted to, the label under it, the tile's inner padding,
    /// the gap between tiles, and the file-type mark drawn until a thumbnail
    /// arrives.
    pub const GRID_TILE_W: f32 = 136.0;
    pub const GRID_THUMB: f32 = 120.0;
    pub const GRID_LABEL_H: f32 = 22.0;
    pub const GRID_TILE_PAD: f32 = 6.0;
    pub const GRID_TILE_H: f32 = GRID_THUMB + GRID_LABEL_H + 2.0 * GRID_TILE_PAD;
    pub const GRID_GAP: f32 = 10.0;
    pub const GRID_MARK: f32 = 44.0;
    /// Body and data text.
    pub const TEXT: f32 = 13.0;
    /// The status line and the kind tags: smaller, quieter.
    pub const TEXT_SMALL: f32 = 11.5;
    /// Section captions in the sidebar and headings in sheets.
    pub const CAPTION: f32 = 10.5;
    /// tokens `size::MONO`: data (sizes, dates, paths, chords).
    pub const MONO: f32 = 11.5;
    /// tokens `size::MICRO`: the sidebar's uppercase section labels.
    pub const MICRO: f32 = 10.0;
    /// Horizontal padding of every row and chrome line.
    pub const PAD_X: f32 = 14.0;
    /// Vertical padding of the status line.
    pub const CHROME_Y: f32 = 7.0;
    /// Gap between the window edge and a floating panel, and between
    /// panels.
    pub const INSET: f32 = 8.0;
    /// Inner padding of a floating panel.
    pub const PANEL_PAD: f32 = 8.0;
    /// Path field height.
    pub const CAPSULE_H: f32 = 28.0;
    /// The search field's width on a wide toolbar.
    pub const SEARCH_W: f32 = 200.0;
    /// The search field's width on a narrow one (a tile), where the path
    /// bar keeps the room.
    pub const SEARCH_MIN_W: f32 = 96.0;
    /// Below this toolbar width the search field narrows and drops its hint.
    pub const SEARCH_NARROW_W: f32 = 560.0;
    /// Horizontal inset of a pill inside its row.
    pub const PILL_X: f32 = 6.0;
    /// The toolbar's gap between its buttons and its path field. Its buttons
    /// are `CAPSULE_H` square.
    pub const TOOL_GAP: f32 = 4.0;
    /// A toolbar button's icon, inside its cell.
    pub const TOOL_ICON: f32 = 14.0;
    /// Floating menus (history, and the context menu next): their width, and
    /// the tallest they grow before they scroll.
    pub const MENU_W: f32 = 260.0;
    pub const MENU_MAX_H: f32 = 320.0;
    /// Where a menu opened from the keyboard lands before the pointer has
    /// opened one: under the list's first row, past the places column.
    pub const CONTEXT_AT_X: f32 = SIDEBAR_W + PAD_X;
    pub const CONTEXT_AT_Y: f32 = TAB_H + CAPSULE_H + HEADER_H;
    /// One device-independent pixel: rules and hairlines.
    pub const HAIRLINE: f32 = 1.0;
    /// The right-aligned data columns of the list.
    pub const SIZE_W: f32 = 80.0;
    pub const DATE_W: f32 = 132.0;
    pub const TYPE_W: f32 = 88.0;
    /// Horizontal padding inside each list column and its label, so a
    /// label's text sits over its column's.
    pub const COL_PAD: f32 = 8.0;
    /// Horizontal padding of a crumb and of a small text button: enough for
    /// the hover wash to hold its text.
    pub const CRUMB_X: f32 = 3.0;
    /// iced's embedded scrollbar width: the column header leaves it free so
    /// its labels sit over the list's columns.
    pub const SCROLLBAR_W: f32 = 10.0;
    /// Column header height: tighter than a row, it is a caption.
    pub const HEADER_H: f32 = 24.0;
    /// tokens `space::SIDEBAR_W`, and the gap above each of its sections.
    pub const SIDEBAR_W: f32 = 214.0;
    pub const SECTION_GAP: f32 = 14.0;
    /// A sidebar row.
    pub const PLACE_H: f32 = 24.0;
    /// A drive's row: two lines, its name and its size or status.
    pub const DRIVE_H: f32 = 38.0;
    /// The eject (or unmount) cell at a drive row's right, shown under the
    /// pointer: its side, and the glyph's side inside it.
    pub const DRIVE_BTN: f32 = 20.0;
    pub const DRIVE_ICON: f32 = 12.0;
    /// The sidebar's narrowest width on a tile, and the share of the window
    /// it may take before it narrows below [`SIDEBAR_W`].
    pub const SIDEBAR_MIN_W: f32 = 150.0;
    pub const SIDEBAR_SHARE: f32 = 0.3;
    /// tokens `space::BAR_W`: the accent bar at the left of the focused place.
    pub const NAV_BAR_W: f32 = 3.0;
    /// A file's, a place's or a drag ghost's mark (`marks`): its side, in a
    /// 24px row and a 24px sidebar row. The corner of a pill, and the gap
    /// after the mark.
    pub const MARK: f32 = 15.0;
    pub const GLYPH_R: f32 = 3.0;
    pub const GLYPH_GAP: f32 = 8.0;
    /// The drag ghost: its height, widest, and the gap it hangs below the
    /// row it was taken from.
    pub const GHOST_H: f32 = 28.0;
    pub const GHOST_MAX_W: f32 = 280.0;
    pub const GHOST_GAP: f32 = 6.0;
    /// Tab strip height, the widest a tab grows and its accent marker.
    pub const TAB_H: f32 = 30.0;
    pub const TAB_MAX_W: f32 = 200.0;
    pub const TAB_MARK_W: f32 = 18.0;
    pub const TAB_MARK_H: f32 = 2.0;
    /// The palette sheet: width, distance from the top, rows shown.
    pub const PALETTE_W: f32 = 560.0;
    pub const PALETTE_TOP: f32 = 72.0;
    pub const PALETTE_ROWS: usize = 12;
    /// Quick Look's sheet: the most it grows to (it gives way below that, so
    /// it fits a tile), its title, its big count, the mark beside its name,
    /// the gaps between its blocks and its rows, the hero's corner and inner
    /// padding, the facts card's label column, and how far a page key
    /// scrolls a text preview.
    pub const QUICK_W: f32 = 880.0;
    pub const QUICK_H: f32 = 640.0;
    pub const QUICK_TITLE: f32 = 16.0;
    pub const QUICK_BIG: f32 = 34.0;
    pub const QUICK_MARK: f32 = 22.0;
    /// The link emblem over a symlink's picture, as a share of its side.
    pub const LINK_BADGE: f32 = 0.5;
    pub const QUICK_GAP: f32 = 10.0;
    pub const QUICK_RADIUS: f32 = 10.0;
    pub const QUICK_PAD: f32 = 12.0;
    pub const QUICK_LABEL_W: f32 = 84.0;
    pub const QUICK_ROW_Y: f32 = 9.0;
    pub const QUICK_PAGE: f32 = 240.0;
    /// A sheet's input line.
    pub const INPUT_H: f32 = 34.0;
    /// Text caret in the path bar and palette.
    pub const CARET_W: f32 = 2.0;
    /// Average advance of one glyph, in ems: turns a width into a
    /// character budget for eliding the path bar. Slightly generous, so an
    /// estimate never clips the current folder.
    pub const MONO_ADVANCE: f32 = 0.62;
    /// Gap between status line segments.
    pub const GAP: f32 = 18.0;
    /// Below this width the undo bar drops its key hint (a narrow tile).
    pub const UNDO_HINT_MIN_W: f32 = 420.0;
    /// The job tray: rows shown before it scrolls with its cursor, the
    /// kind column, the byte or file count column, the ETA column, and the
    /// height of each job's progress bar.
    pub const TRAY_ROWS: usize = 4;
    pub const KIND_W: f32 = 72.0;
    pub const AMOUNT_W: f32 = 168.0;
    pub const ETA_W: f32 = 72.0;
    pub const PROGRESS_H: f32 = 3.0;
    /// The trash view's "from" column: the folder an item was deleted from.
    pub const FROM_W: f32 = 220.0;
    /// The conflict and delete sheets, and the name sheet.
    pub const DIALOG_W: f32 = 560.0;
    pub const NAME_W: f32 = 420.0;
    /// The picker bar's dropdowns, and the menus that open over them.
    pub const DROP_W: f32 = 210.0;
    /// A picker checkbox's box.
    pub const CHECK: f32 = 14.0;
    /// The name field's caption column in the picker bar.
    pub const BAR_LABEL_W: f32 = 52.0;
    /// A dropdown menu's padding inside its edge.
    pub const MENU_PAD: f32 = 4.0;
    /// Padding inside a sheet.
    pub const SHEET_PAD: f32 = 18.0;
    /// A dialog's choice button.
    pub const CHOICE_PAD_Y: f32 = 5.0;
    pub const CHOICE_PAD_X: f32 = 12.0;
    /// Initial window size.
    pub const WINDOW_W: f32 = 1040.0;
    pub const WINDOW_H: f32 = 680.0;
}

/// Motion: how long each spring takes to settle, and how far a sheet rises
/// into place while it fades in.
pub mod motion {
    use std::time::Duration;

    /// How long Back or Forward is held before its history list opens.
    pub const HOLD: Duration = Duration::from_millis(450);
    /// How often a held toolbar button is checked against [`HOLD`].
    pub const HOLD_TICK: Duration = Duration::from_millis(50);

    /// Sheets fade in with a slight overshoot.
    pub const SHEET: Duration = Duration::from_millis(260);
    /// Sidebar and tray slide.
    pub const PANEL: Duration = Duration::from_millis(220);
    /// The selection pill moving between rows.
    pub const PILL: Duration = Duration::from_millis(140);
    /// Hover wash.
    pub const HOVER: Duration = Duration::from_millis(120);
    /// Logical px a sheet rises from as it fades in.
    pub const SHEET_RISE: f32 = 10.0;
}

/// What the desktop sets, read over the control socket (ec-ui's `ipc`) and
/// kept current: the corner rounding the compositor's glass is concentric
/// with, whether its blur is on, and its own reduce-motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Desktop {
    /// `decoration.rounding`.
    pub radius: f32,
    /// `decoration.blur.mode` is not `off`.
    pub blur: bool,
    /// `animations.reduce-motion`.
    pub reduce_motion: bool,
}

/// The defaults, used wherever the socket cannot answer: blur off, so every
/// ground is solid.
const DESKTOP: Desktop = Desktop {
    radius: ec_ui::tokens::radius::WINDOW,
    blur: false,
    reduce_motion: false,
};

impl Default for Desktop {
    fn default() -> Desktop {
        DESKTOP
    }
}

impl Desktop {
    /// Read the desktop over the control socket, one short connection per
    /// key group. Blocking: call it before iced starts, or from a task, never
    /// from `view`. Also syncs the surface values (`decoration.surface.*`)
    /// into ec-ui, so every ec-ui style follows the live tints.
    pub fn read() -> Desktop {
        let (radius, blur) = ec_ui::ipc::fetch_glass();
        ec_ui::ipc::sync_surface_now();
        Desktop {
            radius: radius.unwrap_or(DESKTOP.radius),
            blur: blur.unwrap_or(DESKTOP.blur),
            reduce_motion: ec_ui::ipc::fetch_reduce_motion().unwrap_or(DESKTOP.reduce_motion),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct State {
    desktop: Desktop,
    appearance: Appearance,
}

static STATE: RwLock<State> = RwLock::new(State {
    desktop: DESKTOP,
    appearance: Appearance {
        reduce_motion: false,
        reduce_transparency: false,
    },
});

/// Fix the desktop's values and fog.kdl's `appearance`. Before iced starts.
pub fn init(desktop: Desktop, appearance: Appearance) {
    set_desktop(desktop);
    set_appearance(appearance);
}

/// The desktop's values changed (a theme event, a glass flip, a reload).
pub fn set_desktop(desktop: Desktop) {
    STATE
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .desktop = desktop;
}

/// fog.kdl's `appearance` changed under a running window.
pub fn set_appearance(appearance: Appearance) {
    STATE
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .appearance = appearance;
}

/// What the window draws with now: the rounding, the blur wanted and the
/// motion. A copy; it can change between frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The window's and panels' radius: the compositor's rounding, so every
    /// glass pane is concentric with the corner mask abyss cuts.
    pub radius: f32,
    /// An inset field's radius, one step inside a panel's.
    pub inset_radius: f32,
    /// A cursor's or a chip's radius: half a panel's.
    pub chip_radius: f32,
    /// The compositor's material is wanted: its blur is on and
    /// `reduce-transparency` is not set. Drawn only with glass available
    /// ([`glass_on`]).
    pub blur: bool,
    /// Springs run; `false` under either `reduce-motion`, and every value
    /// snaps.
    pub motion: bool,
}

impl Look {
    fn new(d: Desktop, a: Appearance) -> Look {
        let r = d.radius;
        Look {
            radius: r,
            inset_radius: (r - 3.0).max(0.0),
            chip_radius: (r / 2.0).max(0.0),
            blur: d.blur && !a.reduce_transparency,
            motion: !a.reduce_motion && !d.reduce_motion,
        }
    }

    /// Spring parameters, or `None` to snap.
    pub fn spring(&self, settle: Duration) -> Option<Params> {
        self.motion.then(|| Params::critical(settle))
    }

    pub fn bouncy(&self, settle: Duration) -> Option<Params> {
        self.motion.then(|| Params::bouncy(settle))
    }
}

/// The look now.
pub fn look() -> Look {
    let s = *STATE.read().unwrap_or_else(PoisonError::into_inner);
    Look::new(s.desktop, s.appearance)
}

/// Whether the window's material is glass now: blur is wanted and the
/// compositor draws its panes. Otherwise every ground is solid, the look with
/// blur off: an opaque window, and opaque sheets with a hairline. This is also
/// what the compositor's pane needs, so a flip of the capability (the next
/// login, a blur change) redraws the window in its new material.
pub fn glass_on() -> bool {
    look().blur && ec_ui::glass::available()
}

/// `c` at alpha `a`.
pub const fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look_of(radius: f32, blur: bool, reduce_motion: bool, reduce_transparency: bool) -> Look {
        Look::new(
            Desktop {
                radius,
                blur,
                reduce_motion,
            },
            Appearance {
                reduce_motion: false,
                reduce_transparency,
            },
        )
    }

    #[test]
    fn radii_follow_the_compositor_rounding() {
        let l = look_of(9.0, true, false, false);
        assert_eq!((l.radius, l.inset_radius, l.chip_radius), (9.0, 6.0, 4.5));
        let tight = look_of(2.0, true, false, false);
        assert_eq!(tight.inset_radius, 0.0);
    }

    #[test]
    fn reduce_transparency_turns_the_material_off() {
        assert!(look_of(9.0, true, false, false).blur);
        assert!(!look_of(9.0, true, false, true).blur);
        assert!(!look_of(9.0, false, false, false).blur);
    }

    #[test]
    fn reduce_motion_from_either_side_snaps() {
        let settle = motion::PILL;
        assert!(look_of(9.0, true, false, false).spring(settle).is_some());
        assert!(look_of(9.0, true, true, false).spring(settle).is_none());
        let fog_side = Look::new(
            Desktop::default(),
            Appearance {
                reduce_motion: true,
                reduce_transparency: false,
            },
        );
        assert!(fog_side.spring(settle).is_none());
        assert!(fog_side.bouncy(motion::SHEET).is_none());
    }

    #[test]
    fn the_defaults_are_solid() {
        // No socket answers: blur is off, so every ground is opaque.
        assert!(!Desktop::default().blur);
        assert!(!look().blur);
    }
}
