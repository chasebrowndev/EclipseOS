# 0143 — Apotheosis is the default terminal; M31 preconditions waived in part
Status: proposed
Date: 2026-12-29
Deciders: chase (owner), Claude (advisory)

## Context
T-24 §5 gates the default-terminal switch on: a clean W6 parity audit for every R1
`must`, green M31 budgets, every T-18 §11 fuzz target with seeds and a CI smoke run,
the T-20 Orca checklist, and a one-week owner dogfood. Some are owner-only or need
equipment and elapsed time.

## Options
1. Hold the switch until every precondition is met.
2. Switch now, waive the preconditions the owner cannot run, and record them.

## Decision
Option 2. The owner waived the formal preconditions they cannot run themselves. A
waiver is not a pass:

| Precondition | State at the switch |
|---|---|
| T-20 Orca checklist | not run; left to the owner as a manual pass |
| One-week dogfood (M18) | waived, not recorded |
| `vttest` manual checklist (class M) | waived, not run |
| Class-M measurements (`LAT-PHOTON`, `PWR-SCROLL`, peer comparisons) | waived, not measured |
| W6 audit, CI budgets, fuzz targets | not waived; see `docs/STATUS.md` |

`foot` leaves `eclipseos-meta` and stays an optional dependency for one release.

## Consequences
Rollback while `foot` is installed is user config only (T-24 §5). The shell-guard
policy rule now names Apotheosis (ADR 0117). Machines without a GPU driver render
the terminal on `vulkan-swrast`.

## Revisit when
The Orca pass or daily use finds a blocking defect.
