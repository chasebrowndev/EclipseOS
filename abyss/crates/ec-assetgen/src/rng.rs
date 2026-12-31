// SPDX-License-Identifier: AGPL-3.0-only
//! The random stream behind the wallpaper dither: numpy's `default_rng(seed)`.
//!
//! SeedSequence hashes the seed into four 64-bit words, PCG64 (XSL-RR 128/64)
//! runs on them, and numpy's conversions turn the words into floats. The
//! dither must come out the same as the Python generator's, so the same
//! arithmetic is kept; the unit tests pin it to numpy's own raw outputs.

const INIT_A: u32 = 0x43b0_d7e5;
const MULT_A: u32 = 0x931e_8875;
const INIT_B: u32 = 0x8b51_f9dd;
const MULT_B: u32 = 0x58f3_8ded;
const MIX_MULT_L: u32 = 0xca01_f9dd;
const MIX_MULT_R: u32 = 0x4973_f715;
const XSHIFT: u32 = 16;
const PCG_MULT: u128 = 0x2360_ED05_1FC6_5DA4_4385_DF64_9FCC_F645;

fn hashmix(value: u32, hash_const: &mut u32) -> u32 {
    let mut v = value ^ *hash_const;
    *hash_const = hash_const.wrapping_mul(MULT_A);
    v = v.wrapping_mul(*hash_const);
    v ^ (v >> XSHIFT)
}

fn mix(x: u32, y: u32) -> u32 {
    let r = MIX_MULT_L
        .wrapping_mul(x)
        .wrapping_sub(MIX_MULT_R.wrapping_mul(y));
    r ^ (r >> XSHIFT)
}

/// numpy `SeedSequence(seed).generate_state(4, np.uint64)` for a one-word seed,
/// viewed as little-endian 64-bit words.
fn seed_words_u64(seed: u32) -> [u64; 4] {
    const POOL: usize = 4;
    let mut mixer = [0u32; POOL];
    let mut hc = INIT_A;
    for (i, m) in mixer.iter_mut().enumerate() {
        let data = if i == 0 { seed } else { 0 };
        *m = hashmix(data, &mut hc);
    }
    for src in 0..POOL {
        for dst in 0..POOL {
            if src != dst {
                let h = hashmix(mixer[src], &mut hc);
                mixer[dst] = mix(mixer[dst], h);
            }
        }
    }
    let mut words = [0u32; 8];
    let mut hc = INIT_B;
    for (i, out) in words.iter_mut().enumerate() {
        let mut d = mixer[i % POOL] ^ hc;
        hc = hc.wrapping_mul(MULT_B);
        d = d.wrapping_mul(hc);
        *out = d ^ (d >> XSHIFT);
    }
    let mut q = [0u64; 4];
    for (i, w) in q.iter_mut().enumerate() {
        *w = words[2 * i] as u64 | ((words[2 * i + 1] as u64) << 32);
    }
    q
}

/// PCG64 as numpy seeds it: state from the first two words, increment from the last two.
pub struct Pcg64 {
    state: u128,
    inc: u128,
    has_u32: bool,
    buffered: u32,
}

impl Pcg64 {
    /// numpy `np.random.default_rng(seed)` for a one-word seed.
    pub fn seeded(seed: u32) -> Self {
        let w = seed_words_u64(seed);
        let initstate = ((w[0] as u128) << 64) | w[1] as u128;
        let initseq = ((w[2] as u128) << 64) | w[3] as u128;
        let inc = (initseq << 1) | 1;
        let mut rng = Pcg64 {
            state: 0,
            inc,
            has_u32: false,
            buffered: 0,
        };
        rng.step();
        rng.state = rng.state.wrapping_add(initstate);
        rng.step();
        rng
    }

    fn step(&mut self) {
        self.state = self.state.wrapping_mul(PCG_MULT).wrapping_add(self.inc);
    }

    /// The next raw 64-bit output (XSL-RR).
    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let s = self.state;
        let xorshifted = ((s >> 64) as u64) ^ (s as u64);
        xorshifted.rotate_right((s >> 122) as u32)
    }

    /// numpy's 32-bit draw: the low half of a 64-bit output, then its high half.
    pub fn next_u32(&mut self) -> u32 {
        if self.has_u32 {
            self.has_u32 = false;
            return self.buffered;
        }
        let v = self.next_u64();
        self.has_u32 = true;
        self.buffered = (v >> 32) as u32;
        v as u32
    }

    /// `random(dtype=np.float32)`: 24 random bits, in [0, 1). Numpy takes the
    /// top 24 bits of each 32-bit draw, low half first (checked in the tests).
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0f32 / 16_777_216.0f32)
    }

    /// `random()`: 53 random bits, in [0, 1).
    #[cfg(test)]
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0f64 / 9_007_199_254_740_992.0f64)
    }
}

#[cfg(test)]
mod tests {
    use super::Pcg64;

    /// `np.random.default_rng(7).bit_generator.random_raw(3)`.
    #[test]
    fn raw_outputs_match_numpy() {
        let mut r = Pcg64::seeded(7);
        assert_eq!(r.next_u64(), 0xa006_41a9_f1e5_4a8b);
        assert_eq!(r.next_u64(), 0xe5af_cdbc_af26_6a95);
        assert_eq!(r.next_u64(), 0xc693_565f_940a_f962);
    }

    /// `default_rng(7).random(6, dtype=float32)` and `default_rng(7).random(4)`.
    #[test]
    fn floats_match_numpy() {
        let mut r = Pcg64::seeded(7);
        let f32s = [0.9449049_f32, 0.6250954, 0.6841799, 0.89721376];
        for want in f32s {
            assert_eq!(r.next_f32(), want);
        }
        let mut r = Pcg64::seeded(7);
        let f64s = [
            0.625_095_466_604_667_f64,
            0.897_213_800_969_575_5,
            0.775_685_690_245_193_5,
        ];
        for want in f64s {
            assert!((r.next_f64() - want).abs() < 1e-15);
        }
    }
}
