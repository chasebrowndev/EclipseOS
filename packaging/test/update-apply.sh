#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Rootless tests for packaging/bin/ec-update-apply (ADR 0085): the closed argv
# set, the root check, `all`, and the staged download/install run with its
# cancel. The helper's two absolute tool paths are rewritten to fakes in a temp
# dir; the real pacman, pkexec and id are never run.
#
#   packaging/test/update-apply.sh
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
src="$here/../bin/ec-update-apply"

tmp=$(mktemp -d)
trap 'exec 4>&- 2>/dev/null || true; rm -rf "$tmp"' EXIT
pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
no() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { name=$1; shift; if "$@"; then ok "$name"; else no "$name"; fi; }

# The fake pacman logs its argv; its -Syuw behaves per $tmp/dl (fast|hang|fail).
cat >"$tmp/pacman" <<FAKE
#!/bin/sh
echo "\$*" >>"$tmp/log"
case "\$1" in
-Syuw)
    case "\$(cat "$tmp/dl")" in
    fast) echo "Total Download Size:   1.00 MiB"; exit 0 ;;
    fail) exit 1 ;;
    hang)
        trap 'echo TERM >>"$tmp/log"; exit 143' TERM
        echo "Total Download Size:   1.00 MiB"
        while :; do sleep 0.05; done ;;
    esac ;;
-Syu) exit 0 ;;
-Su) sleep 1; echo install-finished >>"$tmp/log"; exit 0 ;;
esac
exit 9
FAKE
chmod +x "$tmp/pacman"
printf '#!/bin/sh\necho 0\n' >"$tmp/id0"
printf '#!/bin/sh\necho 1000\n' >"$tmp/id1000"
chmod +x "$tmp/id0" "$tmp/id1000"

# The helper under test, with its tool paths pointed at the fakes.
mk() { sed -e "s#/usr/bin/pacman#$tmp/pacman#g" -e "s#/usr/bin/id#$2#g" "$src" >"$1"; chmod +x "$1"; }
mk "$tmp/helper" "$tmp/id0"
mk "$tmp/helper-user" "$tmp/id1000"
reset() { : >"$tmp/log"; printf '%s' "$1" >"$tmp/dl"; }
logged() { cat "$tmp/log"; }

# --- closed argv set: exit 2, pacman never reached --------------------------
reset fast
closed=1
for a in "" "x" "ALL" "-Syu" "all x" "staged x" "all staged" "cancel" "staged;id" "all --noconfirm"; do
    # shellcheck disable=SC2086
    set -- $a
    [ "$a" = "" ] && set --
    rc=0
    "$tmp/helper" "$@" </dev/null >/dev/null 2>&1 || rc=$?
    [ "$rc" -eq 2 ] || { closed=0; echo "  argv '$a' gave $rc"; }
done
# An empty-string argument is one argument that is not in the set either.
rc=0; "$tmp/helper" "" </dev/null >/dev/null 2>&1 || rc=$?
[ "$rc" -eq 2 ] || closed=0
check "any argv outside {all, staged} exits 2" test "$closed" -eq 1
check "refused argv never reaches pacman" test ! -s "$tmp/log"

rc=0; "$tmp/helper-user" staged </dev/null >/dev/null 2>&1 || rc=$?
check "not root exits 1" test "$rc" -eq 1
check "not root never reaches pacman" test ! -s "$tmp/log"

# --- all: unchanged -----------------------------------------------------------
reset fast
"$tmp/helper" all </dev/null >/dev/null
check "all execs pacman -Syu --noconfirm only" test "$(logged)" = "-Syu --noconfirm"

# --- staged, no cancel --------------------------------------------------------
# The cancel pipe stays open (fd 4 holds a writer), as the client's does.
fifo="$tmp/in"
mkfifo "$fifo"
exec 4<>"$fifo"
reset fast
rc=0; "$tmp/helper" staged <"$fifo" >"$tmp/out" || rc=$?
check "staged: exit 0" test "$rc" -eq 0
check "staged: -Syuw then -Su, in order" test "$(logged | sed -n '1p;2p' | tr '\n' ';')" = "-Syuw --noconfirm;-Su --noconfirm;"
check "staged: markers in order" test "$(grep '^ec-update-phase' "$tmp/out" | tr '\n' ';')" = "ec-update-phase: download;ec-update-phase: install;"
exec 4>&-

# --- staged, cancel during download -------------------------------------------
exec 4<>"$fifo"
reset hang
rc=0
{ sleep 0.5; echo cancel >&4; } &
"$tmp/helper" staged <"$fifo" >"$tmp/out" || rc=$?
wait
check "cancel in download: exit 3" test "$rc" -eq 3
check "cancel in download: pacman got SIGTERM" grep -qx TERM "$tmp/log"
check "cancel in download: -Su never runs" test -z "$(grep -x -e '-Su --noconfirm' "$tmp/log" || true)"
check "cancel in download: cancelled marker, no install marker" \
    test "$(grep '^ec-update-phase' "$tmp/out" | tr '\n' ';')" = "ec-update-phase: download;ec-update-phase: cancelled;"
exec 4>&-

# --- staged, stdin closed during download cancels too (caller died) ---------------
reset hang
rc=0
{ sleep 0.5; } | "$tmp/helper" staged >"$tmp/out" || rc=$?
check "EOF in download cancels: exit 3" test "$rc" -eq 3
check "EOF in download: no install" test -z "$(grep -x -e '-Su --noconfirm' "$tmp/log" || true)"

# --- an unknown stdin line does not cancel --------------------------------------------
exec 4<>"$fifo"
reset fast
{ echo "stop please" >&4; } 
rc=0; "$tmp/helper" staged <"$fifo" >"$tmp/out" || rc=$?
check "unknown stdin line is ignored" test "$rc" -eq 0
exec 4>&-

# --- cancel after the install phase begins is ignored --------------------------------
exec 4<>"$fifo"
reset fast
rc=0
"$tmp/helper" staged <"$fifo" >"$tmp/out" &
hp=$!
i=0
while ! grep -q 'ec-update-phase: install' "$tmp/out" 2>/dev/null; do
    i=$((i + 1)); [ "$i" -lt 200 ] || break; sleep 0.05
done
echo cancel >&4
wait "$hp" || rc=$?
check "cancel after install begins: exit 0" test "$rc" -eq 0
check "cancel after install begins: transaction ran to the end" grep -qx install-finished "$tmp/log"
check "cancel after install begins: no TERM, no cancelled marker" \
    test -z "$(grep -x TERM "$tmp/log" || true)$(grep cancelled "$tmp/out" || true)"
exec 4>&-

# --- a failed download is exit 1, never 3, and does not install -----------------------
exec 4<>"$fifo"
reset fail
rc=0; "$tmp/helper" staged <"$fifo" >"$tmp/out" || rc=$?
check "failed download exits 1" test "$rc" -eq 1
check "failed download never installs" test -z "$(grep -x -e '-Su --noconfirm' "$tmp/log" || true)"
exec 4>&-

printf '%s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
