// SPDX-License-Identifier: AGPL-3.0-only
//! Colour temperature to a gamma ramp.
//!
//! A blackbody approximation (Tanner Helland's fit of the Planckian locus)
//! normalised so [`NEUTRAL_K`] is exactly the identity ramp: the display's own
//! white point is what 6500 K means, and below it each channel only ever gets
//! dimmer, red last.

/// The display's own white point: no change.
pub const NEUTRAL_K: u32 = 6500;
/// Warmest temperature the daemon will draw.
pub const MIN_K: u32 = 1900;
/// Most the ramp is ever scaled down, percent (the config caps `dim` here).
pub const MAX_DIM: f32 = 70.0;

/// Per-channel gain in `0.0..=1.0` for `kelvin` (clamped to
/// [`MIN_K`]..=[`NEUTRAL_K`]) and `dim` percent (clamped to `0..=`[`MAX_DIM`]).
/// Dimming scales every channel by `(100 - dim) / 100`, on top of the tint.
/// This scales the gamma ramp; it is not the backlight.
pub fn gains(kelvin: f32, dim: f32) -> [f32; 3] {
    let scale = 1.0 - dim.clamp(0.0, MAX_DIM) / 100.0;
    let mut g = tint(kelvin);
    for c in &mut g {
        *c *= scale;
    }
    g
}

fn tint(kelvin: f32) -> [f32; 3] {
    let k = kelvin.clamp(MIN_K as f32, NEUTRAL_K as f32);
    let raw = |k: f32| -> [f32; 3] {
        let t = k / 100.0;
        let r = 255.0;
        let g = (99.470_8 * t.ln() - 161.119_57).clamp(0.0, 255.0);
        let b = if t <= 19.0 {
            0.0
        } else {
            (138.517_73 * (t - 10.0).ln() - 305.044_8).clamp(0.0, 255.0)
        };
        [r, g, b]
    };
    let white = raw(NEUTRAL_K as f32);
    let c = raw(k);
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = (c[i] / white[i]).clamp(0.0, 1.0);
    }
    // Exact identity at the neutral point, whatever the float rounding did.
    if k >= NEUTRAL_K as f32 {
        return [1.0; 3];
    }
    out
}

/// The three ramps back to back, `size` entries each: red, then green, then
/// blue, in the layout `zwlr_gamma_control_v1.set_gamma` reads.
pub fn ramp(kelvin: f32, dim: f32, size: usize) -> Vec<u16> {
    let g = gains(kelvin, dim);
    let mut out = Vec::with_capacity(size * 3);
    let last = size.saturating_sub(1).max(1) as f64;
    for gain in g {
        for i in 0..size {
            let v = (i as f64 / last) * f64::from(gain) * f64::from(u16::MAX);
            out.push(v.round() as u16);
        }
    }
    out
}

/// [`ramp`] as the bytes of the fd: native-endian `u16`s.
pub fn ramp_bytes(kelvin: f32, dim: f32, size: usize) -> Vec<u8> {
    ramp(kelvin, dim, size)
        .into_iter()
        .flat_map(u16::to_ne_bytes)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(size: usize) -> Vec<u16> {
        let last = (size - 1) as f64;
        let one: Vec<u16> = (0..size)
            .map(|i| (i as f64 / last * f64::from(u16::MAX)).round() as u16)
            .collect();
        one.repeat(3)
    }

    #[test]
    fn neutral_is_the_identity_ramp() {
        for size in [2, 256, 1024] {
            assert_eq!(ramp(6500.0, 0.0, size), identity(size));
        }
        assert_eq!(ramp(9000.0, 0.0, 256), identity(256), "above neutral clamps");
    }

    #[test]
    fn the_ramp_is_three_channels_of_the_asked_length() {
        let r = ramp(3400.0, 0.0, 256);
        assert_eq!(r.len(), 3 * 256);
        // Every channel starts at black and rises monotonically.
        for ch in r.chunks(256) {
            assert_eq!(ch[0], 0);
            assert!(ch.windows(2).all(|w| w[0] <= w[1]));
        }
        // Red is untouched; blue is cut the most.
        assert_eq!(r[255], u16::MAX);
        assert!(r[256 + 255] < r[255]);
        assert!(r[512 + 255] < r[256 + 255]);
    }

    #[test]
    fn warming_never_brightens_a_channel() {
        let mut prev = gains(6500.0, 0.0);
        for k in (MIN_K..6500).rev().step_by(50) {
            let g = gains(k as f32, 0.0);
            for c in 0..3 {
                assert!(g[c] <= prev[c] + 1e-6, "{k}K channel {c}: {} > {}", g[c], prev[c]);
            }
            assert_eq!(g[0], 1.0, "red stays full");
            prev = g;
        }
    }

    #[test]
    fn the_floor_is_clamped_and_stays_visible() {
        assert_eq!(gains(100.0, 0.0), gains(MIN_K as f32, 0.0));
        let g = gains(MIN_K as f32, 0.0);
        assert!(g[1] > 0.1, "green must not black out at the floor: {g:?}");
    }

    #[test]
    fn bytes_are_native_endian_u16s() {
        let b = ramp_bytes(3000.0, 10.0, 16);
        assert_eq!(b.len(), 16 * 3 * 2);
        let back: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_ne_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(back, ramp(3000.0, 10.0, 16));
    }

    #[test]
    fn a_degenerate_size_does_not_panic() {
        assert_eq!(ramp(3000.0, 0.0, 0).len(), 0);
        assert_eq!(ramp(3000.0, 0.0, 1).len(), 3);
    }

    #[test]
    fn dim_zero_changes_nothing() {
        assert_eq!(gains(3400.0, 0.0), tint(3400.0));
        assert_eq!(ramp(6500.0, 0.0, 64), identity(64));
    }

    #[test]
    fn dim_alone_scales_every_channel_equally_and_monotonically() {
        let mut prev = 1.0;
        for d in 0..=70 {
            let g = gains(6500.0, d as f32);
            assert_eq!(g[0], g[1]);
            assert_eq!(g[1], g[2]);
            assert!(g[0] <= prev);
            assert!((g[0] - (1.0 - d as f32 / 100.0)).abs() < 1e-6);
            prev = g[0];
        }
        let r = ramp(6500.0, 50.0, 256);
        assert_eq!(r[255], (f64::from(u16::MAX) * 0.5).round() as u16);
    }

    #[test]
    fn dim_and_temperature_compose() {
        let w = gains(3000.0, 0.0);
        let both = gains(3000.0, 40.0);
        for c in 0..3 {
            assert!((both[c] - w[c] * 0.6).abs() < 1e-6);
        }
        assert!(both[2] < both[1] && both[1] < both[0], "tint order kept");
    }

    #[test]
    fn dim_never_exceeds_the_cap() {
        assert_eq!(gains(6500.0, 100.0), gains(6500.0, MAX_DIM));
        assert_eq!(gains(6500.0, -5.0), [1.0; 3]);
        assert!(
            gains(MIN_K as f32, 500.0)[0] >= 0.3 - 1e-6,
            "the screen never goes near black"
        );
        let r = ramp(6500.0, 100.0, 256);
        assert!(r[255] >= (f64::from(u16::MAX) * 0.3).round() as u16 - 1);
    }

    #[test]
    fn identity_only_at_neutral_and_zero_dim() {
        assert_eq!(gains(6500.0, 0.0), [1.0; 3]);
        assert_ne!(gains(6500.0, 1.0), [1.0; 3]);
        assert_ne!(gains(6400.0, 0.0), [1.0; 3]);
    }
}
