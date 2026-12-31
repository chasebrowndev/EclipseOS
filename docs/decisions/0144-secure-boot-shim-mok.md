# 0144 — Secure Boot: Microsoft-signed shim, a per-machine key, hash-sealed Limine
Status: proposed
Date: 2026-12-13
Deciders: chase (owner), Claude (advisory)

## Context
EclipseOS asked users to turn Secure Boot off. That is the step where many Linux
installs fail: the user has to find the firmware setup, find the option, and
know to turn it back on afterwards or never. The goal is that nobody visits the
firmware setup, for the install medium and the installed system alike.

Facts that shape the design (each checked, see Verification):
- Firmware trusts Microsoft's UEFI CA, not us. Getting our own bootloader signed
  by Microsoft means a shim submission and review; not a route for this branch.
  The route chosen is to reuse a shim another distribution already got signed.
- Microsoft's 2011 UEFI CA expired on 2026-06-26. Firmware generally keeps
  trusting it, but new shim builds are signed with the 2023 CA only, which
  older firmware has no key for. A shim carrying both signatures boots both.
- shim trusts only what its embedded vendor CA signed, the Machine Owner Key
  (MOK) list, and the firmware db. A fresh PC has none of ours.
- shim 16.1 rejects a second stage with no `.sbat` section, even when the
  signature verifies. Limine has none.
- Limine's own Secure Boot model is not the firmware's: with a signed image and
  a BLAKE2B hash of `limine.conf` enrolled into it, Limine requires every file
  the config names to carry a BLAKE2B hash and panics on a mismatch. It does not
  call shim to verify the kernel.
- Arch's kernel does not lock down under Secure Boot
  (`CONFIG_LOCK_DOWN_IN_EFI_SECURE_BOOT` is unset). It has the machine keyring
  (`CONFIG_INTEGRITY_MACHINE_KEYRING=y`), so a module signed with an enrolled MOK
  key is accepted when the user also trusts the MOK list.

## Options
1. **Installed system only; users turn Secure Boot off to install.** Smallest.
   Keeps the failure this exists to remove. Rejected by the owner.
2. **A project-wide signing key held by the owner**, CI signing Limine and the
   kernel. The NVIDIA modules are built by DKMS on the machine, so each machine
   needs its own key anyway: two keys and a private key to guard, for no gain.
3. **Per-machine key (MOK), enrolled once through shim's MokManager**, with the
   install medium booting a distribution-signed chain that needs no enrollment.

## Decision
Option 3.

**Shim.** Fedora's `shim-x64` 16.1-7, repackaged as `eclipseos-shim`
(`packaging/pkg/eclipseos-shim`) with a pinned checksum. It carries both the
Microsoft UEFI CA 2011 and CA 2023 signatures; the PKGBUILD's `check()` refuses
a bump that loses either. Debian's `shim-signed` 1.51 (shim 16.1) is dual-signed
too; Ubuntu's 1.59 (shim 15.8) is 2011-only. Fedora was chosen because it ships
shim, MokManager and the fallback in one release and tracks upstream fastest.
Consequence of any shim: its embedded vendor CA is trusted without enrollment,
so Fedora-signed binaries also boot here. The install medium uses exactly that.

**Install medium.** The UEFI boot files are Fedora's signed shim, GRUB and kernel
(`eclipseos-live-boot`), so the medium boots with Secure Boot on and nothing
enrolled. `build-iso.sh` puts `packaging/iso/tools/grub-mkstandalone` first on
`PATH`; mkarchiso's `uefi.grub` mode calls it and gets the signed chain instead
of a GRUB built here. Initramfs and squashfs are not verified by Secure Boot and
stay ours. The medium runs Fedora's kernel (locked down, so no NVIDIA module
there; nouveau, amdgpu and i915 are Fedora's and signed). BIOS boot keeps
syslinux and Arch's kernel. GRUB's config uses built-in commands only: a signed
GRUB refuses `insmod`, and Fedora's has no `probe`.

**Installed system.** `eclipseos-secureboot` (`packaging/secureboot`):
- `eclipseos-sb-keygen` makes an RSA-3072 code-signing leaf, root-only in
  `/var/lib/eclipseos/secureboot`, and points DKMS at it. The installer runs it
  *before* pacstrap so the NVIDIA module is signed when DKMS builds it.
- `eclipseos-sb-seal` puts shim at `/EFI/BOOT/BOOTX64.EFI` with MokManager
  beside it, signs the kernels, appends a BLAKE2B hash to every `path:` and
  `module_path:` in `limine.conf`, adds a `.sbat` section to Limine, enrolls the
  config hash into it and signs it with the machine key. Idempotent; fails closed
  on a path it cannot hash.
- It runs from a mkinitcpio post hook (every initramfs written, by any route)
  and a pacman hook (Limine, shim or microcode changes).
- `eclipseos-sb-enroll` queues the key with `mokutil --import` and a random
  8-character password (lowercase letters and digits, no look-alikes). The
  installer shows it on its last screen; MokManager asks for it on the first
  start. One screen, once. The kernel's trust of the MOK list is a second
  MokManager step and is not queued: nothing needs it until lockdown is on.

**Key custody.** Per machine, root-only, on the installed disk (inside the LUKS
volume once disk encryption lands). Nothing in the repo or on the medium holds a
private key. TPM sealing is a later option.

## Consequences
- Secure Boot stays on from the stick through the installed system; there is one
  MokManager screen on first start, with a code the installer displays.
- A stale hash is a boot failure by design. Anything that changes a file Limine
  loads must run the seal step; the hooks do, and the install medium boots under
  Secure Boot, so `arch-chroot` plus `eclipseos-sb-seal` is the rescue. The two
  renames that publish a new config and stub are not atomic; a power cut between
  them leaves a mismatch the rescue repairs.
- `ec-boot-apply` (the startup settings) re-seals after editing `limine.conf`,
  and restores the old text if sealing fails.
- The old `95-limine-esp.hook` (copied Limine over `BOOTX64.EFI`) is gone: it
  would overwrite shim.
- The medium grows by Fedora's kernel and modules (~165 MB packaged).
- Under Secure Boot Limine drops its config editor, and the medium's UEFI shell
  and Memtest86+ entries are removed (both unsigned).
- Without lockdown a root user can still load unsigned modules on the installed
  system; Secure Boot protects the boot chain up to the kernel. Enabling
  `lockdown=integrity` also needs the MOK trust step and disables hibernation.
- We owe: a hardware test on real firmware (see below), `eclipseos-sb-setup` for
  machines installed before this, and a shim bump procedure.

## Verification
Software Secure Boot (QEMU + OVMF with Microsoft's keys, 2011-only and 2023-only
db variants), `packaging/test/secureboot-ovmf.sh`: the installed chain boots and
the key reaches the kernel's machine keyring; an initramfs changed after sealing
is refused by Limine; a Limine signed by an unenrolled key is refused by shim;
the medium boots from CD and USB-style disk with no enrollment, lockdown on.
`packaging/test/secureboot-seal.sh` covers the seal step and runs in the gate.
Not exercised: a real MokManager enrollment (the OVMF test seeds the MOK list),
a real `mokutil --import`, the full mkarchiso build, the live environment under
Fedora's kernel past its first messages, the installer end to end, a DKMS build
of the NVIDIA module, and any physical firmware.

## Revisit when
- Real hardware shows firmware that refuses the Fedora shim or Limine.
- Microsoft's 2011 or 2023 CA is revoked in dbx, or shim's SBAT level revokes
  `limine`.
- Limine gains shim-lock verification, or Arch's kernel enables lockdown under
  Secure Boot.
- EclipseOS gets its own shim signed (then the Fedora trust and the live-boot
  kernel go away).
