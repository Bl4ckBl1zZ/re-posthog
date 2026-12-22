//! Formats of stored passwords and API keys. The target checks them, this module
//! only tells which ones it will know. See page 04 of `docs/compat/migration`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Password {
    Pbkdf2Sha256,
    Pbkdf2Sha1,
    Argon2,
    BcryptSha256,
    Scrypt,
    /// Social login or SSO only.
    Unusable,
    /// Nobody can sign in with it: the user needs a password reset.
    Unknown,
}

impl Password {
    pub fn of(stored: &str) -> Self {
        if stored.starts_with('!') {
            return Self::Unusable;
        }
        let parts: Vec<&str> = stored.split('$').collect();
        let size = |text: &str| STANDARD.decode(text).map_or(0, |bytes| bytes.len());
        let number = |text: &str| text.parse::<u64>().is_ok_and(|n| n > 0);
        match parts[..] {
            ["pbkdf2_sha256", rounds, salt, hash]
                if number(rounds) && !salt.is_empty() && size(hash) == 32 =>
            {
                Self::Pbkdf2Sha256
            }
            ["pbkdf2_sha1", rounds, salt, hash]
                if number(rounds) && !salt.is_empty() && size(hash) == 20 =>
            {
                Self::Pbkdf2Sha1
            }
            ["argon2", kind, version, _, salt, hash]
                if kind.starts_with("argon2")
                    && version.starts_with("v=")
                    && !salt.is_empty()
                    && !hash.is_empty() =>
            {
                Self::Argon2
            }
            ["bcrypt_sha256", "", kind, cost, hash]
                if kind.starts_with('2') && number(cost) && hash.len() == 53 =>
            {
                Self::BcryptSha256
            }
            ["scrypt", n, salt, r, p, hash]
                if [n, r, p].into_iter().all(number) && !salt.is_empty() && size(hash) == 64 =>
            {
                Self::Scrypt
            }
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pbkdf2Sha256 => "pbkdf2_sha256",
            Self::Pbkdf2Sha1 => "pbkdf2_sha1",
            Self::Argon2 => "argon2",
            Self::BcryptSha256 => "bcrypt_sha256",
            Self::Scrypt => "scrypt",
            Self::Unusable => "no password",
            Self::Unknown => "unknown format",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ApiKey {
    Sha256,
    /// Django's hasher with a fixed salt, with 390000 or 260000 rounds.
    Pbkdf2,
    Unknown,
}

impl ApiKey {
    pub fn of(stored: &str) -> Self {
        let parts: Vec<&str> = stored.split('$').collect();
        match parts[..] {
            ["sha256", hash] if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Self::Sha256
            }
            [
                "pbkdf2_sha256",
                "260000" | "390000",
                "posthog_personal_api_key",
                hash,
            ] if STANDARD.decode(hash).is_ok_and(|bytes| bytes.len() == 32) => Self::Pbkdf2,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sha256 => "sha256",
            Self::Pbkdf2 => "pbkdf2_sha256 with a fixed salt",
            Self::Unknown => "unknown format",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_every_format_of_the_fixtures() {
        let file = include_str!("../../../fixtures/migration/secrets/vectors.json");
        let vectors: serde_json::Value = serde_json::from_str(file).unwrap();
        for case in vectors["passwords"].as_array().unwrap() {
            let format = Password::of(case["hash"].as_str().unwrap());
            assert_ne!(format, Password::Unknown, "{}", case["note"]);
            assert_eq!(format == Password::Unusable, case["password"].is_null());
        }
        for case in vectors["api_keys"].as_array().unwrap() {
            assert_ne!(
                ApiKey::of(case["stored"].as_str().unwrap()),
                ApiKey::Unknown
            );
        }
    }

    #[test]
    fn cut_or_new_formats_are_unknown() {
        for text in [
            "",
            "md5$a$b",
            "pbkdf2_sha256$x$salt$aGk=",
            "pbkdf2_sha256$1$salt$aGk=",
        ] {
            assert_eq!(Password::of(text), Password::Unknown, "{text}");
        }
        for text in ["", "sha256$abc", "pbkdf2_sha256$1$other$aGk="] {
            assert_eq!(ApiKey::of(text), ApiKey::Unknown, "{text}");
        }
    }
}
