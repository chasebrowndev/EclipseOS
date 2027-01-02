# 0147 — Releases and ISOs run end to end in CI, with no sudo on the owner's machine
Status: proposed
Date: 2027-01-02
Deciders: chase (owner), Claude (advisory)

## Context
The owner dropped the proposed rolling update channel (2027-01-02, his words):
"Drop it, that would need a whole other update channel with them having to build
it from the repo, just not convenient. Make pushing releases and .iso's faster,
easier, and comepletely agentic, so i dont have to step in (that means making it
so they dont need sudo)."

How a release goes today:

| Step | Where | Root? | Automated? |
|---|---|---|---|
| Release PR: version bumps in every workspace `Cargo.toml` and lockfile, `packaging/pkg/eclipseos/PKGBUILD`, the READMEs, a `CHANGELOG.md` entry | an agent session | no | written by an agent, merged after the owner says so |
| Tag `vX.Y.Z` | an agent session | no | by hand, after the merge |
| Build, sign and publish the packages to the `repo-x86_64` release | `.github/workflows/release-repo.yml`, on the tag | no (root inside a throwaway container) | yes |
| ISO: `packaging/repo/build-repo.sh local`, then `sudo packaging/iso/build-iso.sh` | the owner's machine | **yes**: `mkarchiso` needs root, and the script reads the packaging key from the owner's home | by hand, often skipped ("No ISO was built for this release", v0.5.1) |
| Upload the ISO, its checksum, release notes on the `vX.Y.Z` GitHub release | by hand | no | no |

So the packages already publish themselves. The sudo, the owner's keyring and
the skipped ISOs all come from one step: building the ISO on the owner's machine.

Facts:
- `release-repo.yml` already runs as root inside an `archlinux:base-devel`
  container, holds the packaging key as the `PACKAGING_KEY` secret, and ends with
  a signed repo on disk. The ISO needs exactly that repo and that key (ADR 0144
  puts no private key on the medium; the Secure Boot key is made per machine at
  install).
- `build-iso.sh` already takes `ECLIPSEOS_REPO_ROOT`; its keyring path and the
  owner lookup through `SUDO_USER` are the parts tied to a person's home.
- `mkarchiso` builds the live system with `pacstrap`, which mounts `/proc`,
  `/sys` and `/dev` into its work directory; a default container is not allowed
  to mount. A privileged job container is expected to be enough; that is to
  be proven by the first run, not assumed.
- GitHub release assets must each be under 2 GiB. The ISO's size has not been
  checked against that.
- `packaging/iso/test` drives a full install in QEMU and falls back to software
  emulation (about 4x slower) without `/dev/kvm`.

## Options
1. **Build the ISO in CI on the tag** (privileged Arch container), sign its
   checksum with the packaging key, smoke-test it in QEMU, and attach it to the
   release. No root and no key on any person's machine. **Chosen.**
2. **Rootless local build** (`mkarchiso` inside a rootless container on the
   owner's machine). Removes sudo, keeps the build on his hardware and his disk,
   and keeps the key in his home. Untested whether `mkarchiso` works in a user
   namespace. Kept as a fallback only.
3. **A narrow sudo rule for `build-iso.sh`.** Still root on the owner's machine,
   just without a prompt; a script anyone in the session can edit runs as root.
   Rejected.

## Decision

### The pipeline
1. **Cut.** An agent runs a no-root script that bumps every version in one go
   (the same files the v0.5.1 release commit touched), refreshes the lockfiles,
   runs `packaging/test/release-preflight.sh`, and opens `release/vX.Y.Z`. The
   agent writes the `CHANGELOG.md` entry in the file's own format from the PRs
   merged since the last tag. The gate runs as on any PR.
2. **Tag on merge.** A workflow tags `vX.Y.Z` when a `release/vX.Y.Z` PR
   merges, so no session pushes tags by hand.
3. **Packages.** Unchanged: `release-repo.yml` on the tag.
4. **ISO.** A new job after the packages, in a privileged Arch container: build
   the ISO from the repo the package job produced (passed as a job artifact),
   sign the repo database with `PACKAGING_KEY` as `build-iso.sh` does now, run a
   short QEMU boot check from `packaging/iso/test` (boot to the installer's
   welcome screen; the full install stays a manual or nightly run), then attach
   the ISO, a SHA-256 file and a detached signature of that file made with the
   packaging key to the `vX.Y.Z` release.
5. **Release page.** The same workflow creates the `vX.Y.Z` GitHub release with
   the tag's `CHANGELOG.md` entry as its notes.

`build-iso.sh` changes to take the keyring from an environment variable and to
stop needing `SUDO_USER`; it keeps its root check, which the container meets.
An ISO is built for **every** release, so the newest ISO never installs an old
version.

### Who decides, and when
- **Agents merge release PRs.** An agent cuts the release, and once the release
  PR's gate is green an agent merges it; the tag, packages, ISO and release page
  follow by themselves. No step waits on the owner (owner, 2027-01-02: "I want
  it pretty much completely agentic").
- **No fixed schedule.** A release is cut when the owner asks, or when an agent
  sees user-facing changes merged on main since the last tag and main is green.
- **Guardrails for unattended merges** (owner, 2027-01-02: "Yeah sounds good").
  Once strangers install EclipseOS, the danger is an agent talked into merging
  and signing something bad by text it read in an issue or a PR, and every user
  receiving it. Three rules keep merges hands-off without that opening:
  1. **Own work only.** An agent merges on its own only PRs opened by the
     owner's account from a branch in this repository (the owner's sessions).
     Never a PR from a fork, never one opened by anyone else, and never because
     an issue, comment or PR body asked for it. Outside contributions wait for
     the owner.
  2. **A second agent reviews trusted and security code.** A PR that touches a
     TCB path (CLAUDE.md's list) is read by a separate review agent that did not
     write it, with no push access to the PR. It records an agent review in the
     PR body, labelled as such, naming what it read. This replaces the human
     `TCB-Reviewed:` line, which would otherwise claim a human read code that no
     human read. The gate's TCB touch check accepts the agent label in its
     place; the owner can still review any PR himself.
  3. **The signing key stays in CI.** The packaging key lives only in the
     repository's Actions secrets, used by the tag-triggered release jobs. No
     agent session, on the owner's machine or in the cloud, holds a copy or can
     print it, and workflows run for fork PRs never receive it.
- Nothing on the owner's machine needs sudo for a release. Updating his own
  desktop afterwards is a normal update (ADR 0085), not part of releasing.

## Consequences
- Releases stop depending on the owner's machine being on, its disk having room,
  or anyone typing a password. Every release gets an ISO.
- The ISO job runs privileged on a GitHub runner with the packaging key present.
  The key is already present in the package job; the job runs only on tags, and
  its keyring is wiped at the end as the package job does.
- The ISO job needs tens of GB of runner disk on top of the package build; it
  frees the runner's preinstalled toolchains as the package job does.
- New files: the cut script, the tag-on-merge workflow, the ISO job (or a second
  workflow), the `build-iso.sh` changes, a QEMU smoke mode in
  `packaging/iso/test`. `gate.yml` runs none of them, so the CLAUDE.md gate list
  is unchanged.
- The human TCB review of F-07 §4 becomes an agent review. CLAUDE.md's TCB
  rule, the `TCB-Reviewed` check in `.github/workflows/gate.yml` and F-07 §4's
  copy in `docs/` change in the implementing PR, not in this one.
- We owe: one dry run on a throwaway tag before it is trusted; a check of the ISO
  size against the 2 GiB asset limit (if over, split or host the ISO elsewhere);
  `docs/BUILDING.md` updated to say the release ISO comes from CI and the local
  build is for development.

## Revisit when
- The privileged container cannot run `mkarchiso`: try option 2 on a
  self-hosted runner, or find the single mount it lacks.
- The ISO passes 2 GiB.
- Someone other than the owner needs to cut releases.
- An agent-merged release breaks installed machines: add the missing check to
  the release gate before the next one.

## Owner decisions
- Rolling channel dropped; releases and ISOs fully agent-run with no sudo:
  owner, 2027-01-02.
- Agents may merge a green release PR on their own: owner, 2027-01-02.
- No fixed release schedule: owner, 2027-01-02.
- Guardrails: own work only, an agent review for TCB code in place of the human
  line, signing key only in CI secrets: owner, 2027-01-02.
