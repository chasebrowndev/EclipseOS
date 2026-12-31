# ec-launcher — the application launcher

Its own crate and package so it installs without the taskbar (ADR 0052).
Never depend on `hyperion`.

Read the root `CLAUDE.md` first. Governing spec: DP-4 (`docs/design/DP-4-desktop-profiles.md`), ADR 0038.

- **Not TCB.** An ordinary layer-shell Wayland client with no authority of
  its own. Anything here that would only be safe if it could be
  trusted belongs in `abyss/crates/ec-abyss/src/trusted_ui/` instead — trusted UI is
  compositor-drawn, never a layer-shell client (root invariant).
- **It runs under any layer-shell host**, Hyprland included; abyss is not
  required to develop against it. With nothing listening on the
  bus it renders empty rather than failing — the screenshot loop depends on it.
- **Never fail silently.** `DENIED (-32000)` and the `ConfigError` object
  render the same way here as in `ec-settings`.
- **Human input is never logged by content** (root invariant) — the query box
  included. No tracing of what was typed.
- No literal colour, radius or size: `ec_ui::tokens` is the only source,
  and `ec_ui::widget` is the composition vocabulary. See
  `docs/STYLE.md` and `docs/COMPOSITION.md` before writing a view.
- **Resident mode** (`--resident`, started by the bar ~3s after its first
  update): hidden, GPU warm. A 1x1 transparent `ec-launcher-host` surface
  keeps the wgpu device alive (iced_layershell drops it with the last
  window); the launcher's own surface is created per show and removed on
  hide. Requests are one line (`toggle`/`show`) on
  `$XDG_RUNTIME_DIR/ec-launcher-<WAYLAND_DISPLAY>.sock` (`resident.rs`); the
  bar carries a copy of the path logic. Nothing polls while hidden. No
  resident answering = the one-shot path, unchanged. Each show opens Mesa
  registries the compositor keeps until the connection closes, so a resident
  hands over to a fresh process after `RECYCLE_AFTER` shows (`app::retire`);
  `abyss/ci/surface-leak.sh` checks it.
- Every `.rs` starts with `// SPDX-License-Identifier: AGPL-3.0-only`.
