# 0141 — Installer full-disk encryption: root-only LUKS2, opt-in, recovery key
Status: proposed
Date: 2026-12-13
Deciders: chase (owner), Claude (advisory)
Relies on: 0060

## Context
ADR 0060 shipped a whole-disk-erase installer and left LUKS for later. The
installed layout is a 1 GiB ESP mounted at `/boot` (Limine, kernel and
initramfs on it) and one ext4 root. Limine cannot read LUKS, so `/boot` cannot
be encrypted without changing the bootloader.

## Options
1. **Root-only LUKS2**, kernel and initramfs stay on the ESP. Simple, one
   passphrase prompt, works with the current Limine layout. The ESP contents
   are readable offline but hold no secrets.
2. **Encrypted `/boot`** via GRUB. Changes the bootloader; out of scope.
3. **TPM2 auto-unlock** on top of option 1. Needs Secure Boot and measured-boot
   decisions first; deferred.

## Decision
Option 1. LUKS2, argon2id, on the root partition only. Opt-in: one tick under
"More options" on the Disk step, off by default (owner decision). When ticked a
separate Passphrase step (typed twice, 10 characters minimum) follows Disk, and
Review shows a generated recovery key once (160 bits, `XXXX-` groups, no
ambiguous characters) that the user must confirm saving before the install can
start. The recovery key is a second key slot. The initramfs is the systemd one
(`base systemd ... sd-vconsole block sd-encrypt filesystems`), written as a
`mkinitcpio.conf.d` drop-in only when encrypting; the kernel command line is
`rd.luks.name=<luks-uuid>=cryptroot root=/dev/mapper/cryptroot`.

The passphrase and recovery key never leave the wizard except as separate
zeroizing fields of the helper's stdin frame (never part of the plan). `cryptsetup`
receives the passphrase on stdin and the recovery key through an unlinked
memfd (`--new-keyfile=/proc/<pid>/fd/<n>`), never on a command line or on disk.

## Consequences
- The plan language gains `encrypt`, `passphrase`, `recovery_key`; the helper
  refuses secrets without `encrypt` and an encrypted plan without valid ones.
- `ec-setup-helper` is TCB: owner line-by-line review of the new `cryptsetup`
  calls and the memfd path.
- TRIM is not passed through (`rd.luks.options=discard` is off): the discard
  leak is a deliberate trade, so `fstrim.timer` has no effect on the encrypted
  root (it still trims the ESP).
- Hibernate is not set up (no swap in v1).

## Revisit when
Secure Boot / measured boot lands (TPM2 unlock), or Limine gains LUKS support.
