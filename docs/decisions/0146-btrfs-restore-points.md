# 0146 — Restore points: a btrfs snapshot before every update, on by default, opt-out
Status: proposed
Date: 2027-01-02
Deciders: chase (owner), Claude (advisory)

## Context
M7 asks for one-step rollback. What exists is ADR 0101: a pacman hook keeps the
previous `ec-abyss`, the login screen offers "Abyss (previous)", and the greeter
falls back by itself. ADR 0101 says plainly what it does not cover: the kernel,
firmware, mesa, NVIDIA/DKMS, library soname bumps and every other package. It
names this ADR's route (its Option 1) as the real answer once the installer
gains btrfs, and calls itself insurance until D-04 exists. D-04 has no document;
this ADR is the rollback half of it.

What the installer lays down today (`installer/crates/ec-setup-helper/src/stages.rs`):
one GPT disk, a 1 GiB FAT ESP at `/boot` holding Limine, the kernels and the
initramfs images, and the rest as **ext4** root, optionally inside LUKS2 (ADR
0141, root only; Limine cannot read LUKS). Secure Boot (ADR 0144) hashes every
file `limine.conf` names and re-seals on any change.

The owner's decision (2027-01-02, his words): "Yeah snapshots sounds good, just
make sure people can opt out and make sure they arent crazy on disk, so like,
keep it efficient and optimal." Project rule: prefer a crate over a system
package dependency.

Facts that shape the design:
- LUKS2 sits under the filesystem, so btrfs inside the existing LUKS2 volume is
  the same layout change with or without encryption. ADR 0141 is unaffected.
- The ESP is FAT and outside any snapshot. A snapshot restores
  `/usr/lib/modules/<ver>`, but the kernel and initramfs Limine loads live on the
  ESP. Rolling back across a kernel update therefore needs the older kernel and
  initramfs on the ESP, or the restored system boots a kernel with no modules.
- Arch's kernel packages also install the image inside the root filesystem, at
  `/usr/lib/modules/<ver>/vmlinuz`. A snapshot therefore carries its own kernel;
  only the ESP copy and its initramfs have to be kept or rebuilt.
- Snapshots are copy-on-write: a new one costs almost nothing, and then grows by
  the size of every block later changed or deleted in the live root. In practice
  a restore point costs about the size of the updates applied after it.
- btrfs quota groups give exact per-snapshot sizes but slow every write and
  every snapshot delete. Not used.

## Options
1. **Keep ext4, add "undo last update" by reinstalling the previous package
   versions from pacman's cache.** Works on existing installs with no installer
   change. Arch does not support partial downgrades; the cache can be cleaned;
   some upgrades (a database or config migration) do not reverse. Rejected as the
   M7 mechanism; ADR 0101 stays as the ext4 fallback.
2. **btrfs root with a read-only snapshot before each update**, a boot entry per
   restore point, restore from the boot menu or Settings. Whole-system rollback,
   including kernel and drivers, in one step. Needs the installer change, our own
   small snapshot tool, and an ESP budget. Existing ext4 installs get it only
   after a reinstall. **Chosen.**
3. **A/B system images.** Most robust; replaces pacman's update model. That is a
   different distribution, not a milestone. Rejected.

Within option 2, the tool: snapper plus limine-snapper-sync (AUR) was weighed.
Both are system packages, snapper brings its own config and timeline model
(hourly snapshots) this design does not want, and limine-snapper-sync is not in
the official repositories. A small Rust tool that calls the btrfs snapshot and
delete ioctls directly keeps the runtime dependency at zero; `btrfs-progs` is
needed only on the install medium, for `mkfs.btrfs`.

## Decision

### Layout (new installs)
Root becomes btrfs, inside LUKS2 when encryption is ticked. Mounted with
`compress=zstd:1,noatime`. Subvolumes:

| Subvolume | Mounted at | Rolled back? | Why |
|---|---|---|---|
| `@` | `/` | yes | the system |
| `@home` | `/home` | **no** | user files never go back in time |
| `@log` | `/var/log` | no | the log of what broke survives the rollback |
| `@pkg` | `/var/cache/pacman/pkg` | no | the cache is not duplicated into every snapshot |
| `@snapshots` | `/.snapshots` | — | restore points live here |

The ESP stays FAT, 1 GiB, unchanged.

### When a restore point is taken
A pacman `PreTransaction` hook fires on any upgrade, install or removal that
touches the system, like ADR 0101's keep hook, so the Settings update button and
a hand-typed `pacman -Syu` are both covered. It takes one **read-only** snapshot
of `@` named by time and the pending transaction. Only pre-update snapshots: no
post-update snapshot (it would double the count for no restore value) and no
timeline snapshots.

### How many, and how big (the "lean" rule)
- **At most 3 restore points**, plus **1 last-known-good** (the newest restore
  point taken while a normal session, not a recovery boot, was running; the same
  "only a proven build replaces the fallback" rule as ADR 0101). Four at most.
  The oldest unpinned one is deleted when a fourth would be taken.
- **Free-space floor:** before taking a restore point, delete the oldest
  unpinned ones until free space is at least 10 % of the filesystem or 5 GiB,
  whichever is smaller. If the floor still is not met, **the update waits**: the
  hook aborts the transaction before pacman changes a file, as ADR 0101's keep
  hook does. An update never runs without a restore point while restore points
  are on (owner, 2027-01-02).
- **Making room in one tap.** When an update waits for space, Settings → Updates
  (and the update notification) says how much is needed and offers one button
  per item, each showing what it frees:
  - **Empty the Trash** (the user's own, no root).
  - **Clear app caches** (`~/.cache`, no root).
  - **Remove old downloaded updates**: pacman's cache, keeping the installed
    version of each package (root, through the `ec-update-apply` verb below).
  - **Shrink old system logs** to a fixed size (root, same verb).
  - **Delete older restore points**, leaving only last-known-good.
  After any of them the update retries by itself if the floor is met. None of
  them touches `/home` beyond the Trash and `~/.cache`.
- **When the waiting update is a security fix, say so loudly** (owner,
  2027-01-02: "if its a security fix we should be more uh, expressive, about
  it"). Before it waits, the update check marks which pending packages fix a
  published vulnerability: Arch packages against Arch's security tracker (the
  data `arch-audit` reads, fetched directly, no new package), EclipseOS packages
  by a flag in the release's own metadata. If any does:
  - The notification is a distinct, higher-urgency kind: titled as a security
    fix, naming the affected package and what the flaw allows in one plain
    sentence taken from the advisory (for example "lets a website run code on
    this computer"), and saying it cannot install until space is freed.
  - It does not time out or auto-dismiss. It stays in the notification list and
    as a badge on the bar's power/update button until the fix installs.
  - Opening it lands on Settings → Updates with the space buttons first, the
    amount still needed on top, and the rest of the page below them.
  - Ordinary updates keep the quiet wording and normal notification.
- **Proposed, awaiting owner approval: "Install this security fix without a
  restore point".** A one-time button on that same page, shown only when the
  waiting update includes a security fix and space cannot be freed. It runs that
  one update with the snapshot skipped, says plainly that this update cannot be
  undone, and leaves restore points on for every later update. Not part of the
  decision until the owner says yes.
- **Ways past the wait.** Turning restore points off in Settings lets updates run
  without one, as for anyone who opted out. A hand-typed update can skip the
  snapshot once with an environment override, as ADR 0101's
  `EC_ABYSS_KEEP=skip` does; the Settings path has no override.
- No age limit: an idle machine keeps its last three, which cost nothing until
  updates change the files under them.
- Expected cost: about the size of the updates applied since the oldest kept
  restore point, after zstd compression. Settings shows the real figure on
  request (computed on demand, not tracked continuously).

### Kernels on the ESP
- The installed `linux` and `linux-lts` sets stay as they are.
- A restore point gets its own ESP kernel set **only if the update it precedes
  changes a kernel package**. Restore points that share a kernel version share
  one set. Kernel images are copied from the snapshot's own
  `/usr/lib/modules/<ver>/vmlinuz`; the initramfs is built from the snapshot.
- **At most 2 kept kernel sets** beyond the installed ones, and the ESP stays
  under **700 MiB used** (300 MiB headroom). A restore point whose kernel set
  would break either limit gets no boot-menu entry; it is still restorable from
  Settings, which rebuilds its kernel set at restore time from the snapshot.
  Fallback initramfs images are not kept for restore points.
- Every boot entry the tool adds goes through `eclipseos-sb-seal` (ADR 0144)
  like any other change to `limine.conf`. Sealing failure removes the entry it
  added and keeps the old config, as `ec-boot-apply` does.
- The kernel-set sizes are estimates until measured on the ISO; the 700 MiB cap
  is the rule, and the number of kept sets follows from it.

### Restoring
Two routes, one result.
- **Boot menu** (the system does not reach a desktop). Limine lists "EclipseOS
  before the update of <date>" for each restore point that has a kernel set. It
  boots the read-only snapshot with a throwaway overlay on top
  (`systemd.volatile=overlay`, handled by the systemd-based initramfs ADR 0141
  already uses), so nothing is written into the restore point by looking at it.
  Settings, in that session, offers **Keep this version**.
- **Settings** (the desktop works, something else broke). Settings → Updates
  lists restore points with date, what the update changed, and **Go back to
  this**.
- Either way the privileged step is a new verb on ADR 0085's `ec-update-apply`
  (as ADR 0140 added `staged`), not a new root entry point: the current `@` is
  renamed `@broken-<date>`, a writable snapshot of the chosen restore point
  becomes `@`, its kernel set is put in place and sealed, and the machine
  restarts. `@broken-<date>` is kept until the next update, then deleted by the
  normal count rule, so the failure can still be looked at.
- The same verb does the two root cleanups offered when an update waits for
  space (old downloaded updates, old logs), each with a fixed action and no
  path or size argument from the caller.

### Opt-out
- **Installer:** the Disk step has "Keep a restore point before each update",
  ticked by default. Unticked, the layout is still btrfs (it costs nothing), but
  the hook is off, so it can be turned on later.
- **Settings → Updates:** a **Restore points** switch, and **Delete all restore
  points**. Off deletes nothing until asked, and takes no new ones.
- Both write one config value; Settings and the text file stay in sync (M2).

### What stays on ADR 0101
Machines installed on ext4 (every install so far) keep ADR 0101's previous
compositor and show no restore-point settings. An archinstall btrfs install
through `eclipseos-postinstall.sh` is out of scope until that path is tested
(KNOWNBUGS). ADR 0101's keep hook stays on btrfs installs too: it is the
one-click fallback when only the compositor broke.

## Consequences
- M7's one-step rollback becomes real for new installs: kernel, drivers and every
  package go back together. Existing installs, including the owner's machines,
  need a reinstall to get it.
- A disk too full for a restore point now holds back every update, security
  fixes included, until space is freed or restore points are turned off. The
  one-tap buttons and the notification exist so that this is a minute's fix.
- `/home`, logs and the package cache are never rolled back. A restored system
  reads config written by a newer build; ADR 0064 already makes an old build
  drop nodes it does not know.
- The ESP now changes on kernel updates in one more way, so every path that
  writes it must keep sealing (ADR 0144).
- New code: the snapshot tool (Rust, btrfs ioctls, no btrfs-progs at runtime),
  the pacman hook, the `ec-update-apply` verb, the installer layout and Disk-step
  tick, the Settings page. The hook and the verb run as root: owner review.
- `btrfs-progs` joins the install medium's package list, for `mkfs.btrfs` only.
- We owe: a QEMU test through `packaging/iso/test` (install, update across a
  kernel bump, break the session, restore from the boot menu and from Settings,
  with and without encryption and Secure Boot); measured kernel-set sizes; an
  update to D-01 §2 and §4 and to ADR 0101's "Revisit when" in the change that
  lands this.

## Revisit when
- Measured ESP use says 2 kept kernel sets do not fit in 700 MiB, or leave far
  more room than that.
- Limine gains LUKS or btrfs support, which would let kernels live inside the
  snapshots.
- A user reports restore points filling a disk despite the floor.

## Owner decisions
- Opt-out, on by default: owner, 2027-01-02 ("make sure people can opt out").
- Nearly full disk: block the update and offer one-tap cleanup buttons. Owner,
  2027-01-02 ("Block the update, but also offer some easy buttons to clear stuff
  like trash and cache").
- A held-back security fix gets a loud, persistent, clearly labelled
  notification: owner, 2027-01-02.
- Still open: the one-time "install this security fix without a restore point"
  button.
- Counts (3 + 1) and the 700 MiB ESP cap: accepted on the advisory
  recommendation, owner, 2027-01-02.
