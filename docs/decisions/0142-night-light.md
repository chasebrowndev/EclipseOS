# 0142 — Night light: a gamma-control daemon, manual switch and fixed schedule
Status: proposed
Date: 2026-12-25
Deciders: chase (owner), Claude (advisory)

## Context
Abyss implements `zwlr_gamma_control_manager_v1` (COMP-06 §1 lists
`wlr_gamma_control` for "night light") but nothing consumed it, so the screen
could not be warmed in the evening. ADR 0084 rules out using the machine's
location, which is what a sunrise/sunset schedule needs.

## Options
1. A compositor feature: abyss applies the tint in its own render path. Touches
   the render hot path and every output backend for what is a slow, rare change.
2. A client daemon holding `wlr_gamma_control`, as `wlsunset` and `gammastep` do.
   The compositor already restores the identity ramp when a control drops, and
   the tint never reaches captures taken by the compositor's own render path.
3. Sunrise/sunset from geolocation or a timezone guess. Forbidden by ADR 0084.

## Decision
Option 2. `ec-nightlight` (`shell/crates/ec-nightlight`) is a headless user
unit in `abyss-session.target`, a plain `zwlr_gamma_control_v1` client with no
authority of its own. Per output it creates a control, reads the ramp size and
sends a blackbody-approximated ramp (6500 K is exactly the identity, floor
1900 K) through a memfd. Changes to either control fade together over about three seconds. When the
screen is neutral (6500 K and dim 0) and settled it destroys its controls, leaving outputs free for
another gamma client. An output that answers `failed` or a gamma size of 0
(a nested or headless session, a backend without a LUT) is logged once, left
alone and retried on the slow tick; it never takes the daemon down.

Settings are `abyss.kdl` keys, read over the control socket as the bar and the
toast stack read theirs (`get_config {path}`, refetched on the `config` event):

- `night-light.enabled` (bool, `#false`): master switch.
- `night-light.temperature` (int 1900..6500 K, `3400`).
- `night-light.dim` (int 0..70 percent, `0`): brightness reduction, independent
  of the temperature. The daemon multiplies the final ramp, all three channels,
  by `(100 - dim) / 100`. Dim only is 6500 K with a dim; warm only is dim 0;
  both compose. The cap of 70 keeps the screen from going near black. This
  scales the gamma ramp (it lowers contrast as well as brightness); it is not
  the backlight, which Abyss does not touch here.
- `night-light.schedule` (`off` | `custom`, `off`): `off` warms whenever
  enabled; `custom` warms only inside `from`..`to`, and only while enabled.
- `night-light.from`, `night-light.to` (`"HH:MM"` local, `"21:00"`, `"07:00"`).
  A window ending before it starts wraps midnight; equal times are an empty
  window.

There is no location mode. `ec-ctl nightlight on|off` sets `night-light.enabled`.

## Consequences
- No TCB path is touched; the compositor change is config schema only.
- Gamma is per output and applies to what the display shows, so colour-critical
  work wants the switch off.
- Needs a DRM backend that exposes a gamma LUT. Nested winit and headless
  sessions refuse the control; the feature is a no-op there.
- Owed: a Settings page (the keys sit on `effects/graphics` until it exists),
  and a real-hardware check of the tint on the DRM backend.

## Revisit when
A compositor-side per-output colour pipeline lands (HDR or ICC work), which
would be the better home for the tint, or the owner wants a sunrise schedule
that does not need a location.
