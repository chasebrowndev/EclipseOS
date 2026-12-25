#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# Rootless tests for ec-greeter-session (ADR 0126 amendment 2026-12-15): the
# text login runs when ec-greeter-run left a failure marker or the compositor
# exited non-zero, and never after a normal login. Each case builds a fake
# system root in a temp dir with stand-ins for the programs the script runs;
# nothing outside it is touched.
#
#   packaging/test/greeter-fallback.sh
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
session="$here/../bin/ec-greeter-session"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pass=0
fail=0
ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
no() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }

# A fake root. $1 = name, $2 = what the compositor launcher does (a shell
# snippet; $root and $marker are set), $3 = what ec-greeter-run left before it.
mkroot() {
    r="$tmp/$1"
    mkdir -p "$r/usr/lib/eclipse" "$r/var/cache/eclipse-greeter" "$r/bin"
    # systemd-cat -t TAG CMD...: run CMD.
    printf '#!/bin/sh\nshift 2\nexec "$@"\n' >"$r/bin/systemd-cat"
    printf '#!/bin/sh\nroot=%s\nmarker=%s\n%s\n' "$r" "$r/var/cache/eclipse-greeter/failed" "$2" \
        >"$r/usr/lib/eclipse/ec-abyss-launch"
    # The text login records that it ran and why.
    printf '#!/bin/sh\necho "$@" >%s/tty-ran\n' "$r" >"$r/usr/lib/eclipse/ec-greeter-tty"
    chmod +x "$r/bin/systemd-cat" "$r/usr/lib/eclipse/ec-abyss-launch" "$r/usr/lib/eclipse/ec-greeter-tty"
    if [ -n "${3:-}" ]; then printf '%s\n' "$3" >"$r/var/cache/eclipse-greeter/failed"; fi
}
# Run the script in root $1; sets $status.
go() { status=0; ECLIPSE_ROOT="$tmp/$1" PATH="$tmp/$1/bin:$PATH" sh "$session" 2>/dev/null || status=$?; }
case_() {
    name=$1 want_status=$2 want_tty=$3
    if [ "$status" = "$want_status" ] && { [ -e "$tmp/$name/tty-ran" ] && [ "$(cat "$tmp/$name/tty-ran")" = "$want_tty" ] || { [ ! -e "$tmp/$name/tty-ran" ] && [ -z "$want_tty" ]; }; }; then
        ok "$name"
    else
        no "$name (status $status, tty: $(cat "$tmp/$name/tty-ran" 2>/dev/null || echo none))"
    fi
}

mkroot normal 'exit 0'
go normal
case_ normal 0 ''

mkroot greeter_failed 'echo greeter >"$marker"; exit 0'
go greeter_failed
case_ greeter_failed 0 '--reason greeter'

mkroot kiosk_failed 'exit 3'
go kiosk_failed
case_ kiosk_failed 0 '--reason kiosk'

# Stopped by a signal (greetd stopping, shutdown): no text login.
for sig in 129 130 143; do
    mkroot "sig$sig" "exit $sig"
    go "sig$sig"
    case_ "sig$sig" 0 ''
done

# ec-greeter-run's marker wins when both happened: the greeter is what broke.
mkroot both 'echo greeter >"$marker"; exit 1'
go both
case_ both 0 '--reason greeter'

# A marker left by an earlier run must not trigger the text login after a good one.
mkroot stale 'exit 0' greeter
go stale
case_ stale 0 ''
if [ -e "$tmp/stale/var/cache/eclipse-greeter/failed" ]; then no 'stale: marker was cleared'; else ok 'stale: marker was cleared'; fi

# The marker is consumed, so the next greeter starts clean.
if [ -e "$tmp/greeter_failed/var/cache/eclipse-greeter/failed" ]; then no 'marker consumed'; else ok 'marker consumed'; fi

printf '\n%s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
