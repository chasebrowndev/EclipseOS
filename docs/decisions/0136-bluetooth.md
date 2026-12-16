# 0136 — Bluetooth that just works
Status: proposed
Date: 2026-12-07
Deciders: chase (owner), Claude (advisory)
Relies on: 0038, 0053, 0066, 0131; D-01 §package set, D-03 §8, D-05

## Context
Bluetooth is the part of desktop Linux people stop trusting first. The owner's bar is the
phone experience: earbuds come out of the case and connect, a controller wakes and
works, and when something breaks the machine repairs it before anyone has to notice.

What exists (ADR 0053, 0066): a zbus BlueZ client (`ec-services/src/status/bluetooth.rs`),
one pairing agent (`ec-pairing`) that routes PINs through `ec-secret-prompt`, a bar cell
and drawer, and a paired-devices list on the Network settings page. What is missing:

- Nothing detects or repairs failure. A connect that fails once stays failed; an adapter
  that wedges after resume stays wedged; `pair()` ignored a failed `Trusted` write, so a
  device could pair and then never reconnect.
- Settings has no Bluetooth page. Bluetooth shares Network's page and cannot scan, pair
  or connect from it.
- The image sets no BlueZ options (`FastConnectable`, `JustWorksRepairing`), keeps a USB
  adapter's autosuspend on, gives apps no `hidraw` on Sony controllers, and the
  archinstall path (`eclipseos-postinstall.sh`) did not enable `bluetooth.service`,
  diverging from D-03 §8.
- The trigger was a DualSense Edge that would not pair or reconnect on the mainframe box.

What we do not know: how each failure presents on real hardware. No adapter was
available when this was written, so every behaviour below is proven against a fake
`org.bluez` and a virtual controller, and the hardware checks are listed as owed.

Hard limits, stated so nobody expects more:
- The AirPods case-open popup for *unpaired* devices rides Apple's proprietary
  advertisements. We cannot do it for AirPods. For any device in pairing mode we offer a
  nearby suggestion instead.
- "Earbuds out of the case connect by themselves" for a *paired* device is
  device-initiated reconnect. It works only when the bond is trusted, the adapter is
  powered and page-scanning, the profiles are accepted and PipeWire switches output. We
  make each link deterministic; we cannot make a device that never calls us call us.

## Options
1. **Keep the pane-local model**: the bar and Settings each poll BlueZ and heal on their own.
   Smallest change. Healing stops when a pane closes, the logic is written twice, and the
   two disagree about state.
2. **Fold healing into `ec-pairing`.** One fewer process. It mixes the agent, which handles
   secrets, with long-running retry logic that does not need them.
3. **A new session service, `ec-bluetoothd`.** One owner of health and one state stream
   for every pane. One more unit.
4. **Replace BlueZ.** Out of scope; BlueZ is the kernel's partner and the whole ecosystem.

## Decision
Option 3. `ec-bluetoothd` is a non-TCB session service in `ec-services` (it holds no
capability and enforces no policy; a compromised one can annoy the human, not escalate).
It owns a per-device state machine and a healing ladder, and publishes one stream,
`org.eclipse.Services.Bluetooth`, that the bar and Settings consume instead of speaking
BlueZ themselves. `ec-pairing` stays the only agent and the only holder of PINs.

**Healing ladder**, cheapest first, with jittered backoff and a circuit breaker, so it can
never loop or spam. After N failed passes it stops and marks the device `NeedsYou` with a
reason; a human action resets it.
1. Retry `Connect` for a trusted device that should be connected.
2. Re-assert `Trusted`, `Blocked=false`, adapter `Powered`.
3. Audio with no usable profile: reconnect once.
4. Stale bond: report, never delete silently. The UI offers one-tap re-pair.
5. Wedged adapter: rfkill unblock, then restart `bluetooth.service`, then re-power.

**Privilege.** Step 5 is the only step that touches system state. A polkit rule allows
exactly `restart` of `bluetooth.service` to the active local session. There is no
privileged helper and no module reload or USB unbind: that class of fix stays out until
real hardware shows it is needed, and then it is its own ADR with an owner review.
No boot-time rfkill unit either: systemd already restores a deliberate "off", and a
unit that overrode it would fight the owner's choice.

**Image.** `packaging/bluetooth/`: `ec-bluetooth-tune` sets `FastConnectable`,
`JustWorksRepairing=always`, and pins `AutoEnable`, `ReconnectAttempts` and
`UserspaceHID` in bluez's own conf files, re-run by a pacman hook (BlueZ 5.88 reads no
drop-in directory); a udev rule keeps `btusb` awake and gives `hidraw` to Sony
controllers; WirePlumber is left alone, because its defaults already auto-switch to the
headset profile when a mic opens and give Bluetooth sinks a higher priority than ALSA.
`bluetooth.service` is enabled on every install path.

**Settings.** Bluetooth gets its own page under Devices and leaves Network. The old
search target and deep link keep resolving.

**Failures are sentences.** Every error maps to a plain sentence and one action ("Hold
PS and Create until the light flashes"), never a BlueZ error string.

## Consequences
- Easier: one place to reason about connection health; the bar and Settings cannot
  disagree; controllers and earbuds each get class-specific guidance.
- Harder: one more unit to keep running (`Restart=always`); the bar cell must still read
  fail-soft when the daemon is down.
- Forbidden: logging device names, addresses (a short hash only), PINs or HID content;
  silently deleting a bond; any privileged action beyond the one polkit rule.
- We owe: unit tests for every ladder rung against a fake BlueZ; the greeter and lock
  case (a Bluetooth keyboard before login) relies on BlueZ's own reconnect, since the
  daemon is session-level, and needs a hardware check.
- **Unverified on hardware, owed before this is called done**: DualSense Edge pairing and
  reconnect after sleep; earbuds connect, default-sink switch and mic profile; a
  Bluetooth keyboard at the greeter.

## Open for the owner
- `ClassicBondedOnly=false` is the commonly cited fix for some controllers (DualShock 4,
  Switch Pro). It also lets a device that never paired open an HID connection, which is a
  keyboard-injection hole. It is **not** set. If the DualSense Edge proves to need it, that
  is a decision to make on the hardware, with the trade-off in front of you.
- Whether nearby-device suggestions default on. They cost scan duty cycle.

## Revisit when
Real-hardware testing shows a failure the ladder cannot reach, BlueZ ships a main.conf
drop-in directory (retire the tune script), or LE Audio (BAP) devices are common enough to
need their own handling.
