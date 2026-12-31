#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
#
# D-02 (reduced): tag -> build -> sign -> repo-add, for a private tailnet repo.
# Audience is the repo owner only; see docs/design/D-02 for what that drops.
#
#   ./build-repo.sh v0.1.0
#
# Signing uses a dedicated packaging key in an isolated keyring. It never
# touches ~/.gnupg.
set -euo pipefail

# `build-repo.sh local` builds from this working tree's HEAD instead of a
# pushed tag. Packaging bugs only surface under mkarchiso, and making every
# one-line fix wait on a tag -- which means a PR, which means the full gate
# and wlcs -- is minutes of CI per character. Iterate with `local`, then build
# the real tag once when it works.
#
# `build-repo.sh ci` is the GitHub Actions mode (.github/workflows/release-repo.yml):
# it builds this working tree's HEAD as ECLIPSEOS_PKGVER-ECLIPSEOS_PKGREL
# (parsed from the pushed tag by the workflow), so a tag like v0.1.2-3 needs no
# matching `#tag=` in the PKGBUILD. It makes its own checkout, uses the key
# named by ECLIPSEOS_KEY_FPR (already imported) and, with ECLIPSEOS_NODEPS=1,
# skips makepkg's pacman dependency step (rust comes from rustup there).
TAG="${1:?usage: build-repo.sh <tag>|local|ci}"
REPO_NAME=eclipseos
REPO_ROOT="${ECLIPSEOS_REPO_ROOT:-$HOME/.local/share/eclipseos/repo}"
export GNUPGHOME="${ECLIPSEOS_GNUPGHOME:-$HOME/.local/share/eclipseos/gnupg}"
KEY_UID="EclipseOS Packaging <packaging@eclipseos.invalid>"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
build_dir="$here/../pkg/eclipseos"
repo_top="$(git -C "$here" rev-parse --show-toplevel)"

# --- packaging key -----------------------------------------------------------
mkdir -p "$GNUPGHOME"
chmod 700 "$GNUPGHOME"
if [[ -n "${ECLIPSEOS_KEY_FPR:-}" ]]; then
  gpg --list-secret-keys "$ECLIPSEOS_KEY_FPR" >/dev/null 2>&1 ||
    { echo "secret key $ECLIPSEOS_KEY_FPR not in $GNUPGHOME" >&2; exit 1; }
  KEY_UID="$ECLIPSEOS_KEY_FPR"
elif ! gpg --list-secret-keys "$KEY_UID" >/dev/null 2>&1; then
  echo "==> generating the EclipseOS packaging key in $GNUPGHOME"
  gpg --batch --passphrase '' --quick-generate-key "$KEY_UID" ed25519 sign 5y
fi
KEY_ID="$(gpg --list-secret-keys --with-colons "$KEY_UID" | awk -F: '/^fpr:/{print $10; exit}')"
echo "==> signing key $KEY_ID"

# --- build -------------------------------------------------------------------
(
  cd "$build_dir"
  # Only the staging root is disposable. src/ holds the git checkout and its
  # cargo target/ dir; deleting it turns every run into a cold release build
  # (~30 min). makepkg re-fetches the tag into the existing checkout itself.
  rm -rf pkg
  if [[ "$TAG" == ci ]]; then
    : "${ECLIPSEOS_PKGVER:?ci mode needs ECLIPSEOS_PKGVER}"
    sed -i -e "s/^pkgver=.*/pkgver=${ECLIPSEOS_PKGVER}/" \
      -e "s/^pkgrel=.*/pkgrel=${ECLIPSEOS_PKGREL:-1}/" PKGBUILD
    # Fresh runner: make the checkout the extract step would have made.
    [[ -d src/EclipseOS/.git ]] || {
      mkdir -p src
      git clone -q "$repo_top" src/EclipseOS
    }
  elif [[ "$TAG" != local ]]; then
    sed -i "s/^pkgver=.*/pkgver=${TAG#v}/" PKGBUILD
  fi

  # makepkg will not re-checkout an srcdir that already exists, so a moved or
  # newer tag would silently build the previous one. Reset the existing
  # checkout to the tag ourselves and skip makepkg's extract step; that keeps
  # target/ and makes a repeat build incremental instead of a cold ~30 min.
  extract=()
  if [[ -d src/EclipseOS/.git ]]; then
    if [[ "$TAG" == local || "$TAG" == ci ]]; then
      git -C src/EclipseOS fetch --force "$repo_top" HEAD
      git -C src/EclipseOS checkout -f --detach FETCH_HEAD
    else
      git -C src/EclipseOS fetch --tags --force "$repo_top"
      git -C src/EclipseOS checkout -f --detach "refs/tags/$TAG"
    fi
    git -C src/EclipseOS clean -fd -e target
    extract=(--noextract)
  elif [[ "$TAG" == local ]]; then
    echo "local mode needs an existing checkout; run once against a tag first" >&2
    exit 1
  fi
  # check() is `cargo test --workspace --release`, which is most of the runtime
  # and is already a required CI check on every push. Opt back in with
  # ECLIPSEOS_CHECK=1 when packaging a release you have not pushed.
  check_flag=--nocheck
  [[ "${ECLIPSEOS_CHECK:-0}" == 1 ]] && check_flag=--check
  deps=-s
  [[ "${ECLIPSEOS_NODEPS:-0}" == 1 ]] && deps=-d
  makepkg "$deps" -f "${extract[@]}" "$check_flag" --noconfirm --sign --key "$KEY_ID"
)

# --- repackaged and script-only packages --------------------------------------
# Not part of the split build: they repackage an upstream release (paru, ADR
# 0138; Fedora's shim, kernel and GRUB, ADR 0144) or ship scripts from this
# tree, so they need no checkout and no version stamping.
extra_pkgs=(paru eclipseos-shim eclipseos-secureboot eclipseos-live-boot)
for p in "${extra_pkgs[@]}"; do
  (
    cd "$here/../pkg/$p"
    rm -rf pkg rpm release
    makepkg -d -f --noconfirm --sign --key "$KEY_ID"
  )
done

# --- publish -----------------------------------------------------------------
mkdir -p "$REPO_ROOT/x86_64"
mv -f "$build_dir"/*.pkg.tar.zst "$REPO_ROOT/x86_64/"
mv -f "$build_dir"/*.pkg.tar.zst.sig "$REPO_ROOT/x86_64/" 2>/dev/null || true
for p in "${extra_pkgs[@]}"; do
  mv -f "$here/../pkg/$p"/*.pkg.tar.zst "$REPO_ROOT/x86_64/"
  mv -f "$here/../pkg/$p"/*.pkg.tar.zst.sig "$REPO_ROOT/x86_64/" 2>/dev/null || true
done
# Rebuild the database from what is actually on disk rather than adding into
# the old one: an incremental repo-add keeps entries for packages that have
# since been removed or changed arch, and pacman then asks for a file that is
# not there. (eclipseos-meta went from x86_64 to any and did exactly that.)
rm -f "$REPO_ROOT/x86_64/$REPO_NAME".db* "$REPO_ROOT/x86_64/$REPO_NAME".files*
repo-add --sign --key "$KEY_ID" \
  "$REPO_ROOT/x86_64/$REPO_NAME.db.tar.zst" "$REPO_ROOT/x86_64"/*.pkg.tar.zst

# The public key clients need in order to trust the repo. Served alongside it.
gpg --armor --export "$KEY_ID" >"$REPO_ROOT/eclipseos-packaging.asc"

echo
echo "==> repo at $REPO_ROOT"
echo "    serve it:  $here/serve.sh"
echo "    key id:    $KEY_ID"
