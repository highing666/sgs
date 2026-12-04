use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};

/// Unbiased uniform integer in `0..upper` (`upper > 0`) from any `RngCore`.
pub(crate) fn gen_range_u64(rng: &mut impl RngCore, upper: usize) -> usize {
    assert!(upper > 0, "gen_range upper bound must be > 0");
    let bound = upper as u64;
    let threshold = bound.wrapping_neg() % bound;
    loop {
        let sample = rng.next_u64();
        if sample >= threshold {
            return (sample % bound) as usize;
        }
    }
}

/// Deterministic Fisher-Yates shuffle driven by any `RngCore`.
pub(crate) fn shuffle_slice<T>(slice: &mut [T], rng: &mut impl RngCore) {
    if slice.len() <= 1 {
        return;
    }
    for i in (1..slice.len()).rev() {
        let j = gen_range_u64(rng, i + 1);
        slice.swap(i, j);
    }
}

/// `Copy` POD wrapper around `rand_chacha::ChaCha8Rng` preserving exact stream determinism.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GameRng {
    seed: [u8; 32],
    stream: u64,
    word_pos: u128,
}

impl Default for GameRng {
    fn default() -> Self {
        Self::from_u64_seed(0)
    }
}

impl GameRng {
    pub fn from_u64_seed(seed: u64) -> Self {
        let mut bytes = [0u8; 32];
        // Deterministically expand u64 seed via SplitMix64 into a 256-bit ChaCha8 seed.
        let mut z = seed;
        for chunk in bytes.as_chunks_mut::<8>().0 {
            z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^= x >> 31;
            *chunk = x.to_le_bytes();
        }
        Self {
            seed: bytes,
            stream: 0,
            word_pos: 0,
        }
    }

    pub fn reseed_from_rng(&mut self, rng: &mut impl RngCore) {
        let mut bytes = [0u8; 32];
        rng.fill_bytes(&mut bytes);
        self.seed = bytes;
        self.stream = 0;
        self.word_pos = 0;
    }

    pub fn with_rng<R>(&mut self, f: impl FnOnce(&mut ChaCha8Rng) -> R) -> R {
        let mut rng = ChaCha8Rng::from_seed(self.seed);
        rng.set_stream(self.stream);
        rng.set_word_pos(self.word_pos);
        let result = f(&mut rng);
        self.word_pos = rng.get_word_pos();
        result
    }

    pub fn next_u32(&mut self) -> u32 {
        self.with_rng(RngCore::next_u32)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.with_rng(RngCore::next_u64)
    }

    /// Unbiased uniform integer in `0..upper` (`upper > 0`).
    pub fn gen_range(&mut self, upper: usize) -> usize {
        assert!(upper > 0, "gen_range upper bound must be > 0");
        self.with_rng(|rng| gen_range_u64(rng, upper))
    }

    /// Deterministic Fisher-Yates shuffle driven by the embedded `ChaCha8Rng`.
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        if slice.len() <= 1 {
            return;
        }
        self.with_rng(|rng| shuffle_slice(slice, rng));
    }

    pub const fn seed_bytes(&self) -> [u8; 32] {
        self.seed
    }

    pub const fn stream(&self) -> u64 {
        self.stream
    }

    pub const fn word_pos(&self) -> u128 {
        self.word_pos
    }
}

/// Cross-platform deterministic 64-bit SipHash-2-4 with fixed keys (never `DefaultHasher`).
#[derive(Clone, Debug)]
pub struct StableHasher {
    v0: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    buf: [u8; 8],
    buf_len: usize,
    total_len: usize,
}

impl Default for StableHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StableHasher {
    const K0: u64 = 0x7367_735f_636f_7265; // "sgs_core"
    const K1: u64 = 0x6a75_6e7a_6865_6e67; // "junzheng"

    pub const fn new() -> Self {
        Self {
            v0: Self::K0 ^ 0x736f_6d65_7073_6575,
            v1: Self::K1 ^ 0x646f_7261_6e64_6f6d,
            v2: Self::K0 ^ 0x6c79_6765_6e65_7261,
            v3: Self::K1 ^ 0x7465_6462_7974_6573,
            buf: [0; 8],
            buf_len: 0,
            total_len: 0,
        }
    }

    #[inline]
    fn sip_round(&mut self) {
        self.v0 = self.v0.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(13);
        self.v1 ^= self.v0;
        self.v0 = self.v0.rotate_left(32);

        self.v2 = self.v2.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(16);
        self.v3 ^= self.v2;

        self.v0 = self.v0.wrapping_add(self.v3);
        self.v3 = self.v3.rotate_left(21);
        self.v3 ^= self.v0;

        self.v2 = self.v2.wrapping_add(self.v1);
        self.v1 = self.v1.rotate_left(17);
        self.v1 ^= self.v2;
        self.v2 = self.v2.rotate_left(32);
    }

    #[inline]
    fn compress(&mut self, m: u64) {
        self.v3 ^= m;
        self.sip_round();
        self.sip_round();
        self.v0 ^= m;
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.total_len = self.total_len.wrapping_add(bytes.len());
        let mut idx = 0;
        while idx < bytes.len() {
            let take = (8 - self.buf_len).min(bytes.len() - idx);
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&bytes[idx..idx + take]);
            self.buf_len += take;
            idx += take;
            if self.buf_len == 8 {
                let m = u64::from_le_bytes(self.buf);
                self.compress(m);
                self.buf_len = 0;
            }
        }
    }

    pub fn write_u8(&mut self, v: u8) {
        self.write_bytes(&[v]);
    }

    pub fn write_i8(&mut self, v: i8) {
        self.write_bytes(&[v as u8]);
    }

    pub fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    pub fn write_u16(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn write_u128(&mut self, v: u128) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub fn finish(mut self) -> u64 {
        let mut last = ((self.total_len & 0xff) as u64) << 56;
        for (i, &b) in self.buf.iter().enumerate().take(self.buf_len) {
            last |= (b as u64) << (8 * i);
        }
        self.compress(last);
        self.v2 ^= 0xff;
        for _ in 0..4 {
            self.sip_round();
        }
        self.v0 ^ self.v1 ^ self.v2 ^ self.v3
    }
}
