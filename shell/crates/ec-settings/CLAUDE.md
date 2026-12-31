# ec-settings — the settings app

Read the root `CLAUDE.md` first. Governing spec: COMP-17 §3 (DP-5).

- **Not TCB.** It is an ordinary client on the control socket and holds no
  authority of its own; every write goes through `set_config_value`, which
  does its own capability check.
- **Every action has a command line.** A new Settings action needs an `ec-ctl` verb or an `ec-settingsctl` command
  (`src/bin/ec-settingsctl/`, which `ec-ctl` forwards to) in the same change, calling the same function as the page, never a
  copy. Add it to the table in `cli.rs` (help, `help --json` and dispatch all read it), with `--dry-run` if it writes. A command also needs its row in
  `abyss/crates/ec-ctl/src/table.rs` (regenerate `docs/EC-CTL.md`); a test here fails if the two differ.
- **Every control is generated** from `get_config {schema: true}`. There is no
  hand-written key list in this crate. `tests/coverage.rs` fails the build if
  the compositor grows a key this app cannot render — the only way to pass
  without rendering it is to add the key to `ci/gui-coverage-exceptions.txt`,
  and that file only ever shrinks.
- **No persistent state of its own, bar search history.** Window size and the
  selected pane are not remembered. `abyss.kdl` is the only config state. The one
  exception is `settings-usage.json` in `$XDG_STATE_HOME/eclipse/` (frecency for
  search results: config path, count, last-used; never query text), gated by
  `settings.search.frecency` and cleared from the Settings pane.
- **Scoped to `abyss.kdl`.** Policy-owned keys are shown, read-only, with the
  "edit requires the policy editor" affordance — never writable by any path in
  this app. `policy.kdl` belongs to B6.
- **Never fail silently, never hide that a setting exists.** The two error
  shapes (`DENIED (-32000)` and the `ConfigError` object) render identically
  here and in every other DE app.
- The calibration overlay on the Display pane is compositor-drawn
  (COMP-03 §1.1). This pane sends `calibrate_output` verbs and shows numbers.
- No literal colour, radius or size: `ec_ui::tokens` is the only source.
- Every `.rs` starts with `// SPDX-License-Identifier: AGPL-3.0-only`.
- **The sitemap is presentation.** `pane.rs` owns it: `Group` (five sidebar headings) over `Section` over `Page`. A key's
  page path (`effects/blur-glass`), the CLI argument and every config key are unchanged by how the sidebar is grouped; the
  presentation table is `ec_abyss_config::meta`. Pages that group differently from the meta (`schema::card`), captions
  (`schema::group_caption`) and the advanced settings (`schema::ADVANCED`) are in `schema.rs`, and still searchable. Tests in
  `pane.rs` and `search.rs` fail on a duplicate id, a section with no group or icon, a key or page search cannot reach.
- **The overview** (`overview.rs`) is "About this device": an update banner (the `Glyph::ArrowUp` hero tile, a step brighter, while an update waits or runs; the neutral cube tile otherwise), a device card (memory, storage, battery, uptime)
  and a list of facts; "Operating System" reads `EclipseOS v<ver>`, this build's own version, so a dev build reports
  itself rather than the installed package. The hostname subtitle is the DMI model. It reads the machine without privilege (os-release, `/proc`, `/sys`, `pci.ids`, `statvfs` of `/`) once,
  on reload and when opened, never from a `view`. The banner is `ec_services::updates` (ADR 0085) on a feed thread that owns
  the service `Handle` and runs while the page shows or an upgrade runs; the headline is "Update available: v0.4.4" (the release is the one yellow; the
  version is the highest `pkgver` of the pending Eclipse packages, `[0-9.]` only, no count). "Changelog" opens the
  release's GitHub page with a fixed `xdg-open` argv built from that validated version (`NOTES_URL`). Its other control
  is "Update & reboot" (`Upgrade`, a pure state machine): drawn only while an Eclipse package is pending, logind offers
  Reboot and nothing runs; the first press asks "Upgrade all packages and reboot now? Save your work." with Confirm and Cancel, Confirm sends `After::Reboot`
  once, and the outcome (running with a Cancel pill only while the helper is downloading (`Handle::cancel`, via the feed thread; "Cancelling" until `Event::Cancelled`, which returns to the idle banner with the update still pending; gone once installing), and a progress bar from the service's own fraction, `Handle::progress`, unknown = empty track; installed, or the failure reason with the machine still up) is the banner's text. It is
  the bar's apply path, never a second one: no pkexec or polkit code lives here.
- **Art** is `ec_ui::widget::art` (tiles, vignettes) and `previews.rs` (live diagrams). No asset, no new dependency, nothing
  drawn while idle, nothing gold. See STYLE.md > Art.
- **Login and Lock screen builders** (`login_screen/`) are one editor (`layout_view.rs`, `layout_edit::Screen::{Login, Lock}`).
  Each tile is the real screen's plan scaled (`ec_glance::tile`, `ec_glance::cells`), with colours from the screen's derived
  palette (`Skin.pal`); no tile may carry its own sizes or alphas (`lock_mock.rs` too; the drift tests enforce it). The only
  allowed deviations are the 8 px text floor, the 2 px minimum rail and bar, non-glass frost and the fixed preview tile gap.
  The Lock screen page (`lock.rs`) edits the user's own `$XDG_CONFIG_HOME/eclipse/lock-layout`: no polkit, no Apply bar, atomic
  0600 write on each finished gesture, revert and one sentence on failure, Reset deletes the file, reads refuse symlinks and
  files over 4 KiB. Preview examples: `examples/builder_preview.rs` (`LOCK=1`, `PREVIEW_*`, `PREVIEW_LIGHT`).
  Sitemap: Desktop has Mode, Components, Wallpaper, Login screen and Lock screen (`desktop.lock-screen`).
- **Startup page** (`startup.rs`, System > Startup): the boot menu, startup messages and console colours, read from the
  world-readable `/etc/eclipse/boot.conf` (`ec_boot`). Writes are `pkexec /usr/lib/eclipse/ec-boot-apply apply|reset` only
  (`login_screen::{pkexec, Outcome}`); no Apply. A switch shows the asked-for state while the prompt is open and every
  control is held; 126 reverts silently, any other failure reverts and says why. With no helper installed the page is
  disabled and says so. `SETTINGS_STUB_RUNNER=1` (debug builds) stands in for pkexec in screenshot sessions.
