# 0134 — The `remote-shell` hook and its trusted indicator
Status: proposed
Date: 2026-11-29
Deciders: chase (owner), Claude (advisory)
Relies on: 0041, 0066, 0067, 0097, 0133

## Context
ADR 0133 lets a phone attach to Apotheosis sessions. A remote shell the owner cannot see
is a remote shell the owner cannot trust, so the host must show, in Trusted UI, when one
is available and when one is attached. ADR 0066 says an add-on never draws Trusted UI; a
hook may make the compositor draw one of its own surfaces, with the add-on supplying no
pixels or text (ADR 0067 is the precedent).

What exists to copy: the capture indicator. It is compositor-drawn on every output from
the backends (`render/capture.rs`, `ec-abyss-render/src/capture_eye.rs`), lit by a
frame-based rule with a 2 s linger, coloured by `ui.capture-indicator-color`, and emitted
to clients as the `capture` event. The hyperion bar is not TCB, so a bar widget can be
hidden by killing the bar and is only ever a convenience.

Forces:
- The indicator must not be hideable by the thing it reports on. The gateway is same-uid
  and untrusted (ADR 0098), so the gateway cannot be the source of truth.
- The Apotheosis server enforces the lease (ADR 0133), so it knows whether a shell is
  available and whether a view is attached.
- Abyss's control socket is owner-uid only (ADR 0028), so a peer's uid is not enough to
  tell the Apotheosis server from anything else the owner runs.
- Every audit builder today returns early unless the `agents` hook is on, which is the
  wrong gate for this feature.

## Options
1. **Bar widget only.** Delegable and quick. Hideable, so not a security signal.
2. **Gateway reports to abyss.** Simple. The reporter is the untrusted party.
3. **The Apotheosis server reports; the compositor draws.** The reporter is the enforcer.
   Needs a new hook, a gated method and compositor code.

## Decision
Option 3.

**Hook.** A seventh hook, `remote-shell`, added to the closed set in
`ec-abyss-wire/src/hooks.rs` (with its `name`, `off_reason` and `ALL` entries). The
`eclipseos-remote-shell` manifest names it. Hook off means the method below is refused
with `off_reason()`, nothing is drawn and no records are written.

**Method.** One gated method, `remote_shell_state`, with a row in `ec-abyss-wire/src/gate.rs`.
Abyss accepts it only from a peer whose `/proc/<pid>/exe` is the installed `apotheosis`
binary (ADR 0094 style admission by executable path) and whose uid is the owner's; the
gateway and every other peer are refused. The payload is a closed enum, not text:
`locked`, `unlocked { remaining_s }`, `attached { remaining_s, views }`, plus a device
label that the compositor treats as data and truncates. No colour, no geometry.

**Binding rule, "no indicator, no shell".** The server must hold a live, accepted
`remote_shell_state` channel to abyss before it grants a lease, and it drops the lease if
abyss closes the channel or refuses a report. If the hook is off or the compositor is
absent (a nested dev backend that lacks it, a different compositor), the answer is no
shell, never "shell without a light". Only a state report the compositor has accepted may
precede a grant.

**Drawing.** Abyss draws a trusted surface on every output from each backend, as the
capture eye is, whenever the state is not `locked`. It shows two states so the owner can
tell "a shell could be opened right now" from "someone is in it": `unlocked` (rim only)
and `attached` (filled), with the remaining time. The exact glyph, its placement and the
remaining-time presentation are a visual task for `docs/STYLE.md` and are settled in the
implementation PR, not here. It follows the Apple-glass rules already in the repo: a
brighter fill and a crisp rim for emphasis, never a halo or glow.

**Config.** `ui.remote-shell-indicator-color` in `abyss.kdl`, Abyss-owned and live, like
`ui.capture-indicator-color`. The default is distinct from the capture red. Alpha is forced
opaque so it cannot be configured to invisibility, and `docs/CONFIG.md` is regenerated from
the schema.

**Event.** The control socket emits a `remote_shell` event (`EventKind` in `ec-ipc`) with
the same closed payload, so a bar widget can show the countdown later. That widget is a
convenience; the compositor surface is the signal.

**Audit.** A new builder in `audit/mod.rs`, gated on `remote-shell`, not `agents`, records
`connect`, `disconnect`, `lease-granted`, `lease-extended`, `lease-expired` and
`lease-revoked` with a device label and times. It has no field that can carry input,
output or clipboard content or a password (the `SecretRecord` shape in
`ec-brokerd/src/audit.rs`). Because only the compositor, agentd and brokerd may write to
policyd, the builder lives in abyss and fires from the accepted state reports.

## Consequences
- The trusted indicator is TCB-adjacent: `gate.rs`, `audit/` and the compositor drawing
  stay with the main session with a line-by-line owner review (F-07 §4). Only the colour
  pass may go to a frontend agent.
- The hook set grows by one, which is a host change with its own review, as ADR 0066 says.
- A new `ui.*` key needs the config schema, the generated config doc and an entry in
  `docs/STYLE.md`.
- The remote shell is unavailable on any session without the hook, including nested dev
  sessions that do not carry it. That is deliberate.
- We owe: gate-table tests (wrong exe refused, hook off refused), a lease-refused-without-
  channel test in the server, a backend draw test per backend, the config-doc test, and an
  audit test that no field can carry content.

## Revisit when
- Active-grant-driven capture indication (ADR 0097) lands, and the two indicators should
  share one mechanism.
- ADR 0098 is accepted and the Apotheosis server can be admitted by something stronger
  than its executable path.
- Owners ask for the indicator to be per-output, or to name the device in the surface.
