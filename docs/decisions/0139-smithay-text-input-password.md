# 0139 — Password and PIN text inputs never reach the input method
Status: accepted
Date: 2026-12-08
Deciders: chase (owner), Claude (advisory)

## Context
`zwp_text_input_v3` forwards the focused field's surrounding text, content
type and cursor to the active `zwp_input_method_v2`, and the IME sees every
committed keystroke. smithay 0.7.0's text-input handler does this for every
field, including `password` and `pin` purposes. That contradicts the root
invariant that `password`-role values are never delivered (KNOWNBUGS SEC-01).
The input-method bind is already allowlisted (ADR 0094), but a trusted IME
still has no business seeing a password field. The handler is inside smithay,
so the compositor cannot interpose without the vendored copy.

## Options
1. Compositor-side wrapper that drops the IME grab when the purpose is
   secret — racy: the purpose arrives in the same commit as `enable`.
2. A second vendored change (as ADR 0079 did) — a few lines in one file.
3. Leave it — contradicts the invariant.

## Decision
Option 2. `src/wayland/text_input/text_input_handle.rs` remembers the last
content purpose per text input across commits. A commit on a `password` or
`pin` field activates nothing, forwards nothing, and deactivates an input
method an earlier non-secret commit had activated. The change is
`0139-smithay-text-input-password.patch`; `abyss/vendor/README.md` lists it
beside the 0079 change.

## Consequences
An IME cannot compose or predict into password fields (desired). The vendor
copy now carries two changes; both drop when upstream carries them or the pin
moves. Owed: a runtime check with a real IME and a password field.

## Revisit when
Upstream smithay filters secret purposes, or the smithay pin is bumped.
