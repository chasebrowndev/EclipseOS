<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# D-03 — Installation media and installer

Status: **written 2026-09-18**, profile built but never run through
`mkarchiso`. Depends on D-01 (written) and D-02 (written, reduced).

Governing specs: Tier 6 D-03. Constrained by D-01 (session and seat model),
D-02 §3 (repository trust), F-05 (licensing).

The medium is a UEFI-only live/install ISO for one machine — a Framework 13
AMD — built on the machine that builds the packages. Like D-02, it is written
for an audience of one, and the places where that shows are named rather than
hidden.

## 1. Derivation

`packaging/iso/` is a copy of upstream archiso's `releng` profile with a rebrand and
two removals. Starting from `releng` rather than `baseline` is deliberate: the
live networking (iwd + `systemd-networkd` + `systemd-resolved`), the `.zlogin`
boot flow, the syslinux/GRUB menus and the mkinitcpio archiso hooks are
all things this project has no reason to reimplement and every reason to keep
matching upstream.

`profiledef.sh` differs only in identity and permissions:

```
iso_name="eclipseos"        install_dir="eclipseos"
iso_label="ECLIPSEOS_YYYYMM"
iso_publisher / iso_application  rebranded
file_permissions:  - choose-mirror, - automated_script
                   + /root/install-eclipseos.sh        0:0:755
                   + /root/eclipseos-packages.txt      0:0:644
```

**Removed from releng:**

- **The `choose-mirror` machinery** — the binary, the script, its unit and the
  wants-symlink, and the `automated_script` hook that ran it. It exists to
  rewrite `/etc/pacman.d/mirrorlist` from a kernel cmdline parameter for people
  installing from a mirror of their choosing over a network they do not control.
  Nothing here needs that, and leaving it in means a boot-time unit editing the
  one file the build-time `[eclipseos]` entry sits beside. `grep -rn
  choose-mirror packaging/iso` is clean, and is the check to re-run after any
  upstream resync.
- **`pacman-init.service.d/`** — the drop-in, not the unit. `pacman-init`
  itself stays: the live medium still needs `pacman-key --init` and
  `--populate archlinux` before it can install anything. The drop-in was the
  `choose-mirror` ordering dependency, and with the mirror chooser gone it
  ordered against a unit that no longer exists.

Everything else under `airootfs/` is releng's, unmodified, plus the two new
`/root/` files.

## 2. Package selection

`packages.x86_64` is written for exactly one laptop (D-01 §2). The
Framework 13 AMD choices and why:

| Package | Why, and what it replaces |
|---|---|
| `amd-ucode` | Installed when `/proc/cpuinfo` says AMD; `intel-ucode` when Intel; neither in a VM. The Limine entry adds it as a `module_path` ahead of the initramfs. Intel is **untested** until the second machine is run. |
| `linux-firmware-amdgpu` | Split out of `linux-firmware` upstream; without it amdgpu does not come up on this generation. Named explicitly rather than relied on as a transitive pull. |
| `vulkan-radeon` + `mesa` + `libva-mesa-driver` | The RADV path. The live medium also carries `vulkan-intel`, `vulkan-nouveau` and `vulkan-swrast`: the live session's panels render through wgpu, and on a GPU with no Vulkan driver it falls back to GL, which drew blank panels on an NVIDIA desktop (2026-10-20). All three are Mesa ICDs that only bind to their own hardware, lavapipe last. `amdvlk` is not installed — two Vulkan ICDs on one system is a loader-ordering problem, not a choice worth offering. |
| Detected GPUs (sysfs) | AMD as above; Intel adds `vulkan-intel` and `intel-media-driver`; NVIDIA Turing or newer (PCI vendor `0x10de`, device id >= `0x1e00`) gets `nvidia-open-dkms`, `nvidia-utils` and `linux-headers` and `linux-lts-headers` (the installer always adds `linux-lts` as a second kernel, D-01 §2), the §2.3 cmdline and `mkinitcpio` arrangement, and an install-time check that the module built for every installed kernel; older NVIDIA uses nouveau/NVK (`vulkan-nouveau`). Owner decision 2026-10-18; see D-01 §2.3. Intel and NVIDIA are detected and installed but **untested**. |
| *(no DKMS on AMD/Intel)* | amdgpu is in-tree. On AMD and Intel there is no out-of-tree module, so there is no `dkms`, no headers package, and **no kernel-upgrade step that can fail after reboot** (the NVIDIA Turing+ path above is the one exception). This is the single biggest reason the target hardware is AMD; it is a property of the install, not a preference. |

Beyond that: disk tooling the installer calls (`gptfdisk`, `dosfstools`,
`e2fsprogs`, `arch-install-scripts`), the D-Bus services the bar consumes
(`networkmanager`, `bluez`, `upower`, `pipewire`/`wireplumber`, `polkit` —
D-01 §1), the greeter set (`greetd`, `greetd-regreet`), Apotheosis, fonts,
and `eclipseos-meta`, which pulls `abyss`, the desktop and `policyd`.

``noto-fonts-cjk` is on the live medium only (the wizard shows language names in their own script); the helper adds it to the target only for a ja/zh/ko locale.

`archinstall` was on the medium as the guided alternative (§4) until v0.5.0, when it left to keep the ISO under GitHub's 2 GiB asset limit; `install-eclipseos.sh` and the graphical installer are the supported routes.

### 2.1 One list, two jobs

`airootfs/root/eclipseos-packages.txt` is `packages.x86_64` minus the
archiso-only entries (`mkinitcpio-archiso`, `mkinitcpio-nfs-utils`, `syslinux`,
`edk2-shell`, `memtest86+-efi`), plus `base-devel`, which paru no longer pulls
in and the live medium does not need. The installer pacstraps that file. The property worth having is that **what you booted is what you install**:
if the live session drives the panel, the installed system has the same set of
packages driving it, and a "works on the ISO, dead after reboot" gap has one
fewer place to live.

## 3. Repository trust at build time

`packaging/iso/pacman.conf` is stock but for one appended repository:

```
[eclipseos]
SigLevel = Optional TrustAll
Server = file:///home/chase/.local/share/eclipseos/repo/x86_64
```

This is the build-time half of the split described in **D-02 §3**, and the
disagreement with the installed system is the design, not an oversight:

- **Here**, `mkarchiso` reads packages this machine built and signed minutes
  earlier, off its own filesystem. The filesystem is the trust boundary.
  Requiring signatures would mean seeding the packaging key into `mkarchiso`'s
  throwaway keyring to verify a claim the path already establishes.
- **On the installed system**, `/etc/pacman.d/eclipseos.conf` (shipped by
  `eclipseos-meta`) points at the `repo-x86_64` GitHub release (D-02) with
  `Required DatabaseRequired`, because there the packages cross a network.

`TrustAll` is therefore scoped to a local path on the build machine and never
reaches the target. The absolute path in it is the one machine-specific string
in the profile; a second build host edits this line.

## 4. The installer

`airootfs/root/install-eclipseos.sh` — about 115 lines, root-only, UEFI-only,
run by hand from the live root shell. Flow:

1. Refuse unless `EUID == 0` and `/sys/firmware/efi` exists.
2. `lsblk` the disks; prompt for the target; **require the disk path typed a
   second time** before anything destructive. Prompt for hostname and username.
3. `sgdisk --zap-all`, then GPT: 1 GiB `ef00` ESP + rest `8304` root.
   `partprobe` and `udevadm settle` before touching the new nodes.
4. `mkfs.fat -F32` / `mkfs.ext4`, mount at `/mnt` and `/mnt/boot`.
   No LUKS, no btrfs subvolumes, no swap — see §6.
5. `pacstrap -K /mnt` from `eclipseos-packages.txt`; `genfstab -U`.
6. Locale (`en_US.UTF-8`), timezone, hostname, `hwclock --systohc`.
7. Append `Include = /etc/pacman.d/eclipseos.conf` to `/mnt/etc/pacman.conf`
   if absent (D-02 §5). The *drop-in* ships in `eclipseos-meta`; the `Include`
   line is added here so that no package edits a file it does not own.
8. In `arch-chroot`: `mkinitcpio -P`; then Limine's stub is copied to
   the ESP's removable fallback path, with a pacman hook to keep it current,
   `useradd -m -G wheel`, a `%wheel` sudoers drop-in at 0440,
   `systemctl enable greetd NetworkManager iwd bluetooth systemd-timesyncd`.
9. A Limine config with `root=UUID=… rw amd_pstate=active`.
   `amd_pstate=active` is on from first boot rather than discovered later.
10. `passwd` for root and the new user, `umount -R /mnt`.

*(amended DA-04, 2026-09-24)* **This script is the fallback installer, not the
primary one.** The primary installer is `ec-setup --install`, a graphical
program in the live session (D-07), which asks these questions and many more
(language, network, profile, mode, components, applications, appearance,
displays, agents) and drives the same steps through the D-07 §6 helper. The
pacstrapped list becomes the D-07 §2.2 setup floor, `eclipseos-base`, installed
from the baked on-medium `[eclipseos]` repository (already the case for the
EclipseOS packages; their official-repo dependencies still need a mirror, see
D-07 §2.2). Specified, not built:
the script is what exists today, and the list is still `eclipseos-meta`.

### 4.1 Why this and not an `archinstall` JSON

`archinstall` supports an unattended config file, which is the obvious answer
and was rejected for a concrete reason: **`archinstall` is not installed on the
build machine, so its JSON schema could not be validated locally.** Shipping an
unverifiable config that is consumed by a tool whose schema moves between
releases is worse than shipping forty lines of `pacstrap` that can be read in
full. `bash -n` passes; it has never been executed end to end, and that is the
next thing that happens to it.

`archinstall` remains on the medium. Anyone who wants the guided installer has
it; this script is the one that produces *this* layout without questions.

### 4.2 No group management

The chroot block creates the user with `-G wheel` and nothing else. No `video`,
no `input`, no `render`, and specifically **no `seat` group — there is no such
group on Arch.** Per **D-01 §5**, a logind session on a seat is the entire
requirement: logind sets the ACL on the DRM and input nodes for whoever owns
the active session, and `seatd`/libseat consume that. Adding legacy groups here
would grant device access *outside* the session — ambient authority, granted at
install time, to a user who might not be the one sitting at the machine. The
absence of those lines is load-bearing; do not "fix" it when a device looks
inaccessible.

### 4.3 Flaky networks and failed attempts

*(amended 2026-10: a pacstrap on a filtered network died with "Operation too
slow" and left a mounted, empty target.)* Both installers (the script and the
D-07 §6 helper) share one behaviour, kept in step by hand:

- **Download settings.** The pacman.conf handed to `pacstrap -C` (and to the
  helper's preflight `pacman` calls) gets `DisableDownloadTimeout` and
  `ParallelDownloads = 3` under `[options]`; any existing setting is replaced.
  The live medium's own `/etc/pacman.conf` is untouched.
- **Mirror order.** The medium ships `airootfs/etc/pacman.d/eclipseos-mirrors`
  (`geo.mirror.pkgbuild.com` first, then a few tier-1 HTTPS mirrors), and the
  build-time `uncomment-mirrors.hook` puts it on top of the uncommented stock
  list. It is staged under its own name because `pacman-mirrorlist` owns
  `mirrorlist`. `reflector`
  is deliberately not on the medium: it fetches the mirror status from
  archlinux.org, which is itself what a filtered network breaks, and rate
  sorting takes minutes.
- **Retries.** A failed pacstrap is classified from its stderr: network/mirror
  (`failed retrieving`, `too slow`, `timed out`, `could not resolve`, a
  checksum mismatch, an "unexpected error" commit), disk full, signature or
  keyring, other. Only the network class is retried, three attempts in all,
  after a 5 s then 10 s backoff. Before each retry the live mirrorlist is
  rotated (first `Server` line moved last) and the target's stray gpg daemons
  are stopped. Packages stay in the target's pacman cache (pacstrap's default)
  so a retry fetches only what is missing. A bad signature, a full disk or an
  unrecognised error is never retried into success; neither is the NVIDIA
  module check, which runs after pacstrap.
- **Messages.** Each class has one actionable line, shown as the failed
  stage's progress message (helper) or printed before a non-zero exit with the
  exact command to run next (script). Only fixed text is shown; pacman's output
  is matched, never echoed into a progress line.
- **Rerun after failure.** The script, once the disk is chosen, unmounts `/mnt`
  (stopping stale gpg daemons first, no lazy unmount) and any other mount from
  that disk. The helper tolerates mounts at or under `/mnt` left by an earlier
  attempt in preflight, and unmounts them after the erase is confirmed and
  before repartitioning; a mount of the disk anywhere else still refuses. A
  failed run unmounts on the way out in both.

Out of scope: checkpoint/resume across reboots, and keeping the package cache
across a fresh run (the disk is repartitioned, the live medium's RAM overlay is
too small to hold the cache).

## 5. greetd on the live medium

*(rewritten with D-07 §2.1, 2026-09-24. Before this, the medium had only a root
shell on tty1 and greetd was not enabled.)*

The medium boots to a session, not a prompt. `airootfs/` carries:

- **`liveuser`**, made at boot by `sysusers.d/liveuser.conf` (uid 1000, no
  groups, no password, no sudoers or wheel entry; D-01 §5). `sysusers` rather
  than a copy of `/etc/group`, which would replace the base file wholesale.
- **`/etc/eclipse/greetd-live.toml`** and a `greetd.service.d/20-live.conf` drop-in pointing greetd at it: the shipped greetd config plus an
  `initial_session` running `abyss-session` as `liveuser`. A different path from the
  package's file, since pacstrap refuses to overwrite an overlay file at the same path: the live medium needs the
  initial session and the installed system must not have it. `display-manager`
  and `default.target` link greetd and `graphical.target`.
- **`/etc/systemd/user/ec-setup-live.service`**, wanted by
  `abyss-session.target` and conditioned on `/run/archiso`. It starts the
  installer. It is the medium's own unit, not a key in any `abyss.kdl`.
- **`/etc/polkit-1/rules.d/50-eclipse-live-install.rules`**, allowing
  `org.eclipse.install.apply` and NetworkManager's
  `settings.modify.system` (the Wi-Fi join in D-07 §4.3) for a local, active
  `liveuser` only.
- **`kernel.yama.ptrace_scope = 1`**, so a same-uid client cannot trace the
  compositor that draws the erase confirmation (D-07 §6).
- **No sshd, no mDNS listener.** `sshd` is not enabled and its `PermitRootLogin`
  drop-in is gone; nothing on the medium listens to the network.
- **NetworkManager** owns networking (D-07 §4 step 3), with iwd as its wifi
  backend so `iwctl` and the fallback script's saved-network carry-over work.

**Look of the live session.** It is the installed system's look, with no live-only
user config. The live `liveuser` has no `~/.config/eclipse/abyss.kdl`: D-07 §5 copies that file to the
new user at Apply, so a blur mode or quality key written there for the medium would
be installed on every machine and fight the graphics profile (the live medium ships no
config of its own for this: `profile "auto"` is the built-in default). Blur is the schema
default (`glass`) and its quality is the auto graphics profile's call, on the medium
as on disk. The wallpaper is the packaged default in `/etc/eclipse/abyss.kdl`
(`/usr/share/backgrounds/eclipseos/eclipse-dark.png`, STYLE.md "Wallpaper"). `ec-setup`
is on the compositor's glass allowlist, so the installer is a glass sheet over that
wallpaper, light or dark with the compositor's scheme.

### 5.1 Graphics profile on the live medium *(added with `decoration.profile`)*

The live session runs on whatever the PC has, often a software rasteriser or a
virtual GPU, and a user must not lag through the installer. The built-in default
is `decoration { profile "auto" }`. The medium ships no file for it:
`/etc/eclipse/abyss.kdl` belongs to `eclipseos-meta`, and a copy in
`airootfs/etc/eclipse/` collides with it when mkarchiso installs the packages. At startup abyss measures the renderer string, RAM, CPU
count, output size and hypervisor hints; a weak PC gets `minimal` or `low`
(blur and animation off or short, no shadows), capable hardware keeps `full`.
`ec-ctl graphics` shows the choice and the reason.

The installed system **inherits `auto`, not the live decision.** The decision is
never written to a file, `decoration.profile` is not on the seed allowlist
(D-07 §5), The
installed system measures its own hardware on every start, so a disk installed
from a VM and booted on real hardware renders accordingly. The installer's last
screen says so.

The root shell moves to **tty2** and stays: root has an empty password, reachable
only from the local console now that sshd is gone. A session that will not start
on some hardware must not strand the user (D-07 §8), and `/root/install-eclipseos.sh`
runs from there.

## 6. Build

```
mkarchiso -v -w /var/tmp/eclipseos-work -o /var/tmp/eclipseos-out packaging/iso
```

Root is required (loop mounts and `mkinitcpio` in a chroot), via `~/bin/ksudo`.
The work directory is under `/var/tmp` rather than `/tmp` because a tmpfs
`/tmp` cannot hold the extracted airootfs. `packaging/repo/build-repo.sh` must have
run first — `mkarchiso` resolves `eclipseos-meta` out of the `file://` repo of
§3, and an empty repo fails as a missing package rather than a missing repo.

## 7. What this does not do

No LUKS (top known gap, deferred to D-04), no swap partition (zram only), no btrfs snapshots, no secure boot enrolment, no unattended
mode, no second target machine. Each is a real gap and each is deferred:
disk encryption and rollback belong with D-04 (update strategy), which is also
where "what happens when an upgrade breaks the session" is answered. D-03's job
ends when a machine boots to the greeter with a signed EclipseOS installed.
