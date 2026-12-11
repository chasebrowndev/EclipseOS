// SPDX-License-Identifier: AGPL-3.0-only
//! The launcher pane: a prompt cell, a run of result cells, a hint line —
//! three blocks on one sheet of glass, none of them framed.
//!
//! The sheet is the compositor's material under a light tint
//! (`parts::surface`), and everything on it is cut from the one glass-cell
//! material the taskbar's chips are (`theme::glass_cell`): a faint white
//! fill, a hairline just inside the edge and a soft one-pixel drop. No
//! stroke on this pane is structure — no bordered band, no rules between
//! rows, no frame around the list. What separates things is air, and depth
//! is a cell lifting off the glass.
//!
//! Composition (`docs/COMPOSITION.md`): the hero is the **prompt cell** — the
//! live query at hero type in the tallest lozenge on the sheet, a mono marker
//! at its left and the cursor's place in the match list at its right, which
//! doubles as the machine's reading of the index (`1 / 37`). There is no
//! header strip above it: a launcher is a prompt, and a title plus a
//! two-line status chip stacked over the prompt read as a debug panel. Under
//! it the results are a **run of latent cells**: at rest a row is only its
//! text on the glass, and it becomes a cell only when it means something —
//! under the pointer it lifts into the white lozenge without taking the
//! selection, and the selected row rests as the focused one. So the three
//! blocks read as lozenge / floating run / line, and the hero is the only
//! cell that is always there. The hint line's keys sit in small glass caps
//! (`parts::key_hint`), never accented.
//!
//! **The accent ledger: the one live yellow is the selected row's name.**
//! Its cell is the focused glass — a clearer white fill and rim, no gold
//! ground and no glow — and its identifier sits beside it in tertiary mono.
//! That row is what Enter runs, which is the only state this pane has — the
//! drawn window scrolls with `selected` (see `scroll`) precisely so that the
//! statement stays true past the last drawn row. A selected row that cannot
//! launch (a terminal-only entry) wears the plain cell and a grey name
//! instead, and a refusal is `DANGER`, which is its own channel and not the
//! accent.
//!
//! Every colour and size comes from `ec_ui`; a literal anywhere in here
//! is a bug, with the exception of the layout metrics named at the top of the
//! file, which the surface height is derived from and which therefore cannot
//! live in a styling token.

use iced::widget::text::Wrapping;
use iced::widget::{button, container, row, text, text_input, Column, Space};
use iced::{Alignment, Color, Element, Length, Theme};

use ec_services::apps::Entry;
use ec_ui::theme::{self, CellTone};
use ec_ui::tokens::{color, font, radius, size, space};
use ec_ui::widget as parts;

use crate::app::{App, Message, INPUT_ID};
#[cfg(test)]
use crate::MAX_ROWS;

/// Height of the hero prompt cell, its padding included.
const BAND_H: f32 = 52.0;
/// Height of one result cell.
const ROW_H: f32 = 36.0;
/// The air between two result cells. Air, not a rule: two lit cells side by
/// side (the selection and the row under the pointer) need a sliver of glass
/// between them or their drops merge into one slab.
const ROW_GAP: f32 = 2.0;
/// Width of the name column. A list whose second column starts at a
/// different x on every row is not a list, so this is a layout metric and not
/// a styling token.
const NAME_W: f32 = 196.0;
/// A typical glyph's advance in em, a little generous so a cut line errs short.
const GLYPH_EM: f32 = 0.5;
/// The mono identifier's advance in em.
const MONO_EM: f32 = 0.6;
/// Card-widths of padding a row spends outside its name and note: the sheet's
/// two edges, the cell's two, and the note's own right gap.
const NOTE_MARGIN: f32 = 5.0;

/// `s` cut to about `px` pixels of `font_size` text, ending in an ellipsis
/// when something was left.
fn ellipsize(s: &str, px: f32, font_size: f32) -> String {
    let fit = (px / (font_size * GLYPH_EM)).floor().max(1.0) as usize;
    if s.chars().count() <= fit {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(fit.saturating_sub(1)).collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('\u{2026}');
    out
}

/// The widest the "Run on <GPU>" cell grows; a long adapter name is clipped.
const GPU_CHIP_W: f32 = 212.0;
/// The last line of the panel, where a refusal, the key hints and the match
/// count go. It is reserved whether or not there is anything to say: a panel
/// that grows a line when a launch fails moves every row under the pointer
/// that just clicked. With `ui.show-key-hints` off the line is not drawn and
/// not reserved: the refusal moves onto the row that refused, and the count
/// into the prompt's reading.
const PROBLEM_H: f32 = 28.0;

/// The launcher's surface height, in whole pixels, for the key-hint setting.
///
/// Constant for the life of the launcher. A layer surface fixes its size
/// before the boot fn runs, so a height that depended on how many entries
/// matched would need a `SizeChange` round trip on every keystroke. Without
/// the hint line the sheet ends at the last row: the space is given back,
/// not left as a gap. `rows` is `launcher.centered.max-rows`.
pub fn surface_height(show_key_hints: bool, rows: usize) -> u32 {
    let rows = rows.max(1);
    let footer = if show_key_hints {
        space::BLOCK + PROBLEM_H
    } else {
        0.0
    };
    (space::CARD * 2.0 + BAND_H + space::BLOCK + ROW_H * rows as f32 + ROW_GAP * (rows - 1) as f32 + footer)
        .ceil() as u32
}

/// The surface height once an app has been launched: the sheet's padding
/// around one cell, the prompt's height.
pub fn starting_height() -> u32 {
    (space::CARD * 2.0 + BAND_H).ceil() as u32
}

/// The surface height with the sheet `fold` of the way into the strip:
/// `full` at 0, [`starting_height`] at 1.
pub fn folded_height(full: u32, fold: f32) -> u32 {
    let strip = starting_height();
    let rest = full.saturating_sub(strip) as f32;
    strip + (rest * (1.0 - fold.clamp(0.0, 1.0))).round() as u32
}

pub fn view(app: &App, id: iced::window::Id) -> Element<'_, Message, Theme> {
    // The resident's host surface is not the launcher: one empty pixel.
    if app.window != Some(id) {
        return iced::widget::Space::new().into();
    }
    if app.starting.is_some() {
        return starting(app, id);
    }
    let mut body = Column::new()
        .spacing(space::BLOCK)
        .push(prompt(app))
        .push(results(app));
    if app.show_key_hints {
        body = body.push(footer(app));
    }

    // The sheet is the whole surface: the compositor masks it to
    // `decoration.rounding` and draws its material underneath, so there is
    // no outer padding for a blurred rim to show through.
    ec_ui::glass::root(
        id,
        container(parts::surface(app.glass_radius, app.blur, body)).width(Length::Fixed(app.width as f32)),
    )
    .into()
}

/// The folded pane: one cell, the prompt's silhouette, in place of the prompt
/// and the list. A quiet spinner, "Starting", then the app's name, the one
/// yellow, since it is the one live thing here; `esc` at the right says how to
/// stop waiting.
fn starting(app: &App, id: iced::window::Id) -> Element<'_, Message, Theme> {
    let Some(starting) = &app.starting else {
        return Space::new().into();
    };
    let name = ellipsize(
        &format!("{}\u{2026}", starting.name),
        app.width as f32 - NAME_W,
        size::PROMPT,
    );
    let line = row![
        parts::spinner(starting.wait.phase(), color::text_secondary()),
        text("Starting")
            .size(size::PROMPT)
            .font(font::UI)
            .wrapping(Wrapping::None)
            .color(color::text_secondary()),
        text(name)
            .size(size::PROMPT)
            .font(font::UI_MEDIUM)
            .wrapping(Wrapping::None)
            .color(color::accent_text()),
        Space::new().width(Length::Fill),
        text("esc")
            .size(size::MONO)
            .font(font::DATA)
            .color(color::text_tertiary()),
    ]
    .spacing(space::CARD * 0.75)
    .align_y(Alignment::Center);
    let cell = container(line)
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .height(Length::Fixed(BAND_H))
        .align_y(Alignment::Center)
        .style(cell_style);
    // The strip first; what the sheet held under the prompt rolls up beneath
    // it as the surface shrinks, clipped at the height the fold has reached.
    let rest = app.folded_height().saturating_sub(starting_height());
    let mut body = Column::new().push(parts::glass_card(cell, CellTone::Plain, radius::INSET));
    if rest > 0 {
        let mut under = Column::new().spacing(space::BLOCK).push(results(app));
        if app.show_key_hints {
            under = under.push(footer(app));
        }
        body = body.push(
            container(under.padding(iced::Padding::ZERO.top(space::BLOCK)))
                .height(Length::Fixed(rest as f32))
                .clip(true),
        );
    }
    ec_ui::glass::root(
        id,
        container(parts::surface(app.glass_radius, app.blur, body)).width(Length::Fixed(app.width as f32)),
    )
    .into()
}

/// The prompt cell's material, shared by the folded strip.
fn cell_style(t: &Theme) -> container::Style {
    let c = theme::glass_cell(CellTone::Plain, radius::INSET)(t, button::Status::Active);
    theme::bare_container_if_glass(container::Style {
        background: c.background,
        border: c.border,
        shadow: c.shadow,
        ..container::Style::default()
    })
}

/// The hero. The query at hero scale, with the cursor's place in the match
/// list at the right so that arrowing has a readable effect even when the
/// selected row is the one already on screen.
fn prompt(app: &App) -> Element<'_, Message, Theme> {
    let field = text_input("search applications", &app.query)
        .id(INPUT_ID)
        .on_input(Message::Query)
        // iced's `text_input` captures Enter itself, so the launcher's Enter
        // is wired here rather than in the key subscription.
        .on_submit(Message::Activate)
        .size(size::PROMPT)
        .font(font::UI)
        // The cell is the box and does the padding; a field that padded
        // itself as well would sit off-centre inside it.
        .padding(iced::Padding::ZERO)
        .style(theme::prompt_input);

    let mut position = if app.matched.is_empty() {
        "no match".to_owned()
    } else {
        format!("{} / {}", app.selected + 1, app.matched.len())
    };
    // No hint line to carry the count: the reading that already says where
    // the cursor is says how much is off the list as well.
    let tally = tally(app);
    if !app.show_key_hints && !tally.is_empty() {
        position = format!("{position} \u{00b7} {tally}");
    }
    let position = text(position)
        .size(size::MONO)
        .font(font::DATA)
        .color(color::text_tertiary());

    // Same material as `prompt_cell`'s own ground (a glass cell at rest), but
    // with glass the compositor draws it and the cell keeps only its content.
    let cell = parts::prompt_cell("/", field, Some(position.into()))
        .height(Length::Fixed(BAND_H))
        .style(cell_style);
    parts::glass_card(cell, CellTone::Plain, radius::INSET)
}

/// How far the drawn window has scrolled down the match list.
///
/// Derived, not stored: `matched` and `selected` stay the only state this
/// pane has, and a stored offset would be a third thing to keep consistent
/// with them across a refilter. The rule is the smallest one that keeps the
/// selection drawn — scroll only as far as it takes to bring `selected` back
/// inside the window — so the selection rides the bottom row going down and
/// the top row coming back up, and the accent is never off the pane.
fn scroll(app: &App) -> usize {
    app.selected.saturating_sub(rows(app) - 1)
}

/// How many result rows the surface holds: `launcher.centered.max-rows`,
/// never fewer than one — a launcher with no row has nothing to select.
fn rows(app: &App) -> usize {
    app.rows.max(1)
}

/// The visible slice of the match list, always [`rows`] tall.
///
/// No container: the rows float on the sheet itself. A frame around them
/// would be a stroke doing the job the air between the blocks already does,
/// and a card holding cells is the card-in-card the spec rules out.
fn results(app: &App) -> Element<'_, Message, Theme> {
    let offset = scroll(app);
    let mut col = Column::new().spacing(ROW_GAP);
    for slot in 0..rows(app) {
        let index = offset + slot;
        col = match app.matched.get(index) {
            Some(&entry) => {
                let selected = index == app.selected;
                // Hints off, there is no footer to hold a refusal, so it sits
                // on the row it is about — the selected one, since a click
                // selects before it runs and an arrow clears the refusal.
                let refusal = app.problem.as_deref().filter(|_| selected && !app.show_key_hints);
                let entry = &app.entries[entry];
                // The GPU actions ride the selected row: it is the one Enter
                // runs, and the fixed-height sheet has no room for a menu.
                let gpu = app
                    .gpu
                    .as_deref()
                    .filter(|_| selected && !entry.terminal && refusal.is_none())
                    .map(|name| (name, app.always_discrete(entry)));
                col.push(entry_row(entry, index, selected, refusal, gpu, app.width as f32))
            }
            // An empty slot rather than a shorter list: the panel is a fixed
            // height, and rows that slide up as you type are rows you misclick.
            None => col.push(Space::new().height(Length::Fixed(ROW_H)).width(Length::Fill)),
        };
    }
    col.into()
}

/// One row. `index` is an index into `matched`, not a slot on screen: the
/// drawn window scrolls, so a click has to name the match it lands on.
/// `refusal` replaces the note, in the warning colour, when the launch of
/// this row was refused and there is no footer line to say so.
fn entry_row(
    entry: &Entry,
    index: usize,
    selected: bool,
    refusal: Option<&str>,
    gpu: Option<(&str, bool)>,
    panel_w: f32,
) -> Element<'static, Message, Theme> {
    // A terminal-only entry is listed and greyed: `apps::launch` will refuse
    // it, and a row that is simply missing teaches the human nothing. The
    // greying wins over the selection: a selected row that cannot launch must
    // not read as a selected row that can.
    let live = selected && !entry.terminal;
    let name_tint = if entry.terminal {
        color::text_tertiary()
    } else if live {
        color::accent_text()
    } else {
        color::text()
    };
    let name = text(entry.name.clone())
        .size(size::BODY)
        .font(if selected { font::UI_MEDIUM } else { font::UI })
        .wrapping(Wrapping::None)
        .color(name_tint);

    // One line, clipped. A comment that wraps makes its row taller than its
    // neighbours, and a list whose rows are different heights is a list you
    // cannot arrow down by eye. A refusal is the exception: it is the one
    // line the human must read whole, so it wraps inside the fixed row
    // height rather than losing its tail (`… (os error 2)`).
    let note = if let Some(refusal) = refusal {
        refusal.to_owned()
    } else if entry.terminal {
        "needs a terminal".to_owned()
    } else {
        // iced has no eliding text, so the comment is cut to what the column
        // can hold and ends in an ellipsis; the clip below stays as the backstop.
        let tail_w = if live {
            entry.id.trim_end_matches(".desktop").len() as f32 * size::MONO * MONO_EM
        } else {
            0.0
        };
        let room = panel_w - NAME_W - tail_w - NOTE_MARGIN * space::CARD;
        ellipsize(
            entry.comment.as_deref().unwrap_or_default(),
            room,
            size::BODY_SMALL,
        )
    };
    let note: iced::widget::Text<'_, Theme> = text(note)
        .size(size::BODY_SMALL)
        .font(if refusal.is_some() { font::DATA } else { font::UI })
        .wrapping(if refusal.is_some() {
            Wrapping::WordOrGlyph
        } else {
            Wrapping::None
        })
        .color(if refusal.is_some() {
            color::danger()
        } else if entry.terminal {
            color::text_tertiary()
        } else {
            color::text_secondary()
        });

    // The identifier is on the selected row only. It is what will actually be
    // spawned, so it belongs beside the choice — and printing all eight makes
    // a column of mono noise that reads louder than the names it labels.
    // Tertiary, not gold: the name already carries the row's one yellow.
    // A refusal takes the identifier's room too: it is the longer line, and
    // the one the human needs to read.
    let tail: Element<'static, Message, Theme> = if let Some((gpu, always)) = gpu {
        gpu_actions(gpu, always, index)
    } else if live && refusal.is_none() {
        text(entry.id.trim_end_matches(".desktop").to_owned())
            .size(size::MONO)
            .font(font::DATA)
            .wrapping(Wrapping::None)
            .color(color::text_tertiary())
            .into()
    } else {
        Space::new().into()
    };

    // The name column is a fixed width so every note starts at one x. A
    // refusal gives that alignment up: the name keeps only what it needs
    // (never more than the column) and the reason takes the rest, with the
    // same air between them as the note's right edge.
    let name: Element<'static, Message, Theme> = if refusal.is_some() {
        // Clip on the inner box, as for the note below: a clip on the
        // padded box would let an unwrapped name run through the gap.
        container(container(name).max_width(NAME_W - space::CARD).clip(true))
            .padding(iced::Padding::ZERO.right(space::CARD))
            .into()
    } else {
        container(name).width(Length::Fixed(NAME_W)).clip(true).into()
    };
    let line = row![
        name,
        // The gap to the identifier has to be real padding: two strings that
        // meet at a clip edge read as one string. The clip has to sit on the
        // inner box, inset by that padding — a clip on the outer, padded
        // container clips at its full width, which is the same edge the
        // identifier starts at, so an unwrapped text node overflows straight
        // through the padding before the clip ever stops it.
        // With the GPU cells in the tail the comment has no room left (a
        // clipped "P" reads as a bug), so the row gives it up for the cells.
        if gpu.is_some() {
            Element::<Message, Theme>::from(Space::new().width(Length::Fill))
        } else {
            container(container(note).width(Length::Fill).clip(true))
                .width(Length::Fill)
                .padding(iced::Padding::ZERO.right(space::CARD))
                .into()
        },
        tail,
    ]
    .align_y(Alignment::Center);

    // The focused glass for the row Enter runs, the plain lozenge for a
    // selected row that cannot run, and nothing at all for the rest until
    // the pointer lifts them — the taskbar chip's glass cell, at the sheet's
    // inset radius.
    let tone = if live {
        CellTone::Focused
    } else if selected {
        CellTone::Plain
    } else {
        CellTone::Latent
    };

    // The terminal row stays pressable on purpose: clicking it must put the
    // refusal on the footer rather than being silently inert. The press names
    // its row — the pointer may rest on a row the arrow keys have since moved
    // off, and a click runs what it lands on, not what the keyboard chose.
    let cell = button(container(line).height(Length::Fill).align_y(Alignment::Center))
        .width(Length::Fill)
        .height(Length::Fixed(ROW_H))
        .padding([0.0, space::CARD])
        .style(move |t, st| theme::bare_if_glass(theme::glass_cell(tone, radius::INSET)(t, st)))
        .on_press(Message::Launch(index));

    parts::glass_ground(cell, tone, radius::INSET)
}

/// The selected row's secondary actions: run once on the discrete GPU, and
/// the standing choice to always do so. Two small glass cells in the row's
/// tail, in the identifier's place. "Always" is a toggle: when on it is the
/// clearer glass (brighter fill, crisp rim) with plain ink, since the row's
/// name already holds the pane's one yellow.
fn gpu_actions(gpu: &str, always: bool, index: usize) -> Element<'static, Message, Theme> {
    let cell = |label: String, on: bool, msg: Message| {
        button(
            text(label)
                .size(size::BODY_SMALL)
                .font(font::UI_MEDIUM)
                .wrapping(Wrapping::None),
        )
        .padding([space::BADGE_Y + space::BADGE_Y, space::CHIP_X])
        .on_press(msg)
        .style(move |t, st| {
            let tone = if on { CellTone::Focused } else { CellTone::Plain };
            let mut style = theme::glass_cell(tone, radius::CHIP)(t, st);
            style.text_color = if on {
                color::text()
            } else {
                color::text_secondary()
            };
            style
        })
    };
    row![
        container(cell(format!("Run on {gpu}"), false, Message::RunDiscrete(index)))
            .max_width(GPU_CHIP_W)
            .clip(true),
        cell("Always".to_owned(), always, Message::ToggleAlways(index)),
    ]
    .spacing(space::CHIP_GAP)
    .align_y(Alignment::Center)
    .into()
}

/// The refusal or the key hints at the left, how much of the list is off the
/// bottom at the right. Plain text on the glass; only the keys are capped.
fn footer(app: &App) -> Element<'_, Message, Theme> {
    let left: Element<'_, Message, Theme> = match app.problem.as_ref() {
        // Verbatim, and in the warning colour: the human asked for something
        // and did not get it.
        Some(problem) => text(problem.clone())
            .size(size::BODY_SMALL)
            .font(font::DATA)
            .color(color::danger())
            .into(),
        None if app.gpu.is_some() => parts::key_hints(&[
            ("\u{2191}\u{2193}", "select"),
            ("enter", "run"),
            ("tab", "run on GPU"),
            ("esc", "close"),
        ]),
        None => parts::key_hints(&[("\u{2191}\u{2193}", "select"), ("enter", "run"), ("esc", "close")]),
    };

    let tally = tally(app);
    let right: Element<'_, Message, Theme> = if tally.is_empty() {
        Space::new().into()
    } else {
        text(tally)
            .size(size::MONO)
            .font(font::DATA)
            .color(color::text_tertiary())
            .into()
    };

    container(row![left, Space::new().width(Length::Fill), right].align_y(Alignment::Center))
        .height(Length::Fixed(PROBLEM_H))
        .align_y(Alignment::Center)
        .into()
}

/// How much of the list is off the drawn window: `+3 above · +12 below`,
/// empty when it all fits.
///
/// Both counts come from the scroll position, so the line changes as the
/// selection descends. Computed from `matched.len()` alone it would name a
/// constant, which is what made a scrolled-away selection invisible.
fn tally(app: &App) -> String {
    let offset = scroll(app);
    let above = offset;
    let below = app.matched.len().saturating_sub(offset + rows(app));
    match (above, below) {
        (0, 0) => String::new(),
        (0, below) => format!("+{below} below"),
        (above, 0) => format!("+{above} above"),
        (above, below) => format!("+{above} above \u{00b7} +{below} below"),
    }
}

/// The panel draws itself; the surface behind it is nothing at all, so it
/// floats over whatever is on screen rather than sitting on a sheet.
pub fn style(_app: &App, theme: &Theme) -> iced::theme::Style {
    iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The surface has to be tall enough for every row it draws, or the last
    /// one is clipped off the bottom of the screen.
    #[test]
    fn the_surface_holds_every_row() {
        assert!(surface_height(true, MAX_ROWS) as f32 >= BAND_H + ROW_H * MAX_ROWS as f32 + PROBLEM_H);
        assert!(surface_height(false, MAX_ROWS) as f32 >= BAND_H + ROW_H * MAX_ROWS as f32);
    }

    #[test]
    fn the_surface_follows_the_configured_rows() {
        assert_eq!(
            surface_height(true, 8) - surface_height(true, 4),
            (ROW_H * 4.0 + ROW_GAP * 4.0) as u32
        );
        assert_eq!(surface_height(false, 0), surface_height(false, 1));
    }

    /// Hints off gives the hint line's room back rather than leaving a gap.
    #[test]
    fn hiding_the_hints_shortens_the_surface() {
        assert_eq!(
            surface_height(true, MAX_ROWS) - surface_height(false, MAX_ROWS),
            (space::BLOCK + PROBLEM_H) as u32
        );
    }

    fn app_with(matched: usize, selected: usize) -> App {
        let mut app = App::new();
        app.matched = (0..matched).collect();
        app.selected = selected;
        app
    }

    /// The accent is what Enter runs, so the drawn window has to contain the
    /// selection for every reachable value of it.
    #[test]
    fn the_drawn_window_always_contains_the_selection() {
        for selected in 0..64 {
            let app = app_with(285, selected);
            let offset = scroll(&app);
            assert!(offset <= app.selected, "selection above the window");
            assert!(app.selected < offset + MAX_ROWS, "selection below the window");
        }
    }

    /// A list that fits does not scroll: the first match stays on the first
    /// row while the human arrows down it.
    #[test]
    fn a_list_that_fits_does_not_scroll() {
        assert_eq!(scroll(&app_with(MAX_ROWS, MAX_ROWS - 1)), 0);
    }
}

#[cfg(test)]
mod ellipsis_tests {
    use super::ellipsize;

    #[test]
    fn a_short_note_is_untouched_and_a_long_one_ends_in_an_ellipsis() {
        assert_eq!(ellipsize("Policy", 400.0, 12.0), "Policy");
        let cut = ellipsize(
            "Review what each app may do and revoke it at any time",
            100.0,
            12.0,
        );
        assert!(cut.ends_with('\u{2026}') && cut.chars().count() < 20, "{cut}");
    }
}
