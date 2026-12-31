//! Reproduce `random.Random(integer)` for charts made with the original
//! planner. Float draws and discrete choices consume different numbers of
//! MT19937 words, so both must stay on the same stream.

const N: usize = 624;

/// A snapshot of the performance's random stream, returned by `plan_with_rng`.
/// Clone it to render the same plan again without repeating the planning step.
#[derive(Clone)]
pub struct Random {
    state: [u32; N],
    cursor: usize,
}

impl Random {
    pub(crate) fn new(seed: i64) -> Self {
        Self::with_offset(seed, 0)
    }

    pub(crate) fn with_offset(seed: i64, offset: u32) -> Self {
        // Python feeds the absolute value, least significant word first,
        // through MT's init_by_array (even for a one-word seed). Compute
        // seed + 27 for the hand sounds before taking the magnitude.
        let value = (i128::from(seed) + i128::from(offset)).unsigned_abs();
        let key = [value as u32, (value >> 32) as u32];
        let len = if key[1] == 0 { 1 } else { 2 };
        let mut state = [0u32; N];
        state[0] = 19_650_218;
        for i in 1..N {
            let x = state[i - 1];
            state[i] = (x ^ (x >> 30))
                .wrapping_mul(1_812_433_253)
                .wrapping_add(i as u32);
        }
        let mut i = 1;
        for k in 0..(2 * N - 1) {
            let x = state[i - 1];
            let mix = x ^ (x >> 30);
            state[i] = if k < N {
                let j = k % len;
                (state[i] ^ mix.wrapping_mul(1_664_525))
                    .wrapping_add(key[j])
                    .wrapping_add(j as u32)
            } else {
                (state[i] ^ mix.wrapping_mul(1_566_083_941)).wrapping_sub(i as u32)
            };
            i += 1;
            if i == N {
                state[0] = state[N - 1];
                i = 1;
            }
        }
        state[0] = 0x8000_0000;
        Self { state, cursor: N }
    }

    fn word(&mut self) -> u32 {
        if self.cursor == N {
            for i in 0..N {
                let bits = (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % N] & 0x7fff_ffff);
                let twist = if bits & 1 == 0 { 0 } else { 0x9908_b0df };
                self.state[i] = self.state[(i + 397) % N] ^ (bits >> 1) ^ twist;
            }
            self.cursor = 0;
        }
        let mut x = self.state[self.cursor];
        self.cursor += 1;
        x ^= x >> 11;
        x ^= (x << 7) & 0x9d2c_5680;
        x ^= (x << 15) & 0xefc6_0000;
        x ^ (x >> 18)
    }

    pub(crate) fn random(&mut self) -> f64 {
        let high = u64::from(self.word() >> 5);
        let low = u64::from(self.word() >> 6);
        ((high << 26) | low) as f64 / (1u64 << 53) as f64
    }

    pub(crate) fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.random()
    }

    // Python's _randbelow uses rejection sampling even for a single item.
    // Skipping that draw would shift every subsequent release and stroke.
    fn index(&mut self, len: usize) -> usize {
        let bits = len.ilog2() + 1;
        loop {
            let index = (self.word() >> (32 - bits)) as usize;
            if index < len {
                return index;
            }
        }
    }

    pub(crate) fn choice<T: Clone>(&mut self, items: &[T]) -> T {
        items[self.index(items.len())].clone()
    }

    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.index(i + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_float_choice_and_twist_boundaries() {
        let mut r = Random::new(7712);
        assert_eq!(r.random(), 0.13277431759831315);
        assert_eq!(r.uniform(-0.01, 0.45), -0.003682673146095412);
        let indices = [2, 2, 3, 3, 4, 6, 6].map(|n| r.choice(&[0, 1, 2, 3, 4, 5][..n]));
        assert_eq!(indices, [1, 0, 1, 0, 2, 0, 5]);
        assert_eq!(r.random(), 0.7601179983068602);
        for _ in 0..622 {
            r.random();
        }
        assert_eq!(r.random(), 0.46562659397273454);
    }

    #[test]
    fn integer_seed_uses_the_full_magnitude() {
        assert_eq!(Random::new(0).random(), 0.8444218515250481);
        assert_eq!(Random::new(-58).random(), 0.5807571649339567);
        assert_eq!(Random::new(1 << 32).random(), 0.11299430095636409);
        assert_eq!(Random::new(i64::MAX).random(), 0.3166448820870279);
        assert_eq!(Random::new(i64::MIN).random(), 0.5534639983914199);
    }

    #[test]
    fn hand_seed_shuffle_and_singleton_choice_match_python() {
        assert_eq!(
            Random::with_offset(i64::MAX, 27).random(),
            0.25077041136919065
        );
        assert_eq!(
            Random::with_offset(-27, 27).random(),
            Random::new(0).random()
        );
        let mut rng = Random::with_offset(7712, 27);
        let mut bag: Vec<_> = (0..12).collect();
        rng.shuffle(&mut bag);
        assert_eq!(bag, [6, 3, 10, 1, 4, 0, 5, 2, 7, 8, 11, 9]);
        assert_eq!(rng.choice(&[19]), 19);
        assert_eq!(rng.random(), 0.47791947473983387);
    }
}
