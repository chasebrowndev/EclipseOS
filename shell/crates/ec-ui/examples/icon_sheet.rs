// SPDX-License-Identifier: AGPL-3.0-only
//! The contact sheet of the drawn system icons (`ec_ui::icons`): every icon,
//! labelled with the freedesktop name it replaces, at 16, 24 and 48 px, in
//! the default ink and in the accent.
//!
//! `cargo run -p ec-ui --example icon_sheet`
//!
//! A screenshot subject, so it is static and takes its page from the
//! environment: `ICON_SHEET_PAGE=<n>` (default 0) picks a page of the grid.
//!
//! Accent ledger: this is a specimen, not a pane; the accent column exists to
//! show the tint, so there are two yellows by design.

use ec_ui::icons::{self, Icon};
use ec_ui::theme;
use ec_ui::tokens::{color, font, icon as tk, radius, size, space};
use iced::widget::{column, container, row, text, Column, Row};
use iced::{Alignment, Element, Length, Theme};

type El<'a> = Element<'a, (), Theme>;

/// Cells per row and rows per page of the grid.
const COLS: usize = 6;
const ROWS: usize = 7;
/// The cell's gap and the grid's own padding, in the sheet's own rhythm.
const GAP: f32 = space::ROW_Y;

struct Sheet {
    page: usize,
}

fn label<'a>(name: &str) -> El<'a> {
    text(name.to_owned())
        .font(font::DATA)
        .size(size::MICRO)
        .style(theme::text_tertiary)
        .into()
}

fn ours(i: Icon, side: f32, tint: iced::Color) -> El<'static> {
    icons::icon(i, side, tint)
}

fn sizes_cell(i: Icon) -> El<'static> {
    let strip = |tint: iced::Color| {
        tk::SHEET_SIZES
            .iter()
            .fold(Row::new().spacing(GAP).align_y(Alignment::End), |r, s| {
                r.push(ours(i, *s, tint))
            })
    };
    let body = column![
        label(i.name()),
        row![strip(color::text()), strip(color::accent())].spacing(space::BLOCK)
    ]
    .spacing(space::CAPTION_GAP * 2.0);
    cell(body.into())
}

fn cell(body: El<'static>) -> El<'static> {
    container(body)
        .padding(space::ROW_Y)
        .width(Length::FillPortion(1))
        .style(theme::panel(radius::INSET))
        .into()
}

fn view(s: &Sheet) -> El<'_> {
    let per = COLS * ROWS;
    let page: Vec<Icon> = Icon::ALL.iter().copied().skip(s.page * per).take(per).collect();
    let mut grid = Column::new().spacing(GAP);
    for chunk in page.chunks(COLS) {
        let mut r = Row::new().spacing(GAP);
        for i in chunk {
            r = r.push(sizes_cell(*i));
        }
        // A short last row keeps its cells the width of the others.
        for _ in chunk.len()..COLS {
            r = r.push(container(Row::new()).width(Length::FillPortion(1)));
        }
        grid = grid.push(r);
    }
    let pages = Icon::ALL.len().div_ceil(per);
    let title = "16 / 24 / 48, ink | accent";
    let head = row![
        text(format!("icons  {}/{}", s.page + 1, pages))
            .font(font::UI_SEMIBOLD)
            .size(size::CARD_TITLE)
            .style(theme::text_secondary),
        label(title),
        label(&format!("{} icons", Icon::ALL.len())),
    ]
    .spacing(space::BLOCK)
    .align_y(Alignment::Center);
    container(column![head, grid].spacing(space::BLOCK))
        .padding([space::PANE_Y, space::PANE_X])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::window(radius::WINDOW))
        .into()
}

fn main() -> iced::Result {
    let page = std::env::var("ICON_SHEET_PAGE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut app = iced::application(move || Sheet { page }, |_: &mut Sheet, _: ()| {}, view)
        .title("icon sheet")
        .theme(|_: &Sheet| theme::theme())
        .window_size((1517.0, 1011.0))
        .antialiasing(true);
    for face in ec_ui::FONTS {
        app = app.font(*face);
    }
    app.run()
}
