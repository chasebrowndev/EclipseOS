# Changelog

Every release has a name and a full set of patch notes, written like a game
update: what's new, what changed, what was fixed, and what to know before you
update. The newest release is at the top. Older releases stay below it.

**How an entry is written**

- A codename and a date. The version number is set when the release is tagged.
- *Headline* says what the release is about, in a few lines.
- *New*, *Changed* and *Fixed* describe what you will notice, not the commit log.
- *Upgrade notes* lists anything that moves under you: defaults, config,
  files you may need to re-sign or re-install.
- *Known issues* is honest. If it is not verified, it says so.
- Spec and ADR numbers are cited where they exist.

---

## Xanthic v0.5.1

**Status:** to be released as v0.5.1. Date: 2027-01-01.

### Headline

Apotheosis is now the default terminal, Fog grows into a usable file manager,
and most of the desktop can be driven from `ec-ctl`. Secure Boot support is in the
tree and arrives with the next ISO.

### New

- **Apotheosis is the default terminal.** Super+Q and Super+Return open it. `foot`
  leaves the base set and is optional. On first run it offers once to import your
  `foot.ini`. It gains `--hold`, `--layout`, notifications, Compose keys, more
  actions and reflow of wrapped lines on resize. (ADR 0143, T-24 §5)
- **Fog.** Search, a sidebar with removable drives, list and grid views with
  thumbnails, quick preview on Space, right-click menus and Open with, mouse box
  selection, visible Undo, and the shared icon set on the compositor's glass.
  Mounting and ejecting are jobs, so an eject waits for copies to that drive.
- **Fog shortcuts live in `abyss.kdl`** (`fog.bind.<action>`), with a Fog page in
  Settings.
- **Secure Boot (next ISO).** An ISO built from this release, and the system it
  installs, boot with Secure Boot on, with one MokManager screen on first start.
  (ADR 0144)
- **Update reminders** for releases, security fixes and pending updates, set under
  System > General.
- **Night light** with warm and dim controls.
- **`ec-ctl` and `ec-settingsctl`** cover the Settings app's settings and actions.
- **Animations.** `rise`, `drop`, `swipe-down` and `swipe-up`, with their own
  events for prompts.

### Changed

- A folded taskbar slides fully off screen and gives its space to windows
  (`bar.fold-style strip` brings back the line).
- Prompts and portal dialogs are shorter and glassier. Sudo prompt facts are
  behind "Details". Sharing a lone screen skips the chooser.
- One Wallpaper page covers desktop, lock and login pictures.
- The installer carries the live session's accent to the desktop and boot menu,
  and surfaces outside `ec-ui` follow your accent.

### Fixed

- The pointer animates, and is no longer scaled twice on a scaled display.
- Prompts no longer tile for a moment when they open, or render squashed.
- A failed terminal drawing surface recovers instead of taking every tab down.
- A large set of Apotheosis parity, security and input defects.
- **Updating a machine that has Adwaita installed.** 0.5.0 stopped with "unresolvable
  package conflicts", and the Update button could not get past it.
  `eclipseos-icon-theme` no longer conflicts with the Adwaita packages. (ADR 0141)
- **The pointer in apps opened from the bar or launcher.** They now get the session's
  pointer theme and size, as apps started by the compositor already did.
- No text-login fallback while the machine is shutting down.
- Updated `zbus` and `zvariant` for RUSTSEC-2026-0740, 0741 and 0752.

### Upgrade notes

- **From 0.5.0, run `sudo pacman -Syu` by hand once.** The 0.5.0 update check
  needed `pacman-contrib`; this release replaces it.
- **Adwaita stays if you had it.** Nothing needs it any more. To remove it:
  `sudo pacman -R adwaita-icon-theme adwaita-icon-theme-legacy adwaita-fonts adwaita-cursors default-cursors`.
- **Next login.** The compositor changes, the new `fog` config node and the glass
  prompts apply at your next login. `ec-update` does not restart `ec-abyss`.
- **Fog keys.** A `keys` block in `fog.kdl` is ignored. Ctrl+1 is list and Ctrl+2
  is grid; Ctrl+G is gone.
- **Existing installs are not set up for Secure Boot.** There is no setup tool for
  them yet.
- A config of yours that names `foot` keeps using it.

### Known issues

- **Apotheosis parity is not finished.** Rows remain open
  (`docs/internal/apotheosis/PARITY-NOTES.md`), and the screen-reader checklist
  has not been run. The default switch waived these. (ADR 0143)
- **Secure Boot is untested on real firmware**, as are a real key enrollment and
  an NVIDIA module build under it. (ADR 0144)
- **Removable drives in Fog** have not been tried on a real device.
- **No ISO was built for this release.** The 0.5.0 ISO installs 0.5.0, then
  updates to this.

---

## Xanthic v0.5.0

<p align="center"><img src="docs/screenshots/xanthic.png" alt="The Xanthic desktop: a black and gold eclipse wallpaper, the bar and a floating terminal" width="90%"></p>

**Status:** to be released as v0.5.0. Date: 2026-12-24.

Xanthic covers everything merged since v0.4.2. A v0.4.3 tag exists in the
repository but was never published, so what it would have held is here.

### Headline

Xanthic means yellowish, and this release leans into it: the new default wallpapers
are a black and gold solar eclipse, the old rainbow is gone, and the gold accent now
sits on a picture that matches it. Around that, EclipseOS stops borrowing from
GNOME. It has its own icon theme and its own pointer, the Adwaita packages and the
GTK login screen are gone, and a login that cannot start the graphical screen falls
back to a text one. The installer can encrypt the disk. The taskbar was rebuilt in
liquid glass with joined drawers and live window thumbnails, and Bluetooth, power
profiles, progress estimates and session restore work without being asked.

### New

**Look and feel**

- **New default wallpapers.** A black and gold solar eclipse, dark and light, in place
  of the old rainbow. (STYLE.md "Wallpaper")
- **Eclipse's own icon theme.** The bar, Settings, desktop, toasts and secret prompt
  draw 136 vector icons from one geometry in `ec-ui`, tinted from theme tokens, with
  no theme lookup. The same icons are exported as a freedesktop theme named
  `Eclipse`, so GTK programs such as Firefox, Thunar and zenity show them too. It
  covers 94 of 94 symbolic names that GTK3, GTK4 and libadwaita ask for. Application
  icons stay on hicolor. Desktop file icons are now single-colour line art. (ADR 0141,
  `docs/ICONS.md`)
- **The Nib pointer.** The built-in cursor is a new set drawn as sharp, pixel-snapped
  polygons with a one-pixel rim: arrow, clickable, text beam, grab, grabbing, resize,
  move, crosshair, busy and not-allowed. It follows your accent. The same shapes are
  written out as an `Eclipse` Xcursor theme, regenerated when the accent changes, and
  `abyss-session` points `XCURSOR_THEME` at it, so X11 and GTK apps match. The
  compositor's pointer and the generated theme use the same size, and Xwayland's
  tiny built-in arrow is drawn at full size on a scaled display. (COMP-02 §2, ADR 0141)
- **Bigger icons.** Icons across the bar, menus, drawers and Settings are about 2 px
  larger. Hit targets did not change.
- **Settings is a lens sheet.** The Settings window's edge now bends the wallpaper
  behind it instead of reading as a flat tint.
- **Lens rim keeps the backdrop's colour.** Rims on bar cells and panes carry the
  hue of what is behind them again, as a crisp band and never a glow.

**Taskbar and launcher**

- **Liquid glass bar.** The pill, its drawers and the today cell are one glass
  material, closed, opening or open. A drawer is joined to the bar as a single
  shape with a smooth concave round where they meet, using `eclipse_glass_v1`
  version 3 (`set_joins`) and version 4 (`set_bevel_scale`). The launcher joins the
  bar the same way and keeps the bar's round end. (COMP-02 §9, ADR 0130, ADR 0141)
- **Drawers and the start menu move smoother.** They open in about 180 ms and close in
  about 220 ms without overshoot. The start menu and a drawer now switch in one
  press instead of two.
- **Window groups show live thumbnails.** The popup for a grouped taskbar chip is a
  glass drawer with a live thumbnail per window. Hover shows a close mark, arrows,
  Enter and Delete work, and a minimised window shows a dimmed ghost. Protected
  windows are never drawn, and redacted ones show a padlock card. (COMP-05 §7.1)
- **"Starting <app>…".** Launching an app folds the launcher or start menu into a
  one-row strip, or expands the pinned chip, until the window appears. Escape closes
  it, and it gives up after 10 seconds.
- **The launcher opens instantly.** A hidden copy is started in the background, so
  the first open after login takes a few milliseconds instead of a cold start.
  Long app names wrap onto a second line instead of ending in an ellipsis.
- **Smart power management.** `power.smart` is on by default. The bar switches to
  Performance while a Steam or gamescope window is open, to Power saver at or below
  `power.low-battery-percent` when unplugged, and to Balanced otherwise. A manual
  choice stands until the next change. The battery drawer's hero is slimmer.
- **Progress with an ETA.** Jobs the bar watches (pacman, cargo, curl, copies) show
  an estimated time left, from what the tool reported, the observed rate, or earlier
  runs of the same command, in a squircle gauge and a job-row drawer. An estimate is
  always shown as `~40%`, never as exact. `ec-ctl progress --eta` feeds it.
  (ADR 0065)
- **Hover on widgets.** Clickable bar widgets brighten their text under the pointer.
- **Long network and device names wrap** in the Wi-Fi, Bluetooth and tray drawers.

**Bluetooth, sessions and system**

- **Bluetooth that just works.** `ec-bluetoothd` keeps trusted devices connected and
  heals failures with a fixed ladder (retry, re-assert trust, audio-profile bounce,
  rfkill unblock, service restart, re-power) with a circuit breaker. A stale bond is
  reported, never silently deleted. Bluetooth has its own page under Devices in
  Settings, and the bar widget lists connected devices first, with battery and
  Disconnect. (ADR 0136)
- **Reopen your apps after a crash.** After an unclean session end the shell offers
  "Reopen N apps?" and relaunches them through the normal launcher and policy path.
  Two unclean ends in a row make no offer. System toasts can ask a yes/no question
  that apps cannot forge, and a bell on a toast silences its app for 1 hour, 24
  hours or forever. (ADR 0131)
- **Settings Overview is "About this device".** It shows an update card (new release
  number, Update & reboot behind a confirmation, Changelog, a progress bar and
  Cancel while downloading) with the device facts beneath. Cancel stops the
  download phase only; the install phase is never interrupted. (COMP-17 §3,
  ADR 0140)
- **Quiet startup.** New installs go straight to the login screen with no boot menu
  and no kernel text. Any key in the first second brings the menu back. Settings >
  System > Startup turns the menu and messages back on, behind a polkit prompt. A
  failed boot still shows its error. (D-01 §2)
- **Games use the discrete GPU on hybrid laptops.** Steam, Lutris, Heroic, Bottles
  and Prism Launcher offload to the dGPU in `hybrid` and `dedicated` modes. (ADR 0084,
  ADR 0135)
- **The lid waits longer.** With the lid closed, losing the last external display now
  waits 15 s, not 3 s, before suspending, so reseating a dock cable no longer puts
  the laptop to sleep. (COMP-01 §4.1, ADR 0108)
- **paru ships in the box.** `eclipseos-meta` depends on paru as the AUR helper.
  (ADR 0138)

**Login and lock**

- **Tile looks in the login and lock builders.** Tiles can take other looks (users as
  a list, dropdown or avatars; password as a field or bar; power as pills, icons or a
  menu; a clock as numeral, line or time only), plus Session and Account tiles. The
  account picker can be dropped when the machine has exactly one account. The
  builders in Settings draw exactly what the screens draw, and the lock has its own
  Settings page. (ADR 0126)
- **A session picker at login.** It lists the sessions installed in
  `/usr/share/wayland-sessions`, with a recovery entry for the previous Abyss build.
- **A lock-screen wallpaper.** Set `wallpaper.lock-path`, or pick one in Settings on
  the Lock screen and Wallpaper pages. The desktop picture returns on unlock. A
  missing or bad file falls back to the desktop picture. (ADR 0104, ADR 0129)
- **Volume and brightness keys work on the lock and login screens** (F1 mute,
  F2 and F3 volume, F7 and F8 brightness, with no modifier). (COMP-04 §5)

**Installer**

- **Full-disk encryption (optional).** One tick under More options, off by default,
  adds a passphrase step and a generated recovery key you must confirm on Review. The
  root partition becomes LUKS2 (argon2id) and you type the passphrase at boot. It was
  tested end to end in a VM: the wizard with encryption, two keyslots on the root
  partition, the unlock prompt at boot, a wrong passphrase refused and the right one
  reaching the session. (D-07 §4.2, ADR 0141 installer encryption)
- **A Gaming tick on the Apps step.** Off on every profile. It installs Steam,
  gamescope, gamemode, mangohud and the 32-bit Vulkan driver for your GPU, and
  enables `[multilib]`. It has not been run in a real install (see Known issues).
  (D-07 §4.4, ADR 0060)

**Add-ons and tools**

- **Remote shell add-on.** A phone terminal in the browser over Tailscale, attached
  to persistent Apotheosis sessions. It is off until you set it up and unlock it,
  leases last up to an hour, and the compositor lights the eclipse eye while a
  remote session is live. The session starts at login and your share survives a
  reboot. (ADR 0133, ADR 0134, COMP-10 §3.6)
- **Firefox glass lens.** Keyed glass can draw a key as a lens with a bevel and rim.
  The Firefox add-on (signed 0.3.1) has a Lens switch, on by default. (COMP-02 §9,
  ADR 0132)
- **Scripting.** `ec-ctl screenshot`, `ec-ctl wait`, held keys, physical-pixel
  coordinates, and click and key results that say what they hit, for scripted UI
  testing. Scripted input stays off unless `misc { scripted-input }` is on.
  (COMP-13 §2, ADR 0093)
- **Settings.** The Animations page has a glass style picker with readable names.

**Security**

- **Policy gaps closed.** A capability line's quota is counted and answered with
  `quota_exceeded`, and installs that read private content and egress outside a
  trusted endpoint are refused. (ADR 0137)
- **Password fields skip the input method.** Password and PIN text inputs never
  reach the IME. (ADR 0139)

### Changed

- **Adwaita is gone.** EclipseOS no longer ships the Adwaita icon theme, fonts or
  cursors. `eclipseos-icon-theme` stands in for them (see Upgrade notes).
- **The login screen is the Abyss kiosk only, and regreet is removed.** The graphical
  login already ran inside Abyss. Now, if it or the kiosk compositor fails to start,
  a gold text login runs on the VT: an apology, then your user, password (not echoed)
  and session. Nothing typed is logged. greetd runs `ec-greeter-session` instead of
  the inline launch line. (ADR 0126 amendment, ADR 0141)
- **Wallpaper and font-atlas tooling is Rust.** `ec-assetgen` replaces the C and
  Python generators. (ADR 0071)
- **Frost tint is `#17140f` at 0.4 everywhere** and light-scheme cells are 0.065 rest,
  0.105 hover, 0.145 press. The dark change is a one-level shift.
- **The bar sits 1 px higher and is 1 px taller.** Windows do not move.
- **A charging battery shows a static bolt** instead of drifting particles. The bar's
  animation clock is capped at 30 fps and the bar stays quiet when nothing on it
  changed.
- **A drawer's rows cut in and out** at half opacity when it folds, rather than
  fading, because iced has no group opacity.
- **A window's glass panes replace its backdrop** where they draw, so a transparent
  client with tiles (the login screen) is no longer tinted and framed edge to edge.
  (ADR 0081)
- **The compositor holds less memory.** Large allocations go back to the system and
  a closed window's control handle is dropped at once.

### Fixed

- **Black card over a folding drawer.** When a bar drawer or the start menu folded
  away, an opaque rounded card covered the glass and shrank with it. Gone.
- **Notch between a window and its titlebar.** A window-sized glass pane (Settings)
  drew its own rounded top and rim under the titlebar. It now reaches up under it,
  so only the bottom corners are round. Tight glass corners no longer show a dark
  diagonal crease.
- **Apotheosis tab strip.** A dark band sat between the titlebar and the tab pills,
  and with two or more tabs the window went clear. The strip now sits on glass, and
  the window keeps its backdrop under its tab chips. (ADR 0081)
- **Bar glass while a drawer is open.** The bar no longer lightens, loses its top or
  bottom rim, flickers, or kinks into a notch where the drawer joins. The rim over a
  drawer samples the window behind it.
- **A ghost box under the launcher.** A faint search-bar-sized box could stay after
  the menu closed.
- **Closing windows keep their glass look** while they animate out. This was not
  watched on a real screen (see Known issues).
- **Pointer size.** Over an X11 window with no cursor of its own the pointer was half
  size on a scaled display.
- **Small things.** The power drawer opens already populated. The Settings sidebar
  scrollbar no longer touches the row chevrons. The pager draws full-size tiles until
  it must wrap. Region select has square corners, no stray line at its edge, and
  the pointer above the dim.
- **X11 menus closed the moment they opened** in Avalonia and Qt apps (seen in
  Ryujinx), because opening them deactivated their owner.
- **The installed mirror list.** A fresh install wrote `\1//host/...` over every
  `Server` line, so pacman warned on every run. (INST-02)
- **The ISO package list.** Building the ISO stopped on a conflict between
  `eclipseos-icon-theme` and `adwaita-icon-theme-legacy` and an unattended provider
  prompt. The two packages are now named as explicit targets.
- **Scripted input.** A multi-click spaces its events 40 ms apart, so double clicks
  register, and a nested winit session gets its own control sockets, title and app id
  instead of reaching the live compositor.
- **Dependencies.** Lockfiles moved off yanked `serde` and `pin-project-lite` releases
  and past RUSTSEC-2026-0620, -0649 and -0650, so `cargo deny` passes in every
  workspace.

### Upgrade notes

- **The ISO.** The release ISO is how you get the installer's encryption and Gaming
  ticks and the new defaults. Download and verify it as the README describes.
  Secure Boot must still be off. The ISO now has a VM test harness
  (`packaging/iso/test`) that drives a full install in QEMU, with and without
  encryption.
- **Next login.** The compositor, the new cursor and the new login launch line apply
  at your next login or reboot. `ec-update` does not restart `ec-abyss`. Panes and
  the bar pick up the new icons when they restart.
- **Adwaita is replaced, and pacman will ask.** `eclipseos-meta` now depends on
  `eclipseos-icon-theme`. That package provides `adwaita-icon-theme`, `adwaita-fonts`,
  `adwaita-cursors` and `default-cursors`, and conflicts with each of them and with
  `adwaita-icon-theme-legacy`. It does not use `replaces`, so pacman does not swap
  them silently. On a machine with any of them installed (most have
  `adwaita-icon-theme`, because `gtk3` and `gtk4` pull it in), `pacman -Syu` stops
  with `eclipseos-icon-theme and adwaita-icon-theme are in conflict. Remove
  adwaita-icon-theme? [y/N]`, once per installed package. The default is No, which
  cancels the upgrade, and `--noconfirm` answers No too. Answer `y`. The new package
  provides the same names, so GTK programs stay satisfied and `-Rdd` is not needed.
  Afterwards GTK apps show Eclipse's line icons and the gold cursor. You cannot keep
  both: the real Adwaita and `eclipseos-meta` cannot be installed together.
- **regreet is not used any more.** `greetd-regreet` leaves the package lists. If it
  is installed it is now an orphan you can remove. The greetd command changes to
  `ec-greeter-session`, so the new login path starts at the next greetd start, which
  is the next boot. Do not restart greetd under a live session.
- **Quiet startup is the install default.** The installers reset it on new installs.
  Whether an upgraded machine keeps its boot menu was not checked. Settings > System >
  Startup shows and changes it.
- **Add-ons.** The shipped Firefox `glass.xpi` is the signed 0.3.1. A rebuilt
  `ec-remote-*` needs its units restarted, or abyss refuses every unlock.
- **Config.** New keys: `wallpaper.lock-path`, `power.smart` and
  `power.low-battery-percent`. Nothing you set changes. The remote shell's
  `ui.remote-shell-indicator-color` now colours the eclipse eye, not a separate pill.
- **Versions.** If you build from source, the workspaces and the `eclipseos` package
  say 0.4.3 until the release commit bumps them to 0.5.0.

### Known issues

- **One journal line on first boot.** The installed system's journal shows
  `ec-abyss: Failed to restore previous state. Error: Invalid argument (os error 22)`
  once at first boot in the VM. The cause is not known, and nothing visibly failed as
  far as seen.
- **Encryption was tested in a VM only,** not on real hardware. It encrypts the root
  partition. The kernel and initramfs stay unencrypted on the ESP, because Limine
  cannot read LUKS. There is no TPM unlock, so you type the passphrase every boot.
  TRIM is not passed through. (ADR 0141 installer encryption)
- **The Gaming tick has not been run in a real install.** Package names were checked
  against a synced multilib database. Steam launching was not tried.
- **The text login has not run on a real VT under greetd.** It was exercised on a
  pseudo-terminal against a fake greetd. The live ISO's greetd config still starts
  the compositor directly, without the fallback.
- **Three ADRs are numbered 0141** (no Adwaita, glass bevel scale, installer
  encryption), and the encryption ADR is cited as 0140 in places. They need
  renumbering.
- **The icon theme package had never been built with `makepkg`** when it was written,
  and `adwaita-fonts` is provided but no font ships, so GTK uses the system sans.
  Names beyond the 94 symbolic ones fall back to hicolor, with known gaps (battery,
  print) listed in `docs/ICONS.md`. A few icons are plain placeholders.
- **Pointer.** The X11 root cursor was never seen. Grab, busy, not-allowed, crosshair
  and move were checked on offline sheets only. There are no press or spin poses, and
  a theme change needs a new session. Any tiny client cursor on a scaled display is
  drawn as the arrow, including a core X I-beam.
- **Glass.** Closing windows keeping their glass look, the lock screen's picture and
  fields, and the volume and brightness keys on the lock and login screens were
  tested headless or by unit test, not on real hardware. Screenshots of a locked
  output are refused, so the lock cannot be captured.
- **Bluetooth is unverified on real devices.** A DualSense Edge pairing and
  reconnecting after sleep, earbuds with default-sink switching and a Bluetooth
  keyboard at the login screen are still owed. Device icons are guessed from names.
- **Remote shell on a real iPhone.** The page, soft keyboard, safe areas and Add to
  Home Screen were not tried on one.
- **Session restore** was unit tested but not run against a live compositor. A toast's
  silence drawer does not close on Escape or click-away; it closes after 2 s idle.
- **Progress estimates** can be skewed by cancelled or failed cargo and pacman runs
  that enter the history, and pacman download parsing was not checked against real
  piped output.
- **Wallpaper.** How the new default looks under every app on a real machine was not
  checked.
- **Tiled windows can show a solid gold seam.** Between tiles over the bright corona of
  the new wallpaper, a thick gold vertical line appeared in a headless capture. It looks
  like a glass rim artifact and is not fixed.
- **Light scheme, Settings.** The content cards are a flat grey where earlier releases
  had near-white cards.
- **Settings sidebar.** The labels "Shadow & glow" and "Rounding & opacity" are clipped
  by the scrollbar.
- **Glass over the bright corona** shows yellow-green fringes along the rims of the
  launcher and toasts. It may be intended dispersion, but it is strong.
- **Settings Overview** shows "Unable to check for updates" when offline (it needs
  `checkupdates` from pacman-contrib and a network link).
- **Bar chips in `de` mode** for Apotheosis show the app name, not the window title,
  and a machine without the Apotheosis `.desktop` file and icon shows a placeholder icon.
- **Capture and the lock.** Toasts are redacted ("Private") in screenshots by default,
  and the lock and the trusted approval overlay cannot be captured, so their README
  images are from an earlier release.

---

## ASCENSIONISM, hotfix v0.4.2

**Status:** released as v0.4.2. Date: 2026-11-23.

This is still ASCENSIONISM: the glass material, Onest, the rebuilt Settings and the
paper-white light scheme are exactly as in v0.4.0. v0.4.2 is a hotfix on top of it,
from the first run on a hybrid-graphics laptop with a portrait monitor, plus screen
sharing that works in OBS.

### Fixed

- **Screen sharing and OBS showed black.** The portal's PipeWire stream negotiated
  and reported itself running, but never delivered a frame: its buffers had no
  memory behind them, and the frame trigger it used never ran on current PipeWire.
  OBS, browsers and recorders that capture through the portal now get the screen.
  (COMP-16 M8, ADR 0029)
- **A second GPU's display showed the top row repeated.** On a laptop where an
  external monitor hangs off the discrete GPU, the picture was one row stretched
  down the whole screen (a patterned wallpaper looked like vertical stripes, the
  bar and cursor were missing). The frame handed to the second GPU was flagged
  upside-down, which OpenGL ES draws as a single repeated row. It is now handed
  over as it is. (COMP-01 §4, ADR 0086)
- **A rotated display on the second GPU showed half the screen and flickered.**
  Only part of the frame was refreshed, so the rest kept stale contents that flipped
  between two buffers. Changed regions are now mapped through the display's
  rotation before they are copied.
- **Glass on a rotated display.** The bar, launcher and toasts had no glass on a
  monitor turned 90 or 270 degrees, because the glass program never compiled and a
  silent fallback hid it. Panes now draw there. Windows on a rotated display keep
  their painted border, so the pane blurs the wallpaper only and its tint differs
  slightly from a normal display. (COMP-02 §9)
- **Screenshots and recordings of a rotated display** had black bands, part of the
  wallpaper, and at 270 degrees no window. The capture frame is now the display's
  own size, with the rotation reported so a client turns it upright.
  (COMP-06 §3)
- **Dragging a window across displays.** A window that straddles two displays is
  drawn on both while you drag it, instead of being cut at the seam and vanishing
  once it is fully across. A tiled window can be dropped onto another display's
  layout, the drop guides and the ghost follow the pointer to that display, and the
  edge snap and the screen-edge tile in desktop mode use the display the window is
  on. A display that is switched off is never a drop target. Output focus follows
  the pointer again as soon as the drag ends. (COMP-05 §5.1, COMP-04 §7)

### New

- **Wallpaper for each display.** Settings > Desktop > Wallpaper shows your displays
  and lets each one have its own picture, sizing and background colour, applied
  live, with "Use the same as all displays" to undo it. A small note appears when a
  picture would be enlarged more than twice to fill a display. The config file's
  `wallpaper { output "<connector>" { … } }` can also be written live over the
  control socket, keeping comments and order. (COMP-17 §3, COMP-13 §1.4)

### Upgrade notes

- Nothing moves under you. A write over the socket that would leave the config file
  byte-identical no longer rewrites it, reloads, or sends a `config` event.
- The first-boot login screen on the same laptop is still being looked at; see below.

### Known issues

- A display on the second GPU is composited on the first and copied; the faster path
  that scans the first GPU's buffer out directly is refused by the NVIDIA plane we
  tested, so every second-GPU display takes the copy. `misc.secondary-compositing`
  (the second GPU composites its own displays) was not measured.
- Right after the login screen hands over, the compositor can lose a short race for
  the display and start on a low-resolution fallback, or the second GPU's display can
  come up empty until a reboot. Seen once each; not fixed.
- The drag changes and the rotated-display glass are covered by tests and headless
  pixel checks. They have not been watched on a real multi-display screen.
- A small wallpaper image set on a large or portrait display is scaled up to cover it
  and looks soft. That is how `fill` works; give that display its own image.
- The signed Firefox extension in the repository is older than its source, so its CI
  check fails until it is re-signed. It does not affect the desktop.

---

## ASCENSIONISM, hotfix v0.4.1

**Status:** released as v0.4.1. Date: 2026-11-22.

### Fixed

- **Text showing along the bar's edge.** The stronger lens bend on the bar pulled
  sharp pixels from just outside it, so a terminal under the bar showed as a
  coloured smear along its rim. The rim now samples the blurred backdrop where it
  reaches outside the pane, so the bend and rim stay and the text does not. The
  pane lens cap is 0.4 (about 16 px on a 40 px pill). (COMP-02 §9)
- **Login screen on real hardware.** On one laptop the glass greeter showed black
  controls and took no typing. The cause was not found. The compositor now resets
  an output whose page flip never completes, the greeter opens a lone account on
  its own so typing needs no click, and the journal records the first page flip,
  keyboard focus and first key event (never their content).

### Known issues

- The glass greeter failure above was seen once and not reproduced. If it
  happens again, `journalctl -b -t ec-abyss -t greeter` now says where it stopped.

---

## ASCENSIONISM

**Status:** released as v0.4.0. Date: 2026-11-21.

### Headline

ASCENSIONISM is the release where EclipseOS stops looking like a dark theme with
blur and becomes a material. Glass is the same everywhere you look, in dark and
in light: the launcher, Settings, the lock screen, the login screen, toasts and
even the compositor's own security prompts. One typeface, Onest, runs through all
of it, from the logo to the window titlebars. Settings was rebuilt around an
Overview page with real navigation, drawn icons and live previews. The light
scheme is now paper white.

### New

**Glass**

- **Lens glass in most places.** Small controls (pills, key caps, rows, toast
  chips) use the lens material: a narrow bright rim, refraction that bends the
  backdrop near the edge only, and a soft contact shadow. Large surfaces stay
  clear in the middle.
- **Stacked glass reads as layers.** A pane wholly inside a larger one draws as a
  cell: its own fill, gradient, rim and contact shadow, with no second backdrop
  sample. A control on a card on a window no longer looks like one flat sheet.
- **Size-aware edge shading.** Edge darkening and lightening follow one
  continuous rule based on a pane's effective size, so long skinny panes, short
  fat panes and big windows all read as one family. Small controls look as they
  did.
- **Bend scales with size.** A big sheet barely bends the backdrop, a key cap
  bends it fully. The launcher and toasts line up with the wallpaper behind them.
- **Faster glass rebuilds.** Blur pyramids are kept per depth tier, rebuilds are
  limited to damaged areas, and dragging a window keeps a margin so it does not
  invalidate the cache. These ship as the glass pull request stack, #363 onward.
- **Panes can be clipped.** `eclipse_glass_v1` version 2 adds `set_clip`, so a
  scrolled list can cut glass panes at its viewport with a straight edge.
  Clients on version 1 keep working and fall back to intersecting the pane.
  (ADR 0127)
- **The compositor's trusted prompts are glass too.** The prompt that asks you to
  confirm a command, a secret or a permission is drawn as lens glass, with a lens
  panel and lens buttons. If glass cannot be drawn it falls back to an opaque
  panel, so a prompt always shows. (COMP-10 §5; its ADR is still to be numbered)
- **Lock screen glass.** The session lock draws real glass over your wallpaper
  and nothing else, by construction. A scan test pins that no window content can
  reach it. (ADR 0129)

**Installer and graphics**

- **The installer is glass.** The setup wizard sits on a glass sheet over the new
  eclipse wallpapers (dark and light, generated by
  `packaging/backgrounds/gen-eclipse.py`), and `ec-setup` is allowed to use glass
  in the live session. (D-03 §5)
- **A graphics profile that picks itself.** `decoration.profile` is `auto` by
  default and chooses `minimal`, `low`, `balanced` or `full` from the GPU, RAM,
  CPU count and screen size, so weak and virtual machines stay smooth. Override
  it with `ec-ctl graphics` or Settings > Graphics. (D-03 §5.1)
- **Erasing a disk takes one decision.** You type the disk's full name on the
  Review page, and that is the consent. The second compositor prompt is gone, and
  the helper still refuses to touch a disk unless the typed name matches it
  exactly. (D-07 §4.2, §6)

**Light mode**

- **Paper white.** Light is `#faf9f6`, barely warm, instead of cream. Surfaces,
  frost and titlebar grounds follow it.
- **It looks like glass now.** Light glass lets the wallpaper through (a lighter
  tint and a thinner white veil), has an ink hairline on the outside edge with a
  white specular just inside it, and its cards are translucent instead of grey
  slabs.
- **Light version of the "Private" cover.** The redaction card shown for secret
  windows has a paper version. It is still fully opaque, so nothing shows
  through. (ADR 0106)

**One typeface**

- **Onest everywhere.** The shell, installer, Fog, the Firefox glass extension,
  Apotheosis's chrome, the compositor's titlebars, menus, overview and HUD, and
  the welcome screen all use Onest. Digits are tabular, so clocks and columns
  stay aligned. The terminal cell grid keeps a monospace face.
- **A new logo.** The wordmark is redrawn in Onest, with the eclipse still
  forming the O. The welcome screen's hand-off onto the O is intact. Boot and ISO
  splashes are regenerated.
- **Trusted prompts: Onest for words, mono for evidence.** Headings, warnings,
  labels and buttons are Onest. The command, path, phrase or fact you must read
  character by character stays in fixed cells, where look-alikes cannot hide.
- **A check that keeps it that way.** `abyss/ci/one-font.sh` fails when a
  non-grid crate names a monospace family.

**Settings**

- **Overview.** A landing page with a device card (host, OS, kernel, display,
  network, battery, uptime), Light, Dark and Automatic cards that are miniatures
  of the window, quick switches and your recently opened pages.
- **Five groups, real navigation.** Look & feel, Devices, System, Privacy &
  accounts, Apps & add-ons. Every section has a drawn icon tile. Pages are split
  into titled cards with captions, and rarely changed settings sit behind an
  Advanced expander.
- **Search that explains itself.** Results show where a setting lives
  (`Effects › Blur & glass › Blur`) and cover pages as well as settings. Jumping
  to a hidden setting opens its Advanced expander.
- **Art and live previews.** Each page has a drawn header. Layout, Gaps, Borders
  and Rounding show a live window set, and Blur & glass shows a live glass pane
  that follows the sliders.
- **Lens controls.** Lens strength and rim light, plus bevel and dispersion under
  advanced.
- **Keyboard.** Tab, arrows, Enter and Space work on the sidebar, cards and
  quick switches, with a crisp focus ring.
- **Narrow windows.** Under 640 px the sidebar becomes a page list with a back
  control, and search works there too.

**Login, lock and widgets**

- **Glance.** The login and lock screens are built from content-sized tiles on a
  shared layout engine (`ec-layout`). The Battery Glance shows each device as an
  iOS-style rounded-square gauge, and the tile is as big as its content.
- **Greeter light scheme.** The greeter reads correctly in light.

**Project**

- **Community files.** A code of conduct, issue forms and a pull request
  template.
- **Looser PR rules.** Spec citations are optional, outside authors can open pull
  requests, the CLA wording is plainer, and the 40-minute wlcs run is advisory.
  The owner is still the only person who merges. TCB paths still need the owner's
  line-by-line review.

### Changed

- Windows and the bar are one material: translucent window bodies use the same
  rim and edge bend as the bar, the pane lens cap goes from 0.16 to 0.45 (the bar
  bends about 18 px instead of 6), and the dark rim is a little brighter.
- Adaptive glass tint defaults to 0.3 (was 0.5): backdrops such as a bright
  corona stay visible through terminals, and measured text contrast stays above
  4.5:1 in dark. (ADR 0092)
- Apotheosis's automatic opacity is 0.55 (was 0.82).
- Default window tint in light drops from .455 to .35 (`LIGHT_TINT_SCALE` .50).
- `decoration.surface.inset-fill` defaults to 0.05 (was 0.03), so insets lift
  off their card more clearly.
- Trusted prompt scrim is .45 (was heavier) so the glass behind it reads. The
  owner has not yet signed this value off.
- Compositor text is proportional: panels are the same pixel width but hold more
  characters, and line boxes are a pixel or two taller.
- Apotheosis's chrome follows the compositor's colour scheme under glass.
- The interface font cache in Apotheosis rebuilds when `font.fallback` changes.

### Fixed

- **The ISO would not build.** A stray `abyss.kdl` on the medium collided with
  the one from `eclipseos-meta`; the medium no longer ships its own.
- **Installer defects found by a full QEMU install:** the Welcome button label,
  retrying after a bad entry, install progress that looked frozen, and a few
  cosmetic issues. The launcher cuts long names with an ellipsis, and the greeter
  button reads "Sign in".
- **The launcher sheet had no glass.** In glass mode the compositor blurs only
  under panes, and the sheet was a plain fill. It is real glass now, along with
  the cheatsheet that shares its code.
- **The lock screen froze after its first frame.** Frame callbacks, presentation
  feedback and fifo/commit-timing release were never serviced for the lock
  surface. They are now.
- **Sidebar glass rows landed in the wrong place** when the sidebar scrolled.
- **Apotheosis's light tab strip was near-black** with unreadable titles under a
  light compositor.
- **Config error carets** were placed by counting mono cells and are now drawn
  under the error span itself.
- **Narrow-mode search** left its results on screen after you picked one.
- Light selected rows no longer render 16% darker than their card.

### Upgrade notes

- Erasing a disk now needs only the typed disk name. The compositor's confirm
  prompt is no longer part of the install path.
- The `decoration.surface.inset-fill` default changed. If you set it yourself,
  nothing changes for you.
- Re-sign the Firefox extension with `packaging/firefox/sign.sh`. The shipped
  `glass.xpi` no longer matches `browser/firefox-glass`.
- The ISO must install Onest. The files are in `assets/fonts`; check the ISO
  package list ships them.
- Welcome-screen CJK greetings use Noto Sans CJK from the system, as Onest has no
  CJK glyphs.
- Branch protection on `main` now requires an approving review from a code
  owner. The attribution check's name changed to `no agent attribution`.

### Known issues

- Some windows may still show a square blur corner behind a rounded rim. It was
  reported and could not be reproduced on the release branches. Treat it as open.
- The dark launcher reads as smoked glass more than clear glass.
- Compositor Greek, maths and arrow glyphs still come from the monospace
  fallback, not Onest.
- Tab does not move focus into text fields or sliders in Settings. Taskbar,
  Terminal and Animations pages have no Advanced expander yet.
- Not yet measured: GPU cost per glass preset. Not yet tested: real DRM, greetd,
  PAM and multi-output sessions.
- Apotheosis tab and palette overlays do not render in headless captures.
- The lock screen shows the wallpaper only in `glass` blur mode. In the other
  modes it keeps an opaque ground, by design (ADR 0129).
- The README has no picture of the trusted prompt as glass yet.
