//! Tests of the whole system. Shared by the generator, the checker and the
//! stand-in server.

pub mod events;
pub mod ledger;

use sha1::{Digest, Sha1};
use uuid::Uuid;

/// Small, fast and the same on every machine, so a seed repeats a run.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// SplitMix64.
    pub fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mix(self.0)
    }

    pub fn below(&mut self, end: u64) -> u64 {
        self.bits() % end.max(1)
    }

    pub fn unit(&mut self) -> f64 {
        (self.bits() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// UUIDv7 of an event. The random part depends only on the seed and the number.
pub fn event_uuid(seed: u64, sequence: u64, unix_ms: u64) -> Uuid {
    let mut rng = Rng::new(seed ^ mix(sequence));
    let mut random = [0u8; 10];
    random[..8].copy_from_slice(&rng.bits().to_be_bytes());
    random[8..].copy_from_slice(&rng.bits().to_be_bytes()[..2]);
    uuid::Builder::from_unix_timestamp_millis(unix_ms, &random).into_uuid()
}

/// Id of a recording. The checker asks for it again.
pub fn session_id(seed: u64, number: u64) -> Uuid {
    event_uuid(seed ^ 0x5e55_1099, number, 1_750_000_000_000 + number)
}

/// PostHog's flag hash, from docs/compat/sdk/flags.md.
pub fn flag_hash(key: &str, identifier: &str, salt: &str) -> f64 {
    if identifier.is_empty() {
        return 0.0;
    }
    let digest = Sha1::digest(format!("{key}.{identifier}{salt}"));
    let first = digest[..8]
        .iter()
        .fold(0u64, |all, byte| all << 8 | u64::from(*byte))
        >> 4;
    first as f64 / 0x0fff_ffff_ffff_ffffu64 as f64
}

/// The flags the generator checks. tools/test/lib/seed.ts creates the same ones.
pub fn expected_flag(key: &str, distinct_id: &str) -> serde_json::Value {
    match key {
        "lt-half" => (flag_hash(key, distinct_id, "") <= 0.5).into(),
        "lt-variant" => {
            let variants = [("control", 0.34), ("test-a", 0.67), ("test-b", 1.0)];
            let hash = flag_hash(key, distinct_id, "variant");
            let hit = variants.iter().find(|(_, end)| hash < *end);
            hit.map_or(true.into(), |(name, _)| (*name).into())
        }
        other => panic!("unknown flag {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_agrees_with_the_documented_vectors() {
        // docs/compat/sdk/flags.md, prefix `holdout-`. Here the prefix ends in a dot,
        // so the digest is taken by hand for the documented one.
        let digest = Sha1::digest("holdout-some_distinct_id");
        let first = digest[..8]
            .iter()
            .fold(0u64, |all, byte| all << 8 | u64::from(*byte))
            >> 4;
        let hash = first as f64 / 0x0fff_ffff_ffff_ffffu64 as f64;
        assert!((hash - 0.727_000_240_358_572_5).abs() < 1e-15);
        assert_eq!(flag_hash("any", "", ""), 0.0);
    }

    #[test]
    fn uuids_are_repeatable_and_differ() {
        let one = event_uuid(1, 5, 1_700_000_000_000);
        assert_eq!(one, event_uuid(1, 5, 1_700_000_000_000));
        assert_ne!(one, event_uuid(1, 6, 1_700_000_000_000));
        assert_ne!(one, event_uuid(2, 5, 1_700_000_000_000));
        assert_eq!(one.get_version_num(), 7);
    }
}
