//! Values that must never be shown, and a filter for text that leaves the tool.

use std::fmt;
use std::sync::Arc;

/// A secret. `Debug` hides it and there is no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Arc<str>);

impl Secret {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }

    /// The value itself. Only for signing in and decrypting.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[secret]")
    }
}

/// Removes secrets and personal data from text. All findings, reports and errors
/// pass through it. It is the second line: code must not put them there at all.
#[derive(Clone, Default)]
pub struct Redactor {
    known: Arc<Vec<String>>,
}

/// Shorter ones would also match ordinary words.
const SHORTEST: usize = 6;

impl Redactor {
    pub fn new<'a>(secrets: impl IntoIterator<Item = &'a str>) -> Self {
        let mut known: Vec<String> = Vec::new();
        for secret in secrets {
            for part in [secret.to_owned(), percent_decode(secret)] {
                if part.len() >= SHORTEST && !known.contains(&part) {
                    known.push(part);
                }
            }
        }
        known.sort_by_key(|part| std::cmp::Reverse(part.len()));
        Self {
            known: Arc::new(known),
        }
    }

    pub fn clean(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for known in self.known.iter() {
            if text.contains(known.as_str()) {
                text = text.replace(known.as_str(), "[secret]");
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut word = String::new();
        for character in text.chars() {
            if character.is_whitespace() || "\"'`,;(){}<>|".contains(character) {
                out.push_str(&mask(&word));
                word.clear();
                out.push(character);
            } else {
                word.push(character);
            }
        }
        out.push_str(&mask(&word));
        out
    }

    /// Cleans every text in a JSON value, keys included.
    pub fn clean_json(&self, value: &mut serde_json::Value) {
        use serde_json::Value;
        match value {
            Value::String(text) => *text = self.clean(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.clean_json(item)),
            Value::Object(map) => {
                *map = std::mem::take(map)
                    .into_iter()
                    .map(|(key, mut value)| {
                        self.clean_json(&mut value);
                        (self.clean(&key), value)
                    })
                    .collect();
            }
            _ => {}
        }
    }
}

/// Hides one word if it has the shape of a secret or an e-mail address.
fn mask(word: &str) -> String {
    if word.contains("gAAAAA") {
        return "[encrypted]".into();
    }
    for hash in ["sha256$", "sha1$", "argon2$", "scrypt$"] {
        if word.contains(hash) {
            return "[hash]".into();
        }
    }
    for prefix in ["phx_", "phs_", "phc_", "pha_", "phr_"] {
        if let Some(start) = word.find(prefix)
            && word.len() > start + prefix.len()
        {
            return format!("{}{prefix}[hidden]", &word[..start]);
        }
    }
    if let Some((before, after)) = word.split_once('@')
        && !before.is_empty()
        && !after.is_empty()
    {
        return "[e-mail]".into();
    }
    word.to_owned()
}

pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = bytes.get(at + 1..at + 3);
        let code = pair.and_then(|pair| std::str::from_utf8(pair).ok());
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) if bytes[at] == b'%' => {
                out.push(byte);
                at += 3;
            }
            _ => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_known_secrets_and_their_shapes() {
        let redactor = Redactor::new(["p%40ssword", "dev"]);
        let cases = [
            ("login p%40ssword failed", "login [secret] failed"),
            ("login p@ssword failed", "login [secret] failed"),
            ("device", "device"),
            ("user a@b.test, next", "user [e-mail], next"),
            ("key='phx_abc'", "key='phx_[hidden]'"),
            ("format pbkdf2_sha256", "format pbkdf2_sha256"),
            ("pbkdf2_sha256$1$x$y", "[hash]"),
            ("a gAAAAABl_x= b", "a [encrypted] b"),
        ];
        for (text, want) in cases {
            assert_eq!(redactor.clean(text), want);
        }
        assert_eq!(format!("{:?}", Secret::new("hello")), "[secret]");
    }

    #[test]
    fn cleans_json_keys_too() {
        let mut value = serde_json::json!({"a@b.test": ["phs_x", 1]});
        Redactor::default().clean_json(&mut value);
        assert_eq!(value, serde_json::json!({"[e-mail]": ["phs_[hidden]", 1]}));
    }
}
