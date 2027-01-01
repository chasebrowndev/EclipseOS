// SPDX-License-Identifier: AGPL-3.0-only
//! `selection.select`, `selection.extend`, `clipboard.paste-to` and `clipboard.clear`
//! (T-11 §1: `read-content` for the selection, `clipboard` for the board).
//!
//! The selection lives in the view on the render thread, so the selection actions are view
//! commands; the clipboard actions are seat requests that main makes directly. Clearing the
//! clipboard releases the seat's selection, as an empty selection would.

use apoth_action::enums::{Board, Dir, Motion, SelectUnit};
use apoth_grid::SelKind;
use apoth_wl::SelectionKind;

use super::App;
use crate::view::ViewCmd;

/// The grid selection kind of a unit (`selection.select {unit}`).
pub(crate) fn select_kind(unit: SelectUnit) -> SelKind {
    match unit {
        SelectUnit::Cell => SelKind::Simple,
        SelectUnit::Word => SelKind::Word,
        SelectUnit::Line => SelKind::Line,
        SelectUnit::Block => SelKind::Block,
    }
}

/// The copy-mode motion one `selection.extend` step takes. Up and down move by row for every
/// unit; left and right move by cell, word or line end. A block selection cannot be extended
/// by a motion (its rectangle is fixed when it starts), so it has none.
pub(crate) fn extend_motion(dir: Dir, unit: Option<SelectUnit>) -> Option<Motion> {
    let unit = unit.unwrap_or(SelectUnit::Cell);
    Some(match (dir, unit) {
        (_, SelectUnit::Block) => return None,
        (Dir::Up, _) => Motion::Up,
        (Dir::Down, _) => Motion::Down,
        (Dir::Left, SelectUnit::Cell) => Motion::Left,
        (Dir::Right, SelectUnit::Cell) => Motion::Right,
        (Dir::Left, SelectUnit::Word) => Motion::WordBack,
        (Dir::Right, SelectUnit::Word) => Motion::WordForward,
        (Dir::Left, SelectUnit::Line) => Motion::LineStart,
        (Dir::Right, SelectUnit::Line) => Motion::LineEnd,
    })
}

/// The seat selection kind of a board (`clipboard.*`).
fn board_kind(board: Option<Board>) -> SelectionKind {
    match board {
        Some(Board::Primary) => SelectionKind::Primary,
        _ => SelectionKind::Clipboard,
    }
}

impl App {
    /// `selection.select {unit}`: select the unit under the terminal cursor.
    pub(super) fn selection_select(&mut self, unit: SelectUnit) {
        self.view(ViewCmd::SelectAtCursor(select_kind(unit)));
    }

    /// `selection.extend {dir, unit}`: move the selection's moving end by one step.
    pub(super) fn selection_extend(&mut self, dir: Dir, unit: Option<SelectUnit>) {
        match extend_motion(dir, unit) {
            Some(m) => self.view(ViewCmd::SelectStep(m)),
            None => tracing::info!("selection.extend: block selections are not extended"),
        }
    }

    /// `clipboard.paste-to {board}`: paste the board into the focused pane through the paste
    /// guard. The primary selection is only read when `input.primary` allows it.
    pub(super) fn clipboard_paste_to(&mut self, board: Option<Board>) {
        match board_kind(board) {
            SelectionKind::Primary => {
                if self.settings.input.primary {
                    self.request_paste(SelectionKind::Primary);
                }
            }
            kind => self.request_paste(kind),
        }
    }

    /// `clipboard.clear {board}`: release the seat's selection of the board, which empties it.
    pub(super) fn clipboard_clear(&mut self, board: Option<Board>) {
        let Some(seat) = self.seat else { return };
        let kind = board_kind(board);
        if kind == SelectionKind::Clipboard {
            self.nav.osc52_tag = None;
        }
        if let Err(e) = self.handle.clear_selection(seat, kind) {
            tracing::warn!(error = %e, "cannot clear the selection");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_map_to_grid_kinds() {
        assert_eq!(select_kind(SelectUnit::Cell), SelKind::Simple);
        assert_eq!(select_kind(SelectUnit::Word), SelKind::Word);
        assert_eq!(select_kind(SelectUnit::Line), SelKind::Line);
        assert_eq!(select_kind(SelectUnit::Block), SelKind::Block);
    }

    #[test]
    fn extend_steps_by_the_unit() {
        assert_eq!(extend_motion(Dir::Left, None), Some(Motion::Left));
        assert_eq!(
            extend_motion(Dir::Right, Some(SelectUnit::Cell)),
            Some(Motion::Right)
        );
        assert_eq!(
            extend_motion(Dir::Left, Some(SelectUnit::Word)),
            Some(Motion::WordBack)
        );
        assert_eq!(
            extend_motion(Dir::Right, Some(SelectUnit::Word)),
            Some(Motion::WordForward)
        );
        assert_eq!(
            extend_motion(Dir::Left, Some(SelectUnit::Line)),
            Some(Motion::LineStart)
        );
        assert_eq!(
            extend_motion(Dir::Right, Some(SelectUnit::Line)),
            Some(Motion::LineEnd)
        );
        assert_eq!(
            extend_motion(Dir::Up, Some(SelectUnit::Word)),
            Some(Motion::Up)
        );
        assert_eq!(extend_motion(Dir::Down, None), Some(Motion::Down));
    }

    #[test]
    fn block_selections_are_not_extended() {
        for d in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            assert_eq!(extend_motion(d, Some(SelectUnit::Block)), None);
        }
    }

    #[test]
    fn unset_board_is_the_clipboard() {
        assert_eq!(board_kind(None), SelectionKind::Clipboard);
        assert_eq!(board_kind(Some(Board::Clipboard)), SelectionKind::Clipboard);
        assert_eq!(board_kind(Some(Board::Primary)), SelectionKind::Primary);
    }
}
