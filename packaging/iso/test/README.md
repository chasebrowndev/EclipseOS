<!-- SPDX-License-Identifier: AGPL-3.0-only -->
**English** | [Español](README.es.md)

# ISO test harness (headless QEMU)

Drives the EclipseOS live ISO with scripted input so the graphical installer (D-07)
can be tested without a display. Python 3 stdlib only. It **never builds an ISO** and
**never touches host processes**: it records the QEMU pid it spawned in `<work>/qemu.pid`
and only ever signals that pid, after re-checking `/proc/<pid>/cmdline` names its own QMP
socket. No `pkill`/`killall`/`pkill -f` anywhere.

## Prerequisites (Arch)

- `qemu-system-x86_64`, `qemu-img` (package `qemu-base`/`qemu-full`)
- OVMF: `edk2-ovmf` (`/usr/share/edk2/x64/OVMF_CODE.4m.fd` + `OVMF_VARS.4m.fd`; other common
  paths are probed; override with `OVMF_CODE=` and `OVMF_VARS=`)
- `/dev/kvm` read/write for speed; otherwise it falls back to TCG (about 4x slower, default
  timeouts scale accordingly). `--tcg` forces it.
- `python3`. Pillow, `magick`, `pnmtopng` are not needed (PPM to PNG is done in pure Python).
- Optional: `shellcheck` for `run.sh`.

## Files

| file | role |
|---|---|
| `run.sh` | wrapper: `run.sh [--work DIR] <cmd>`, plus `unit` and `compare` shortcuts |
| `vm.py` | VM lifecycle, QMP client, input, screendump, waits, `assert-no-keystroke`, `selftest` |
| `scenario.py` | end-to-end install scenario (`run.sh scenario --iso ...`), see below |
| `compare.py` | `compare.py A.png B.png [--tolerance N] [--max-frac F] [--max-mean M] [--ignore x,y,w,h]` |
| `imgtools.py` | PPM/PNG codec, diff, screen heuristics |
| `test_unit.py` | QEMU-free tests (fake QMP socket): `run.sh unit` |

## Work dir

`--work DIR`, else `$ECLIPSEOS_VM_WORK`, else `$TMPDIR/eclipseos-vm-<uid>`. Holds `disk.qcow2`
(20G), `OVMF_VARS.fd` (copied per work dir), `serial.log`, `qemu.log`, `qemu.pid`, `shots/`.
A work dir inside a git checkout is refused. The QMP socket lives there too, or under
`$XDG_RUNTIME_DIR/evm-<hash>/` when the path would exceed the 108-byte unix socket limit.

The disk and vars persist between `up` runs (installed system survives a reboot test);
`up --fresh` resets them. `up` without `--iso` boots the disk.

## Usage

```
./run.sh selftest                                  # no ISO needed
./run.sh unit
W=$TMPDIR/vm1
./run.sh --work $W up --iso /var/tmp/eclipseos-out/eclipseos-*.iso --fresh [--res 1280x800]
./run.sh --work $W wait-screen stable --timeout 300 --save $W/s.png
./run.sh --work $W shot out.png
./run.sh --work $W key ret          # names are QEMU qcodes: ret esc tab spc shift+tab ctrl+alt+f2 meta_l
./run.sh --work $W type 'Hello, World!'   # US layout, shift handled; '-' reads stdin
./run.sh --work $W move 640 400 ; ./run.sh --work $W click 640 400 [--button right] [--double]
./run.sh --work $W wait-image ref/welcome.png --timeout 120 --tolerance 12 --max-frac 0.03
./run.sh --work $W record-ref ref/welcome.png       # wait until stable, save reference
./run.sh --work $W down                              # by recorded pid only
./run.sh compare a.png b.png --tolerance 8 --max-frac 0.01
```

`compare`/`wait-image` semantics: `--tolerance` is the per-channel delta (0..255) under which a
pixel counts as equal; `--max-frac` is the allowed fraction of differing pixels; `--max-mean`
optionally caps the mean absolute channel difference. Output reports `mean_abs` and `frac_diff`.
`--ignore x,y,w,h` (repeatable) masks regions (clock, animation, spinner). Size mismatch is
always a difference. Exit codes: 0 match, 1 differ, 2 error.

Do not type real secrets: `type` text appears in argv. Use throwaway test passwords. The
harness never logs typed text.

## Zero-keystroke gate

```
# record a reference once (from a known-good boot), then assert against it
./run.sh --work $W assert-no-keystroke path.iso --record ref/welcome.png
./run.sh --work $W assert-no-keystroke path.iso --ref ref/welcome.png [--ignore x,y,w,h] [--timeout 300]
./run.sh --work $W assert-no-keystroke path.iso                # no ref: heuristic only
```

It boots fresh, locks the input path in code (any key/type/click raises), polls the screen and
passes after `--settle` consecutive good polls. Good means: matches the reference within
tolerance, or (no reference) non-blank, not a text console, and not thrashing. On timeout it
fails and saves `shots/failure.png`; exit 0 pass, 1 fail, 2 error. The VM is stopped afterwards
unless `--keep`. The bootloader countdown must expire on its own, which is the point.

## What it can verify

- The ISO boots under UEFI and the screen ends up looking like the reference (pixel-level).
- Scripted keyboard and absolute-pointer input reaches the guest (virtio-tablet, PS/2 keyboard).
- A run reaches "not a text console" without any input; serial console output is captured.
- Regression of screens against recorded references, with tolerance and masks.

## What it cannot verify

- Screen contents semantically: there is no OCR. The `login:` check is a heuristic (sparse,
  uncoloured glyphs on black) plus reference matching; a reference is the reliable signal. A
  `login:` on the serial log is reported as a note only (archiso does not put a getty there).
- Anything that needs a real network, real disks of other sizes, GPU acceleration, Secure Boot
  (plain non-secboot OVMF is used), audio, or BIOS boot.
- Animated screens match only within tolerance or with `--ignore` masks.
- TCG runs are slow enough that the timeouts may need raising.
- Pointer events only reach a compositor that reads the virtio-tablet (kernel `virtio_input`).

## Self-test

`./run.sh selftest` boots OVMF with no disk and no ISO (512 MB), checks QMP, that the screendump
is a valid non-empty PNG, waits for stability, sends `esc`, typed text and a pointer click, then
stops QEMU by pid and confirms it is gone. Screens are left in `<work>/shots/`.

## End-to-end install scenario

```
./run.sh scenario --iso /var/tmp/eclipseos-out/eclipseos-*.iso --work $TMPDIR/e2e \
    [--profile standard] [--disk virtio|nvme] [--disk-size 20G] [--second-disk 8G] [--res 1280x800] \
    [--no-net] [--bios] [--wifi] [--vt-test] [--polkit-workaround] [--encrypt] [--encrypt-wrong-pw] [--reboot-count N] [--kernels linux,linux-lts] [--keep] [--tcg]
```

Boots the ISO fresh, asserts the welcome screen appears with zero keystrokes, then drives ec-setup
with the keyboard (Space, Enter, Down, Tab; two clicks where the UI has no key path), confirms
the compositor's erase prompt (Tab to Erase, Space), waits for `ec-setup-helper` to exit, reboots
to the disk with the ISO ejected, logs in at the greeter and health-checks over SSH. Every step is
shot to `<work>/shots/NN-name.png`; the verdict is `<work>/result.json` (pass/fail per check) and the
exit status (0 pass, 1 a check failed, 2 harness/usage error).

Honest limits:
- No OCR. "Advanced" means the screen changed and settled. The disk name typed on Review is
  predicted (`virtio-eclipse0`, `nvme-QEMU_NVMe_Ctrl_eclipse0`; override with `--disk-by-id`).
- **ec-setup has no remote-access step**, so SSH is planted into the finished install from the live
  session's tty2 root shell (key only, like the opt-in in `eclipseos-postinstall.sh`). Output of
  live-side commands returns over the serial port (`/dev/ttyS0` into `serial.log`).
- Only the Standard and Agentic profiles can be picked in ec-setup (`data::selectable`); the other `--profile`
  values are accepted and reported as a failed `profile_selectable` check without booting.
- `--wifi`: mac80211_hwsim and a hostapd/dnsmasq WPA2 AP (SSID `eclipse-test`) in a netns, installed
  from the mirror over the ethernet SLIRP link (which stays the internet uplink). It tests the wizard's
  join and the carry-over of the connection profile, not a real radio.
- `--no-net` expects the install to stop at its first download; a clean stop is recorded, not asserted
  to a particular banner. `--bios` expects the helper to refuse before any erase prompt.
- Click targets are screen fractions (`CLICK_*` in `scenario.py`), calibrated at 1280x800.
- Throwaway credentials (`tester` / `eclipse-test-pw`) are typed through `type`, so they appear in argv.
- Options: `--stop-at SCREEN` ends the walk at a wizard screen (recorded as a pass), `--force-profile`
  skips the check that the profile is selectable in the wizard, `--boot-entry lts` reboots through the
  Limine menu into the LTS entry and asserts `uname -r`.
- Step pacing uses the wizard's progress bar as truth for the step index; BIOS and 2560x1600 get extra
  pacing because the display lags the keys (about 3 minutes per step at 2560x1600).
- The install needs a disk of at least 16 GiB; smaller disks are asserted to be refused.
- VT round trips before the install are avoided (input died after one on ISOs without the libinput
  resume fix), so the Wi-Fi row needs the fixed ISO.
- The installed `[eclipseos]` repo is `chase-pc:8088` (D-03), unreachable from the VM; `pacman -Sy` notes it.

### Full-disk encryption (`--encrypt`, `--encrypt-wrong-pw`)

```
./run.sh scenario --iso /var/tmp/eclipseos-out/eclipseos-*.iso --work $TMPDIR/e2e-enc --encrypt [--encrypt-wrong-pw] [--res 1920x1080]
```

Covers ADR 0141 (PR #477), which had never been run in a VM. Walk: on Disk, select the disk, click **More
options**, click **Encrypt this disk**; the Passphrase step appears (`eclipse-test-pass`, a throwaway, typed in the
first field, Tab, typed again, Enter); on Review the generated recovery key is ticked as saved (click) before the disk
name is typed. The recovery key itself is never read (no OCR) and never needed. The bar then has 14 segments
(`step_bar_target(screen, encrypt=True)`).

How "really encrypted" is checked, all without host root:
- `disk_is_encrypted`: from the live tty2 root shell, before the first reboot, the raw partition must be
  `crypto_LUKS` (no bare ext4 on the disk), LUKS version 2, `argon2id`, exactly 2 keyslots (passphrase + recovery key).
  The same script then opens it with the throwaway passphrase (`cryptsetup open`) to plant the SSH key, and closes it.
- `limine_cmdline_luks`: the installed `limine.conf` has `rd.luks.name=` and `root=/dev/mapper/cryptroot`.
- `unlock_prompt`: after the install reboot the VM must settle on plain console text (sparse grey glyphs on black,
  `looks_like_text_console`) with SSH silent for three polls. A system that booted without the passphrase would answer
  SSH and fail the run. `tesseract`, if installed, adds the OCR text to the detail (advisory only).
- `unlock_prompt_differs_from_boot`: the prompt screendump differs from the post-login session screen, which is not
  console text.
- `--encrypt-wrong-pw` first types `eclipse-wrong-pass`: `unlock_wrong_refused` (the screen reacts, still a console, SSH
  silent) and `unlock_wrong_prompts_again` (still waiting 15 s later); the right passphrase typed afterwards must boot,
  which proves the prompt came back.
- With `--reboot-count N` every extra reboot stops at the prompt and is unlocked again.

Uncalibrated (no encrypted run has happened): the three clicks (More options, Encrypt tick, "I have saved this key")
have no key path and no known position. The driver scans candidate points (`SCAN_*` in `scenario.py`), hovering
first and keeping the first click that visibly changes the screen (`disk-more-options`, `disk-encrypt-ticked`,
`review-recovery-saved` shots; review them). If it aborts with "no click ... changed the screen", read the shots and pass
`--click-more FX,FY --click-encrypt FX,FY --click-saved FX,FY` (screen fractions). Prefer `--res 1920x1080` so Review,
which now also carries the recovery key, fits without scrolling. `--stop-at passphrase` stops on the new step.
