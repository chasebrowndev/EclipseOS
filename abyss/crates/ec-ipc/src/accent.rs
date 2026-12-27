// SPDX-License-Identifier: AGPL-3.0-only
//! The accent in effect (`general.accent`), for surfaces that cannot use `ec-ui`.

use ec_style_tokens::accent::{FILL, TEXT, TEXT_ON_LIGHT};
use ec_theme::{Rgba, DARK_SEEDS, LIGHT_SEEDS};
use serde_json::Value;

use crate::{Client, Result};

/// `0xrrggbb` values: the accent, and its text shade on a dark and a light ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accent {
    pub fill: u32,
    pub text_dark: u32,
    pub text_light: u32,
}

impl Default for Accent {
    fn default() -> Self {
        Accent {
            fill: FILL,
            text_dark: TEXT,
            text_light: TEXT_ON_LIGHT,
        }
    }
}

impl Accent {
    /// From a `get_theme` reply. `None` if it carries no well-formed accent.
    pub fn from_theme(theme: &Value) -> Option<Accent> {
        let seeds = theme.get("seeds")?;
        let fill = hex(seeds.get("accent")?.as_str()?)?;
        let light = theme.get("scheme").and_then(Value::as_str) == Some("light");
        let chosen = seeds.get("accent_text").and_then(Value::as_str).and_then(hex);
        let base = if fill == FILL {
            Accent::default()
        } else {
            let text = |ground: Rgba| pack(ec_theme::accent_text_for(Rgba::rgb(fill), ground));
            Accent {
                fill,
                text_dark: text(DARK_SEEDS.base),
                text_light: text(LIGHT_SEEDS.base),
            }
        };
        // The theme's own text shade is for the scheme in effect only.
        Some(match chosen {
            Some(c) if light => Accent {
                text_light: c,
                ..base
            },
            Some(c) => Accent { text_dark: c, ..base },
            None => base,
        })
    }
}

impl Client {
    pub fn accent(&mut self) -> Result<Option<Accent>> {
        Ok(Accent::from_theme(
            &self.call("get_theme", serde_json::json!({}))?,
        ))
    }
}

/// One-shot read. `None` when no compositor answers.
pub fn accent() -> Option<Accent> {
    Client::connect().ok()?.accent().ok()?
}

fn hex(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok())?
}

fn pack(c: Rgba) -> u32 {
    let q = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u32;
    q(c.0[0]) << 16 | q(c.0[1]) << 8 | q(c.0[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_accent_and_derives_both_text_shades() {
        let a = Accent::from_theme(&json!({"scheme": "dark", "seeds": {"accent": "#4f9fe0"}})).unwrap();
        assert_eq!(a.fill, 0x4f9fe0);
        assert_ne!(a.text_dark, TEXT);
        assert_ne!(a.text_light, TEXT_ON_LIGHT);
    }

    #[test]
    fn a_chosen_text_shade_applies_to_the_current_scheme_only() {
        let t = json!({"scheme": "light", "seeds": {"accent": "#f2c33c", "accent_text": "#112233"}});
        let a = Accent::from_theme(&t).unwrap();
        assert_eq!((a.text_light, a.text_dark), (0x112233, TEXT));
    }

    #[test]
    fn anything_but_rrggbb_is_refused() {
        for bad in ["", "f2c33c", "#f2c33", "#f2c33cff", "#+2c33c", "#;}x{}"] {
            assert_eq!(
                Accent::from_theme(&json!({"seeds": {"accent": bad}})),
                None,
                "{bad}"
            );
        }
    }
}
