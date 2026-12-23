//! Reads the values that PostHog stores encrypted. See page 04 of
//! `docs/compat/migration`.
//!
//! There are two schemes: one for model fields, with current and legacy keys, and
//! one for the payloads of feature flags. A value can be encrypted several times.

use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use fernet::Fernet;
use serde_json::Value;

use crate::config::SourceKeys;
use crate::secret::Secret;

/// Defaults in PostHog's code. Installs that never set the variables use them, so
/// their values are as good as public.
const DEFAULT_ENCRYPTION_SALT_KEY: &str = "00beef0000beef0000beef0000beef00";
const DEFAULT_SALT_KEY: &str = "0123456789abcdefghijklmnopqrstuvwxyz";
const LEGACY_ITERATIONS: u32 = 100_000;
/// Up to 4 layers are known.
const MAX_LAYERS: u32 = 5;

/// Which key opened a value. Shown in reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyKind {
    /// Entry of `ENCRYPTION_SALT_KEYS`, counted from 1.
    Current(usize),
    /// `SECRET_KEY` (1) or a fallback, with an entry of `SALT_KEY`.
    Legacy { secret: usize, salt: usize },
    /// Entry of `FLAGS_SECRET_KEYS`, or `SECRET_KEY` if that is empty.
    Flags(usize),
    /// A key that only holds the public default of PostHog's code.
    PublicDefault,
}

impl std::fmt::Display for KeyKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Current(n) => write!(f, "ENCRYPTION_SALT_KEYS #{n}"),
            Self::Legacy { secret, salt } => {
                write!(f, "legacy, secret #{secret} with SALT_KEY #{salt}")
            }
            Self::Flags(n) => write!(f, "FLAGS_SECRET_KEYS #{n}"),
            Self::PublicDefault => f.write_str("public default key"),
        }
    }
}

/// What a stored text turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    /// Never encrypted. Fields with `ignore_decrypt_errors` can hold such values.
    Plaintext,
    Decrypted {
        plain: Secret,
        layers: u32,
        /// The key of the outermost layer.
        key: KeyKind,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    /// The value is encrypted and none of the keys opens it, or not all of its layers.
    /// One changed byte in it looks the same.
    #[error("no key opens this value")]
    NoKey,
    /// Starts like an encrypted value and is not whole, for example cut short. Never
    /// take it for plain text.
    #[error("this encrypted value is damaged")]
    Damaged,
}

/// Encrypts for the target, with the target's own key. Values are never carried
/// over in their old encryption.
pub trait Encryptor: Send + Sync {
    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, EncryptError>;
}

/// The target's encryption, as text for JSON: `SealText(&secrets, "flag_payload")`.
pub struct SealText<'a>(pub &'a app_core::secrets::Secrets, pub &'a str);

impl Encryptor for SealText<'_> {
    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, EncryptError> {
        let plain = std::str::from_utf8(plain).map_err(|_| EncryptError)?;
        Ok(self.0.seal_text(self.1, plain).into_bytes())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("cannot encrypt for the target")]
pub struct EncryptError;

struct Key {
    kind: KeyKind,
    fernet: Fernet,
}

/// Opens values with a list of keys, in PostHog's order. The public defaults are
/// tried last.
pub struct KeyRing {
    keys: Vec<Key>,
    unusable: Vec<KeyKind>,
}

impl std::fmt::Debug for KeyRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeyRing({} keys)", self.keys.len())
    }
}

impl KeyRing {
    /// Keys for encrypted model fields. Slow: about 50 ms per legacy key.
    pub fn fields(source: &SourceKeys) -> Self {
        let mut keys = Vec::new();
        let mut unusable = Vec::new();
        let mut add = |kind, bytes: &[u8]| match Fernet::new(&URL_SAFE.encode(bytes)) {
            Some(fernet) => keys.push(Key { kind, fernet }),
            None => unusable.push(kind),
        };
        for (n, salt) in source.encryption_salt_keys.iter().enumerate() {
            // As public when somebody has written it into the settings.
            let kind = if salt.expose() == DEFAULT_ENCRYPTION_SALT_KEY {
                KeyKind::PublicDefault
            } else {
                KeyKind::Current(n + 1)
            };
            add(kind, salt.expose().as_bytes());
        }
        let secrets = source.secret_keys.iter().enumerate();
        for (secret, password) in secrets.clone() {
            for (salt, value) in source.salt_keys.iter().enumerate() {
                let kind = KeyKind::Legacy {
                    secret: secret + 1,
                    salt: salt + 1,
                };
                add(kind, &legacy_key(password.expose(), value.expose()));
            }
        }
        add(
            KeyKind::PublicDefault,
            DEFAULT_ENCRYPTION_SALT_KEY.as_bytes(),
        );
        // This one still needs the secret, so it is not a public key.
        for (secret, password) in secrets {
            let kind = KeyKind::Legacy {
                secret: secret + 1,
                salt: source.salt_keys.len() + 1,
            };
            add(kind, &legacy_key(password.expose(), DEFAULT_SALT_KEY));
        }
        Self { keys, unusable }
    }

    /// Keys for `filters.payloads` of flags with `has_encrypted_payloads`.
    pub fn flag_payloads(source: &SourceKeys) -> Self {
        let list = if source.flags_secret_keys.is_empty() {
            source.secret_keys.get(..1).unwrap_or_default()
        } else {
            &source.flags_secret_keys
        };
        let keys = list.iter().enumerate().filter_map(|(n, key)| {
            let bytes = key.expose().as_bytes();
            let bytes = &bytes[..bytes.len().min(32)];
            let mut padded = [0; 32];
            padded[32 - bytes.len()..].copy_from_slice(bytes);
            let fernet = Fernet::new(&URL_SAFE.encode(padded))?;
            let kind = KeyKind::Flags(n + 1);
            Some(Key { kind, fernet })
        });
        Self {
            keys: keys.collect(),
            unusable: Vec::new(),
        }
    }

    /// Given keys that cannot be used: a salt key must have exactly 32 characters.
    pub fn unusable(&self) -> &[KeyKind] {
        &self.unusable
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Removes all layers of encryption from one text.
    pub fn open(&self, stored: &str) -> Result<Opened, OpenError> {
        let mut text = stored.to_owned();
        let mut first = None;
        let mut layers = 0;
        while looks_encrypted(&text) {
            if !is_token(&text) {
                return Err(OpenError::Damaged);
            }
            let mut opened = self.keys.iter().filter_map(|key| {
                let plain = key.fernet.decrypt(&text).ok()?;
                Some((key.kind, String::from_utf8(plain).ok()?))
            });
            let Some((kind, plain)) = opened.next().filter(|_| layers < MAX_LAYERS) else {
                return Err(OpenError::NoKey);
            };
            first.get_or_insert(kind);
            layers += 1;
            text = plain;
        }
        Ok(first.map_or(Opened::Plaintext, |key| Opened::Decrypted {
            plain: Secret::new(text),
            layers,
            key,
        }))
    }

    /// Opens a JSON value whose leaves are encrypted one by one. Its keys are
    /// readable. Types are gone: `true` comes back as `"True"`.
    pub fn open_json(&self, stored: &Value) -> Result<Value, OpenError> {
        Ok(match stored {
            Value::String(text) => match self.open(text)? {
                Opened::Plaintext => Value::String(text.clone()),
                Opened::Decrypted { plain, .. } => Value::String(plain.expose().into()),
            },
            Value::Array(items) => {
                let items = items.iter().map(|item| self.open_json(item));
                Value::Array(items.collect::<Result<_, _>>()?)
            }
            Value::Object(map) => {
                let map = map
                    .iter()
                    .map(|(name, value)| Ok((name.clone(), self.open_json(value)?)));
                Value::Object(map.collect::<Result<_, _>>()?)
            }
            other => other.clone(),
        })
    }

    /// Decrypts, then encrypts for the target in the same step.
    pub fn reencrypt(
        &self,
        stored: &str,
        target: &dyn Encryptor,
    ) -> Result<Vec<u8>, ReencryptError> {
        let plain = match self.open(stored)? {
            Opened::Plaintext => Secret::new(stored),
            Opened::Decrypted { plain, .. } => plain,
        };
        Ok(target.encrypt(plain.expose().as_bytes())?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReencryptError {
    #[error(transparent)]
    Open(#[from] OpenError),
    #[error(transparent)]
    Encrypt(#[from] EncryptError),
}

fn legacy_key(secret: &str, salt: &str) -> [u8; 32] {
    pbkdf2::pbkdf2_hmac_array::<sha2::Sha256, 32>(
        secret.as_bytes(),
        salt.as_bytes(),
        LEGACY_ITERATIONS,
    )
}

/// Every token starts like this: version 0x80 and a time before the year 2106.
/// Nothing else that PostHog stores in these places does.
pub fn looks_encrypted(text: &str) -> bool {
    text.starts_with("gAAAAA")
}

/// Has the shape of a Fernet token: version 0x80, then 8 bytes of time, 16 of IV,
/// whole AES blocks and 32 bytes of HMAC.
pub fn is_token(text: &str) -> bool {
    if !looks_encrypted(text) {
        return false;
    }
    let bytes = URL_SAFE_NO_PAD.decode(text.trim_end_matches('='));
    bytes.is_ok_and(|bytes| bytes.len() >= 73 && (bytes.len() - 57).is_multiple_of(16))
}

/// Long texts that are made of the characters of a token and do not start like one. In a
/// column for encrypted values that is plain text, or a token that is damaged at its start.
pub fn unlike_tokens(value: &Value) -> Vec<&str> {
    /// The shortest token.
    const SHORTEST: usize = 100;
    let of_token = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'=');
    match value {
        Value::String(text)
            if text.len() >= SHORTEST && !looks_encrypted(text) && text.bytes().all(of_token) =>
        {
            vec![text]
        }
        Value::Array(items) => items.iter().flat_map(unlike_tokens).collect(),
        Value::Object(map) => map.values().flat_map(unlike_tokens).collect(),
        _ => Vec::new(),
    }
}

/// All texts in a JSON value that look like tokens, also damaged ones.
pub fn tokens(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) if looks_encrypted(text) => vec![text],
        Value::Array(items) => items.iter().flat_map(tokens).collect(),
        Value::Object(map) => map.values().flat_map(tokens).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value {
        let file = include_str!("../../../fixtures/migration/secrets/vectors.json");
        serde_json::from_str(file).unwrap()
    }

    fn secrets(value: &Value) -> Vec<Secret> {
        let text = value.as_str().unwrap();
        text.split(',').map(Secret::new).collect()
    }

    fn source(env: &Value) -> SourceKeys {
        let mut secret_keys = secrets(&env["SECRET_KEY"]);
        secret_keys.extend(secrets(&env["SECRET_KEY_FALLBACKS"]));
        SourceKeys {
            secret_keys,
            encryption_salt_keys: secrets(&env["ENCRYPTION_SALT_KEYS"]),
            salt_keys: secrets(&env["SALT_KEY"]),
            flags_secret_keys: secrets(&env["FLAGS_SECRET_KEYS"]),
        }
    }

    struct Reverse;
    impl Encryptor for Reverse {
        fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, EncryptError> {
            Ok(plain.iter().rev().copied().collect())
        }
    }

    #[test]
    fn opens_every_field_of_the_fixtures() {
        let vectors = vectors();
        let ring = KeyRing::fields(&source(&vectors["env"]));
        let mut seen = 0;
        for case in vectors["encrypted_fields"].as_array().unwrap() {
            let name = &case["name"];
            match case["shape"].as_str().unwrap() {
                "text" => {
                    let stored = case["stored"].as_str().unwrap();
                    let opened = ring.open(stored);
                    if case["plain"].is_null() {
                        assert_eq!(opened, Err(OpenError::NoKey), "{name}");
                        assert!(ring.reencrypt(stored, &Reverse).is_err());
                    } else if case["layers"] == 0 {
                        assert_eq!(opened, Ok(Opened::Plaintext), "{name}");
                    } else {
                        let Ok(Opened::Decrypted { plain, layers, .. }) = opened else {
                            panic!("{name}");
                        };
                        assert_eq!(plain.expose(), case["plain"], "{name}");
                        assert_eq!(u64::from(layers), case["layers"].as_u64().unwrap_or(1));
                        let mut back = ring.reencrypt(stored, &Reverse).unwrap();
                        back.reverse();
                        assert_eq!(back, case["plain"].as_str().unwrap().as_bytes());
                    }
                }
                "json_leaves" => {
                    assert_eq!(ring.open_json(&case["stored"]).unwrap(), case["plain"])
                }
                "json_string" => {
                    let Ok(Opened::Decrypted { plain, .. }) =
                        ring.open(case["stored"].as_str().unwrap())
                    else {
                        panic!("{name}");
                    };
                    let plain: Value = serde_json::from_str(plain.expose()).unwrap();
                    assert_eq!(plain, case["plain"]);
                }
                other => panic!("unknown shape {other}"),
            }
            seen += 1;
        }
        assert_eq!(seen, 9);
    }

    #[test]
    fn opens_flag_payloads() {
        let cases = vectors()["flag_payloads"].clone();
        for case in cases.as_array().unwrap() {
            let keys = case["keys"].as_array().unwrap();
            let keys: Vec<_> = keys
                .iter()
                .map(|k| Secret::new(k.as_str().unwrap()))
                .collect();
            // Without FLAGS_SECRET_KEYS the SECRET_KEY is used.
            let source = if keys.len() == 1 {
                SourceKeys {
                    secret_keys: keys,
                    ..SourceKeys::default()
                }
            } else {
                SourceKeys {
                    flags_secret_keys: keys,
                    ..SourceKeys::default()
                }
            };
            let stored = case["stored"].as_str().unwrap();
            let Ok(Opened::Decrypted { plain, .. }) = KeyRing::flag_payloads(&source).open(stored)
            else {
                panic!("{}", case["name"]);
            };
            assert_eq!(plain.expose(), case["plain"]);
            let empty = KeyRing::flag_payloads(&SourceKeys::default());
            assert!(empty.is_empty());
            assert_eq!(empty.open(stored), Err(OpenError::NoKey));
        }
    }

    #[test]
    fn finds_values_encrypted_with_the_public_default() {
        let key = URL_SAFE.encode(DEFAULT_ENCRYPTION_SALT_KEY);
        let token = Fernet::new(&key).unwrap().encrypt(b"x");
        let ring = KeyRing::fields(&SourceKeys::default());
        let Ok(Opened::Decrypted { key, .. }) = ring.open(&token) else {
            panic!();
        };
        assert_eq!(key, KeyKind::PublicDefault);
    }

    #[test]
    fn a_lost_inner_key_is_a_failure() {
        let ring = KeyRing::fields(&SourceKeys::default());
        let lost = Fernet::new(&URL_SAFE.encode([7; 32]))
            .unwrap()
            .encrypt(b"x");
        let outer = Fernet::new(&URL_SAFE.encode(DEFAULT_ENCRYPTION_SALT_KEY)).unwrap();
        assert_eq!(
            ring.open(&outer.encrypt(lost.as_bytes())),
            Err(OpenError::NoKey)
        );
    }

    #[test]
    fn damage_is_never_plain_text() {
        let key = URL_SAFE.encode([7; 32]);
        let source = SourceKeys {
            encryption_salt_keys: vec![Secret::new("a".repeat(32))],
            ..SourceKeys::default()
        };
        let ring = KeyRing::fields(&source);
        let token = Fernet::new(&key).unwrap().encrypt(b"x");
        let cut = &token[..token.len() - 9];
        assert_eq!(ring.open(cut), Err(OpenError::Damaged));
        assert_eq!(ring.open(&token[..12]), Err(OpenError::Damaged));
        assert!(ring.open_json(&serde_json::json!({"a": [cut]})).is_err());
        assert!(ring.reencrypt(cut, &Reverse).is_err());
        assert_eq!(tokens(&serde_json::json!({"a": cut})), [cut]);
        // Inside of a layer that opens.
        let outer = Fernet::new(&URL_SAFE.encode("a".repeat(32))).unwrap();
        assert_eq!(
            ring.open(&outer.encrypt(cut.as_bytes())),
            Err(OpenError::Damaged)
        );
        assert_eq!(ring.open("plain"), Ok(Opened::Plaintext));
    }

    #[test]
    fn says_which_salt_keys_are_unusable_or_public() {
        let source = SourceKeys {
            encryption_salt_keys: ["too short", DEFAULT_ENCRYPTION_SALT_KEY]
                .map(Secret::new)
                .to_vec(),
            ..SourceKeys::default()
        };
        let ring = KeyRing::fields(&source);
        assert_eq!(ring.unusable(), [KeyKind::Current(1)]);
        let outer = Fernet::new(&URL_SAFE.encode(DEFAULT_ENCRYPTION_SALT_KEY)).unwrap();
        let Ok(Opened::Decrypted { key, .. }) = ring.open(&outer.encrypt(b"x")) else {
            panic!();
        };
        assert_eq!(key, KeyKind::PublicDefault);
    }
}
