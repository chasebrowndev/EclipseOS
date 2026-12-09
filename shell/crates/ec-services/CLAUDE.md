# ec-services — the userland's D-Bus services

Read the root `CLAUDE.md` first. Governing spec: ADR 0038 (DE services),
ADR 0051 (screensaver bridge), ADR 0053 (status actions, secret prompt),
ADR 0065 (taskbar widgets: `media`, `audio`, `usage`, `custom`).

- **Not TCB**, except the `ec-polkit-agent` binary (below). Ordinary services running as the human, outside `abyss`. They
  hold no capability and enforce no policy; a compromised service can annoy
  the human, not escalate. Anything that would need to be trusted belongs in
  `abyss/crates/ec-abyss/src/trusted_ui/` instead.
- `src/bin/ec-lock-trigger.rs` starts `ec-lock` on logind's `Session.Lock`
  for the display session and on `PrepareForSleep(true)`, holding a sleep
  `delay` inhibitor for at most `session::SLEEP_GRACE` (3 s, under logind's
  5 s default). It only ever starts the locker, in its own `app-*.scope` so a
  unit restart never kills it; nothing logind says (`Unlock`) unlocks. The
  decision logic is pure (`session::{classify, respond, release_sleep_delay}`)
  (`packaging/ec-lock-trigger.service`, ADR 0095).
- Lib plus bins. The lib is linked by the panes (`notifications`, `tray`,
  `status`, `session`, `apps`, which launches each app in its own `app-*.scope` and, via `app_scope`, stops opted-in apps such as Zoom when their last window closes); `src/bin/ec-screensaver.rs` owns
  `org.freedesktop.ScreenSaver` and forwards inhibits to the compositor
  (`packaging/ec-screensaver.service`); `src/bin/ec-pairing.rs` is the
  session's one BlueZ pairing agent and serves `org.eclipse.Services.Pairing`
  (`packaging/ec-pairing.service`, ADR 0066); `src/bin/ec-bluetoothd.rs` keeps trusted
  devices connected and heals a stalled profile or wedged radio (`bluetooth/`: a pure ladder in
  `heal.rs` over a `BlueZ` trait, so every rung is tested with a fake), and serves
  `org.eclipse.Services.Bluetooth` to the bar and Settings; it never holds a PIN, and logs no
  device name or address (`packaging/ec-bluetoothd.service`, ADR 0136); `src/bin/ec-polkit-agent.rs` is
  the session's polkit agent, **TCB**, holds no secret (`packaging/ec-polkit-agent.service`,
  ADR 0088); `src/bin/ec-portal.rs` is the
  xdg-desktop-portal backend: Settings (`org.freedesktop.appearance` from the
  compositor's `get_theme`/`theme`, ADR 0084) and FileChooser (`filechooser.rs`,
  one `ec-fog-ui --pick` child per request, ADR 0100; app strings reach it as
  sanitized argv values only, never through a shell; `packaging/ec-portal.service`).
- Deps stay at `zbus` (already in the tree via iced_layershell → mundy, so no
  new supply chain), `ec-ipc` and `serde_json`, plus what ADR 0065
  admits for the taskbar widgets: `pulseaudio` (pure-Rust PulseAudio
  protocol, served by pipewire-pulse; no libclang), `realfft`, `libc`, and
  `nvml-wrapper`/`nvml-wrapper-sys` (NVML `dlopen`ed at runtime). Blocking zbus only: iced
  runs no tokio runtime, so each server owns its own thread and talks to its
  GUI over a channel.
- **`password`-role values** (wifi passphrase, Bluetooth PIN) travel only as
  `status::secret::Secret`: no `Debug`, bytes overwritten on drop, readable
  only crate-private. Never log, store or echo one. The prompt that collects
  them is a separate process (`ec-secret-prompt`), reached through the
  session-bus door in `status/agent.rs`.
- `progress/` (taskbar progress widget) is a watcher like the others, fed by a
  per-user unix socket, `$XDG_RUNTIME_DIR/eclipse/progress.sock`, not D-Bus.
  The socket is 0600 in a 0700 dir, peer uid checked; its wire contract is
  `ec_ipc::progress`. It reads `/proc` only for the session user's processes.
  Jobs carry an ETA with its basis (reported, rate, history); the history store
  (`history.rs`) holds labels and durations only and is written by the progress
  thread, never the GUI. It stores each label as written, in plaintext, so
  labels are display text and never carry a secret. `abort` removes a job
  without recording it; a scanned cargo/pacman job is recorded when it vanishes
  whether or not it succeeded.
- `restore.rs` and `notifications/system.rs` are the session-restore flow and the system-toast
  path (ADR 0131). The manifest holds only desktop-entry id, workspace, tile slot and output
  name: never a title, argv, env, cwd, grant or handle. A relaunch runs an installed desktop
  entry through `apps::launch` and nothing else; nothing is replayed. Only this crate's system
  path may set `Notification::class = System` or `question`; the D-Bus builder must keep
  forcing `App`/`false`.
- `tests/live_bus.rs` is `#[ignore]`d: it spawns a private `dbus-daemon` and
  must never run against the human's session bus.
- Every `.rs` starts with `// SPDX-License-Identifier: AGPL-3.0-only`.
