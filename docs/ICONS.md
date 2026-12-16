<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# Drawn icons: inventory, theme export and status

Every system icon the Eclipse DE shell panes ask the freedesktop theme for,
what sizes they are drawn at, and the drawn replacement
(`shell/crates/ec-ui/src/icons/`, enum `Icon`).

**Status: phase 2 done (wired).** Every row below now draws `ec_ui::icons`; no pane
names the Adwaita theme and no theme lookup runs for a system glyph. Left on
hicolor (application icons only): window chips and pinned apps, tray items, a
launcher's own `Icon=` on the desktop, notification pictures, and user-configured
custom-widget / quick-action names that are not ours (`Icon::from_name` first).
The only `adwaita` strings left in `shell/` are `sctk-adwaita` in the lockfiles
(winit's client-side window decorations, unrelated to icons).
`packaging/greetd/regreet.toml`'s cursor theme is untouched.

## Where "Adwaita" is named

| File | Const | Use |
|---|---|---|
| `ec-hyperion-bar/src/icons.rs:59` | `SYMBOLIC_THEME` | `symbolic()`: every bar/menu/drawer mark |
| `ec-settings/src/icons.rs:19` | `SYMBOLIC_THEME` | `symbolic()` + `Glyphs` (taskbar page preview of the bar) |
| `ec-desktop/src/icons.rs:18` | `FALLBACK_THEME` | `resolve()`: file/folder icons (64 px lookup) and menu marks (16 px lookup) |
| `ec-toasts/src/art.rs:16` | `FALLBACK_THEME` | notification `icon` name lookup (app-supplied names) |
| `ec-secret-prompt/src/app.rs:152` | `ICON_THEME` | `symbolic()` for the sheet's head glyph |

No other pane (launcher, lock, greeter, greeter-ui, glance, policy-viewer,
wallpaper, console) or `ec-services` looks anything up in a theme. There is no
`ec-center` crate in the tree. `ec-greeter-ui/src/looks.rs` already draws its
own glyphs (power, restart, sleep, arrow, chevrons) and is not affected.

## Icons that are ours to draw

Draw size: bar `bar::MARK` 14, menu/drawer `MARK` 13, secret-prompt disc glyph
24, desktop entry `desktop::ICON` 48 (looked up at 64), desktop menu mark 13.
Settings' taskbar preview draws the bar's marks at the bar's size.

| Name(s) | Variants / states | Pane / file | Drawn at |
|---|---|---|---|
| audio-volume-muted / -low / -medium / -high | 4 levels (muted if muted or 0; <.34 low; <.67 medium) | bar `widgets/volume.rs` (`glyph`, drawer lead row), menu `view.rs` (Mute = muted, Unmute = high) | 14 bar, 13 drawer/menu |
| microphone-sensitivity-high / -muted | mic drawer lead | bar `widgets/volume.rs:200` | 13 |
| audio-speakers, audio-headphones, audio-headset, video-display, bluetooth, audio-input-microphone, audio-card | output device kinds (Hdmi = display, Usb/Other = card, Mic) | bar `widgets/volume.rs` `kind_glyph` | 13 |
| computer-laptop (**new**, `Icon::Laptop`) | built-in panel display, vs `Display` (video-display) for an external monitor | no code today: neither the bar nor settings classifies outputs (only audio `DeviceKind`, which has no internal-panel kind). Proposed rule for phase 2: a compositor output whose connector name starts with `eDP`, `LVDS` or `DSI` is built-in (Laptop), anything else (HDMI, DP, DVI, VGA, USB-C) is Display | 13-24 |
| bluetooth-active / -disconnected / -disabled | mood: Starting/Idle disconnected, Absent/Off disabled, Working/Connected/NeedsYou active (tint = danger) | bar `widgets/bluetooth.rs` `glyph_and_tint` | 14 |
| input-gaming, input-keyboard, input-mouse, phone, audio-headphones, bluetooth-active | bluetooth device rows (`DeviceIcon`) | bar `widgets/bluetooth.rs` `device_mark` | 13 |
| network-wireless-signal-none / -weak / -ok / -good / -excellent | strength 0..10 / ..35 / ..60 / ..80 / above. Drawn as dot + 2 arcs: none = all ghosted, weak = dot, ok = dot + inner arc, good and excellent = dot + both arcs (same picture) | bar `widgets/network.rs` `signal_glyph`; drawer rows | 14 bar, 13 drawer |
| network-wireless-offline | Offline | `widgets/network.rs` `glyph` | 14 |
| network-wireless-connected | Wired / Other link | `widgets/network.rs` `glyph` | 14 |
| network-wireless-encrypted | secured Wi-Fi row | `widgets/network.rs:144` | 13 |
| network-wireless | Wi-Fi password sheet head | secret-prompt `Target::glyph` | 24 |
| bluetooth-active | Bluetooth pairing sheet head | secret-prompt | 24 |
| dialog-password | ApiKey, non-elevated terminal sheet head; tray fixture | secret-prompt; bar `radio.rs:288` (debug preview fixture) | 24 |
| system-lock-screen | elevated terminal sheet head; power menu Lock | secret-prompt; bar `widgets/power.rs` `icon` | 24, 13 |
| preferences-system-notifications | history bell Normal; empty-history bell; settings preview bell | bar `widgets/history.rs`; settings `icons.rs` `Glyphs.bell` | 14 |
| weather-clear-night | history Quiet; power Suspend/Hibernate | bar `widgets/history.rs`, `widgets/power.rs` | 14, 13 |
| notifications-disabled | history Dnd | bar `widgets/history.rs` | 14 |
| dialog-warning | history error; desktop broken symlink; (toast names) | bar `widgets/history.rs:321`; desktop `icons.rs` `names_for` | 14, 48 |
| system-shutdown | power cell + PowerOff row | bar `widgets/power.rs` (`CELL_ICON`, `icon`) | 14, 13 |
| system-log-out, system-reboot | power rows | bar `widgets/power.rs` | 13 |
| software-update-available | update rows (idle; spinner while running) | bar `widgets/power.rs:356` | 13 |
| power-profile-performance | "Smart power management" row | bar `widgets/battery.rs:288` | 13 |
| view-app-grid | quick-actions cell | bar `widgets/quick_actions.rs` `CELL_ICON` | 14 |
| window-minimize, window-restore, window-new, view-pin, list-remove (Unpin), window-close (danger tint) | chip context menu verbs | bar `view.rs` `menu_mark` | 13 |
| document-open, document-edit, edit-copy, user-trash (danger), emblem-ok, folder-new, document-new, utilities-terminal, preferences-system, view-sort-ascending | desktop context menu verbs | desktop `view.rs` `verb_mark` | 13 |
| folder | directory; symlink to a directory | desktop `icons.rs` `names_for` | 48 |
| application-x-executable | `.desktop` launcher without an icon of its own | desktop `icons.rs` | 48 |
| text-x-generic | text/*, and the final fallback | desktop `mime::icon_names` | 48 |
| image-x-generic, audio-x-generic, video-x-generic | family fallback of image/*, audio/*, video/* | desktop `mime::icon_names` | 48 |
| application-x-generic | every other application/* type | desktop `mime::icon_names` | 48 |
| package-x-generic | archives (zip, gz, xz, zst, tar, 7z, iso): **not in the current fallback chain**, see below | desktop (new mapping) | 48 |
| audio-volume-high, network-wireless-signal-excellent, bluetooth-active, preferences-system-notifications | the bar's four resting marks, resolved once | settings `icons.rs` `Glyphs` (taskbar page preview) | bar size |
| emblem-synchronizing, weather-few-clouds, weather-clear | preview fixtures (tray / quick-action examples), debug builds only | bar `radio.rs:281`, `preview.rs:324`; settings `editor.rs:489` | 13/14 |
| dialog-information, dialog-error, dialog-question | **new**: standard names apps send in notifications | toasts `art.rs` (see below) | 32 avatar |

Unique names counted: 68 icon variants drawn (see `Icon::ALL`); 78 freedesktop
names map onto them (some names share a picture).

### Notes on the table

- Names built dynamically: volume level (4), Wi-Fi rung (5 + offline + wired),
  bluetooth mood (3) and device kind (6), history mode (3), power action (5),
  menu verb (8), desktop verb (10), output-device kind (7), mime family chain.
  `crate::icons::symbolic(name)` is always `<name>-symbolic` first, then the
  plain name in Adwaita, then hicolor.
- `bluetooth-active` is used for two different pictures: the connected state
  (bar) and the generic Bluetooth mark (device "other", pairing sheet). Drawn
  as `BluetoothConnected` (rune + link dots) and `Bluetooth` (plain rune); the
  call site picks, `Icon::from_name("bluetooth-active")` gives Connected.
- The mime table in `ec-desktop/src/mime.rs` produces names like
  `application-vnd-oasis-...` that Adwaita mostly lacks, so those already fall
  through to `application-x-generic`. Archives currently also land there; the
  drawn set adds `FileArchive` (an opt-in mapping, owner call).
- Desktop entry icons are the only full-colour Adwaita icons in use (folder,
  file types at 48). The drawn replacements are single-tint line art, a visible
  style change on the desktop (see the contact sheet).

## NOT ours to draw (stays as is)

These come from the application or user and are looked up in hicolor (and
inherited themes), never drawn by us:

| What | Where | Handling |
|---|---|---|
| Window chip / pinned app icon (`app_id`, `.desktop` `Icon=`) | bar `icons.rs` `resolve` / `lookup_app` | unchanged; theme `hicolor`, SVG or CPU-resampled raster, cached per `app_id`. Missing = the token placeholder |
| System tray items (`IconName`, `IconThemePath`, pixmap) | bar `icons.rs` `tray`, `radio.rs` `TrayIcon`; settings `icons.rs` `tray` | unchanged; app theme path, then hicolor, then the item's pixmap silhouetted |
| Launcher entries | desktop launcher `Icon=` key | unchanged (`names_for` puts it first) |
| Notification pictures (`image-data`, `icon` path / name, `desktop-entry`) | toasts `art.rs` | unchanged except that the fallback theme `Adwaita` goes: a named standard icon (`dialog-information`, `dialog-warning`, `dialog-error`, `dialog-question`) is answered from the drawn set via `Icon::from_name`, any other name by hicolor only, else the app's initial |
| Custom taskbar widget `icon "<name or path>"`, quick-action `icon "<name>"` (user config) | bar `widgets/custom.rs` `icon`, `widgets/quick_actions.rs` | the name is the user's. Proposed: `Icon::from_name` first (so `weather-clear`, `audio-volume-muted` from the docs keep working), a path as today, any other name by hicolor, else the placeholder |
| dbusmenu entry icons | not rendered today | n/a |

## Open questions for the owner

1. Style: drawn set is line art (1.5/24 stroke, round caps); Adwaita symbolic
   is solid. The contact sheet shows both side by side.
2. Desktop file icons: single-tint line art replaces Adwaita's full-colour
   48 px icons.
3. Wi-Fi slash / bell-off / mic-muted slash have no knock-out (single colour,
   no blend), unlike Adwaita.

## Built-in display rule: wired

`Icon::for_output(connector)` (eDP/LVDS/DSI -> Laptop, else Display) now draws in
every place a shell pane shows an output: the arrangement tile
(`ec_ui::widget::arrangement_tile`, 16 px, text_secondary / text_tertiary when off),
which serves both Settings > Display and Settings > Desktop > Wallpaper, and the
selected output's card on the Display page (20 px, text_secondary). No new accent;
the selected tile keeps its existing highlight tokens. Sizes are tokens
`icon::OUTPUT_TILE` / `OUTPUT_CARD`. The bar, launcher and ec-ctl show no per-output
icon. Debug fixture: `SETTINGS_PREVIEW_OUTPUTS=1` (eDP-1 + HDMI-A-1).

## Theme export (stub package `eclipseos-icon-theme`)

Exporter: `cargo run -p ec-ui --example icon_theme -- <out-dir>` (from `shell/`).
It writes an icon theme "Eclipse" (`Inherits=hicolor`): `index.theme`,
`scalable/<context>/<name>.svg` (fixed ink = palette text colour, stroked) and
`symbolic/<context>/<name>-symbolic.svg` for every name in `Icon::names()`
(103 drawn icons, 147 names, 294 SVGs, about 1.7 MB; contexts actions,
categories, devices, emblems, mimetypes, places, status).

Single source: `icons/paint.rs` now describes each icon as ops (path, rect,
circle, arc, stroke or fill, ghost flag) in grid units; the canvas painter and
`icons/svg.rs` both consume that list. The in-pane output is pixel-identical to
before (contact sheet before/after: 0 differing pixels over the 66 old icons
compared).

GTK finding (verified with GTK3 `load_symbolic`): GTK recolours a symbolic icon
by forcing `fill` on `path`/`circle`/`rect`, and cannot recolour a stroke on
them. A `currentColor` stroke renders black, and a stroked open path comes out
as a filled wedge. So the symbolic files are filled outlines (every stroke is a
union of round-capped capsules, ghost parts as `fill-opacity`), and only the
fixed-ink `scalable/` files keep real strokes. Both come from the same ops.

Validation done: `gtk-update-icon-cache` builds a cache; GTK3 `IconTheme` finds
12 sampled names and recolours (red gives 100% red pixels); GTK4 `has_icon` is
true for 5 sampled names; `rsvg-convert` renders the stroked SVGs; a GTK3 sheet
of every symbolic name, recoloured, looks correct. Not verified: GTK4 symbolic
recolouring (no snapshot harness here), and Firefox/Thunar/zenity themselves.

Added for GTK (not wired into any pane): pan-up/down/start/end, go-previous/
next/up/down, user-home, open-menu, view-more, list-add, edit-find, zoom-in/out,
edit-clear/cut/paste/undo/redo, process-stop, media-playback-start/pause,
window-maximize, document-save, view-list, view-sort-descending, starred,
non-starred, view-reveal/conceal, document-open-recent, drive-harddisk,
view-fullscreen, bookmark-new. New aliases of existing icons: object-select,
dialog-ok, dialog-cancel, folder-open, edit-delete, user-trash(-full),
view-refresh, view-grid, value-increase/decrease, application-exit,
changes-prevent, emblem-system, system-run, applications-system, help-about,
info-outline, tab-new, user-bookmarks, emblem-favorite, edit-clear-all,
image-missing, image-loading, inode-directory and the folder-* places (all the
one folder drawing).

Still missing (GTK3/4/libadwaita core strings, roughly by visibility in
Firefox/Thunar/zenity): edit-select-all, media-eject, network-server,
face-smile and emoji-* (emoji chooser), caps-lock, changes-allow (unlock),
find-location, media-playlist-repeat, gesture-* and adw-* (libadwaita apps
only), switch-on/off. App extras: battery-* (we draw none), go-top/bottom/
first/last, document-print/properties, media-record/seek/skip,
zoom-fit/original, help-browser, drive-removable-media. GTK draws check, radio
and switch marks itself (CSS), not as icons. The non-symbolic `scalable/` icons
use a light ink, so on a light GTK theme the symbolic names are the usable ones.

### Update: all GTK/libadwaita core names covered

Re-extracted the `-symbolic` strings of libgtk-3, libgtk-4 and libadwaita: 99
strings, of which 5 are not icon names (`force`, `use`, `is`, `traditional`,
`icon-redraw`: enum and property nicks, CSS property name). All 94 real names now
resolve. Totals: 136 drawn icons, 364 SVG files. Drawn this round (33, same
grid, stroke and ghost rules): caps-lock, changes-allow, edit-select-all,
media-eject, media-playlist-repeat, network-server, find-location, switch-on,
switch-off, adw-external-link, adw-mail-send, adw-avatar-default,
adw-tab-overflow, adw-tab-counter, adw-tab-icon-missing, adw-adaptive-preview,
face-smile (also emoji-people), emoji-body/nature/food/travel/activities/
objects/symbols/flags, gesture-pinch/stretch/rotate-clockwise/
rotate-anticlockwise/swipe-left/swipe-right/two-finger-swipe-left/-right.
Aliased: emoji-people -> face-smile, emoji-recent -> document-open-recent.
GTK3 `lookup_icon` + `load_symbolic` over all 94: found and fully recoloured;
GTK4 `has_icon`: true for all 94 (false only for the 5 non-icon strings).
