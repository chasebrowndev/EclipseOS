# 0140 — Cancellable update download: the helper's second verb, `staged`
Status: proposed
Date: 2026-12-11
Deciders: chase (owner), Claude (advisory)

ADR 0085 says that if the update helper needs a second shape, write a new ADR
rather than add an option. This is that ADR. It widens `ec-update-apply` from
one verb to a closed set of two, which is a privilege change and needs the
owner's line-by-line review (F-07 §4).

## Context
Settings > Overview now shows the pending release and runs "Update & reboot"
(ADR 0085's apply path). The owner wants a Cancel button while the update is
downloading. Today there is none: the upgrade runs as root through
`pkexec /usr/lib/eclipse/ec-update-apply all` (`pacman -Syu --noconfirm`), the
unprivileged client cannot signal a root child, and the only stop is the
timeout's SIGKILL of the process group, which fails with EPERM once polkit has
authenticated (reasoned, not run). Interrupting pacman mid-transaction can leave
a half-upgraded system or a stale lock, so a cancel must never reach the
install.

## Options
1. **Cancel anytime** (SIGINT/SIGTERM through the helper). Rejected: a
   mid-transaction interrupt is the failure this ADR exists to avoid.
2. **No cancel.** The Confirm step is the only safeguard. Safe, but the owner
   asked for Cancel.
3. **Two phases, cancellable until the second begins.** Chosen.

## Decision
The helper gains a second verb, `staged`. Its argv set is closed to
`{all, staged}`; anything else exits 2, and no options, package names or
pass-through arguments are added. `staged` is one pkexec (one polkit prompt) in
two phases, announced on stdout as their own lines:

- `ec-update-phase: download`: `pacman -Syuw --noconfirm`. Refreshes the sync
  databases and downloads; installs nothing.
- `ec-update-phase: install`: `pacman -Su --noconfirm` on the downloaded set.

During the download phase the helper reads its stdin. A line `cancel`, or EOF
(the caller closed the pipe or died), stops pacman with SIGTERM; the helper
prints `ec-update-phase: cancelled` and exits 3. Before `install` is printed the
reader is killed and pacman gets stdin from `/dev/null`, so nothing the caller
sends can interrupt a transaction. A cancel that lands before that decision
point is honoured even if the download had just finished; one that lands after
it is ignored.

The client never signals a root process. `Handle::cancel()` is accepted only
while the helper has announced `download`; `Event::Cancelled` is emitted only
when the helper confirms (marker plus exit 3). `Event::Phase` tells the UI when
Cancel may be shown. Power runs only on exit 0 of the install phase; a
cancelled or failed run never powers. `all` is kept unchanged but the client no
longer sends it.

## Consequences
- `Update & reboot` shows a Cancel button only while downloading, in the
  Settings Overview. The taskbar widget never offers it.
- A cancelled download leaves the sync databases refreshed (`-Sy` already ran)
  while installed packages are unchanged. A later bare `pacman -S pkg` is then
  the classic partial-upgrade hazard. Open: snapshot and restore
  `/var/lib/pacman/sync` on cancel (adds root file operations; owner decision).
- Owed: owner review of `packaging/bin/ec-update-apply`; a run of both verbs,
  including a cancel during download and SIGTERM on real pacman, on a disposable
  VM (the helper test uses a fake pacman); confirming pkexec passes stdin
  through. The polkit policy is unchanged: it keys on the exec path only.
- `packaging/test/update-apply.sh` is added to the gate.
- Known, not fixed here: the 45-minute timeout's `killpg` cannot signal a root
  child after authentication, so a hung update can block until pacman exits.

## Revisit when
- The helper needs a third verb or any argument.
- Real pacman does not release `db.lck` and partial files on SIGTERM.
- The sync-database drift after a cancel proves to bite.
