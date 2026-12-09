# apoth-web — the terminal core as a wasm module for the remote-shell page

Read the root `CLAUDE.md` first. ADR 0133. Spec: `docs/decisions/0133-remote-shell-addon.md`.

- **Not TCB.** It renders what a lease already allows; it holds no authority.
- **Same behaviour as native or it is a bug.** `tests/differential.rs` runs every
  `apoth-testkit` fixture through the wasm, in-process under `wasmi` (a pure-Rust interpreter,
  dev-dependency only, `portable-dispatch`), and diffs it against `apoth-term`. It must not be
  weakened to make a case pass; list a case as skipped, with the reason, instead.
- **Plain C ABI, no JS glue, no imports.** Numbers are `u32`/`i32`/`f64` only. The exports are the
  only `unsafe`-flavoured items (`#[unsafe(no_mangle)]` under edition 2024); there are no `unsafe`
  blocks. Bump `ABI_VERSION` when a signature or the read-out layout changes (`render.rs`).
- **No clock of its own.** `std::time::Instant::now()` panics on wasm32; `apoth-term::clock`
  takes the host's `performance.now()` milliseconds instead.
- **No C, no new runtime dependencies.** `ci/lang-rule.sh` must stay green. The one dependency
  is the dev-only `wasmi` in the differential test. Build the module with
  `cargo build --profile web --target wasm32-unknown-unknown -p apoth-web`.
- Images are not rendered (the mux snapshot carries none and the server denies graphics).
