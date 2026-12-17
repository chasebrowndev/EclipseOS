# ec-greeter — login screen customisation

Read the root `CLAUDE.md` first. Governing spec: ADR 0089, D-01 §3.5, §4.1.

- **TCB.** `ec-greeter-apply` runs as root under polkit, and `ec-greeter-run`
  stands between greetd and the only way to log in.
- `ec-greeter-apply` writes only what it serialised or encoded itself. It never
  parses a PNG from a user and never copies input bytes to disk.
- `ec-greeter-run` runs `ec-greeter-ui` and leaves a marker if it fails; `ec-greeter-session`
  (packaging/bin) then runs `ec-greeter-tty`, the text login (ADR 0126, amendment 2026-12-15;
  regreet is gone). The text login logs and echoes nothing typed.
- No dependency on a desktop crate or `ec-ui`: this package has no edge to the
  desktop packages, so removing one cannot take the login screen with it.
- `Settings::parse` checks a layout's shape with `ec_layout::validate_shape`, so a file may
  leave out the account picker. Whether it may (one account) is the greeter-ui's call, with the
  account count from its own list (`ec_layout::validate_for`). A tile's optional look word is
  parsed by `ec_layout::Tile::from_value`; an unknown look fails the whole file.
- `sessions` (ADR 0126, amendment 2026-12-04) is the only source of a session's launch
  command for the greeter's picker. It reads root-owned desktop files in
  `/usr/share/wayland-sessions` only: no link, no argument, no field code, no metacharacter,
  no group- or other-writable file, a size and count cap. A file that fails any check
  drops that one entry. Nothing else may supply a command.
