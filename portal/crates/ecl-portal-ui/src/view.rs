// SPDX-License-Identifier: AGPL-3.0-only
//! The panes' pictures. All state and behaviour live in [`crate::model`].
//!
//! Every pane is one glass sheet, centred, the same shape as the password
//! sheet: a glyph disc, a title, one short line naming who asks, the controls,
//! the pills. Nothing moves on the client's side; the compositor animates the
//! window in.
//!
//! These are ordinary dialogs of a session client. They do not borrow the
//! look of the compositor's own confirmation (ADR 0009). The requester's name
//! is a claim: it is cleaned, quoted, and marked unverified unless a sandbox
//! vouched for where it came from.
//!
//! Accent ledger: the one yellow is what Enter takes. In the source chooser
//! and the screenshot cards that is the tile's name; on every other sheet it
//! is the focused or committing pill.

use iced::widget::{column, container, row, scrollable, svg, text, text_input, Space};
use iced::{Alignment, Background, Border, Element, Length, Theme};

use ecl_portal_proto::{IdentitySource, Requester, ScreenshotMode, Source};

use ec_ui::icons::Icon;
use ec_ui::theme::{self, CellTone};
use ec_ui::tokens::{color, font, radius, secret, size, space};
use ec_ui::widget::{
    color_picker, glass_card, glyph_disc, inset, pick_pill, pill_group, prompt_band, sheet_pill,
    status_grid, value, Toggle,
};

use crate::app::{App, Message};
use crate::metrics;
use crate::model::{clean, Choice, Chooser, Confirm, Nav, Pane, Tab, MODES};
use crate::tile::{source_tile, Glyph, TileSpec};

type El<'a> = Element<'a, Message, Theme>;

pub fn view(app: &App) -> El<'_> {
    let body = match &app.pane {
        Pane::Source(c) => source(app, c),
        Pane::Permission {
            title,
            detail,
            confirm,
            ..
        } => permission(app, title, detail, confirm),
        Pane::Shot(s) => shot(app, s.mode),
        Pane::Color(p) => colour(app, p),
        Pane::Account { form, .. } => account(app, form),
        Pane::Email { addresses, confirm } => email(app, addresses, confirm),
    };

    // Centred in a window larger than it, scrolled in a smaller one; glass
    // panes follow the scroll and are cut to it.
    let scrolled = ec_ui::glass::scroll_region(
        scrollable(body)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(space::SCROLLBAR_W)
                    .scroller_width(space::SCROLLBAR_W),
            ))
            .style(theme::eclipse_scrollable),
    );
    let (blur, rounding) = (app.blur, app.radius);
    let sheet = glass_card(
        container(scrolled)
            .padding([space::PANE_Y, space::PANE_X])
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(move |t: &Theme| {
                // Blur on: a light tint over the compositor's blur. Off: an
                // opaque ground, or the tint would land on nothing.
                theme::bare_container_if_glass(if blur {
                    theme::window_pane(true)(t)
                } else {
                    theme::window(rounding)(t)
                })
            }),
        CellTone::Plain,
        rounding,
    );
    ec_ui::glass::root_sole(sheet).into()
}

// ---- shared pieces ---------------------------------------------------------

/// Who is asking, as one line. The name is what the requester calls itself, so
/// it is quoted; anything a sandbox did not vouch for says so.
pub fn who(req: &Requester) -> String {
    let name = clean(
        req.display_name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(&req.app_id),
        metrics::MAX_NAME,
    );
    let checked = matches!(
        req.source,
        IdentitySource::Flatpak | IdentitySource::SecurityContext
    );
    match (name.is_empty(), checked) {
        (true, _) => "An unverified app".to_owned(),
        (false, true) => format!("\u{201c}{name}\u{201d}"),
        (false, false) => format!("\u{201c}{name}\u{201d} \u{b7} unverified"),
    }
}

/// The requester's own icon when it named one, else the sheet's glyph.
fn mark<'a>(app: &App, icon: Icon) -> El<'a> {
    match &app.icon {
        Some(path) => svg(svg::Handle::from_path(path))
            .width(Length::Fixed(secret::DISC))
            .height(Length::Fixed(secret::DISC))
            .into(),
        None => glyph_disc(icon, secret::DISC, secret::DISC_GLYPH),
    }
}

/// The sheet: mark, title, who asks, the controls, the pills.
fn sheet<'a>(
    app: &App,
    icon: Icon,
    title: String,
    controls: Vec<El<'a>>,
    pills: Vec<El<'a>>,
) -> El<'a> {
    let mut col = column![
        mark(app, icon),
        Space::new().height(secret::DISC_GAP),
        text(title)
            .font(font::UI_SEMIBOLD)
            .size(size::PROMPT)
            .style(theme::text_primary)
            .center(),
        Space::new().height(secret::TITLE_GAP),
        text(who(&app.requester))
            .size(size::BODY)
            .style(theme::text_secondary)
            .center(),
    ]
    .align_x(Alignment::Center)
    .width(Length::Fill)
    .max_width(app.pane.window().0 - 2.0 * space::PANE_X);
    for c in controls {
        col = col.push(Space::new().height(secret::GROUP_GAP)).push(c);
    }
    let mut bar = row![].spacing(space::CONTROL_GAP);
    for p in pills {
        bar = bar.push(p);
    }
    col.push(Space::new().height(secret::FIELD_GAP))
        .push(bar)
        .into()
}

fn cancel<'a>(app: &App) -> El<'a> {
    sheet_pill("Cancel", false, Some(Message::Key(Nav::Escape)), app.hover)
}

// ---- source chooser --------------------------------------------------------

fn source_tile_for<'a>(app: &App, c: &Chooser, i: usize, cursor: bool) -> El<'a> {
    let (glyph, title, caption, well_note, aspect) = match c.source(i) {
        Source::Output {
            name,
            width,
            height,
        } => (
            Glyph::Screen,
            clean(name, metrics::MAX_CAPTION),
            None,
            Some(format!("{width} \u{d7} {height}")),
            (*height > 0).then(|| *width as f32 / *height as f32),
        ),
        Source::Window { title, app_id, .. } => {
            let t = clean(title, metrics::MAX_CAPTION);
            let id = clean(app_id, metrics::MAX_CAPTION);
            let (title, caption) = if t.is_empty() {
                (id, None)
            } else {
                (t, Some(id))
            };
            (Glyph::Window, title, caption, None, None)
        }
    };
    let multiple = c.allow_multiple();
    source_tile(
        TileSpec {
            glyph,
            title,
            caption,
            well_note,
            aspect,
            // The daemon sends frames later; until then the well shows the
            // type icon and the resolution.
            thumb: None,
            well_h: metrics::THUMB_H,
            // One choice: the tile Enter takes. Several: the picked ones.
            selected: if multiple { c.is_selected(i) } else { cursor },
            dot: multiple,
        },
        Message::Pick(i),
        app.hover,
    )
}

fn source<'a>(app: &App, c: &Chooser) -> El<'a> {
    let title = match c.tabs() {
        [Tab::Screen] => "Share your screen",
        [Tab::Window] => "Share a window",
        _ => "Share your screen or a window",
    };

    let mut controls: Vec<El<'a>> = Vec::new();
    if c.tabs().len() > 1 {
        let tabs: Vec<El<'a>> = c
            .tabs()
            .iter()
            .map(|t| {
                let label = match t {
                    Tab::Screen => "Screen",
                    Tab::Window => "Window",
                };
                pick_pill(label, *t == c.tab(), Some(Message::Tab(*t)))
            })
            .collect();
        controls.push(container(pill_group(tabs)).center_x(Length::Shrink).into());
    }

    let visible = c.visible();
    let at = c.cursor_source();
    let grid: El<'a> = if visible.is_empty() {
        text("Nothing to share")
            .size(size::BODY)
            .style(theme::text_tertiary)
            .into()
    } else {
        let cols = visible.len().min(metrics::GRID_COLS);
        let tiles = visible
            .iter()
            .map(|i| source_tile_for(app, c, *i, at == Some(*i)))
            .collect();
        container(status_grid(tiles, cols))
            .max_width(cols as f32 * metrics::TILE_W + (cols - 1) as f32 * space::GRID_GAP)
            .into()
    };
    controls.push(
        match metrics::tab_area_h(c.widest_tab()).filter(|_| c.tabs().len() > 1) {
            Some(h) => container(grid).center_y(Length::Fixed(h)).into(),
            None => grid,
        },
    );

    if c.allow_audio() {
        controls.push(
            row![
                Toggle::new(c.audio, Message::Audio),
                text("Audio").size(size::BODY).style(theme::text_secondary),
            ]
            .spacing(space::CONTROL_GAP)
            .align_y(Alignment::Center)
            .into(),
        );
    }

    let mut pills = vec![cancel(app)];
    if c.allow_multiple() {
        let label = match c.selected_count() {
            0 | 1 => "Share".to_owned(),
            n => format!("Share {n}"),
        };
        let go = c.can_share().then_some(Message::Key(Nav::Enter));
        pills.push(sheet_pill(&label, false, go, app.hover));
    }
    sheet(app, Icon::Display, title.to_owned(), controls, pills)
}

// ---- yes / no sheets -------------------------------------------------------

/// The two answers; the yellow marks the one Enter would give.
fn confirm_pills<'a>(app: &App, confirm: &Confirm, deny: &str, allow: &str) -> Vec<El<'a>> {
    [(deny, Choice::Deny), (allow, Choice::Allow)]
        .into_iter()
        .map(|(label, choice)| {
            sheet_pill(
                label,
                confirm.focus == choice,
                Some(Message::Choose(choice)),
                app.hover,
            )
        })
        .collect()
}

fn permission<'a>(app: &App, title: &str, detail: &str, confirm: &Confirm) -> El<'a> {
    let mut controls: Vec<El<'a>> = Vec::new();
    if !detail.is_empty() {
        // The requester's own words, so quoted.
        controls.push(
            text(format!("\u{201c}{detail}\u{201d}"))
                .size(size::BODY_SMALL)
                .style(theme::text_tertiary)
                .center()
                .into(),
        );
    }
    let pills = confirm_pills(app, confirm, "Deny", "Allow");
    sheet(app, Icon::Lock, title.to_owned(), controls, pills)
}

fn email<'a>(app: &App, addresses: &[String], confirm: &Confirm) -> El<'a> {
    let n = addresses.len();
    let mut list = column![]
        .spacing(space::LINE_GAP)
        .align_x(Alignment::Center);
    for a in addresses.iter().take(metrics::MAX_ADDRESSES) {
        list = list.push(value(a));
    }
    if n > metrics::MAX_ADDRESSES {
        list = list.push(
            text(format!("and {} more", n - metrics::MAX_ADDRESSES))
                .size(size::BODY_SMALL)
                .style(theme::text_tertiary),
        );
    }
    let controls = if n == 0 {
        Vec::new()
    } else {
        vec![inset(list.width(Length::Fill)).padding(space::ROW_Y).into()]
    };
    let pills = confirm_pills(app, confirm, "Cancel", "Open");
    sheet(
        app,
        Icon::Info,
        "Open your mail app".to_owned(),
        controls,
        pills,
    )
}

// ---- screenshot mode -------------------------------------------------------

fn shot<'a>(app: &App, mode: ScreenshotMode) -> El<'a> {
    let cards = MODES
        .iter()
        .map(|m| {
            let (glyph, title) = match m {
                ScreenshotMode::Screen => (Glyph::Screen, "Screen"),
                ScreenshotMode::Window => (Glyph::Window, "Window"),
                ScreenshotMode::Area => (Glyph::Area, "Area"),
            };
            source_tile(
                TileSpec {
                    glyph,
                    title: title.to_owned(),
                    caption: None,
                    well_note: None,
                    aspect: None,
                    thumb: None,
                    well_h: metrics::MODE_WELL_H,
                    selected: *m == mode,
                    dot: false,
                },
                Message::Mode(*m),
                app.hover,
            )
        })
        .collect();
    let pills = vec![cancel(app)];
    sheet(
        app,
        Icon::Display,
        "Take a screenshot".to_owned(),
        vec![status_grid(cards, MODES.len())],
        pills,
    )
}

// ---- colour ----------------------------------------------------------------

fn colour<'a>(app: &App, p: &crate::model::ColorPick) -> El<'a> {
    let [r, g, b, _] = p.rgba();
    let picked = iced::Color::from_rgb8(r, g, b);
    let swatch = container(Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(metrics::SWATCH_H))
        .style(move |_t: &Theme| container::Style {
            background: Some(Background::Color(picked)),
            border: Border {
                color: color::border_strong(),
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        });
    let hex = text_input("#rrggbb", &p.draft)
        .on_input(Message::Hex)
        .on_submit(Message::Key(Nav::Enter))
        .font(font::DATA)
        .size(size::BODY)
        .width(Length::Fill)
        .style(if p.draft_valid() {
            theme::eclipse_input
        } else {
            theme::eclipse_input_invalid
        });
    let hero = row![
        color_picker(p.rgba(), false, Message::Rgba, Message::Released),
        column![swatch, hex]
            .spacing(space::ROW_Y)
            .width(Length::Fixed(metrics::HEX_W))
    ]
    .spacing(space::BLOCK)
    .wrap();

    let go = p.draft_valid().then_some(Message::Key(Nav::Enter));
    let pills = vec![cancel(app), sheet_pill("Pick", true, go, app.hover)];
    sheet(
        app,
        Icon::Sun,
        "Pick a colour".to_owned(),
        vec![container(hero).center_x(Length::Shrink).into()],
        pills,
    )
}

// ---- account ---------------------------------------------------------------

fn account<'a>(app: &App, form: &crate::model::AccountForm) -> El<'a> {
    let name = text_input("login name", &form.name)
        .on_input(Message::Name)
        .on_submit(Message::Key(Nav::Enter))
        .font(font::DATA)
        .size(size::BODY)
        .style(theme::prompt_input);
    let real = text_input("display name", &form.real_name)
        .on_input(Message::RealName)
        .on_submit(Message::Key(Nav::Enter))
        .font(font::DATA)
        .size(size::BODY)
        .style(theme::prompt_input);
    let fields =
        column![prompt_band("@", name, None), prompt_band("~", real, None)].spacing(space::ROW_Y);

    let go = form.can_share().then_some(Message::Key(Nav::Enter));
    let pills = vec![cancel(app), sheet_pill("Share", true, go, app.hover)];
    sheet(
        app,
        Icon::Key,
        "Share your name".to_owned(),
        vec![fields.into()],
        pills,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(name: &str, source: IdentitySource) -> Requester {
        Requester {
            app_id: String::new(),
            display_name: Some(name.to_owned()),
            icon: None,
            source,
        }
    }

    #[test]
    fn a_name_is_quoted_and_marked_unless_a_sandbox_vouched() {
        assert_eq!(
            who(&req("Rec", IdentitySource::Flatpak)),
            "\u{201c}Rec\u{201d}"
        );
        assert_eq!(
            who(&req("Rec", IdentitySource::Host)),
            "\u{201c}Rec\u{201d} \u{b7} unverified"
        );
        assert_eq!(who(&req("", IdentitySource::Host)), "An unverified app");
    }
}
