# ec-ctl — control-socket CLI

Governing spec: COMP-13 §2.3. **Not TCB**: it is an ordinary client of the
control socket and holds no authority of its own — everything it can do, any
process running as the same user can do by writing JSON to the socket. The
gate lives in `abyss` (`abyss/crates/ec-abyss-wire/src/gate.rs`), never here.

- Dependencies: `serde_json`, `libc` (SIGPIPE reset only), `kdl` (only for
  `ec-ctl config migrate`, `src/migrate.rs`) and `ec-ipc` (only for the progress
  feed's wire contract, `src/progress.rs`; `ec-ctl progress` talks to
  `$XDG_RUNTIME_DIR/eclipse/progress.sock`, not to abyss). Argument parsing is hand-rolled; a
  clap dependency on a tool this small is not worth the supply chain.
- SPDX `AGPL-3.0-only` on every file (it is a system tool, not an SDK).
- It must stay thin: no state, no caching, no retries that could mask a
  compositor that is wedged.
- Every verb and flag has a row in `src/table.rs`: help, `help --json`,
  [`docs/EC-CTL.md`](../../../docs/EC-CTL.md) and dispatch all come from it, and
  a flag a row does not list is refused. After editing it:
  `UPDATE_EC_CTL_DOC=1 cargo test -p ec-ctl`.
- `config set` values are typed from the compositor's schema
  (`src/prepare.rs`), never guessed from the word.
