//! The hasher the collections use when they are not given one.

use std::hash::{BuildHasher, Hasher};

/// An odd constant with well spread bits.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// A hasher that does one multiplication for each eight bytes.
///
/// It is for keys the program makes. It does **not** resist someone choosing keys to collide: for
/// a map keyed by input that a stranger controls, give it `std`'s `RandomState` instead.
#[derive(Clone, Copy, Debug)]
pub struct FastHasher(u64);

impl FastHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        let product = (self.0 ^ word).wrapping_mul(MIX);
        // A multiplication only carries upwards: fold the high half back down.
        self.0 = product ^ (product >> 32);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let len = bytes.len();
        let start = bytes.as_ptr();
        let mut at = 0;
        while len - at >= 8 {
            // SAFETY: the eight bytes from `at` are in `bytes`, and an unaligned read is allowed.
            self.mix(u64::from_le(unsafe { start.add(at).cast::<u64>().read_unaligned() }));
            at += 8;
        }
        if len - at >= 4 {
            // SAFETY: the four bytes from `at` are in `bytes`.
            self.mix(u64::from(u32::from_le(unsafe {
                start.add(at).cast::<u32>().read_unaligned()
            })));
            at += 4;
        }
        let mut last = 0u64;
        while at < len {
            // SAFETY: `at` is within `bytes`.
            last = (last << 8) | u64::from(unsafe { *start.add(at) });
            at += 1;
        }
        // The length tells `[1]` from `[0, 1]`, which are the same word.
        self.mix(last ^ ((len as u64) << 32));
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    #[inline]
    fn write_u128(&mut self, value: u128) {
        self.mix(value as u64);
        self.mix((value >> 64) as u64);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.mix(value as u64);
    }
}

/// Builds [`FastHasher`]s. Every one built in a process starts the same way, and that start differs
/// from one run to the next where the system loads programs at random addresses.
#[derive(Clone, Copy, Debug)]
pub struct FastBuildHasher {
    seed: u64,
}

impl Default for FastBuildHasher {
    #[inline]
    fn default() -> Self {
        static ANCHOR: u8 = 0;
        Self {
            seed: (&raw const ANCHOR).addr() as u64,
        }
    }
}

impl BuildHasher for FastBuildHasher {
    type Hasher = FastHasher;

    #[inline]
    fn build_hasher(&self) -> FastHasher {
        FastHasher(self.seed)
    }
}

#[cfg(test)]
mod tests {
    use std::hash::BuildHasher;

    use super::*;

    fn distinct(mut hashes: Vec<u64>) -> usize {
        hashes.sort_unstable();
        hashes.dedup();
        hashes.len()
    }

    #[test]
    fn the_same_input_hashes_the_same_way() {
        let build = FastBuildHasher::default();
        assert_eq!(build.hash_one("text"), FastBuildHasher::default().hash_one("text"));
        assert_eq!(build.hash_one("text"), build.hash_one(String::from("text")));
    }

    #[test]
    fn every_length_and_every_byte_count() {
        let build = FastBuildHasher::default();
        let hash = |bytes: &[u8]| {
            let mut hasher = build.build_hasher();
            hasher.write(bytes);
            hasher.finish()
        };
        let zeros = [0u8; 40];
        assert_eq!(distinct((0..40).map(|len| hash(&zeros[..len])).collect()), 40);
        for len in 1..40 {
            let mut bytes = vec![7u8; len];
            let before = hash(&bytes);
            for at in 0..len {
                bytes[at] ^= 0x80;
                assert_ne!(hash(&bytes), before, "byte {at} of {len} was not read");
                bytes[at] ^= 0x80;
            }
        }
    }

    #[test]
    fn counters_and_similar_strings_spread_over_both_ends_of_the_hash() {
        let build = FastBuildHasher::default();
        let counters: Vec<u64> = (0..4096u64).map(|n| build.hash_one(n)).collect();
        let lines: Vec<u64> = (0..4096)
            .map(|n| build.hash_one(format!("let value_{n} = {n};")))
            .collect();
        for hashes in [counters, lines] {
            assert_eq!(distinct(hashes.clone()), 4096);
            assert!(distinct(hashes.iter().map(|hash| hash & 0xfff).collect()) > 2400);
            assert!(distinct(hashes.iter().map(|hash| hash >> 52).collect()) > 2400);
        }
    }
}
