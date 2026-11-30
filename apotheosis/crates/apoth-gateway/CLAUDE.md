# apoth-gateway — ec-remote-gateway, the phone terminal's bridge

Read the root `CLAUDE.md` first. The remote-shell add-on (ADR 0066, 0133, 0134). Spec:
`docs/decisions/0133-remote-shell-addon.md`; the attach authority is T-21 §3 "Leased peer".

- **Not TCB, but security-sensitive: main only, never delegated.** `serve.rs` (identity, password,
  relay filter) and `store.rs` (verifier, limiter) get a line-by-line review. The page under `web/`
  is visual work and goes to the frontend agent.
- **It holds no authority.** The Apotheosis server decides: a lease only on a shared session, at
  most 3600 s, extend only in the last 900 s, and only while the compositor accepted the indicator
  report. This process asks; it cannot widen, extend on its own, or hide the indicator.
- **Auth order, every request:** came through `tailscale serve` (identity header, expected `Host`)
  -> login on the allowlist -> master password (Argon2id verifier, 3 tries per 5 minutes, global)
  -> a lease from the server -> the `ec_rs` cookie, valid only while the lease is.
  Tailnet membership is never authorization.
- **The relay drops everything but** Attach, List, Input, Resize, Spawn, Close, Resync, Detach.
  A logged-in page must not be able to share, kill, detach others or touch the lease.
- **Never listens on a network address.** A `0600` unix socket in production (`tailscale serve
  unix:...`), loopback TCP only for `--dev-login` development. It refuses to start while Tailscale
  Funnel is on.
  `setup` never replaces another site on the tailnet name: it serves on 443 only when that is
  free (or already ours), else the first free HTTPS port from 8443, and the host check accepts that
  port (the name must still match exactly).
- **The password** lives in `Zeroizing` memory just long enough to compare, is never logged or
  stored (only the verifier is), and `--dev-login` is development only.
- **No async runtime, no TLS, no C.** `std` threads, hand-written HTTP/1.1 and RFC 6455, pure-Rust
  crypto. `ci/lang-rule.sh` must stay green.
- The page is embedded with `include_str!` and capped at 64 KiB (T-00 §3.3, ADR 0133 amendment). The wasm module is
  read from `--assets` (packaged under `/usr/share/eclipse/remote-shell`).
- Tests: `tests/e2e.rs` runs a real server and this binary; it skips when `apotheosis` is not built
  next to it.
