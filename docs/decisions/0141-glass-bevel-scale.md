<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# 0141 — Per-surface bevel scale for lens glass panes (eclipse_glass_v1 version 4)
Status: proposed
Date: 2026-12-16
Deciders: chase (owner), Claude (advisory)
Amends: 0081 (glass panes, protocol surface), 0130 (protocol version list), 0132 (the keyed lens "Forbidden" sentence, for `bevel_scale` only)

## Context
The lens look (`decoration.blur.glass.lens.*`) is one global setting. Every
lens pane on the desktop takes the same bevel width, so a taskbar chip, a
drawer and a card cannot be tuned apart. The owner wants each surface to
request its own multiplier of the bevel, with the global width staying the
user's base.

The request path is `eclipse_glass_v1`, the only client request that gives
lens glass to a surface (ADR 0081). A pane takes its band from
`decoration.blur.glass.lens.bevel` when its bezel is 0 (`insert_panes`,
`lib.rs`). Layer-shell lens surfaces that get lens geometry from their shape
or size (`GlassPreset::of_sheet`, shaped layers) have no request of their
own: they come from `ext_background_effect_v1`, a standard protocol with no
field to extend. They are not changed by this ADR.

## Decision
`eclipse_glass_surface_v1` gets `set_bevel_scale(scale: fixed)` at
**version 4** (additive; the manager and surface interfaces both bump to 4).

- **Scope: the bevel only.** The effective band of a pane that takes the
  global width is `lens.bevel x scale`. Refraction (strength), rim, dispersion
  and the size-based lens falloff stay global.
- **Range.** The compositor clamps to 0.0..=4.0. A non-finite value is 1.0.
  The clamp is `ec_protocols::glass::clamp_bevel_scale`, shared with clients.
  No error is raised: out-of-range is clamped, as `set_clip` ignores a
  pane it cannot use, so a bad value never drops the client. A scale of 0.0
  is a flat edge: no band and no bend. The shader's 1 px floor is not applied
  to it (`glass::flat_bevel_bend`).
- **Order.** `bevel = lens.bevel x scale`, then the existing caps apply
  (`effects::lens_bevel`: at most 40% of the pane's shorter side, and the
  small-shape rules in `effective_bend`). Nothing bypasses them.
- **Double-buffered.** The scale is part of the pending pane set, latched on
  `wl_surface.commit` with the panes, as `set_clip` is. It persists across
  `set_panes` until set again, and a new object starts at 1.0. The scale lives
  in the surface's `GlassState` cached state beside the clip; there is no new
  global state and no lock.
- **Old clients.** A client that never sends it, or binds version 3, is drawn
  exactly as before: the default is 1.0. A version 3 object that sends it
  changes nothing (fail closed, as `set_joins` on v2).
- **Panes with an explicit bezel** carry their own band (`band()`). The scale
  does not touch them: it multiplies only the global width, which is what
  "bevel = global x scale" means.

## Keyed lens windows (ADR 0132)
A keyed window's lens is requested over `set_client_strips`, not
`eclipse_glass_v1`. The owner amended ADR 0132's "Forbidden" sentence: a key
may carry `bevel_scale`, a bounded multiplier of the global bevel band only.
- Parsed in `ec-abyss/src/ipc/client_strips.rs` into `Keys::bevel_scale`
  (`ec-abyss-render/src/userdata.rs`), one value per key, default 1.0.
- Clamped to 0.0..=4.0 by `clamp_bevel_scale`; non-finite is 1.0; a
  non-number is `invalid_params`.
- A window's lens takes the scale of its first live lens key
  (`Keys::lens_bevel_scale`). It is read in `keyed_lens::lens_uniforms`, the one
  path both the live and still renders use. The strength, dispersion and rim
  are not touched.

## Layer-shell lens (`eclipse_lens_v1`, version 1)
A layer surface whose glass is a lens (a shaped layer, or a sheet under 48 px)
has no `eclipse_glass_v1` object, and `ext_background_effect_v1` is a standard
protocol with no field to extend. So a companion, `eclipse_lens_v1`
(`ec-protocols/protocols/eclipse-lens-v1.xml`), carries the one value:
- `eclipse_lens_manager_v1.get_lens(surface)`: one per `wl_surface`, a second
  is `lens_exists`. Bound by the same allow-list as `eclipse_glass_v1`.
- `eclipse_lens_v1.set_bevel_scale(scale: fixed)`: the same clamp as above, latched
  on `wl_surface.commit` (`LayerLensState`), default 1.0, reset to 1.0 on
  destroy. Out of range never drops the client.
- Applies only to a Lens-preset layer (`GlassPreset::Lens`). A layer that takes
  the Regular preset, or a bezel, keeps the global width.
- Rendered in `ec-abyss-render/src/lib.rs` (the layer's blur request): the
  band is `lens.bevel x scale`, then the existing caps.

## Shell panes
- `ec-ui` binds `eclipse_glass_v1` at version 4 and exposes
  `ec_ui::glass::set_bevel_scale(f32)`, default 1.0, process-wide (every pane
  of the process). It is sent only when it differs from the last value sent,
  so the default sends nothing. No pane in the tree passes a non-default scale.
- Per-surface tuning in the shell (a different scale per pane of one app) is a
  follow-up.

## Consequences
- Easier: a surface can have its own bevel width while the user keeps one
  base setting.
- Harder: the lens bevel now depends on the surface as well as the config, so
  a bar and its drawer may differ if a client sets it. The effective value is
  visible only from the surface's own request.
- No new cost: the multiply is one float on the pane set, and the bevel
  feeds the same uniform. Reach depends on refraction only, so the blur
  region does not change with the scale.

## Status of the implementation
Landed, `proposed` until the headless check below is done:
- `eclipse_glass_v1` version 4 (`set_bevel_scale`), the shared clamp in
  `ec-protocols/src/glass.rs`, `PaneSet::bevel_scale`, the scaled bevel at both
  lens call sites in `ec-abyss-render/src/lib.rs`, the handler in
  `ec-abyss/src/protocols/standard/glass.rs`.
- Flat edge at 0.0 for bezel-0 panes, and for a lens layer or a keyed lens
  (`glass::flat_bevel_bend`).
- Keyed windows: `bevel_scale` per key on `set_client_strips` (ADR 0132 amended).
- Layer lens: `eclipse_lens_v1` version 1 (`ec-protocols/protocols/eclipse-lens-v1.xml`),
  handler `ec-abyss/src/protocols/standard/lens.rs`, render read in the layer
  blur request.
- `ec-ui` binds `eclipse_glass_v1` at version 4 with a default-1.0 setter.
- CONFIG and spec notes.

Tests: the clamp, the default, the product with the global bevel, the lens caps
after the scale, persistence across `set_panes`, the commit latch, the v3
fail-closed path, the flat edge at 0.0, `bevel_scale` parsing and clamping,
and the lens global (commit latch, clamp, `lens_exists`, allow-list, version 1).
A `wl_fixed` cannot carry NaN, so the non-finite rule is tested on the clamp
only.

Owed before this leaves `proposed`: a headless visual check of a pane (or a
lens layer) with a non-default scale against the same surface at 1.0
(`headless-capture-recipe`). No pane sends a non-default scale, so this is
visible only in a test surface.
