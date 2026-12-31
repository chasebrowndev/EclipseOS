# Parity audit (W6): working notes

Kept so the work survives a lost session. The counts and row tables live in
`docs/STATUS.md` (on `feat/apoth-default-terminal`).

## Branches, in merge order
1. `fix/apoth-m31-blockers` (#543, base main)
2. `fix/apoth-parity-audit` (#554), then `fix/apoth-audit-input` (#562),
   `-render` (#563), `-config` (#564), `-defects` (#565), `-security` (#566)
3. `perf/apoth-lazy-reflow` (#550), merged into `fix/apoth-audit-integrate`
4. Later waves stack on `fix/apoth-audit-integrate`
- `feat/apoth-default-terminal` (#546) is independent and needs the owner's `TCB-Reviewed:`.

## Owner decisions
- `font.map` overrides the font stack (FONTS-03). In #563.
- A profile may loosen local security classes, as the spec says. In #566; only a
  profile the user picked loosens, others only tighten.
- `catch_all` precedence, copy-on-select type, OSC 9;9 cwd, scrollback overshoot:
  do what kitty and WezTerm do where they agree; name each pick in the PR body.

## Open rows
156 of the audit's 200 unproven rows were open or partial after #566.
