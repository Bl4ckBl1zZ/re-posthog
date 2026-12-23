//! Encryption of stored secrets. Needs the key from the environment, so a copy of
//! the database alone does not reveal them.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use sha2::Sha256;

const VERSION: u8 = 1;
const NONCE: usize = 24;
const TEXT_PREFIX: &str = "enc1:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("the key is not 32 bytes in base64")]
    InvalidKey,
    /// Damaged, made with another key, or for another purpose.
    #[error("the secret cannot be decrypted")]
    Unreadable,
}

#[derive(Clone)]
pub struct Secrets {
    cipher: XChaCha20Poly1305,
    hashing: Arc<[u8; 32]>,
}

impl Secrets {
    /// `key` is 32 random bytes in base64: `openssl rand -base64 32`.
    pub fn new(key: &str) -> Result<Self, SecretError> {
        let key = STANDARD.decode(key.trim()).unwrap_or_default();
        if key.len() != 32 {
            return Err(SecretError::InvalidKey);
        }
        let encryption: [u8; 32] = mac(&key, &[b"encryption"]);
        Ok(Self {
            cipher: XChaCha20Poly1305::new(&Key::from(encryption)),
            hashing: Arc::new(mac(&key, &[b"hashing"])),
        })
    }

    /// `purpose` says what the secret is and whose, such as `totp:<user_id>`. It is
    /// needed to open it again, so one secret cannot be put in place of another.
    pub fn seal(&self, purpose: &str, plain: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE] = rand::random();
        let payload = Payload {
            msg: plain,
            aad: purpose.as_bytes(),
        };
        let sealed = self.cipher.encrypt(&XNonce::from(nonce), payload);
        // Fails only for more than 256 GB.
        let sealed = sealed.unwrap_or_default();
        [&[VERSION][..], &nonce, &sealed].concat()
    }

    pub fn open(&self, purpose: &str, sealed: &[u8]) -> Result<Vec<u8>, SecretError> {
        let Some((&VERSION, rest)) = sealed.split_first() else {
            return Err(SecretError::Unreadable);
        };
        let (nonce, msg) = rest
            .split_first_chunk::<NONCE>()
            .ok_or(SecretError::Unreadable)?;
        let payload = Payload {
            msg,
            aad: purpose.as_bytes(),
        };
        self.cipher
            .decrypt(&XNonce::from(*nonce), payload)
            .map_err(|_| SecretError::Unreadable)
    }

    /// The same as text, for secrets inside JSON.
    pub fn seal_text(&self, purpose: &str, plain: &str) -> String {
        let sealed = self.seal(purpose, plain.as_bytes());
        format!("{TEXT_PREFIX}{}", URL_SAFE_NO_PAD.encode(sealed))
    }

    pub fn open_text(&self, purpose: &str, sealed: &str) -> Result<String, SecretError> {
        let sealed = sealed.strip_prefix(TEXT_PREFIX);
        let sealed = sealed.and_then(|text| URL_SAFE_NO_PAD.decode(text).ok());
        let plain = self.open(purpose, &sealed.ok_or(SecretError::Unreadable)?)?;
        String::from_utf8(plain).map_err(|_| SecretError::Unreadable)
    }

    /// For `backup_codes.code_hash`. Case, spaces and dashes do not count. Codes
    /// are short, so the hash needs the key.
    pub fn code_hash(&self, user: crate::ids::UserId, code: &str) -> String {
        let code = code.chars().filter(|c| !c.is_whitespace() && *c != '-');
        let code: String = code.flat_map(char::to_lowercase).collect();
        let user = user.to_string();
        let hash = mac(
            &*self.hashing,
            &[b"backup_code:", user.as_bytes(), b":", code.as_bytes()],
        );
        URL_SAFE_NO_PAD.encode(hash)
    }

    /// For `erased_distinct_ids.id_hash`. Distinct ids can be e-mail addresses, which
    /// are easy to guess from a hash without a key.
    pub fn erased_id_hash(&self, team: crate::ids::TeamId, distinct_id: &str) -> [u8; 32] {
        let team = team.to_string();
        mac(
            &*self.hashing,
            &[b"erased_id:", team.as_bytes(), b":", distinct_id.as_bytes()],
        )
    }
}

fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key)
        .unwrap_or_else(|_| unreachable!("HMAC takes keys of any length"));
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{TeamId, UserId};

    fn secrets(byte: u8) -> Secrets {
        Secrets::new(&STANDARD.encode([byte; 32])).unwrap()
    }

    #[test]
    fn opens_only_with_the_same_key_and_purpose() {
        let sealed = secrets(1).seal("totp", b"abc");
        assert_eq!(secrets(1).open("totp", &sealed).unwrap(), b"abc");
        assert_ne!(sealed, secrets(1).seal("totp", b"abc"));
        assert!(secrets(1).open("smtp", &sealed).is_err());
        assert!(secrets(2).open("totp", &sealed).is_err());
        for end in 0..sealed.len() {
            assert!(secrets(1).open("totp", &sealed[..end]).is_err());
        }
        for index in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[index] ^= 1;
            assert!(secrets(1).open("totp", &changed).is_err(), "byte {index}");
        }
    }

    #[test]
    fn text_form() {
        let sealed = secrets(1).seal_text("flag_payload", "{\"é\":1}");
        let open = |text: &str| secrets(1).open_text("flag_payload", text);
        assert_eq!(open(&sealed).unwrap(), "{\"é\":1}");
        assert!(open("plain").is_err());
        assert!(open("enc1:%").is_err());
    }

    #[test]
    fn code_hashes() {
        let hash = |user, code: &str| secrets(1).code_hash(UserId(user), code);
        assert_eq!(hash(1, "ABCD-ef 12"), hash(1, "abcdef12"));
        assert_ne!(hash(1, "abcdef12"), hash(2, "abcdef12"));
        assert_ne!(
            hash(1, "abcdef12"),
            secrets(2).code_hash(UserId(1), "abcdef12")
        );
    }

    #[test]
    fn hashes_of_erased_ids_need_the_key_and_the_team() {
        let hash = |byte, team, id: &str| secrets(byte).erased_id_hash(TeamId(team), id);
        assert_eq!(hash(1, 1, "a"), hash(1, 1, "a"));
        assert_ne!(hash(1, 1, "a"), hash(2, 1, "a"));
        assert_ne!(hash(1, 1, "a"), hash(1, 2, "a"));
        assert_ne!(hash(1, 1, "1:a"), hash(1, 11, "a"));
    }

    #[test]
    fn short_keys_are_refused() {
        for key in ["", "secret", "AAAA"] {
            assert!(matches!(Secrets::new(key), Err(SecretError::InvalidKey)));
        }
    }
}
