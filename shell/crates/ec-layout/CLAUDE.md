# ec-layout — tile layout on a snapped grid

Read the root `CLAUDE.md` first. Governing decision: ADR 0126. **Linked by TCB
(`ec-greeter`), so treat it as TCB-adjacent: line-by-line review.**

- Pure: no iced, no I/O, no dependencies. Keep it that way; a root helper links it.
- A layout is valid or rejected whole. `validate` is the only gate for anything read
  from disk; `place` and `resize` only ever return valid spots.
- `Password` is always required. `Users` is required unless the machine has exactly one
  account (`required_for(accounts)`, ADR 0126 amendment 2026-12-04). The count comes from the
  greeter's own account list, never from a layout file. `validate` and `Layout::remove` are the
  strict rule (Users required) for a caller that does not know the count; `validate_for` and
  `remove_for` take it. `validate_shape` is the file reader's check, without the Users rule.
  The greeter, not the file, decides whether Users may be absent.
- A tile's look (`Tile::variant`, one of its kind's `*Variant` enums) is `None` exactly when its
  kind has no looks. `validate` refuses any other pairing. A look's default is today's; the
  first look a kind lists is its default. Each look has its own `min_size` and `default_size`.
  A look name in a file is one word after the numbers; an unknown one fails the whole text.
- `validate_lock` refuses any kind the lock does not draw (`LOCK_KINDS`). The lock's reader
  still ignores such tiles rather than refusing the file (ADR 0126).
- `Session` and `Account` are optional kinds: never in the default layout, never required.
- `Kind::needs_session` kinds (now playing) must never reach the pre-auth greeter.
- Content-sized kinds (`Kind::is_intrinsic`, now `Battery`) store only `x y`: their `w h` in a
  file or a `Rect` is ignored, `validate`/`place`/`fit` use `Tile::extent(Content)`, and
  `resize` refuses them. `intrinsic` holds the px numbers; the greeter's gauge reads them from here.
