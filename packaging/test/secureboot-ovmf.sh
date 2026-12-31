#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# ADR 0139 end to end, in QEMU with OVMF's Secure Boot firmware. Not part of the
# gate (it needs the built shim and live-boot packages and a few minutes); run it
# after touching anything under packaging/secureboot, packaging/iso/tools or the
# two PKGBUILDs. It uses only the firmware's own Secure Boot logic, so it proves
# the chain verifies; what real firmware does with it is a hardware question.
#
#   packaging/test/secureboot-ovmf.sh PKGDIR
#
# PKGDIR holds eclipseos-shim-*.pkg.tar.zst and eclipseos-live-boot-*.pkg.tar.zst
# (the output of `makepkg` in packaging/pkg/<name>). Needs: qemu-system-x86_64,
# OVMF with the secboot build, virt-fw-vars (python virt-firmware), mtools,
# xorriso, sbsigntools, limine, binutils, openssl, bsdtar. Missing one: SKIP.
#
# It checks, on a firmware whose db trusts only the 2011 CA and again on one that
# trusts only the 2023 CA:
#   installed system  shim -> Limine signed with a machine key (MOK) -> kernel
#                     boots, loads the key into the kernel's machine keyring;
#                     refuses an initramfs changed after sealing; refuses a
#                     Limine signed by a key that was never enrolled.
#   install medium    Fedora-signed GRUB and kernel boot from an El Torito CD and
#                     from a USB-style disk with no key enrolled, lockdown on.
set -euo pipefail

here=$(cd -- "$(dirname -- "$0")" && pwd)
pkgdir=${1:?usage: secureboot-ovmf.sh PKGDIR}
code=${OVMF_CODE:-/usr/share/edk2/x64/OVMF_CODE.secboot.4m.fd}
vars=${OVMF_VARS:-/usr/share/edk2/x64/OVMF_VARS.4m.fd}
fwvars=${VIRT_FW_VARS:-$(command -v virt-fw-vars || true)}

for t in qemu-system-x86_64 mformat mcopy xorriso sbsign sbverify sbattach limine objcopy openssl bsdtar b2sum python3; do
  command -v "$t" >/dev/null || { echo "SKIP: $t not installed"; exit 0; }
done
[ -n "$fwvars" ] || { echo "SKIP: virt-fw-vars not found (pip install virt-firmware, or set VIRT_FW_VARS)"; exit 0; }
[ -f "$code" ] && [ -f "$vars" ] || { echo "SKIP: no OVMF secboot firmware"; exit 0; }
shim_pkg=$(ls "$pkgdir"/eclipseos-shim-*.pkg.tar.zst 2>/dev/null | head -n1 || true)
live_pkg=$(ls "$pkgdir"/eclipseos-live-boot-*.pkg.tar.zst 2>/dev/null | head -n1 || true)
[ -n "$shim_pkg" ] && [ -n "$live_pkg" ] || { echo "SKIP: need eclipseos-shim and eclipseos-live-boot packages in $pkgdir"; exit 0; }
host_kernel=$(ls /usr/lib/modules/*/vmlinuz 2>/dev/null | head -n1 || true)
[ -n "$host_kernel" ] || { echo "SKIP: no host kernel to boot"; exit 0; }

tmp=$(mktemp -d)
# KEEP=1 leaves the logs and images behind for looking at.
trap '[ -n "${KEEP:-}" ] && echo "kept: $tmp" || rm -rf "$tmp"' EXIT
pass=0 fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
no() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
# strip terminal escapes so greps see the text
clean() { tr -d '\033\r' <"$1" | sed 's/\[[0-9;]*[A-Za-z]//g'; }
# (cleaned to a file first: `grep -q` exits at the first match, and with pipefail
# the writer's SIGPIPE would turn that match into a failure)
has() { clean "$1" >"$1.txt"; grep -aqi -- "$2" "$1.txt"; }

root="$tmp/root"; mkdir -p "$root"
bsdtar -xf "$shim_pkg" -C "$root"
bsdtar -xf "$live_pkg" -C "$root" --exclude='usr/lib/modules/*/kernel'
live_kernel=$(ls "$root"/usr/lib/modules/*/vmlinuz | head -n1)

# Firmware variable stores: a generated PK/KEK plus Microsoft's db, old or new.
for v in uefi11 uefi23; do
  "$fwvars" -i "$vars" -o "$tmp/vars-$v.fd" --enroll-generate test-pk \
    --microsoft-db "$v" --microsoft-kek all --secure-boot >/dev/null 2>&1
done

# boot VARS LOG SECS DEVICE-ARGS...   (a pid it started is the only thing it kills)
boot() {
  local v=$1 log=$2 secs=$3; shift 3
  cp "$v" "$log.vars"
  timeout "$secs" qemu-system-x86_64 -machine q35 -m 1024 -no-reboot -nographic \
    -drive if=pflash,format=raw,readonly=on,file="$code" \
    -drive if=pflash,format=raw,file="$log.vars" "$@" \
    -serial file:"$log" -monitor none >/dev/null 2>&1 || true
}
# A MokList entry for a cert, as firmware would hold it after enrollment.
seed_mok() { # CRT VARS-IN VARS-OUT
  python3 -I - "$1" "$tmp/mok.json" <<'PY'
import json, struct, subprocess, sys
der = subprocess.run(["openssl", "x509", "-in", sys.argv[1], "-outform", "DER"], capture_output=True, check=True).stdout
sig = bytes(16) + der
esl = bytes.fromhex("a159c0a5e494a74a87b5ab155c2bf072") + struct.pack("<III", 28 + len(sig), 0, len(sig)) + sig
json.dump({"version": 2, "variables": [
    {"name": "MokList", "guid": "605dab50-e046-4300-abb6-3dd810dd8b23", "attr": 3, "data": esl.hex()},
    {"name": "MokListTrusted", "guid": "605dab50-e046-4300-abb6-3dd810dd8b23", "attr": 3, "data": "01"}]},
    open(sys.argv[2], "w"))
PY
  "$fwvars" -i "$2" -o "$3" --set-json "$tmp/mok.json" >/dev/null 2>&1
}

# An initramfs with nothing in it: the guest panics at "no init", which is as far
# as these tests need it to get (cpio complains about the empty name list).
tiny_initramfs() { { printf 'x\n' | cpio -o -H newc 2>/dev/null || true; } | gzip; }

# ---- installed system ------------------------------------------------------------
sb="$here/../secureboot"
mkesp() { # DIR  -> an ESP tree with the host kernel, an initramfs and a limine.conf
  mkdir -p "$1"
  cp "$host_kernel" "$1/vmlinuz-linux"
  tiny_initramfs >"$1/initramfs-linux.img"
  cat >"$1/limine.conf" <<'CONF'
timeout: 0
serial: yes

/EclipseOS
    protocol: linux
    path: boot():/vmlinuz-linux
    cmdline: console=ttyS0 earlyprintk=serial,ttyS0 panic=1 loglevel=7
    module_path: boot():/initramfs-linux.img
CONF
}
espimg() { rm -f "$2"; mformat -C -i "$2" -F -v ESP -T 262144 ::; mcopy -s -i "$2" "$1"/* ::/; }
export EOS_SB_KEYDIR="$tmp/keys" EOS_SB_SHIM_DIR="$root/usr/share/eclipseos/shim" \
       EOS_SB_LOCK="$tmp/lock" EOS_SB_DKMS_DIR="$tmp/dkms" EOS_SB_HOSTNAME=ovmf
"$sb/eclipseos-sb-keygen"

for v in uefi11 uefi23; do
  export EOS_SB_ESP="$tmp/esp-$v"
  mkesp "$EOS_SB_ESP"
  "$sb/eclipseos-sb-seal" 2>/dev/null
  espimg "$EOS_SB_ESP" "$tmp/esp-$v.img"
  seed_mok "$EOS_SB_KEYDIR/mok.crt" "$tmp/vars-$v.fd" "$tmp/vars-$v-mok.fd"
  boot "$tmp/vars-$v-mok.fd" "$tmp/inst-$v.log" 90 -drive format=raw,file="$tmp/esp-$v.img",if=virtio
  has "$tmp/inst-$v.log" "secureboot: Secure boot enabled\|Secure boot enabled" && has "$tmp/inst-$v.log" "Kernel command line:" \
    && ok "installed: boots on a firmware that trusts only the $v CA" || no "installed: boots on $v"
  has "$tmp/inst-$v.log" "Loaded X.509 cert 'EclipseOS Secure Boot" \
    && ok "installed ($v): the machine key reaches the kernel's keyring" || no "installed ($v): key in keyring"
done

# An initramfs changed after sealing must not boot.
export EOS_SB_ESP="$tmp/esp-uefi23"
printf 'tampered\n' >>"$EOS_SB_ESP/initramfs-linux.img"
espimg "$EOS_SB_ESP" "$tmp/esp-tamper.img"
boot "$tmp/vars-uefi23-mok.fd" "$tmp/tamper.log" 40 -drive format=raw,file="$tmp/esp-tamper.img",if=virtio
if has "$tmp/tamper.log" "PANIC: Blake2b hash" && ! has "$tmp/tamper.log" "Kernel command line:"; then
  ok "installed: a tampered initramfs is refused (Limine's hash check)"; else no "installed: a tampered initramfs is refused"; fi
"$sb/eclipseos-sb-seal" 2>/dev/null   # and sealing again repairs it
espimg "$EOS_SB_ESP" "$tmp/esp-repair.img"
boot "$tmp/vars-uefi23-mok.fd" "$tmp/repair.log" 90 -drive format=raw,file="$tmp/esp-repair.img",if=virtio
has "$tmp/repair.log" "Kernel command line:" && ok "installed: sealing again repairs it" || no "installed: re-seal repairs"

# A Limine signed by a key that was never enrolled must not load.
other="$tmp/other"; EOS_SB_KEYDIR="$other" EOS_SB_DKMS_DIR="$tmp/dkms2" "$sb/eclipseos-sb-keygen"
# (strip the machine key's signature first: sbsign appends, and shim accepts an
# image if any one of its signatures verifies)
sbattach --remove "$tmp/esp-uefi23/EFI/BOOT/grubx64.efi" >/dev/null 2>&1
sbsign --key "$other/mok.key" --cert "$other/mok.crt" --output "$tmp/esp-uefi23/EFI/BOOT/grubx64.efi" \
  "$tmp/esp-uefi23/EFI/BOOT/grubx64.efi" >/dev/null 2>&1
sbverify --cert "$other/mok.crt" "$tmp/esp-uefi23/EFI/BOOT/grubx64.efi" >/dev/null 2>&1 &&
  ! sbverify --cert "$EOS_SB_KEYDIR/mok.crt" "$tmp/esp-uefi23/EFI/BOOT/grubx64.efi" >/dev/null 2>&1 ||
  { echo "FAIL test setup: the rogue image is not signed by only the rogue key"; exit 1; }
espimg "$tmp/esp-uefi23" "$tmp/esp-rogue.img"
boot "$tmp/vars-uefi23-mok.fd" "$tmp/rogue.log" 40 -drive format=raw,file="$tmp/esp-rogue.img",if=virtio
if has "$tmp/rogue.log" "Security Policy Violation\|Security Violation" && ! has "$tmp/rogue.log" "Kernel command line:"; then
  ok "installed: an unenrolled signer is refused (shim)"; else no "installed: an unenrolled signer is refused"; fi

# ---- install medium -----------------------------------------------------------------
iso="$tmp/iso"; mkdir -p "$iso/EFI/BOOT" "$iso/boot/grub" "$iso/eclipseos/boot/x86_64"
cp "$live_kernel" "$iso/eclipseos/boot/x86_64/vmlinuz-eclipseos-fedora"
tiny_initramfs >"$iso/eclipseos/boot/x86_64/initramfs-eclipseos-fedora.img"
touch "$iso/boot/ovmf.uuid"
# mkarchiso's embedded config, as the stand-in reads it for the volume marker.
cat >"$tmp/embed.cfg" <<'CFG'
if search --no-floppy --set=archiso_device --file '/boot/ovmf.uuid' --hint "${ARCHISO_HINT}"; then
    true
fi
CFG
sed 's|%ARCH%|x86_64|g;s|%INSTALL_DIR%|eclipseos|g;s|%ARCHISO_UUID%|OVMF|g;s|^set timeout=.*|set timeout=0|;s|archisosearchuuid=OVMF|archisosearchuuid=OVMF console=ttyS0 panic=1|' \
  "$here/../iso/grub/grub.cfg" >"$iso/boot/grub/grub.cfg"
ECLIPSEOS_AIROOTFS="$root" "$here/../iso/tools/grub-mkstandalone" -O x86_64-efi -o "$iso/EFI/BOOT/BOOTx64.EFI" \
  boot/grub/grub.cfg="$tmp/embed.cfg"
rm -f "$tmp/efiboot.img"; mformat -C -i "$tmp/efiboot.img" -v ARCHISO_EFI -T 16384 ::
mcopy -s -i "$tmp/efiboot.img" "$iso/EFI" ::/
cp "$tmp/efiboot.img" "$iso/efiboot.img"
xorriso -as mkisofs -iso-level 3 -V ECLIPSEOS_OVMF -o "$tmp/medium.iso" -eltorito-platform efi -e efiboot.img \
  -no-emul-boot -isohybrid-gpt-basdat "$iso" >/dev/null 2>&1

for v in uefi11 uefi23; do
  boot "$tmp/vars-$v.fd" "$tmp/cd-$v.log" 60 -drive format=raw,media=cdrom,readonly=on,file="$tmp/medium.iso"
  has "$tmp/cd-$v.log" "locked down from EFI Secure Boot" && has "$tmp/cd-$v.log" "vmlinuz-eclipseos-fedora" \
    && ok "medium ($v): boots from CD with no key enrolled, lockdown on" || no "medium ($v): CD"
  boot "$tmp/vars-$v.fd" "$tmp/usb-$v.log" 60 -drive format=raw,if=none,id=u,file="$tmp/medium.iso",readonly=on \
    -device qemu-xhci -device usb-storage,drive=u
  has "$tmp/usb-$v.log" "locked down from EFI Secure Boot" \
    && ok "medium ($v): boots from USB with no key enrolled, lockdown on" || no "medium ($v): USB"
done

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
