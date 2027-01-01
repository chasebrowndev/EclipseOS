**English** | [Español](README.es.md)

<p align="center">
  <img src="installer/crates/ec-welcome/assets/eclipseos-logo.png" alt="EclipseOS" width="160">
</p>

<p align="center">
  <img src="https://img.shields.io/endpoint?url=https://gist.githubusercontent.com/chasebrowndev/b620b1bbc4d3ba91ccc0385a3cdfe6f9/raw/clones.json" alt="clones">
  <img src="https://img.shields.io/endpoint?url=https://gist.githubusercontent.com/chasebrowndev/b620b1bbc4d3ba91ccc0385a3cdfe6f9/raw/unique-clones.json" alt="unique clones">
</p>

<p align="center">
  <a href="https://github.com/chasebrowndev/EclipseOS/releases/latest"><b>Download the latest ISO</b></a> &nbsp;·&nbsp; <a href="#install">Install guide</a> &nbsp;·&nbsp; <a href="CHANGELOG.md">Patch notes</a>
</p>

> Hello, and welcome to EclipseOS.  
> My gift to the world, my labor of love.  
> I have been working on EclipseOS since 8/28/2026, almost non-stop.  
> The goal of EclipseOS is not recognition, nor is it a quest to surpass others.  
> It is merely my attempt at making something other humans will like.  
> I truly hope you enjoy.\
> — Chase Brown

<table>
  <tr>
    <td rowspan="2" width="60%"><img src="docs/screenshots/hero.png" alt="Eclipse Settings on the EclipseOS desktop"></td>
    <td width="40%"><img src="docs/screenshots/desktop.png" alt="The launcher over the EclipseOS desktop"></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/tiling.png" alt="Tiled terminals"></td>
  </tr>
</table>

<p align="center"><sub>*For photography purposes, adaptive glass (optimized for readability) is turned off in these pictures. The actual default implementation is even more readable.*</sub></p>

<p align="center">
  <img src="docs/screenshots/share-redaction.png" alt="A screen share with a password manager covered by police tape" width="70%"><br>
  <sub>What a screen share sees: the password manager is covered at the source.</sub>
</p>

### Latest release: Xanthic (v0.5.1)

Xanthic means yellowish. The new default wallpapers are a black and gold solar eclipse, and the gold accent now sits on a picture that matches it. EclipseOS also has its own icon theme and its own pointer now, and no longer ships Adwaita. The installer can encrypt the disk. The taskbar is rebuilt in liquid glass, with drawers joined to the bar and live window thumbnails. Bluetooth, power profiles, progress estimates and reopening your apps after a crash work without being asked. If the graphical login can't start, a text login takes over. Version 0.5.1 makes Apotheosis the default terminal, grows Fog into a usable file manager and opens most of Settings to `ec-ctl`. Read the full patch notes in the [CHANGELOG](CHANGELOG.md).

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/light.png" alt="The light scheme: Settings with a live glass preview and a toast"></td>
    <td width="50%"><img src="docs/screenshots/glass-detail.png" alt="A close look at lens glass in Settings: rim light, refraction and colour fringing"></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/lock.png" alt="The lock screen as real glass over the wallpaper"></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/greeter.png" alt="The login screen with Glance tiles"></td>
    <td><img src="docs/screenshots/toasts.png" alt="Notification toasts as glass"></td>
  </tr>
</table>

## What is EclipseOS

EclipseOS is a Linux desktop built on Arch. Its compositor, terminal, file manager, desktop portal and installer are designed together and look and behave as one thing. At the centre is **Abyss**, a Wayland compositor written in Rust. Everything around it is Rust too: the taskbar, launcher, notifications, Settings, the lock and login screens, **Apotheosis** (the terminal), **Fog** (the file manager), the desktop portal and the installer.

It looks like liquid glass: dark by default with a gold accent, with translucent blurred layers, rounded corners, soft depth and fluid motion. It also keeps what is on your screen private when you don't want it seen.

**Philosophy**

- **A whole OS, not a theme.** One design system runs from the installer to the lock screen, so the system feels like one thing.
- **Glass that you can read.** Dark by default with a gold accent. Glass adapts to whatever is behind it, so text stays readable on any wallpaper.
- **Work your way.** A classic desktop, tiling, or a mix of both. Keyboard, mouse, touch and tablet are all first-class.
- **Private by default.** Nothing gets ambient access, and every sensitive operation fails closed. What's on your screen stays yours when you share it. Keystrokes, clipboard and IME are never logged.
- **It stays up.** A bad update or a crashing feature never costs you your session.

## What's different

Other desktops have some of this. EclipseOS was designed around it from the start.

- **Adaptive glass.** Every glass surface measures the backdrop behind it on the GPU, every frame, and shifts its own tint to keep the text on it readable. It darkens over a bright photo and lifts over a dark one. Nothing is read back to the CPU, and no app ever sees your screen to make that happen.
- **Real liquid glass.** Beyond blur there are three styles, `blur`, `frost` and `glass`, which adds refraction, chromatic dispersion, a bevel and rim light. Small controls use a lens material, big surfaces stay clear, and a pane inside a pane reads as its own layer. The compositor draws it, so it is consistent everywhere and costs apps nothing.
- **Glass for apps that don't support it.** Some apps, Firefox among them, always draw opaque windows. *Keyed glass* lets the compositor turn chosen colours in an app's frame into translucent glass. The Firefox add-on uses it, and the Steam add-on does the same for Steam's UI.
- **A compositor-wide animation system.** Windows, workspaces, minimising, layers, focus, taskbar chips and toasts are all animated by the compositor. Pick a preset (`off`, `subtle`, `smooth`, `lively`), tune curves per event, or drop in GLSL transition shaders from an add-on. Reduce-motion is respected everywhere.
- **Radiant tiling.** Splits are weighted and can hold any number of windows, not just pairs. Drag a window and a ghost shows where it will land. Switching layouts and back loses nothing.
- **Move windows from anywhere.** Hold Super and drag on the touchpad, or Alt-drag anywhere in a window.
- **A taskbar with physics.** Chips slide on critically damped springs that can be interrupted mid-motion. Pin apps, rearrange widgets, or write your own that run a command or stream its output. Prefer another bar? `components.bar` swaps in Waybar, Quickshell or none.
- **Screenshots that look like your screen.** The built-in screenshot freezes the frame while you pick a region and renders through the compositor's own pipeline, so shots keep the blur, glass, rounding and shadows. They are redacted by the same rules as a screen share.
- **A terminal that is part of the glass.** Apotheosis is the first-party terminal, written in Rust from the escape-sequence parser up. Its frame, tabs and panes are the same glass as the desktop, and it publishes its content to the compositor so redaction can see it. The terminal grid is the only place a monospace font appears.
- **Your shell on your phone.** The optional remote-shell add-on serves a terminal page to your own devices over Tailscale. It starts at login, you unlock it deliberately, and the compositor lights the eclipse eye while a remote session is live.
- **Add-ons, not forks.** Extras are add-ons: a manifest plus host hooks that are off until you turn them on. Firefox glass, Steam glass, the animation pack, the remote shell and the agent stack are add-ons. Oracle Eyes, which brings the taskbar's eclipse eye to life, is optional and not shipped with the OS.
- **Config that edits like a document.** Settings writes changes into your KDL file in place, byte for byte. Your comments, ordering and formatting survive every change made from the GUI, and [CONFIG.md](docs/CONFIG.md) is generated from the same schema, so the docs can't drift.
- **Hybrid-GPU laptops handled properly.** Each GPU can drive its own screens, with a safe copy path by default and native compositing as an option. Games offload to the discrete GPU, displays are recognised by their EDID, and layouts are remembered per set of monitors.
- **Privacy built into the compositor.** Screen shares are redacted at the source, and the capture indicator is drawn by the compositor so no app can hide it. More [below](#private-by-default).

## The desktop

- **Desktop or tiling, your choice.** In `de` mode you get a stacking desktop with titlebars, maximize, Quick Tile, snapping, desktop icons, Alt-Tab, an overview and hot corners. `wm` mode tiles with Radiant, dwindle and master layouts. `hybrid` sits between the two. Switch at any time and your windows are kept.
- **Dark and light, derived.** Themes are derived from a few seed colours, and contrast is checked automatically. Dark and light are both built in, and the desktop can follow the time of day. Light is paper white, and it is glass too, not frosted plastic.
- **One typeface.** Onest is the interface font everywhere, from the logo to titlebars and prompts. Security prompts keep fixed cells for the text you must verify.
- **A complete desktop, not a parts bin.** The taskbar, launcher with search, notification toasts and history, control centre, Settings, Fog and the screen locker share one design system.
- **Login and lock as Glance tiles.** Both screens are built from content-sized tiles on one layout engine. Pick the tiles and their looks in Settings, choose a session at login, and give the lock screen its own wallpaper per user.
- **Its own icons and pointer.** The shell draws its icons itself from one geometry, and the same set is exported as an icon theme so GTK apps match. The Nib pointer is sharp and follows your accent, in the compositor and for X11 apps. EclipseOS ships no Adwaita.
- **Things that heal themselves.** Bluetooth devices stay connected, the power profile follows what you are doing, a progress gauge estimates time left, and after a crash the shell offers to reopen your apps.
- **Fog, the file manager.** A GPU-drawn explorer with an undo journal for every change. Nothing is ever silently overwritten, and its privileged helper runs only for the one tab that asked for it.
- **A desktop portal that matches.** Apps that ask for a file, a screen to share or a permission get EclipseOS panes, not a foreign toolkit's dialogs.
- **Settings you can't break.** Everything lives in one KDL file that hot-reloads. A bad edit is reported and never takes the session down. Settings has an Overview page, grouped navigation, search that shows where a setting lives, live previews and no Apply button: changes take effect as you make them.
- **Fits the apps you already use.** Firefox and Steam can get the same glass. Multi-monitor and hybrid-GPU laptops are handled, and so are touchpads, touchscreens and tablets.

## Private by default

- **Screen sharing hides what it should.** The compositor redacts at the source. Password managers and marked-secret windows are covered with police tape in shares, recordings and screenshots. Notification toasts are redacted, held back or sent straight to history. Alt-Tab and overview thumbnails never leave the compositor, and a window holding something sensitive is never scanned out directly, so no frame slips past redaction.
- **You always know when you're being captured.** While anything captures the screen, the eclipse eye on the taskbar shows a moving red pupil. The compositor draws it, so an app can't hide it or fake it.
- **Passwords only go where they belong.** The login screen runs inside Abyss in a locked-down kiosk mode, with a plain text login as the last resort if it can't start. Password fields never reach the input method. Admin (polkit) password prompts are drawn by the compositor and sent straight to the root helper, so the desktop-side agent never sees your password.
- **Only approved apps can capture.** Screen capture, input methods, virtual pointers and the clipboard manager admit only the programs you list, by their full path. Everyone else is refused.
- **A real lock screen.** `ec-lock` holds the session until you unlock it. Its glass shows your wallpaper and nothing else, and a test pins that no window content can reach it. If it crashes, it is relaunched and the session stays locked.
- **Prompts no app can fake.** Confirmations are drawn by the compositor above every window, never by a client. They are glass, with the command or path you must check in fixed cells.

## Built to stay up

- **Updates you can walk back.** The previous Abyss build is kept. If a new one crashes at startup, the session falls back to the old one, and "Abyss (previous)" is on the login screen.
- **One broken feature doesn't take the desktop down.** A crash in an optional feature turns that feature off for the session, and you keep working.
- **A gate on every change.** Every pull request runs `rustfmt`, `clippy -D warnings`, the full test suite and `cargo-deny` in each workspace, with a pinned toolchain. Apotheosis also enforces a Rust-only rule. The Wayland conformance suite (WLCS) runs too and reports. Only the owner merges.
- **Spec first.** Three spec volumes and a set of [ADRs](docs/decisions) govern the code. Where code and spec disagree, that is treated as a bug. Changes to the security-critical path get a line-by-line review.

## Agents (in progress)

AI agents are planned as guests on your desktop, not owners of it. That work is **not finished**, and the focus right now is a good, well-rounded OS. The foundations already exist in the tree:

- Agents get their own input seats, so they never steal your focus.
- Every action passes a policy check that fails closed.
- Decisions go into a hash-chained audit log you can verify with `ec-audit`.

The agent stack ships separately, as the optional `eclipseos-agents` add-on, and nothing else on the system depends on it. It is experimental until that work is complete.

## Status

**v0.5.1, early.** The author uses it as their everyday desktop, but expect rough edges. [STATUS.md](docs/STATUS.md) records what is built and verified, and [KNOWNBUGS.md](docs/KNOWNBUGS.md) lists what isn't working yet.

**Hardware.** The author daily-drives it on three machines: an AMD laptop (Framework 13), a desktop with an NVIDIA-only GPU (games included), and a hybrid Intel + NVIDIA laptop. The remaining rough spots are around hybrid setups with several or rotated displays (GPU-03 to GPU-05 in KNOWNBUGS). Other hardware is likely to work but hasn't been seen.

**Known gaps in the security model.** EclipseOS aims for "no ambient authority", and these parts don't meet that yet:
- Clipboard: pasting is deliberately unmediated. Copying a password and pasting it works like anywhere else, because that is useful. The clipboard permission checks in the spec apply to agents, and the agent clipboard path doesn't exist yet.
- Several policy `defaults` (prompt and defer timeouts, dedupe window, hourly breakers, egress caps) run at their built-in values. A different value in `policy.kdl` is parsed and logged as "not enforced", not applied (SEC-06).

Early users should treat the agent and policy layer as experimental.

## Install

**You will need:** a 64-bit UEFI PC, a USB stick (the ISO is a few GB), and an internet connection during install. The 0.5.0 ISO needs Secure Boot off. From the next ISO it can stay on: the USB stick boots with it, and the first start of the installed system shows a one-time key enrollment screen (the installer tells you the code to type). The installer erases the disk you pick, so back up first.

1. **Get the ISO.** Download `eclipseos-YYYY.MM.DD-x86_64.iso` and `SHA256SUMS` from the [latest release](https://github.com/chasebrowndev/EclipseOS/releases/latest) (under *Assets*; the ISO is about 2 GB). Check it before you write it:
   ```
   sha256sum -c --ignore-missing SHA256SUMS
   ```
   It should print `eclipseos-…iso: OK`. Prefer to build your own? See [D-03](docs/design/D-03-installation-media.md) and [BUILDING.md](docs/BUILDING.md).
2. **Write it to a USB stick.** Replace `/dev/sdX` with your stick (check with `lsblk`). Everything on it is erased:
   ```
   sudo dd if=eclipseos-*.iso of=/dev/sdX bs=4M status=progress oflag=sync
   ```
   On Windows or macOS, use [balenaEtcher](https://etcher.balena.io/) or Rufus (DD mode).
3. **Boot from it.** Restart, open your firmware's boot menu (usually F12, F10, F2 or Esc), and choose the USB stick.
4. **Follow the installer.** It is graphical. Pick a profile (Minimal, Standard, Full or Agentic) and it walks you through the rest. Two optional ticks are off by default: **encrypt the disk** (LUKS2 on the root partition, with a passphrase you type at every boot and a recovery key you must save; the boot partition is not encrypted) under More options on the Disk step, and **Gaming** (Steam and 32-bit graphics drivers) on the Apps step. Disk encryption has been tested in a VM only.

Once installed, updates come from the signed EclipseOS package repository with `pacman -Syu`.

## Learn more

| | |
|---|---|
| [Abyss compositor](abyss/README.md) | the window manager at the heart of EclipseOS |
| [CONFIG.md](docs/CONFIG.md) | every setting, what it does and its default |
| [STYLE.md](docs/STYLE.md) | the visual language |
| [ARCHITECTURE.md](docs/ARCHITECTURE.md) | how the pieces fit together |
| [CHANGELOG.md](CHANGELOG.md) | patch notes for every release, newest first |
| [STATUS.md](docs/STATUS.md) | what is built and verified |
| [CONTRIBUTING.md](CONTRIBUTING.md) | how to contribute, and the CLA |
| [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) | how we treat each other |
| [SECURITY.md](SECURITY.md) | the security model and how to report a vulnerability |

## Licence

System code is **AGPL-3.0-only** ([LICENSE](LICENSE)). Protocol definitions and the agent SDKs are **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)). The name and logo are not licensed by the AGPL: [TRADEMARK.md](TRADEMARK.md).
