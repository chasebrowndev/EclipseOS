#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# Fails when the compositor's memory grows with the taskbar's drawers or the
# resident launcher. Not part of the gate (it needs a GPU-less headless abyss
# and built bar and launcher binaries); run it by hand after touching the
# bar's surface sizing, `iced_layershell`, or how the launcher shows and hides:
#
#   abyss/ci/surface-leak.sh [debug|release]
#
# The bar and the launcher used to ask the GPU stack for a new surface
# configuration on every drawer step and every launcher show. Each one makes
# Mesa's Wayland layer open a registry on the connection, and a `wl_registry`
# has no destructor, so abyss keeps it until the client exits: about 330 kB per
# drawer open and close, about 30 kB per launcher show. This starts a hidden
# headless abyss at 2880x1920 (scale 1.898438), the bar and a resident
# launcher, runs a warm-up pass, then CYCLES more drawer opens and launcher
# shows, and fails when abyss's anonymous memory grew by more than
# MAX_GROWTH_KB across them. Before the fix that was about 28 MB for 100 drawer
# cycles and 3.6 MB for 100 launcher shows; after it, about 1.9 MB and 0. The
# drawer's remaining ~19 kB a cycle is the same on both bar edges and is not
# registries (the bar opens none); the limit sits above it and far below the
# old leak.
#
#   CYCLES=100 MAX_GROWTH_KB=4096 abyss/ci/surface-leak.sh
#   EDGE=bottom abyss/ci/surface-leak.sh        # the bar on the other edge
set -euo pipefail

PROFILE=${1:-debug}
CYCLES=${CYCLES:-100}
MAX_GROWTH_KB=${MAX_GROWTH_KB:-4096}
EDGE=${EDGE:-top}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
ABYSS=${ABYSS_BIN:-$ROOT/abyss/target/$PROFILE/ec-abyss}
[ -x "$ABYSS" ] || ABYSS=$ROOT/target/$PROFILE/ec-abyss
BIN=$(dirname "$ABYSS")
BAR=${BAR_BIN:-$ROOT/shell/target/$PROFILE/ec-hyperion-bar}
[ -x "$BAR" ] || BAR=$BIN/ec-hyperion-bar
LAUNCHER=${LAUNCHER_BIN:-$BIN/ec-launcher}
CTL=${CTL_BIN:-$BIN/ec-ctl}
[ -x "$CTL" ] || CTL=$ROOT/abyss/target/$PROFILE/ec-ctl

RUN=$(mktemp -d /run/user/"$(id -u)"/ecleak.XXXXXX)
chmod 700 "$RUN"
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; rm -rf "$RUN"; }
trap cleanup EXIT

mkdir -p "$RUN/cfg/eclipse"
cat >"$RUN/cfg/eclipse/policy.kdl" <<'EOF'
misc { scripted-input #true }
EOF
cat >"$RUN/cfg/eclipse/abyss.kdl" <<EOF
bar {
    position $EDGE
}
EOF
# The bar starts the resident launcher itself, by name, a few seconds in: put
# the built one first on PATH so that is the one under test, not the session's.
mkdir -p "$RUN/bin"
ln -s "$LAUNCHER" "$RUN/bin/ec-launcher"
export PATH=$RUN/bin:$PATH
export XDG_RUNTIME_DIR=$RUN XDG_CONFIG_HOME=$RUN/cfg

"$ABYSS" --backend headless --size 2880x1920 >"$RUN/abyss.log" 2>&1 &
abyss=$!
pids+=("$abyss")
sleep 4
WAYLAND_DISPLAY=$(ls "$RUN" | grep -m1 '^wayland-[0-9]*$')
export WAYLAND_DISPLAY ECLIPSE_SOCKET_DIR=$RUN/eclipse-headless-$WAYLAND_DISPLAY
"$CTL" call set_output '{"output":1,"scale":1.898438}' >/dev/null
"$BAR" >"$RUN/bar.log" 2>&1 &
pids+=($!)
SOCK=$RUN/ec-launcher-$WAYLAND_DISPLAY.sock
sleep 12

anon_kb() { awk '/^RssAnon:/ {print $2}' "/proc/$abyss/status"; }

drawer() {
  for _ in $(seq 1 "$1"); do
    "$CTL" open-power >/dev/null
    sleep 0.3
    "$CTL" key Escape >/dev/null
    sleep 0.3
  done
}

# One toggle to the resident launcher; false when none is listening. A
# resident retires after a fixed number of shows (`app::RECYCLE_AFTER`) and
# the bar starts the next one within a second or two, so a request waits for
# it rather than falling through to a one-shot launcher, which would be a
# different path.
toggle() {
  for _ in $(seq 1 60); do
    python3 -I -c "import socket,sys; s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.send(b'toggle\\n'); s.close()" "$SOCK" 2>/dev/null && return 0
    sleep 0.5
  done
  echo "no resident launcher answered on $SOCK" >&2
  exit 2
}

launcher() {
  for _ in $(seq 1 "$1"); do
    toggle # show
    sleep 0.4
    toggle # hide
    sleep 0.4
  done
}

# The launcher answers on its socket only once it is resident; without it the
# loop below would measure nothing.
for _ in $(seq 1 30); do [ -S "$SOCK" ] && break; sleep 1; done
[ -S "$SOCK" ] || { echo "the resident launcher never opened $SOCK" >&2; exit 2; }

# Warm-up: the first drawer and the first launcher show allocate the clients'
# GPU state once, and the allocator's arenas settle.
warm=$((CYCLES / 4 > 5 ? CYCLES / 4 : 5))
drawer "$warm"
launcher "$warm"
sleep 2

fail=0
for what in drawer launcher; do
  before=$(anon_kb)
  "$what" "$CYCLES"
  sleep 2
  after=$(anon_kb)
  growth=$((after - before))
  printf '%-8s %d cycles: abyss RssAnon %d -> %d kB (%+d kB, %d B per cycle; limit %d kB)\n' \
    "$what" "$CYCLES" "$before" "$after" "$growth" $((growth * 1024 / CYCLES)) "$MAX_GROWTH_KB"
  [ "$growth" -le "$MAX_GROWTH_KB" ] || fail=1
done
kill -0 "$abyss" 2>/dev/null || { echo "abyss died during the run" >&2; exit 2; }
exit "$fail"
