// SPDX-License-Identifier: AGPL-3.0-only
//! The desktop's own icons, drawn.
//!
//! Every system glyph a pane asks the freedesktop icon theme for (volume,
//! signal, battery profile, the verbs of a menu, the file types of the
//! desktop) is a handful of strokes on one 24-unit grid, drawn here and
//! tinted by the caller. Nothing is looked up on disk, nothing is rasterised
//! and cached per size, and nothing depends on a theme being installed.
//!
//! A widget and not a styled container because the picture is geometry (arcs,
//! rounded corners) that a container cannot express, and because the same
//! drawing must come out at 14 px in the bar and at 48 px on the desktop with
//! the same weight and corner: the stroke is [`tokens::icon::STROKE`] of the
//! grid, never a fixed number of pixels, bar a floor so a small mark does not
//! go to a hairline.
//!
//! One colour. A part that is "not lit" (the dimmed rungs of a signal cone)
//! is the same ink at [`tokens::icon::GHOST`] of its alpha, so a tint with an
//! alpha (the ink ramp) still draws the whole glyph.
//!
//! Not the app icons: an application's own icon (a `.desktop` `Icon=`, a tray
//! item, a notification's picture) belongs to that application and is not
//! drawn here.

mod paint;
pub mod svg;

use iced::widget::canvas::{self, Canvas, Frame};
use iced::{Color, Element, Length, Rectangle, Theme};

/// Declares [`Icon`] with, per icon, the freedesktop names it replaces. The
/// first name is the canonical one (the freedesktop name it replaces); the rest
/// are aliases other call sites use for the same picture.
macro_rules! icons {
    ($($variant:ident => [$($name:literal),+ $(,)?]),+ $(,)?) => {
        /// One drawn icon, or one state of one.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($variant),+
        }

        impl Icon {
            /// Every icon, in contact-sheet order (grouped by use).
            pub const ALL: &'static [Icon] = &[$(Icon::$variant),+];

            /// The freedesktop names this icon stands in for, canonical first,
            /// without the `-symbolic` suffix.
            pub fn names(self) -> &'static [&'static str] {
                match self {
                    $(Icon::$variant => &[$($name),+]),+
                }
            }
        }
    };
}

icons! {
    // Sound.
    VolumeMuted => ["audio-volume-muted"],
    VolumeLow => ["audio-volume-low"],
    VolumeMedium => ["audio-volume-medium"],
    VolumeHigh => ["audio-volume-high"],
    Mic => ["microphone-sensitivity-high", "audio-input-microphone"],
    MicMuted => ["microphone-sensitivity-muted"],
    Speakers => ["audio-speakers"],
    Headphones => ["audio-headphones"],
    Headset => ["audio-headset"],
    Display => ["video-display"],
    Laptop => ["computer-laptop"],
    AudioCard => ["audio-card"],
    // Bluetooth and the devices it pairs.
    Bluetooth => ["bluetooth", "bluetooth-disconnected"],
    BluetoothConnected => ["bluetooth-active"],
    BluetoothOff => ["bluetooth-disabled"],
    Gamepad => ["input-gaming"],
    Keyboard => ["input-keyboard"],
    Mouse => ["input-mouse"],
    Phone => ["phone"],
    // Network.
    WifiNone => ["network-wireless-signal-none"],
    WifiWeak => ["network-wireless-signal-weak"],
    WifiOk => ["network-wireless-signal-ok"],
    WifiGood => ["network-wireless-signal-good"],
    WifiExcellent => ["network-wireless-signal-excellent", "network-wireless"],
    WifiOff => ["network-wireless-offline"],
    Wired => ["network-wireless-connected", "network-wired"],
    Lock => ["system-lock-screen", "network-wireless-encrypted", "changes-prevent"],
    Key => ["dialog-password"],
    // Notifications and status.
    Bell => ["preferences-system-notifications", "notifications"],
    BellOff => ["notifications-disabled"],
    Moon => ["weather-clear-night"],
    Sun => ["weather-clear"],
    Cloud => ["weather-few-clouds"],
    Warning => ["dialog-warning"],
    Error => ["dialog-error"],
    Info => ["dialog-information", "info-outline", "help-about"],
    Question => ["dialog-question"],
    // Power.
    Power => ["system-shutdown"],
    LogOut => ["system-log-out", "application-exit"],
    Reboot => ["system-reboot"],
    Update => ["software-update-available"],
    Gauge => ["power-profile-performance"],
    Sync => ["emblem-synchronizing", "view-refresh"],
    Link => ["insert-link"],
    // Window verbs.
    Minimize => ["window-minimize"],
    Restore => ["window-restore"],
    Close => ["window-close", "dialog-cancel"],
    NewWindow => ["window-new", "tab-new"],
    Pin => ["view-pin"],
    Remove => ["list-remove", "value-decrease"],
    AppGrid => ["view-app-grid", "view-grid"],
    // Desktop menu verbs.
    Open => ["document-open", "folder-open"],
    Edit => ["document-edit"],
    Copy => ["edit-copy"],
    Trash => ["user-trash", "edit-delete", "user-trash-full"],
    Check => ["emblem-ok", "object-select", "dialog-ok"],
    FolderNew => ["folder-new"],
    DocumentNew => ["document-new"],
    Terminal => ["utilities-terminal"],
    Gear => ["preferences-system", "emblem-system", "system-run", "applications-system"],
    Sort => ["view-sort-ascending"],
    // File types, as the desktop draws its entries.
    Folder => [
        "folder",
        "inode-directory",
        "folder-documents",
        "folder-download",
        "folder-music",
        "folder-pictures",
        "folder-videos",
        "folder-remote",
        "folder-projects",
        "user-desktop"
    ],
    File => ["application-x-generic"],
    FileText => ["text-x-generic"],
    FileImage => ["image-x-generic", "image-missing", "image-loading"],
    FileAudio => ["audio-x-generic"],
    FileVideo => ["video-x-generic"],
    FileArchive => ["package-x-generic"],
    Executable => ["application-x-executable"],
    FileCode => ["text-x-script"],
    FileSpreadsheet => ["x-office-spreadsheet"],
    FilePresentation => ["x-office-presentation"],
    // Toolkit controls: the names GTK and its apps ask an icon theme for.
    PanUp => ["pan-up"],
    PanDown => ["pan-down"],
    PanStart => ["pan-start"],
    PanEnd => ["pan-end"],
    GoPrevious => ["go-previous"],
    GoNext => ["go-next"],
    GoUp => ["go-up"],
    GoDown => ["go-down"],
    UserHome => ["user-home", "go-home"],
    OpenMenu => ["open-menu"],
    ViewMore => ["view-more", "view-more-horizontal"],
    ListAdd => ["list-add", "value-increase"],
    EditFind => ["edit-find", "system-search", "find"],
    ZoomIn => ["zoom-in"],
    ZoomOut => ["zoom-out"],
    EditClear => ["edit-clear", "edit-clear-all"],
    EditCut => ["edit-cut"],
    EditPaste => ["edit-paste"],
    EditUndo => ["edit-undo"],
    EditRedo => ["edit-redo"],
    ProcessStop => ["process-stop", "media-playback-stop"],
    MediaPlay => ["media-playback-start"],
    MediaPause => ["media-playback-pause"],
    WindowMaximize => ["window-maximize"],
    DocumentSave => ["document-save", "document-save-as"],
    ViewList => ["view-list"],
    SortDesc => ["view-sort-descending"],
    Starred => ["starred", "emblem-favorite"],
    NonStarred => ["non-starred"],
    ViewReveal => ["view-reveal"],
    ViewConceal => ["view-conceal"],
    Recent => ["document-open-recent", "emoji-recent"],
    DriveHarddisk => ["drive-harddisk"],
    Fullscreen => ["view-fullscreen"],
    Bookmark => ["bookmark-new", "user-bookmarks"],
    CapsLock => ["caps-lock"],
    Unlock => ["changes-allow"],
    SelectAll => ["edit-select-all"],
    Eject => ["media-eject"],
    PlaylistRepeat => ["media-playlist-repeat"],
    Server => ["network-server"],
    FindLocation => ["find-location"],
    SwitchOff => ["switch-off"],
    SwitchOn => ["switch-on"],
    ExternalLink => ["adw-external-link"],
    MailSend => ["adw-mail-send"],
    AvatarDefault => ["adw-avatar-default"],
    TabOverflow => ["adw-tab-overflow"],
    TabCounter => ["adw-tab-counter"],
    TabMissing => ["adw-tab-icon-missing"],
    AdaptivePreview => ["adw-adaptive-preview"],
    FaceSmile => ["face-smile", "emoji-people"],
    EmojiBody => ["emoji-body"],
    EmojiNature => ["emoji-nature"],
    EmojiFood => ["emoji-food"],
    EmojiTravel => ["emoji-travel"],
    EmojiActivities => ["emoji-activities"],
    EmojiObjects => ["emoji-objects"],
    EmojiSymbols => ["emoji-symbols"],
    EmojiFlags => ["emoji-flags"],
    GesturePinch => ["gesture-pinch"],
    GestureStretch => ["gesture-stretch"],
    GestureRotateCw => ["gesture-rotate-clockwise"],
    GestureRotateAcw => ["gesture-rotate-anticlockwise"],
    GestureSwipeLeft => ["gesture-swipe-left"],
    GestureSwipeRight => ["gesture-swipe-right"],
    GestureTwoLeft => ["gesture-two-finger-swipe-left"],
    GestureTwoRight => ["gesture-two-finger-swipe-right"],
}

impl Icon {
    /// The icon a freedesktop name stands for, with or without the
    /// `-symbolic` suffix. `None` for a name that is not ours to draw (an
    /// application's own icon): the caller falls through to the theme lookup
    /// it already had for those.
    pub fn from_name(name: &str) -> Option<Icon> {
        let name = name.strip_suffix("-symbolic").unwrap_or(name);
        Icon::ALL.iter().copied().find(|i| i.names().contains(&name))
    }

    /// The icon for a display by its connector name: a laptop's own panel
    /// (`eDP-1`, `LVDS-1`, `DSI-1`) is [`Icon::Laptop`], anything else
    /// (HDMI, DP, DVI, VGA, USB-C) is [`Icon::Display`].
    pub fn for_output(connector: &str) -> Icon {
        let c = connector.to_ascii_uppercase();
        if ["EDP", "LVDS", "DSI"].iter().any(|p| c.starts_with(p)) {
            Icon::Laptop
        } else {
            Icon::Display
        }
    }

    /// The canonical freedesktop name.
    pub fn name(self) -> &'static str {
        self.names()[0]
    }
}

/// Draw `icon` into the square `side` px at the frame's origin, in `ink`.
pub fn paint(frame: &mut Frame, side: f32, icon: Icon, ink: Color) {
    paint::paint(frame, side, icon, ink);
}

struct Face {
    icon: Icon,
    ink: Color,
}

impl<Message> canvas::Program<Message> for Face {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        if side >= 1.0 {
            paint(&mut frame, side, self.icon, self.ink);
        }
        vec![frame.into_geometry()]
    }
}

/// `icon` as a `side` px square widget, drawn in `ink`.
///
/// Not a [`crate::widget::mark`] yet: that one takes a theme file and falls
/// back to a placeholder square; this one cannot miss.
pub fn icon<'a, Message: 'a>(icon: Icon, side: f32, ink: Color) -> Element<'a, Message, Theme> {
    Canvas::new(Face { icon, ink })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_resolves_to_its_own_icon_once() {
        let mut seen = std::collections::HashSet::new();
        for i in Icon::ALL {
            for n in i.names() {
                assert!(seen.insert(*n), "{n} names two icons");
                assert_eq!(Icon::from_name(n), Some(*i));
                assert_eq!(Icon::from_name(&format!("{n}-symbolic")), Some(*i));
            }
        }
    }

    #[test]
    fn a_built_in_panel_is_a_laptop_and_an_external_monitor_is_not() {
        for c in ["eDP-1", "LVDS-1", "DSI-2", "eDP"] {
            assert_eq!(Icon::for_output(c), Icon::Laptop, "{c}");
        }
        for c in ["HDMI-A-1", "DP-3", "DVI-D-1", "VGA-1", "Virtual-1", "WL-1", ""] {
            assert_eq!(Icon::for_output(c), Icon::Display, "{c}");
        }
    }

    #[test]
    fn an_app_icon_is_not_ours() {
        assert_eq!(Icon::from_name("firefox"), None);
    }
}
