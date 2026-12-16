<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# 0126 — An iced greeter, a tile layout and Glances
Status: proposed
Date: 2026-11-18
Deciders: chase (owner), Claude (advisory)
Amends: 0089 (the regreet and `@define-color` parts)

## Context
0089 customises regreet by rewriting its config and CSS. GTK4 has no backdrop filter,
so the login screen cannot have real glass panes, and nothing in regreet can move.
The owner wants a phone-lock-screen style editor (move and resize, nothing overlaps),
real glass panes, no CSS, and one Apply at the end. The idle lock (ADR 0095, 0099) is
to get the same treatment, then the desktop.

## Options
1. Keep regreet and add more config keys. No glass, no layout.
2. A greeter on `ec-ui`. Pulls the desktop widget crate into the login TCB, and 0089's
   package has no edge to desktop packages on purpose.
3. A new iced greeter on a small pure layout crate, with its own glass drawing. Chosen.

## Decision
**Layout.** `ec-layout` is a pure crate (no UI toolkit, no I/O): a 24x14 grid that scales
to any output, tiles that never overlap or leave the grid, per-kind minimum sizes, and
`validate`, `place`, `resize`. `Users` and `Password` are required, so no layout can
hide the way in (amended 2026-12-04: with exactly one account `Users` is optional, see
below). A bad layout is rejected whole and the greeter draws the built-in one.

**Settings.** Same file, same strict hand parser (0089). A tile is
`tile.<kind> = "x y w h"`, four plain decimal cells. No `tile.*` line means the default
layout. `ec-greeter-apply` re-validates through the same parser before writing.

**Greeter.** A new iced client of the kiosk compositor (0087) replaces regreet. It does
not depend on `ec-ui`. Panes use `eclipse_glass_v1`, which kiosk mode does not block
(it follows `decoration.blur.mode`) and which fails soft to opaque panes. `ec-greeter-run`
keeps its panic fallback, now to the built-in layout.

**Apply.** The settings editor previews live and writes nothing until Apply. Apply runs
`pkexec ec-greeter-apply`; the polkit prompt Abyss already draws itself (0088) is the
"are you sure". No new trusted prompt kind, so COMP-10 §3 (closed by 0053) is unchanged.

**Glances.** A *Glance* is a small live-info pane (battery with connected devices, wifi,
power, now playing...) that fills a tile slot. Not "widget": the taskbar owns that word.
On the login screen only Glances that need no session may appear. Now playing needs the
user's session bus and is private on a locked screen, so it is opt-in there.

**Lock screen.** `ec-lock` runs on the same engine. Its layout is
`$XDG_CONFIG_HOME/eclipse/lock-layout`, owned by the user and applied live (the owner's
own screen, so no root helper or prompt). It draws Clock, Greeting, Password, Battery and
Wifi only, never Users, Power or Now playing; only the Password tile is required
(`ec_layout::{LOCK_KINDS, LOCK_REQUIRED, validate_with, Layout::lock_default}`; files
that still name Users or Power are read and the tiles ignored). Its surfaces stay opaque
(glass-styled panes over a blurred wallpaper the lock draws itself), layout code must not
panic, and nothing from the layout reaches `update` or the unlock gate (0095). Glance reads
run off the UI loop with a time limit.

**Settings builders.** Settings > Desktop has a Login screen page and a Lock screen page,
both the one editor (`login_screen/layout_view.rs`, parameterised by `Screen`). The Lock
screen page needs no Apply bar: a finished gesture is written at once (a 0600 temp file in
the same directory, then rename), a failed write reverts the editor to what the file holds,
and Reset deletes the file, which means the built-in layout. Reads refuse symlinks and files
over 4 KiB, and drop tiles the lock does not draw. Changes show the next time the screen locks.

**The builder is the screen.** Every tile the builder draws is the real screen's own plan,
scaled: `ec_glance::tile` (clock, battery, wifi) and `ec_glance::cells` (greeting, accounts,
password, power, and the lock's `lock_frame`, `lock_greeting`, `lock_password` and
`cells::lock` words) are asked by the greeter, the lock and the preview alike, with colours
from the screen's own derived palette. Tests fail on drift. The allowed differences are the
8 px text floor, the 2 px minimum rail and bar, the compositor glass (the preview draws the
non-glass frost) and the preview's fixed tile gap. The lock's bare clock has no pane
and no padding by design; the preview does the same.

## Consequences
- Settings stay world-readable machine state; layout is public like the greeting.
- Login and lock share one layout engine, and the desktop can later.
- The login editor is an exception to live-apply settings, by decision: the login screen is
  the only way in, so changes are batched and confirmed. The lock editor applies live.
- A second greeter binary stands between greetd and login, so it is TCB and
  line-reviewed, with the same all-or-nothing fallback.

## Revisit when
Per-user login screens are wanted, or a Glance needs more than sysfs, NetworkManager or
UPower pre-auth.

## Amendment 2026-11-19: content-sized Glances
A Glance whose content decides its size (the battery gauge row) keeps only a position in
the layout. `ec-layout` marks such kinds (`Kind::is_intrinsic`; today `Battery`) and derives
the footprint from the content: one gauge is 76 px plus an 8 px gap, four to a row, a second
row after that, and the footprint in cells is the content px plus the tile gap, over the
reference cell (1920x1080 / 24x14), rounded up. The file format is unchanged: the
`tile.battery = "x y w h"` line keeps four numbers so every reader still parses it, but `w`
and `h` are ignored (old files keep their position and lose their size). `validate` holds the
tile to the footprint of one gauge, so a stored layout fits whatever devices appear; at run
time `ec_layout::fit` shows as many devices as fit at the place, giving one up at a time
when the footprint would overlap a neighbour or leave the grid, and nothing when there are
none. Resizing such a tile is refused. The settings editor previews three devices.

## Amendment 2026-12-04: an optional account picker, and tile looks
Two rules change; everything else in this ADR stands. The grid, the file format's
`tile.<kind> = "x y w h"` and the all-or-nothing reader are unchanged, and a file written
before this amendment reads and renders exactly as it did.

**The account picker (`Users`) is optional with exactly one account.** `ec_layout::required_for(accounts)`
gives the kinds a layout must hold: `[Password]` when the machine has one account, and
`[Users, Password]` for zero or two or more. `validate_for(layout, accounts)` checks it,
`Layout::remove_for(kind, accounts)` removes by it. The plain `validate` and `Layout::remove`
keep the strict rule (Users required), so a caller that does not know the count fails closed.
The count is the greeter's own account list, read once at start (`auth.users()`); a layout
file never states it. The file is read with `validate_shape` (everything but the Users
requirement), so a one-account layout without a picker is a valid file; the greeter then
checks it with `validate_for` and, with two or more accounts and no picker, draws the
built-in layout. With one account the greeter opens that account itself, as it always has.
`Password` is required with any count.

**Looks.** A tile may carry one look of its kind, named after the `tile.<kind> = "x y w h"`
numbers: `tile.users = "8 5 8 2 dropdown"`. A look left out is the kind's default, which is
today's: a tile with no look name writes and reads exactly as before. An unknown look, or
another kind's look, fails the whole file. The looks (`ec_layout::{UsersVariant, ...}`, the
first of each list is the default):

| Kind | Looks |
|---|---|
| `users` | `list` (today), `dropdown`, `avatars` |
| `session` (new, optional) | `dropdown` |
| `password` | `field` (today), `bar` |
| `account` (new, optional; the selected account) | `stacked`, `inline`, `avatar_only` |
| `power` | `pills` (today), `icons`, `menu` |
| `clock` | `numeral` (today), `line`, `time_only` |

Each look has its own minimum and default size in `ec_layout` (`Variant::min_size`,
`Variant::default_size`); `validate` holds a tile to its own look's minimum. `Greeting`,
`Battery`, `Wifi`, `NowPlaying` have no looks. `Session` and `Account` are not in the
default layout. The settings builder offers both (`+ Session`, `+ Account`, from the
tray). The greeter draws the account (`Account`: the chosen account's disc and name, or a
bare `?` disc with no name while nothing is chosen) and leaves `Session` empty: there is no
session list to draw until the auth backend has one, so a session pane is a gap, not a
feature.

**Lock.** The lock's layout may hold the Clock and Password looks, and only kinds the lock
draws (`LOCK_KINDS`). `ec_layout::validate_lock` refuses anything else (Users, Power,
Session, Account, NowPlaying) whole. The lock's own reader still reads such a file and
ignores those tiles, as the rule above says; switching it to refuse is a separate decision.

**Builder.** The login builder (Settings > Desktop > Login screen) and the lock builder
(Settings > Desktop > Lock screen) both edit this grammar. The Users remove control is
live only with one account; with two or more it is drawn dimmed and its reason shows on
hover, and `layout_edit::Screen::Login(accounts)` carries the count the rules use. A tile
with more than one look shows its look word as a pill; a click cycles to the next look,
and the pill is only drawn on hover or while the tile is held, so a resting tile stays
clear. The lock builder edits the same grammar, per gesture, into the user's own
`lock-layout` file (no Apply bar, as before). The lock draws the Clock `line` and
`time_only` looks and the Password `bar`: the same field with no Unlock pill, no note and
no hints; Enter still submits, through the same path as the field.

**Account name.** An account's name is fitted by width as well as by height
(`ec_glance::cells::account_named`): it is never wider than the room beside or under its
disc. A name that would need less than the smallest size is hidden, not shrunk under the
text floor.

**Plans.** Each look has a pure plan in `ec_glance::cells` (`users_dropdown`,
`session_dropdown`, `users_avatars`, `account`, `password_bar`, `power_icons`,
`power_menu`) or `ec_glance::tile` (`clock_line`, `clock_time_only`). The default look's
plans are the ones that already existed. `ec_glance` depends on `ec_layout` for the look
names, which is the only dependency it gained.

## Consequences (amendment)
- One account, no picker: one fewer pane on the login screen, and the way in is the password
  alone. Two accounts: the picker is required again, whatever the file says.
- Settings files gain an optional look word; old readers reject a file that names one, so a
  look-carrying file is written only once every reader on the machine has this amendment.

## Amendment 2026-12-04: the session picker

The `Session` tile is drawn now. The sentence above that leaves it empty is superseded.

**Where a session's command comes from.** Only from a desktop file in
`/usr/share/wayland-sessions` that root owns and that group and others cannot write
(`ec_greeter::sessions`). Nothing else supplies one: not the layout file, not the
settings, not the screen, not the environment. The file is opened without following
links, read at most 4 KiB, and parsed strictly: `[Desktop Entry]`, `Type=Application`,
`Name`, `Exec`, no `Hidden=true` or `NoDisplay=true`, no repeated key, no stray line,
no control character. `Exec` is one absolute path with no arguments, no field codes
(`%x`), no shell metacharacters and no `.` or `..` part, and it must name an existing
regular file that root owns, that group and others cannot write, and that is
executable. The directory must pass the same owner and write rule. Anything that fails
drops that one entry. At most 16 sessions are offered. A name is text from the file: it
goes through `ec_glance::clean` and is capped at 32 characters.

**What the screen gets.** `Auth::sessions()` returns `(id, name, default)`. The id is the
file name. The command never leaves the backend. `Auth::choose_session(id)` takes an id
that must match a listed entry, and is ignored otherwise.

**Default and choice.** With nothing chosen the greeter starts `SESSION_CMD`
(`/usr/bin/abyss-session`), as before, byte for byte. A choice is remembered in memory for
this run only. The command is fixed when a sign-in begins, so a choice is taken only while
the backend is `Idle`: once an account is chosen, the picker is inert.

**Showing it.** The tile is drawn only with two or more valid sessions. It is a closed
dropdown (`cells::session_dropdown`) that opens its list in its own tile. Escape closes an
open list before it cancels a sign-in. With one or no valid session the tile is not drawn
and the built-in session starts.

**Settings builder.** The builder's mock names the session the greeter starts by default,
read from the same directory; with none installed it shows `cells::SESSION_DEFAULT`.

**Consequences.** A session entry is a root-written file, so only root can add one. A
session whose command takes arguments (`abyss-previous.desktop` as shipped runs
`abyss-session --previous`) is refused until its command is a plain path, such as a
wrapper with no arguments. That is deliberate: the rule keeps the command out of the
argument grammar. `SESSION_CMD` need not be among the entries.

## Amendment 2026-12-15: regreet is dropped, a text login is the last resort

regreet is GTK4, and GTK4 hard-depends on the Adwaita icon theme and fonts. EclipseOS does
not ship Adwaita (the shell panes draw their own icons, and the cursor and icon themes are
Eclipse's own), so regreet goes, and with it the last GTK edge of the login path.

**Last resort.** If the glass greeter or the kiosk compositor under it fails, the user gets
a text login on the VT instead, headed (in the accent colour) by an apology that names what
failed and asks for a bug report. It is `ec-greeter-tty`, a small client of greetd's
protocol in `ec-greeter` (`tty.rs`): user name, then whatever PAM asks, secrets without echo,
then a session (Abyss, and the previous build when one is kept). It logs nothing the user
types, and the accent is the machine's chosen one, else the shipped seed.

**Knowing what failed.** The kiosk compositor cannot report its client's exit status (it
only sees the client go), so the one place that can, `ec-greeter-run`, now runs
`ec-greeter-ui` as a child and, if it is missing, cannot start or dies, leaves a marker in
the `greeter` user's cache. `ec-greeter-session` is greetd's whole command: it clears the
marker, runs the compositor as before (under `ec-abyss-launch`, ADR 0101), and then runs the
text login if the marker exists (reason `greeter`) or the compositor exited non-zero (reason
`kiosk`). Otherwise it exits 0 and greetd starts the session. Tested in
`packaging/test/greeter-fallback.sh`.

**Removed.** `render_config`, `render_style` and `prepare` in `ec-greeter`, `regreet.toml`
and `regreet.css`, and the lines that installed them. **Still to do:** the live ISO's
`greetd-live.toml` runs the compositor directly, without `ec-greeter-session`.
