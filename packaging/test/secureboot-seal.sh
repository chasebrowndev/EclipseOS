#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Rootless tests for ADR 0144's seal step: eclipseos-sb-keygen and
# eclipseos-sb-seal against a fake ESP in a temp dir. Needs sbsigntools,
# limine, binutils and openssl (the Arch `gate` container installs them); on a
# machine without them it says so and exits 0 rather than pretending to pass.
#
#   packaging/test/secureboot-seal.sh
set -euo pipefail

here=$(cd -- "$(dirname -- "$0")" && pwd)
sb="$here/../secureboot"

# SB_REQUIRE=1 (the gate sets it) turns "cannot run here" into a failure, so a
# missing tool cannot make the job pass by testing nothing.
skip() { echo "SKIP: $1"; [ -z "${SB_REQUIRE:-}" ] || { echo "FAIL: SB_REQUIRE is set"; exit 1; }; exit 0; }
for t in sbsign sbverify sbattach limine b2sum objcopy objdump openssl flock cmp python3; do
  command -v "$t" >/dev/null || skip "$t not installed"
done
[ -f /usr/share/limine/BOOTX64.EFI ] || skip "no Limine stub"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pass=0 fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
no() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { local name=$1; shift; if "$@"; then ok "$name"; else no "$name"; fi; }

esp="$tmp/esp" keys="$tmp/keys" shim="$tmp/shim"
export EOS_SB_ESP="$esp" EOS_SB_KEYDIR="$keys" EOS_SB_SHIM_DIR="$shim" \
       EOS_SB_LOCK="$tmp/lock" EOS_SB_DKMS_DIR="$tmp/dkms"
mkdir -p "$esp" "$shim"
head -c 4096 /dev/urandom >"$shim/shimx64.efi"
head -c 4096 /dev/urandom >"$shim/mmx64.efi"
# A PE the signer accepts: any real EFI binary will do.
cp /usr/share/limine/BOOTX64.EFI "$tmp/pe.efi"
head -c 100000 /dev/urandom >"$esp/vmlinuz-linux"
printf 'initrd\n' >"$esp/initramfs-linux.img"
printf 'ucode\n' >"$esp/amd-ucode.img"
# sbsign signs PE files only; the "kernel" has to be one.
cp "$tmp/pe.efi" "$esp/vmlinuz-linux"
cat >"$esp/limine.conf" <<'CONF'
timeout: 2

/EclipseOS
    protocol: linux
    path: boot():/vmlinuz-linux
    cmdline: root=UUID=x rw
    module_path: boot():/amd-ucode.img
    module_path: boot():/initramfs-linux.img
CONF

# No key: the hooks must be a no-op and touch nothing.
check "no key is a no-op" bash -c '"$0" && [ ! -e "$EOS_SB_ESP/EFI" ]' "$sb/eclipseos-sb-seal"

"$sb/eclipseos-sb-keygen"
check "key and cert exist, key is private" bash -c \
  '[ -f "$EOS_SB_KEYDIR/mok.cer" ] && [ "$(stat -c %a "$EOS_SB_KEYDIR/mok.key")" = 600 ] && [ "$(stat -c %a "$EOS_SB_KEYDIR")" = 700 ]'
check "dkms signing is pointed at the key" grep -q "mok_signing_key=\"$keys/mok.key\"" "$tmp/dkms/eclipseos-secureboot.conf"
cert_before=$(sha256sum "$keys/mok.crt")
"$sb/eclipseos-sb-keygen"
check "keygen does not replace an existing key" test "$cert_before" = "$(sha256sum "$keys/mok.crt")"
check "the cert is a non-CA code-signing leaf" bash -c \
  'openssl x509 -in "$EOS_SB_KEYDIR/mok.crt" -noout -text | grep -q "CA:FALSE" && openssl x509 -in "$EOS_SB_KEYDIR/mok.crt" -noout -text | grep -q "Code Signing"'

"$sb/eclipseos-sb-seal" 2>/dev/null
check "shim is the removable-path loader" cmp -s "$shim/shimx64.efi" "$esp/EFI/BOOT/BOOTX64.EFI"
check "MokManager sits beside it" cmp -s "$shim/mmx64.efi" "$esp/EFI/BOOT/mmx64.efi"
check "no fallback binary (it would reset the machine)" test ! -e "$esp/EFI/BOOT/fbx64.efi"
check "kernel is signed with the machine key" sbverify --cert "$keys/mok.crt" "$esp/vmlinuz-linux"
check "Limine is signed with the machine key" sbverify --cert "$keys/mok.crt" "$esp/EFI/BOOT/grubx64.efi"
check "Limine carries a .sbat section (shim refuses it otherwise)" bash -c \
  'objdump -h "$EOS_SB_ESP/EFI/BOOT/grubx64.efi" | grep -q " \.sbat "'

hashes_ok() {
  local line f want got=0
  while IFS= read -r line; do
    [[ $line =~ ^[[:space:]]*(path|module_path):[[:space:]]*boot\(\):/([^#]+)#([0-9a-f]{128})$ ]] || continue
    f="$esp/${BASH_REMATCH[2]}"
    want=$(b2sum "$f"); want=${want%% *}
    [ "$want" = "${BASH_REMATCH[3]}" ] || return 1
    got=$((got + 1))
  done <"$esp/limine.conf"
  [ "$got" -eq 3 ]
}
check "every path line carries its file's BLAKE2B hash" hashes_ok
check "non-path lines are untouched" grep -q '^    cmdline: root=UUID=x rw$' "$esp/limine.conf"

# Limine stores the enrolled config hash as 128 ASCII hex digits inside the image. It
# must be the final limine.conf's, and must not be in the pristine stub.
enrolled_ok() {
  local h
  h=$(b2sum "$esp/limine.conf"); h=${h%% *}
  python3 -I -c '
import sys
h = sys.argv[1].encode()
sealed = open(sys.argv[2], "rb").read()
stub = open("/usr/share/limine/BOOTX64.EFI", "rb").read()
sys.exit(0 if h in sealed and h not in stub else 1)
' "$h" "$esp/EFI/BOOT/grubx64.efi"
}
check "the config hash enrolled in Limine is the final limine.conf's" enrolled_ok

# A second run converges: same config, same hashes.
conf1=$(sha256sum "$esp/limine.conf")
"$sb/eclipseos-sb-seal" 2>/dev/null
check "sealing twice changes nothing in limine.conf" test "$conf1" = "$(sha256sum "$esp/limine.conf")"
check "no .new files are left behind" bash -c '! find "$EOS_SB_ESP" -name "*.new" | grep -q .'

# An initramfs rebuilt behind our back is picked up by the next seal.
printf 'a different initramfs\n' >"$esp/initramfs-linux.img"
check "a stale hash is stale before sealing" bash -c '! hashes_ok' 2>/dev/null || true
"$sb/eclipseos-sb-seal" 2>/dev/null
check "a rebuilt initramfs is re-hashed" hashes_ok

# Fail closed, and leave the working pair alone.
good_efi=$(sha256sum "$esp/EFI/BOOT/grubx64.efi") good_conf=$(sha256sum "$esp/limine.conf")
cp "$esp/limine.conf" "$tmp/conf.bak"
printf '    module_path: boot():/missing.img\n' >>"$esp/limine.conf"
check "a path that does not exist is refused" bash -c '! "$0" 2>/dev/null' "$sb/eclipseos-sb-seal"
check "a refused seal leaves the stub alone" test "$good_efi" = "$(sha256sum "$esp/EFI/BOOT/grubx64.efi")"
cp "$tmp/conf.bak" "$esp/limine.conf"
printf '    module_path: guid(1234):/x.img\n' >>"$esp/limine.conf"
check "a path Limine would resolve elsewhere is refused" bash -c '! "$0" 2>/dev/null' "$sb/eclipseos-sb-seal"
cp "$tmp/conf.bak" "$esp/limine.conf"
check "the conf is restored for the next test" test "$good_conf" = "$(sha256sum "$esp/limine.conf")"

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
