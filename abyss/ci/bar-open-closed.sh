#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Pixel check that the taskbar looks the same closed and with a drawer open,
# with a tiled window under it. Not part of the gate (it needs a GPU-less
# headless abyss, grim and a built bar); run it by hand after touching glass,
# blur clamps or the bar's drawer path:
#
#   abyss/ci/bar-open-closed.sh [debug|release]
#
# It starts a hidden headless abyss at 2880x1920 (scale 1.898438), the bar and
# a foot window, captures the bar strip closed and with the calendar drawer
# out, and fails when the strip left of the drawer differs by more than
# MAX_ROW_DIFF (mean |delta| per channel, any row). Before the pane-blur clamp
# fix the bar's rim rows differed by 10..100; now they differ by under 4.
set -euo pipefail

PROFILE=${1:-debug}
MAX_ROW_DIFF=${MAX_ROW_DIFF:-5}
# Which cell to click (logical px; the default is the clock, its calendar drawer
# hangs off the right end) and the strip of the bar to compare (physical px),
# which must lie clear of the panel: CLICK_X=24 COMPARE=1000:2800 tests the
# start menu, whose panel hangs off the left end.
CLICK_X=${CLICK_X:-1463}
COMPARE=${COMPARE:-0:1700}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
ABYSS=${ABYSS_BIN:-$ROOT/abyss/target/$PROFILE/ec-abyss}
[ -x "$ABYSS" ] || ABYSS=$ROOT/target/$PROFILE/ec-abyss
BIN=$(dirname "$ABYSS")
BAR=${BAR_BIN:-$ROOT/shell/target/$PROFILE/ec-hyperion-bar}
[ -x "$BAR" ] || BAR=$BIN/ec-hyperion-bar
CTL=${CTL_BIN:-$BIN/ec-ctl}
[ -x "$CTL" ] || CTL=$ROOT/abyss/target/$PROFILE/ec-ctl

RUN=$(mktemp -d /run/user/"$(id -u)"/ecbar.XXXXXX)
chmod 700 "$RUN"
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; rm -rf "$RUN"; }
trap cleanup EXIT

mkdir -p "$RUN/cfg/eclipse"
cat >"$RUN/cfg/eclipse/policy.kdl" <<'EOF'
capture { allow "grim"; redact-app-id "x" }
misc { scripted-input #true }
EOF
cat >"$RUN/cfg/eclipse/abyss.kdl" <<'EOF'
decoration {
    blur {
        mode glass
        glass {
            refraction 9
            bevel 29
        }
        passes 2
    }
}
EOF
export XDG_RUNTIME_DIR=$RUN XDG_CONFIG_HOME=$RUN/cfg

"$ABYSS" --backend headless --size 2880x1920 >"$RUN/abyss.log" 2>&1 &
pids+=($!)
sleep 4
WAYLAND_DISPLAY=$(ls "$RUN" | grep -m1 '^wayland-[0-9]*$')
export WAYLAND_DISPLAY ECLIPSE_SOCKET_DIR=$RUN/eclipse-headless-$WAYLAND_DISPLAY
"$CTL" call set_output '{"output":1,"scale":1.898438}' >/dev/null
"$BAR" >"$RUN/bar.log" 2>&1 &
pids+=($!)
foot -e sh -c 'sleep 600' >/dev/null 2>&1 &
pids+=($!)
sleep 10

grim -t ppm "$RUN/closed.ppm"
# The clock cell sits near the right end of the bar; a first click can be
# swallowed while the bar maps, so click until the drawer shows.
opened=no
for _ in 1 2 3; do
  "$CTL" click "$CLICK_X" 25 >/dev/null
  sleep 2.5
  grim -t ppm "$RUN/open.ppm"
  if python3 -I - "$RUN/closed.ppm" "$RUN/open.ppm" <<'PY'
import sys
def load(p):
    d = open(p, 'rb').read().split(b'\n', 3)
    w, h = map(int, d[1].split())
    return w, h, d[3]
a, b = load(sys.argv[1]), load(sys.argv[2])
w = a[0]
# the drawer's body, below the bar, right of x=1900: enough pixels changed
rows = range(120, 400, 4)
cols = range(0, 2800, 4)
n = sum(abs(a[2][(y*w+x)*3+1]-b[2][(y*w+x)*3+1]) > 12 for y in rows for x in cols)
sys.exit(0 if n > 0.02 * len(rows) * len(cols) else 1)
PY
  then opened=yes; break; fi
done
[ "$opened" = yes ] || { echo "the drawer never opened; nothing to compare" >&2; exit 2; }

python3 -I - "$RUN/closed.ppm" "$RUN/open.ppm" "$MAX_ROW_DIFF" "$COMPARE" <<'PY'
import sys
def load(p):
    d = open(p, 'rb').read().split(b'\n', 3)
    w, h = map(int, d[1].split())
    return w, h, d[3]
a, b, limit = load(sys.argv[1]), load(sys.argv[2]), float(sys.argv[3])
x0, x1 = map(int, sys.argv[4].split(':'))
w = a[0]
worst = (0.0, 0)
for y in range(0, 100):  # the bar strip, rim to rim
    s = sum(abs(a[2][(y*w+x)*3+c] - b[2][(y*w+x)*3+c]) for x in range(x0, x1) for c in range(3))
    m = s / ((x1 - x0) * 3)
    worst = max(worst, (m, y))
print("worst row diff %.2f at row %d (limit %.1f)" % (worst[0], worst[1], limit))
sys.exit(0 if worst[0] <= limit else 1)
PY
