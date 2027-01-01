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
137 open after the 2027-01-01 re-audit and #567. List and caveats: `docs/STATUS.md`, W6.
All of #567 and #546 is merged.

## Picks from kitty and WezTerm (owner may overrule; details in PRIOR-ART.md)
- `catch_all` (CONFIG-05): any exact binding in the table wins, user or default. Then a
  modified `catch_all`, then a bare one (feature matrix). In a key table a match ends the
  search. Lone modifier presses never match. Neither terminal has a `catch_all` itself.
- Copy-on-select (INPUT-39): `none`, `primary`, `clipboard`, `both`; default `primary`
  (T-05 §5); old booleans still accepted. The two terminals' defaults differ.
- OSC 9;9 (SHELLINTEGRATION-13): honoured. Not an agreement: kitty does, WezTerm does not;
  the feature matrix asks for it. Absolute path, one pair of quotes stripped, last report wins.
- Scrollback limit: exact, as both do. Amend T-02 §4, which allows one page of overshoot.

## Lookup-and-fix waves
- Wave 1: #569 (fonts, render), #570 (terminal), #571 (socket). Done, mostly partial rows.
- Wave 2: #572 (chrome), #573 (config, picks); #574 (navigation).
- Wave 3: #575, #576. #569 to #576 are folded into #567, which now targets main with main merged in.
- Re-audit of the 200 previously unproven rows: workflow run wf_6e4f38a1-87e on the #546 branch (stack merged in). Record the count in STATUS.md.
- Wave 3 (`fix/apoth-w3-{a,b}`): the 49 rows no earlier wave covered. Merged in #567.
- Re-audit run on the #546 tree; next work starts from the table in `docs/STATUS.md`.
