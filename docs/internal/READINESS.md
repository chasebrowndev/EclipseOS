# Readiness checklist — "ready to daily-drive out of the box"

Verified against the tree on 2026-12-10 (tag `v0.4.3`) by a grep sweep, not by
running anything. "Unclear" means code exists but no record shows it was
exercised. Bug IDs refer to `docs/KNOWNBUGS.md`, which lags the tree.

## Definition (proposed — owner to confirm)

A technical Arch user on AMD graphics can write the ISO, install from `ec-setup`
without a shell, reboot into the greeter, log in, and use the desktop, a browser,
the terminal and one Xwayland app for a week without needing a tty or a fix.
NVIDIA-only (mainframe, gaming included) and the hybrid Intel+NVIDIA laptop are daily-driven by the author. Multi-output and rotated hybrid setups are the open area (see below).

## Blockers for tier 1 (AMD, fresh install)

- [x] **Full graphical install in a VM, recorded** (2026-12-10, `STATUS.md`): passes end to end on the
  2026.11.23 ISO. Still not run on real hardware by the harness, and not on a second ISO build.
- [ ] **btrfs path of `eclipseos-postinstall.sh`.** Logic exists
  (`bf5a2fd3`); never walked, no test references btrfs.
- [ ] **INST-02**: cause found and fixed in the ISO hook (2026-12-10); needs a rebuilt ISO to confirm. INST-01 did not reproduce.
- [ ] **journal error at greeter handoff** (`Failed to restore previous state`, virtio-gpu): open, related to GPU-05.
- [x] **SEC-05**: closed as a decision (2026-12-10): human paste stays unmediated; the agent clipboard check waits for the agent clipboard path. README says so.
- [ ] **SEC-06**: rate, quota and revocation push are done; most policy `defaults` keys run at built-in values (a different value is parsed and logged as not enforced). README says so.
- [x] **SEC-01**: bind allowlist (`d2e1597a`) and password fields skip the IME (ADR 0139); not yet tried with a real IME.
- [ ] **xcursor theme on DRM**: loader written, in review (branch `fix/drm-xcursor-theme`).
- [ ] **Third-party bar over `ext_foreign_toplevel_list`** and **Proton
  mouse-look** (`pointer_constraints`/`relative_pointer`): code present,
  never run against a real client.
- [x] **README and STATUS refresh** (2026-12-10).

## Polish (not blockers, but visible)

- [ ] GLASS-02 (panes not clipped to window rounded mask), GLASS-06 (controls drawing own ground:
  `pick_list` in ec-settings, `list_row`, `prompt_cell`), GLASS-07 (focused rim
  subtle; needs owner look), GLASS-08 (64-pane cap, no test at limit),
  GLASS-09 (ADRs 0081 and 0127 still "proposed").
- [ ] XWL-01: pre-map `_NET_WM_STATE` alone is never read.
- [ ] ZOOM-01 (X11 error log noise), ZOOM-05 (sync request sent, frames not held).
- [ ] ZOOM-02: blank-window cause unverified. (ZOOM-04 closed by the owner 2026-12-10: no recorded compositor crash in months.)

## Hybrid multi-output (author's hybrid laptop is daily-driven; these are the open edges)

- [ ] GPU-03, GPU-04, GPU-05: possible fixes landed (`16ea05ba`, `f5acc18c`)
  but no hardware pass recorded.
- [ ] GPU-07: fixed in code (ADR 0135); laptop confirmation still owed.
- [ ] Installer on Intel and NVIDIA hardware paths: both machines were installed in practice (2026-10-20, 2026-11-02); no automated run.

## Verified done since the docs were written

SEC-01, SEC-03, SEC-04, GLASS-03, GLASS-04 (all but the greeter), GLASS-05 (toasts),
ZOOM-03, GPU-07 (code), most of XWL-01.

## Housekeeping

3 `TODO`s in `ec-abyss/src`, none in `shell/crates`; no `unimplemented!`.
