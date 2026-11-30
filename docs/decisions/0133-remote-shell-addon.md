# 0133 — Remote shell add-on: a phone terminal over Tailscale
Status: proposed
Date: 2026-11-29
Deciders: chase (owner), Claude (advisory)
Amends: ECLIPSEOS_SPECS_APOTHEOSIS T-00 §2 and §3.3, T-21 §3 (attach authority)
Relies on: 0066, 0110, 0116, 0120, 0123; 0134 (the trusted indicator)

## Context
The owner wants a terminal on a phone, iOS first, where there is no Termux and most
native ssh apps cost money. It is opt-in, ships as an add-on (ADR 0066), and attaches to
**persistent** Apotheosis sessions, so a phone browser suspending a tab loses nothing.
An earlier, informal version existed: a pty bridged to a web page, served over Tailscale,
gated by a master password. It had no persistence, no expiry and no visibility on the
host, and its URL was the unabridged MagicDNS name.

What exists: the session daemon and attach protocol (`apotheosis --server`, ADR 0120,
snapshot plus byte-stream tee, ADR 0123), `apoth proxy`, and `apoth-term`/`apoth-vt`/
`apoth-grid`, which are pure Rust. What does not: any web client. T-00 §2 lists "a web or
mobile client" as a non-goal, and T-00 §3.1 and §3.3 make every source file Rust apart
from a closed list of data assets. This ADR amends all three.

Forces:
- A remote shell is the broadest capability this system could hand out. "No ambient
  authority" means reaching the port is never enough.
- The owner's tailnet has other people on it (TailRanch). Tailnet membership is not
  authorization.
- ADR 0098 (proposed) treats same-uid code as untrusted. A gateway running as the owner
  is same-uid.
- KNOWNBUGS records an earlier choice to avoid a third-party account and to keep
  `tailscale` out of every EclipseOS package set.
- `lang-rule.sh` forbids a C-building crate in the graph, which rules out `ring` and
  `aws-lc-rs`, so we cannot terminate TLS ourselves.

## Options
1. **Do not build it.** Native ssh apps work. Several are paid, and "zero install, zero
   cost, any device" is a real use case.
2. **Plain pty-to-websocket bridge** (the old version, or `ttyd`). Small, but it owns its
   own pty, so no persistence, no per-pane authority and no way for the host to see or
   bound it.
3. **Gateway as a thin client of the existing attach protocol, with the lease enforced in
   the Apotheosis server, a compositor-drawn indicator (0134) and a wasm terminal.**
   More work, and every property above is enforced by something other than the gateway.

For the page's terminal: **xterm.js** (mature, but a different parser from the native one,
JS dependencies, a bundler) versus **`apoth-term` compiled to wasm** (identical behaviour
to the native terminal, no JS dependency, but needs a clock shim and bundle-size proof).

## Decision
Option 3, with a wasm terminal, delivered as the `eclipseos-remote-shell` add-on.

**Shape.** Three pieces, all in the apotheosis workspace:
- `apoth-web`: a wasm `cdylib` wrapping `apoth-term` and the mux record codec
  (`apoth-proto`). It is Rust.
- `apoth-gateway` (binary `ec-remote-gateway`): HTTP and WebSocket on **127.0.0.1 only**.
  It serves the page and wasm, authenticates, and bridges WebSocket frames to the mux
  attach socket. It owns no pty and holds no screen state.
- The Apotheosis server gains one more admitted peer kind (below).

**Transport.** Tailscale only. `tailscale serve` terminates HTTPS and proxies to the
loopback port, so we compile no TLS and the page gets a secure context (WebAuthn later,
clipboard, PWA). The add-on does **not** depend on the `tailscale` package and is not in
`eclipseos-meta`; `apoth remote setup` detects Tailscale and otherwise prints a pointer to
Tailscale's own setup documentation. **Tailscale Funnel makes the service public; the
gateway and the setup helper refuse to run while it is on for this port.**

**Authentication.** All of these, in this order, and any failure denies:
1. The connection came through `tailscale serve` (loopback peer, Tailscale identity
   headers present).
2. The device is on an allowlist (`tailscale whois`). The identity header names a
   device; it never authorizes one.
3. A **dedicated master password**, never the login password, set by `apoth remote passwd`
   from a tty. It is verified against an Argon2id hash in a `0600` file under the user
   state directory. Failures are rate-limited and lock out (the `ec-brokerd` TOTP limiter's
   shape: three tries per five minutes).
4. A session cookie (HttpOnly, Secure, SameSite=Strict) bound to the lease. `Host` and
   `Origin` are checked on the WebSocket upgrade.

**Ruling on the password invariant.** `password`-role values are never delivered, logged or
stored (root invariant; ADR 0053, ADR 0088). Following ADR 0088's reading of "delivered"
(to anything except the verifying authority), the master password reaches only the gateway
process, which is the verifier; it is held in zeroizing memory, never logged, and dropped
after the comparison. The stored Argon2id **verifier** is not the password and cannot
recover it. This ruling is limited to the dedicated master password; it does not extend
to the login password, which the gateway never handles.

**Lease, enforced in the server, not the gateway.** After a successful unlock the gateway
asks the Apotheosis server for a lease. The server:
- admits the gateway only as a *leased peer*, identified by the installed
  `ec-remote-gateway` path on the pidfd (T-21 §3 style), on top of the existing
  `SO_PEERCRED` uid and agent/pane-descendant refusals;
- grants at most **3600 s** per grant. `extend` resets it to the cap from now, is accepted
  **only when 900 s or less remain**, and is rate-limited;
- detaches the gateway at expiry. The panes keep running, exactly like any detach;
- lets the lease cover only sessions the owner **shared** (`apoth remote share [SESSION]`)
  plus a dedicated `remote` session the gateway may create. Nothing is visible by default.
  The owner's choice is remembered across restarts: the owner's `Share` message writes
  `$XDG_STATE_HOME/eclipse/remote-shell/shared/<session>` (and unsharing removes it), and the
  server reads it at start. It records only that the owner chose to share; every lease still
  needs the gateway, the indicator and the master password, and the gateway can never write
  it. The `remote` session runs as its own user unit (`ec-remote-session.service`, up at login,
  restarted if it exits) so restarting the gateway never ends an open shell;
- reports lease state to the compositor for the indicator (0134). **If the compositor
  cannot be reached, or refuses the report, the server refuses the lease** ("no indicator,
  no shell").

The page prompts for reauthentication at 15, 10 and 5 minutes remaining. A reauth is the
password again; the gateway then sends `extend`. An unanswered prompt lets the lease run
out and the page shows the locked state. A `apoth remote lock` command revokes immediately.

**Audit.** Lease start and end are written to the journal with a device label only (0134);
a tamper-evident record in the policyd chain is follow-up work (0134 says why). Never
keystrokes, output or clipboard.

**Language and assets.** The wasm module is Rust. The page is a data asset: T-00 §3.3 gains
"the remote-shell page: one HTML file, one CSS file and one hand-written JS loader/canvas
file, together at most 64 KiB, embedded with `include_str!`, reviewed like code, with no
bundler, no npm and no third-party script". Generated glue is not allowed to grow past that
budget; if the wasm build cannot meet it, the budget is raised by an amendment to this ADR,
not silently.

*Amendment (2026-11-29):* the budget is raised from 24 KiB to **64 KiB**. The page shipped at
24.5 KiB with no room left for following the active device or for the animation and visual
polish the owner wants; the rest of the rule (no bundler, no npm, no third-party script,
hand-written, reviewed like code) is unchanged, and it is still an amendment to this ADR, not a
silent overrun.

**Spec amendments made with this ADR.** T-00 §2: "A web or mobile client" becomes "A web
or mobile client, other than the opt-in remote-shell add-on (ADR 0133)". T-00 §3.3 gains the
asset above. T-21 §3 gains the leased-peer paragraph.

## Consequences
- Easier: a phone terminal with real persistence, a short URL (rename the tailnet; install
  the page to the home screen), no new account beyond Tailscale itself, nothing reachable
  from the tailnet alone.
- Harder: Apotheosis grows a second peer kind in `server/auth.rs`, a security review item.
  The wasm build needs a clock-free entry point in `apoth-term` and a wasm job in the gate.
- **Residual risk, stated plainly.** The lease bounds what a gateway *bug* or a *stolen web
  session* can do. It does not defend against a fully compromised same-uid process, which
  can read the verifier hash and attack the gateway directly. That is the ADR 0098 gap, and
  this add-on neither widens nor closes it.
- Forbidden: Funnel exposure; a path that skips any authentication step; the gateway
  holding authority the server does not check; an always-on unlock.
- We owe: lease tests (expiry, extend window, rate limit, wrong peer exe, no compositor),
  native-versus-wasm terminal fixtures, a security probe list, and a real-device iOS test
  before this is called working on iOS.

## Revisit when
- ADR 0098 is accepted (the gateway could move out of the owner's uid and the residual
  risk shrinks).
- The wasm bundle or JS budget cannot be met, in which case the xterm.js option reopens.
- Passkeys are wanted in place of, or beside, the master password.
- Tailscale changes `serve` identity headers or `whois`.
- A second overlay network is requested.
