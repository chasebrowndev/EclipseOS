// SPDX-License-Identifier: AGPL-3.0-only

//! The built-in action names (FOG §UI and navigation). The chords they are
//! bound to live in `abyss.kdl`'s `fog` block; the chord grammar is
//! `ec_abyss_config::fog_keys`, shared with the config parser.

/// Every built-in action, by the name config binds it with. The UI maps
/// these to behaviour; the palette lists them by [`Action::name`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    Down,
    Up,
    Open,
    /// Up to the parent folder.
    Parent,
    /// Back and forward through this tab's history.
    Back,
    Forward,
    Top,
    Bottom,
    Palette,
    QuickLook,
    Visual,
    SelectAll,
    PathEdit,
    Copy,
    Cut,
    Paste,
    Rename,
    Trash,
    Delete,
    Undo,
    NewFolder,
    /// Create an empty file, named inline like a new folder.
    NewFile,
    /// Put the selected trash items back where they were deleted from.
    Restore,
    ToggleHidden,
    NewTab,
    CloseTab,
    SplitToggle,
    NextTab,
    PrevTab,
    ToggleSidebar,
    /// Move the keyboard into the sidebar's places, or back to the list.
    FocusPlaces,
    /// Move the keyboard into the job tray, or back to the list.
    FocusJobs,
    SortName,
    SortSize,
    SortModified,
    SortType,
    SortReverse,
    SortDirsFirst,
    /// Focus the search field (FOG §UI and navigation, Search).
    Search,
    /// Reveal the selected search hit in its folder.
    Reveal,
    /// Show the folder as a list (FOG §UI, Views).
    ViewList,
    /// Show the folder as a grid (FOG §UI, Views).
    ViewGrid,
    /// Open the context menu for the selection, as the menu key does.
    ContextMenu,
}

impl Action {
    pub const ALL: [Action; 43] = [
        Action::Down,
        Action::Up,
        Action::Open,
        Action::Parent,
        Action::Back,
        Action::Forward,
        Action::Top,
        Action::Bottom,
        Action::Palette,
        Action::QuickLook,
        Action::Visual,
        Action::SelectAll,
        Action::PathEdit,
        Action::Copy,
        Action::Cut,
        Action::Paste,
        Action::Rename,
        Action::Trash,
        Action::Delete,
        Action::Undo,
        Action::NewFolder,
        Action::NewFile,
        Action::Restore,
        Action::ToggleHidden,
        Action::NewTab,
        Action::CloseTab,
        Action::SplitToggle,
        Action::NextTab,
        Action::PrevTab,
        Action::ToggleSidebar,
        Action::FocusPlaces,
        Action::FocusJobs,
        Action::SortName,
        Action::SortSize,
        Action::SortModified,
        Action::SortType,
        Action::SortReverse,
        Action::SortDirsFirst,
        Action::Search,
        Action::Reveal,
        Action::ViewList,
        Action::ViewGrid,
        Action::ContextMenu,
    ];

    /// The config and palette name.
    pub fn name(self) -> &'static str {
        match self {
            Action::Down => "down",
            Action::Up => "up",
            Action::Open => "open",
            Action::Parent => "parent",
            Action::Back => "back",
            Action::Forward => "forward",
            Action::Top => "top",
            Action::Bottom => "bottom",
            Action::Palette => "palette",
            Action::QuickLook => "quick-look",
            Action::Visual => "visual",
            Action::SelectAll => "select-all",
            Action::PathEdit => "path-edit",
            Action::Copy => "copy",
            Action::Cut => "cut",
            Action::Paste => "paste",
            Action::Rename => "rename",
            Action::Trash => "trash",
            Action::Delete => "delete",
            Action::Undo => "undo",
            Action::NewFolder => "new-folder",
            Action::NewFile => "new-file",
            Action::Restore => "restore",
            Action::ToggleHidden => "toggle-hidden",
            Action::NewTab => "new-tab",
            Action::CloseTab => "close-tab",
            Action::SplitToggle => "split-toggle",
            Action::NextTab => "next-tab",
            Action::PrevTab => "prev-tab",
            Action::ToggleSidebar => "toggle-sidebar",
            Action::FocusPlaces => "focus-places",
            Action::FocusJobs => "focus-jobs",
            Action::SortName => "sort-name",
            Action::SortSize => "sort-size",
            Action::SortModified => "sort-modified",
            Action::SortType => "sort-type",
            Action::SortReverse => "sort-reverse",
            Action::SortDirsFirst => "sort-dirs-first",
            Action::Search => "search",
            Action::Reveal => "reveal",
            Action::ViewList => "view-list",
            Action::ViewGrid => "view-grid",
            Action::ContextMenu => "context-menu",
        }
    }

    pub fn from_name(name: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.name() == name)
    }
}

/// What a chord runs: a built-in action or a custom `action` by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Action(Action),
    Custom(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_round_trip() {
        for a in Action::ALL {
            assert_eq!(Action::from_name(a.name()), Some(a));
        }
        assert_eq!(Action::from_name("launch-missiles"), None);
        assert_eq!(Action::from_name("toggle-view"), None);
    }

    /// Every built-in action has a default chord in `abyss.kdl`'s table,
    /// and the table names nothing else.
    #[test]
    fn actions_match_the_abyss_table() {
        let names: Vec<&str> = ec_abyss_config::fog_keys::ACTIONS
            .iter()
            .map(|(n, _)| *n)
            .collect();
        let ours: Vec<&str> = Action::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(names, ours);
    }
}
