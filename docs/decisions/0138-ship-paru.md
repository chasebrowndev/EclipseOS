# 0138 — Ship paru as the out-of-the-box AUR helper
Status: accepted
Date: 2026-12-09
Deciders: chase (owner), Claude (advisory)

## Context
D-02 and F-01 S12 keep the AUR out of the TCB and say the AUR is "later,
optional and thin". The owner considers an AUR helper a core utility and wants
it set up and ready on a fresh install. The helpers are AUR-only, so shipping
one needs a source we control.

## Options
1. Build the helper from the AUR in the installer chroot. Needs network and a
   compile during install, and runs unsigned AUR code during setup.
2. Bake a prebuilt binary into the ISO. Goes stale; not updated by pacman.
3. Package upstream's release binary in our signed repo, depend on it from
   `eclipseos-meta`.

## Decision
Option 3, with **paru** (Morganamilo/paru, GPL-3.0). `packaging/pkg/paru`
repackages the upstream static x86_64 release with a pinned sha256;
`build-repo.sh` builds, signs and publishes it beside the split build. The
package depends on `pacman git base-devel`, so `makepkg` works on first use.
`eclipseos-meta` depends on `paru`.

paru is user-space tooling, outside the TCB. No session component depends on
it. What a user installs through it is the user's own responsibility; the
signed repo remains the only update path for EclipseOS packages (D-02), and
AUR packages must not replace `eclipseos-*` ones.

## Consequences
- Installs gain `base-devel` (~tens of MB) and `paru`.
- Bumping paru is a PKGBUILD edit (version + sha256), published with the next
  `v*` tag.
- D-02's "AUR: later, optional" line stays true for EclipseOS's own packages,
  and now says so; VOL1 S12's "AUR excluded from the TCB" is unchanged.
