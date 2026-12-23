//! Random tokens, their hashes, and codes of the second factor.

use hmac::{Hmac, KeyInit as _, Mac as _};
use rand::RngExt as _;
use rand::distr::Alphanumeric;
use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

/// Seconds that a TOTP code counts for.
const STEP: i64 = 30;

/// About 256 random bits, with a prefix that says what it is.
pub fn random_token(prefix: &str) -> String {
    let random = rand::rng().sample_iter(Alphanumeric).take(43);
    prefix.chars().chain(random.map(char::from)).collect()
}

pub fn sha256(value: &str) -> Vec<u8> {
    Sha256::digest(value).to_vec()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The form in which API keys are stored.
pub fn key_hash(key: &str) -> String {
    format!("sha256${}", hex(&sha256(key)))
}

/// `phx_...abcd`, to recognise a key by.
pub fn mask(key: &str) -> String {
    match (key.get(..4), key.get(key.len().saturating_sub(4)..)) {
        (Some(start), Some(end)) if key.len() >= 16 => format!("{start}...{end}"),
        _ => "********".into(),
    }
}

/// Five letters or digits, a dash, five more: 50 bits.
pub fn backup_code() -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let random: [u8; 10] = rand::random();
    let mut code: String = random
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
        .collect();
    code.insert(5, '-');
    code
}

fn totp(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC takes keys of any length");
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = usize::from(hash[19] & 15);
    let word = [
        hash[offset] & 0x7f,
        hash[offset + 1],
        hash[offset + 2],
        hash[offset + 3],
    ];
    format!("{:06}", u32::from_be_bytes(word) % 1_000_000)
}

/// The time step that a code belongs to. One step early or late is accepted.
pub fn totp_step(secret: &[u8], code: &str, unix_time: i64) -> Option<i64> {
    let now = unix_time.div_euclid(STEP);
    let matches = |step: &i64| bool::from(totp(secret, *step).as_bytes().ct_eq(code.as_bytes()));
    // Newest first: accepting it also uses up the older ones.
    [now + 1, now, now - 1].into_iter().find(matches)
}

/// For authenticator apps, without padding.
pub fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut text = String::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8 | u32::from(*byte)) & 0xffff;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            text.push(char::from(ALPHABET[(buffer >> bits & 31) as usize]));
        }
    }
    if bits > 0 {
        text.push(char::from(ALPHABET[(buffer << (5 - bits) & 31) as usize]));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_codes_match_the_migration_vectors() {
        let file = include_str!("../../../../fixtures/migration/secrets/vectors.json");
        let vectors: serde_json::Value = serde_json::from_str(file).unwrap();
        let key = b"12345678901234567890";
        assert_eq!(vectors["totp"]["key_hex"], hex(key));
        for (time, code) in vectors["totp"]["codes"].as_object().unwrap() {
            let (time, code) = (time.parse::<i64>().unwrap(), code.as_str().unwrap());
            for shift in [-STEP, 0, STEP] {
                assert_eq!(totp_step(key, code, time + shift), Some(time / STEP));
            }
            assert_eq!(totp_step(key, code, time + 3 * STEP), None);
        }
        assert_eq!(totp_step(key, "", 59), None);
    }

    #[test]
    fn backup_codes_have_a_dash() {
        let code = backup_code();
        assert_eq!((code.len(), &code[5..6]), (11, "-"));
        assert_ne!(code, backup_code());
    }

    #[test]
    fn base32_matches_the_rfc() {
        for (plain, text) in [
            ("", ""),
            ("f", "MY"),
            ("foob", "MZXW6YQ"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32(plain.as_bytes()), text);
        }
    }

    #[test]
    fn a_code_is_accepted_one_step_early_or_late() {
        let secret = b"12345678901234567890";
        let now = 1_000_000 * STEP + 7;
        for shift in -4..=4 {
            let code = totp(secret, 1_000_000 + shift);
            let expected = (-1..=1).contains(&shift).then_some(1_000_000 + shift);
            assert_eq!(totp_step(secret, &code, now), expected, "{shift}");
        }
    }

    #[test]
    fn keys_are_masked() {
        assert_eq!(mask("phx_123456789abcd"), "phx_...abcd");
        assert_eq!(mask("short"), "********");
    }
}
