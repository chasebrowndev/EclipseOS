# EclipseOS design language (M1)

The shared rules and values that every first-party surface follows: bar, launcher,
lock, greeter, notifications and Settings. [`STYLE.md`](STYLE.md) is the art
direction, with the per-component numbers. This file is what to check a surface
against. Where this file records an owner decision that STYLE.md or the code does
not yet reflect, the decision wins and the row in section 8 says what is left.

## 1. Where values live

| What | Source |
|---|---|
| Default accent, spacing, radii, type sizes, motion | `abyss/crates/ec-style-tokens/src/lib.rs` |
| Colour seeds, derived dark and light palettes | `abyss/crates/ec-theme/src/lib.rs` |
| DE transcription (the only one) | `shell/crates/ec-ui` (`tokens`, `theme`, `surface`, `motion`) |
| Login and lock shapes | `shell/crates/ec-glance/src/cells.rs` |
| Compositor glass, blur, shadow, animation defaults | `abyss/crates/ec-abyss-config/src/` |

## 2. Colour

- Dark seeds: base `#0b0906`, ink `#ffffff`, accent `#f2c33c`, accent text `#f5cf5c`.
  Light seeds: base `#faf9f6`, ink `#1a1610`, accent text `#856000`.
- Frost tint `#17140f` at .4. Dark glass smoke `#0e0c09`.
- Danger: `#e0553f` dark, `#bd3a26` light. The greeter on light glass uses
  `#701609`, because it sits straight on the wallpaper and needs the contrast.
- Light cell fill (ink intent): .065 rest, .105 hover, .145 press.
- Light cell rim (ink intent): .12 rest, .18 hover and focus, .24 focus and hover, .05
  minimized. The compositor and `ec-theme` use the same figures.
- Dark cell fill (sRGB intent): .09 rest, .13 hover, .17 press.
- Panes take colour from the palette. No literal colour, except where the colour
  is the data (a swatch, a picker, a preview of a user's setting).

## 3. Accent

- **Never hard-code gold; use the accent colour.** Read `accent` and `accent_text` from the
  live palette. Before a palette exists, use `ec_style_tokens::accent`. Trusted prompts use
  that compiled-in default, never the user's colour (COMP-10 §5). "Gold" below means the accent.
- One live gold per pane: a label, a rim, a small mark or the selected state. The bar is
  the exception: its focused window chip and its active workspace number both take the accent.
- Gold is never a ground for a pill, chip, row or button.
- No gradients of the accent.
- The boot menu takes the accent at install and on the next Startup change, not when the
  accent changes. This is intended: Limine's file is static and writing it needs a password.

## 4. Focus, hover and glass

- Focus and selection are a brighter fill plus a crisp rim. No glow, no halo.
- Every control has a hover state.
- Blur and the glass material are the compositor's. A client paints only fill and
  rim, and no opaque ground while blur is on.

## 5. Shape and type

- Window corner radius: **9**, the compositor's `decoration.rounding`. A surface
  reads it from the compositor and falls back to the same value.
- Cards 13, insets 10, pills 99, chips 6, toast cards `max(rounding, 20)`.
- Login and lock: 22 for cards and panes, 14 for cells, pill for controls, and
  one card shadow (offset 16, blur 36), defined in `ec-glance`.
- Window shadow and blur are the compositor's shipped defaults: a 16px halo with no drop,
  blur `size` 8 with 4 passes.
- Spacing comes from `space::*`, hairlines from `space::HAIRLINE`.
- Onest only. Sizes from `size::*`: pane title 24, card title and body 13,
  small body 12, data 11.5, micro 10, big numbers 32. Weights 400, 500, 600.

## 6. Motion

- Durations and curves come from `ec_style_tokens::motion` and `ec_ui::motion`
  (default 220 ms). A surface with its own physics shares one definition.
- Poll intervals, timeouts and debounces are not motion and may stay local.

## 7. Icons

- First-party marks are drawn in-process (`ec_ui::icons`, `ec_ui::widget::art`).
- Applications' own icons (app icons, tray items, notification art) are theirs and
  are loaded as supplied.
- A name a user writes in their config (a quick action or custom widget `icon`)
  is drawn if the set has it, and otherwise loaded from the icon theme.

## 8. Owner decisions (1-8: 2026-12-13; 9-11: 2026-12-29)

| # | Decision |
|---|---|
| 1 | Window radius 9 |
| 2 | Draw our own icons |
| 3 | Light cell .065 / .105 / .145 |
| 4 | Frost tint `#17140f` |
| 5 | Warm the smoke tint toward the base |
| 6 | Keep the Glance card radius (22) and record it in STYLE.md |
| 7 | Delete the dead lock constants |
| 8 | STYLE.md follows the shipped dark cell alphas |
| 9 | Light cell rim follows the compositor's alphas |
| 10 | Keep the shipped window shadow and blur defaults |
| 11 | The boot menu keeps taking the accent at install and on a Startup change |

## 9. Not yet decided

Nothing open.
