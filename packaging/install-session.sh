#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Install Abyss as a greeter-selectable session, resolved through symlinks into
# this checkout's release build. Run with sudo:
#
#     sudo ./packaging/install-session.sh
#
# Development install by design: /usr/local/bin/* are symlinks, so a rebuild is
# live at the next login and nothing has to be reinstalled. A distribution
# install copies packaging/abyss.desktop and packaging/abyss-session in unmodified and
# ships real binaries in /usr/bin instead.
#
#     sudo ./packaging/install-session.sh --agents
#
# also installs the agent stack add-on (ADR 0069): ec-policyd, ec-brokerd,
# ec-agentd and ec-audit, their units, the add-on manifest that turns abyss's
# agents hook on, and the reference agent. policyd and brokerd recognise their
# peers by executable path, and a symlinked session's executables resolve into
# this checkout, so both must be dev-peers builds:
#
#     (cd abyss && cargo build --release -p ec-policyd -p ec-brokerd -p ec-inferenced --features dev-peers)
#
# The agents also need bubblewrap and a kernel with Landlock.
set -eu

do_agents=0
for arg in "$@"; do
    case "$arg" in
        --agents) do_agents=1 ;;
        *) echo "unknown flag: $arg (the only flag is --agents)" >&2; exit 2 ;;
    esac
done

[ "$(id -u)" -eq 0 ] || { echo "run me with sudo" >&2; exit 1; }
user="${SUDO_USER:-}"
[ -n "$user" ] || { echo "SUDO_USER unset — run via sudo, not as a root login" >&2; exit 1; }

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
bin="$here/../target/release"
home=$(getent passwd "$user" | cut -d: -f6)
agent_bins='ec-policyd ec-brokerd ec-agentd ec-audit ec-secret ec-inferenced'
agent_units='ec-policyd ec-brokerd ec-agentd ec-inferenced'
ref_agent=/usr/share/eclipse/agents/ec-ref-agent/0.1.0
claude_agent=/usr/share/eclipse/agents/ec-claude-agent/0.1.0
claude_code_agent=/usr/share/eclipse/agents/ec-claude-code-agent/0.1.0

for b in ec-abyss ec-hyperion-bar ec-toasts ec-wallpaper ec-desktop ec-launcher \
         ec-settings ec-settingsctl ec-policy-viewer ec-console ec-cheatsheet ec-ctl ec-screensaver ec-secret-prompt \
         ec-pairing ec-bluetoothd ec-polkit-agent ec-portal ec-lock ec-lock-trigger ec-nightlight; do
    [ -x "$bin/$b" ] || { echo "missing $bin/$b — cargo build --release --workspace --bins" >&2; exit 1; }
done
if [ "$do_agents" -eq 1 ]; then
    for b in $agent_bins ec-ref-agent ec-claude-agent; do
        [ -x "$bin/$b" ] || { echo "missing $bin/$b — cargo build --release --workspace --bins" >&2; exit 1; }
    done
    # A strict build refuses every peer of a symlinked session, which reads
    # exactly like policyd being down. Refuse to install one.
    for b in ec-policyd ec-brokerd ec-inferenced; do
        [ "$("$bin/$b" --build-info 2>/dev/null)" = dev-peers ] || {
            echo "$bin/$b is not a dev-peers build; it would refuse this session's compositor and agentd." >&2
            echo "Build it with: (cd abyss && cargo build --release -p ec-policyd -p ec-brokerd -p ec-inferenced --features dev-peers)" >&2
            exit 1
        }
    done
    command -v bwrap >/dev/null || { echo "--agents needs bubblewrap (bwrap): install your distribution's bubblewrap package" >&2; exit 1; }
fi

# 1. Binaries. Symlinks, so the session always runs what was last built.
install -d /usr/local/bin
for b in ec-abyss ec-hyperion-bar ec-toasts ec-wallpaper ec-desktop ec-launcher \
         ec-settings ec-settingsctl ec-policy-viewer ec-console ec-cheatsheet ec-ctl ec-screensaver ec-secret-prompt \
         ec-pairing ec-bluetoothd ec-portal ec-lock ec-lock-trigger ec-nightlight; do
    ln -sfn "$bin/$b" "/usr/local/bin/$b"
done
if [ "$do_agents" -eq 1 ]; then
    for b in $agent_bins; do
        ln -sfn "$bin/$b" "/usr/local/bin/$b"
    done
fi
install -m 0755 "$here/abyss-session" /usr/local/bin/abyss-session
# A real copy at the shipped path: the compositor admits nothing else at its
# polkit door (ADR 0088), and a symlink's /proc/<pid>/exe is its target.
install -m 0755 "$bin/ec-polkit-agent" /usr/bin/ec-polkit-agent
# The screen locker's PAM service (ADR 0095). Without it PAM falls back to
# `other`, which denies everything, and the locker could never unlock.
install -Dm 0644 "$here/pam.d/ec-lock" /etc/pam.d/ec-lock

# 2. The session entry the greeter lists. Exec is the wrapper, not the binary:
#    XDG_SESSION_TYPE and friends have to be set before the compositor starts.
install -d /usr/share/wayland-sessions
install -m 0644 "$here/abyss.desktop" /usr/share/wayland-sessions/abyss.desktop
sed -i 's|^Exec=.*|Exec=/usr/local/bin/abyss-session|' /usr/share/wayland-sessions/abyss.desktop

# 3. The user units ec-abyss --session pulls in once its socket exists. These are
#    the shipped files with /usr/bin rewritten to /usr/local/bin to match (1).
dest="$home/.config/systemd/user"
install -d -o "$user" -g "$user" "$dest"
install -m 0644 -o "$user" -g "$user" "$here/abyss-session.target" "$dest/abyss-session.target"
# ec-desktop is copied but never enabled: abyss starts it under mode "de".
units_here="ec-hyperion-bar ec-toasts ec-wallpaper ec-desktop ec-screensaver ec-pairing ec-bluetoothd ec-portal ec-lock-trigger ec-nightlight"
[ "$do_agents" -eq 1 ] && units_here="$units_here $agent_units"
for unit in $units_here; do
    sed 's|/usr/bin/|/usr/local/bin/|' "$here/$unit.service" > "$dest/$unit.service"
    chown "$user:$user" "$dest/$unit.service"
done
install -m 0644 -o "$user" -g "$user" "$here/ec-polkit-agent.service" "$dest/ec-polkit-agent.service"

# 3a. The colour-scheme portal backend (ADR 0084). Bus-activated, so its unit
#     is written above but not enabled below.
sed 's|/usr/bin/|/usr/local/bin/|' "$here/dbus/org.freedesktop.impl.portal.desktop.abyss.service" \
    > /usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.abyss.service
chmod 0644 /usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.abyss.service
install -Dm 0644 "$here/portal/abyss.portal" /usr/share/xdg-desktop-portal/portals/abyss.portal
install -Dm 0644 "$here/portal/abyss-portals.conf" /usr/share/xdg-desktop-portal/abyss-portals.conf

# 3b. The taskbar's add-on manifest (ADR 0066). Hosts read manifests only from
#     /usr/share/eclipse/addons, never a user directory, so it is copied there.
install -Dm 0644 "$here/addons/hyperion.kdl" /usr/share/eclipse/addons/hyperion.kdl
#     Its premade command widgets, approved by shipping (ADR 0067).
install -Dm 0644 -t /usr/share/eclipse/widgets "$here"/widgets/*.kdl

# 3c. The agent stack's add-on manifest and the reference agent (--agents).
#     The agent is copied, not symlinked: agentd binds its package directory
#     into the sandbox, and a link into the checkout would point outside it.
if [ "$do_agents" -eq 1 ]; then
    install -Dm 0644 "$here/addons/eclipseos-agents.kdl" /usr/share/eclipse/addons/eclipseos-agents.kdl
    install -Dm 0644 "$here/agents/ec-ref-agent/manifest.kdl" "$ref_agent/manifest.kdl"
    install -Dm 0755 "$bin/ec-ref-agent" "$ref_agent/bin/ec-ref-agent"
    install -Dm 0644 "$here/agents/ec-claude-agent/manifest.kdl" "$claude_agent/manifest.kdl"
    install -Dm 0755 "$bin/ec-claude-agent" "$claude_agent/bin/ec-claude-agent"
    install -Dm 0644 "$here/agents/ec-claude-code-agent/manifest.kdl" "$claude_code_agent/manifest.kdl"
    install -Dm 0755 "$bin/ec-claude-agent" "$claude_code_agent/bin/ec-claude-agent"
fi

# 4. The apps a human launches. The bar, toasts and launcher are session
#    components, not applications, and deliberately have no entry.
apps="$home/.local/share/applications"
install -d -o "$user" -g "$user" "$apps"
for f in "$here"/applications/*.desktop; do
    install -m 0644 -o "$user" -g "$user" "$f" "$apps/"
done

# 5. Reload and enable the user units. sudo drops XDG_RUNTIME_DIR and the bus
#    address, so a bare `runuser -u ... systemctl --user` has no bus to reach
#    and, under `set -e`, ended the installer after every file was in place. Hand
#    it the user's own runtime directory. A user with no running systemd
#    instance (installing from a bare TTY) is not a failure: the units are
#    already written and are read when their manager next starts.
uid=$(id -u "$user")
rt="/run/user/$uid"
units="ec-hyperion-bar.service ec-toasts.service ec-screensaver.service ec-pairing.service ec-bluetoothd.service ec-polkit-agent.service ec-lock-trigger.service ec-nightlight.service"
[ "$do_agents" -eq 1 ] && units="$units ec-policyd.service ec-brokerd.service ec-agentd.service ec-inferenced.service"
if [ -S "$rt/bus" ]; then
    as_user() {
        runuser -u "$user" -- env XDG_RUNTIME_DIR="$rt" DBUS_SESSION_BUS_ADDRESS="unix:path=$rt/bus" "$@"
    }
    as_user systemctl --user daemon-reload
    # Earlier installs enabled ec-wallpaper; abyss draws the wallpaper now (ADR 0104).
    as_user systemctl --user disable ec-wallpaper.service 2>/dev/null || true
    # shellcheck disable=SC2086 # $units is a list of unit names on purpose
    as_user systemctl --user enable $units
else
    echo "No systemd user session for $user right now: the units are installed but not enabled." >&2
    echo "Once logged in, as $user: systemctl --user daemon-reload && systemctl --user enable $units" >&2
fi

echo "Abyss installed. Log out and pick 'Abyss' in the greeter session menu."
echo "Binaries symlink to $bin — rebuild there and the next login picks it up."
