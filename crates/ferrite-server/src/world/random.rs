//! `java.util.Random`: vanilla's tick and world generator draw from it, and
//! the world generator's results depend on every draw (D12).

/// `java.util.Random` (JDK 8), bit for bit.
#[derive(Clone, Debug)]
pub struct JavaRandom(i64);

impl JavaRandom {
    const MULTIPLIER: i64 = 0x5_DEEC_E66D;
    const MASK: i64 = (1 << 48) - 1;

    pub fn new(seed: i64) -> Self {
        Self((seed ^ Self::MULTIPLIER) & Self::MASK)
    }

    /// `setSeed`.
    pub fn set_seed(&mut self, seed: i64) {
        *self = Self::new(seed);
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    pub fn next_double(&mut self) -> f64 {
        let high = i64::from(self.next(26)) << 27;
        (high + i64::from(self.next(27))) as f64 * (1.0 / (1_i64 << 53) as f64)
    }

    pub fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32)) << 32;
        high.wrapping_add(i64::from(self.next(32)))
    }

    pub fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    /// `nextInt(bound)`; panics where Java throws (`bound <= 0`).
    pub fn next_int_below(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "bound must be positive: {bound}");
        if (bound as u32).is_power_of_two() {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            // Java relies on int overflow here.
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_random_matches_the_jdk() {
        // new Random(42).nextInt() and new Random(42).nextInt(10), from the JDK.
        assert_eq!(JavaRandom::new(42).next_int(), -1_170_105_035);
        assert_eq!(JavaRandom::new(42).next_int_below(10), 0);
        assert_eq!(JavaRandom::new(42).next_int_below(16), 11);
        // About half the draws below 2^30 + 1 are rejected through Java's
        // int overflow; the sum of 1000 draws from new Random(7), by the JDK.
        let mut random = JavaRandom::new(7);
        let sum: i64 = (0..1000)
            .map(|_| i64::from(random.next_int_below((1 << 30) + 1)))
            .sum();
        assert_eq!(sum, 534_268_838_476);
    }

    #[test]
    fn the_generators_draws_match_the_jdk() {
        // From JDK 8's java.util.Random.
        let mut random = JavaRandom::new(42);
        assert_eq!(random.next_long(), -5_025_562_857_975_149_833);
        assert_eq!(random.next_double(), 0.683_223_471_759_845_4);
        assert!(!random.next_boolean());
        assert_eq!(random.next_float(), 0.942_073_5);
        assert_eq!(random.next_int_below(256), 70);
        random.set_seed(-4_172_144_997_902_289_642);
        assert_eq!(random.next_long(), 5_916_430_096_470_362_173);
        assert_eq!(random.next_double().to_bits(), 4_592_608_961_929_192_320);
    }
}
