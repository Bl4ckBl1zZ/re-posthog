//! Password hashes: argon2id for new ones, and all formats of Django.

use std::sync::Arc;

use crate::error::ApiError;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use argon2::{Argon2, Params};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use tokio::sync::Semaphore;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How the hashes that we make start. Anything else is replaced at login.
const CURRENT: &str = "$argon2id$v=19$m=19456,t=2,p=1$";
/// More than any real hash uses. A larger number in the database would only
/// block the server.
const MAX_ROUNDS: u32 = 10_000_000;
const MAX_BCRYPT_COST: u32 = 16;
const MAX_MEMORY_KIB: u32 = 1 << 20;
/// Requests that may wait for a free hashing thread.
pub const MAX_WAITING: usize = 64;
const MIN_LENGTH: usize = 8;
/// In bytes. Longer input cannot be anyone's password.
const MAX_LENGTH: usize = 1024;
/// Characters whose strength is estimated. That takes much longer for longer text.
const MAX_ESTIMATED: usize = 64;

/// Every new password goes through this. Guesses like PostHog does, so that common words and
/// patterns are refused, also with a `0` for an `o`.
fn is_easy_to_guess(password: &str, email: &str) -> bool {
    let start: String = password.chars().take(MAX_ESTIMATED).collect();
    let name = email.split('@').next().unwrap_or(email);
    zxcvbn::zxcvbn(&start, &[email, name]).score() < zxcvbn::Score::Three
}

pub fn validate(attr: &str, password: &str, email: &str) -> Result<(), ApiError> {
    let problem = if password.chars().count() < MIN_LENGTH {
        "Use at least 8 characters."
    } else if password.len() > MAX_LENGTH {
        "This password is too long."
    } else if password.to_lowercase() == email.to_lowercase() {
        "Do not use the e-mail address as the password."
    } else if is_easy_to_guess(password, email) {
        "This password is easy to guess. Use a longer one that is not a common word or pattern."
    } else {
        return Ok(());
    };
    Err(ApiError::invalid(attr, problem))
}

/// Runs slow hashes outside the async threads, a few at a time.
pub struct Hasher {
    slots: Arc<Semaphore>,
    waiting: Arc<Semaphore>,
    /// Checked when there is no real hash, so that both cases take as long.
    dummy: String,
}

pub struct Verified {
    pub matches: bool,
    /// To store instead, if the password matches a hash of another format.
    pub replacement: Option<String>,
}

impl Hasher {
    /// # Panics
    /// Never: the parameters are fixed.
    #[must_use]
    pub fn new(parallel: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(parallel.max(1))),
            waiting: Arc::new(Semaphore::new(MAX_WAITING)),
            dummy: hash(&hex(&rand::random::<[u8; 16]>())).expect("the parameters are valid"),
        }
    }

    pub async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ApiError> {
        let busy = || ApiError::Unavailable("The server is busy. Try again.".into());
        let _waiting = self.waiting.try_acquire().map_err(|_| busy())?;
        let slot = self.slots.clone().acquire_owned().await;
        let slot = slot.map_err(ApiError::internal)?;
        // The slot moves along: the work goes on if the client disconnects.
        let run = move || {
            let result = work();
            drop(slot);
            result
        };
        tokio::task::spawn_blocking(run)
            .await
            .map_err(ApiError::internal)
    }

    pub async fn hash(&self, password: String) -> Result<String, ApiError> {
        let hash = self.run(move || hash(&password)).await?;
        hash.map_err(|error| ApiError::internal(error.to_string()))
    }

    /// Without a stored hash this does the work for `other` and never matches. That is
    /// the hash of some other user: old formats take longer than ours, so with always
    /// the same one the time would show which accounts exist.
    pub async fn verify(
        &self,
        password: String,
        stored: Option<String>,
        other: Option<String>,
    ) -> Result<Verified, ApiError> {
        // `!` marks a Django user without a password.
        let stored = stored.filter(|stored| !stored.starts_with('!'));
        let exists = stored.is_some() && password.len() <= MAX_LENGTH;
        let stored = stored.or(other).unwrap_or_else(|| self.dummy.clone());
        self.run(move || {
            let password = if exists { password } else { String::new() };
            let matches = verify(&password, &stored) && exists;
            let outdated = matches && !stored.starts_with(CURRENT);
            let replacement = outdated.then(|| hash(&password).ok()).flatten();
            Verified {
                matches,
                replacement,
            }
        })
        .await
    }
}

fn hash(password: &str) -> Result<String, argon2::password_hash::Error> {
    let hash: PasswordHash = Argon2::default().hash_password(password.as_bytes())?;
    Ok(hash.to_string())
}

/// `None` for a format that is not known or a damaged hash.
fn check(password: &str, stored: &str) -> Option<bool> {
    let password = password.as_bytes();
    let (algorithm, rest) = stored.split_once('$')?;
    let (actual, expected) = match algorithm {
        "" => return argon2(password, stored),
        "argon2" => return argon2(password, stored.strip_prefix("argon2")?),
        "bcrypt_sha256" => {
            // `$2b$12$...`. Each step doubles the time: 16 takes about 5 seconds.
            let cost: u32 = rest.split('$').nth(2)?.parse().ok()?;
            if cost > MAX_BCRYPT_COST {
                return None;
            }
            let digest = hex(&Sha256::digest(password));
            return bcrypt::verify(digest, rest).ok();
        }
        "pbkdf2_sha256" | "pbkdf2_sha1" => {
            let mut parts = rest.split('$');
            let (rounds, salt) = (parts.next()?.parse().ok()?, parts.next()?.as_bytes());
            let expected = BASE64.decode(parts.next()?).ok()?;
            if !(1..=MAX_ROUNDS).contains(&rounds) {
                return None;
            }
            let actual = if algorithm == "pbkdf2_sha256" {
                pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password, salt, rounds).to_vec()
            } else {
                pbkdf2::pbkdf2_hmac_array::<Sha1, 20>(password, salt, rounds).to_vec()
            };
            (actual, expected)
        }
        "scrypt" => {
            let mut parts = rest.split('$');
            let n: u32 = parts.next()?.parse().ok()?;
            let salt = parts.next()?.as_bytes();
            let (r, p) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            let expected = BASE64.decode(parts.next()?).ok()?;
            let memory_kib = u64::from(n) * u64::from(r) / 8;
            if !n.is_power_of_two() || memory_kib > u64::from(MAX_MEMORY_KIB) || p > 64 {
                return None;
            }
            let params = scrypt::Params::new(u8::try_from(n.ilog2()).ok()?, r, p).ok()?;
            let mut actual = vec![0; 64];
            scrypt::scrypt(password, salt, &params, &mut actual).ok()?;
            (actual, expected)
        }
        _ => return None,
    };
    Some(actual.ct_eq(&expected).into())
}

fn argon2(password: &[u8], stored: &str) -> Option<bool> {
    let hash = PasswordHash::new(stored).ok()?;
    let params = Params::try_from(&hash).ok()?;
    if params.m_cost() > MAX_MEMORY_KIB || params.t_cost() > 100 {
        return None;
    }
    Some(Argon2::default().verify_password(password, &hash).is_ok())
}

fn verify(password: &str, stored: &str) -> bool {
    check(password, stored).unwrap_or_else(|| {
        tracing::warn!("a stored password has an unknown format; its user needs a reset");
        false
    })
}

/// How PostHog stored personal API keys before 2024: a fixed salt, so that the
/// hash can be looked up.
pub fn legacy_key_hash(key: &str, rounds: u32) -> String {
    const SALT: &str = "posthog_personal_api_key";
    let hash = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(key.as_bytes(), SALT.as_bytes(), rounds);
    format!("pbkdf2_sha256${rounds}${SALT}${}", BASE64.encode(hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> serde_json::Value {
        let file = include_str!("../../../fixtures/migration/secrets/vectors.json");
        serde_json::from_str(file).unwrap()
    }

    #[tokio::test]
    async fn every_django_format_works_and_is_replaced() {
        let hasher = Hasher::new(4);
        for vector in vectors()["passwords"].as_array().unwrap() {
            let stored = vector["hash"].as_str().unwrap().to_owned();
            let wrong = hasher.verify("wrong password".into(), Some(stored.clone()), None);
            assert!(!wrong.await.unwrap().matches, "{stored}");
            let Some(password) = vector["password"].as_str() else {
                continue;
            };
            let right = hasher.verify(password.into(), Some(stored.clone()), None);
            let right = right.await.unwrap();
            assert!(right.matches, "{stored}");
            let replacement = right.replacement.unwrap();
            assert!(replacement.starts_with(CURRENT));
            let again = hasher.verify(password.into(), Some(replacement), None);
            let again = again.await.unwrap();
            assert!(again.matches && again.replacement.is_none());
        }
    }

    #[tokio::test]
    async fn missing_and_damaged_hashes_never_match() {
        let hasher = Hasher::new(2);
        for stored in [
            None,
            Some(""),
            Some("!"),
            Some("md5$salt$abc"),
            Some("pbkdf2_sha256$4000000000$salt$AAAA"),
            Some("pbkdf2_sha256$x"),
            Some("scrypt$16384$salt$8000000$5$AAAA"),
            Some("argon2$argon2id$v=19$m=4000000000,t=2,p=1$Zml4dHVyZXNhbHRERERE$AAAA"),
            Some("bcrypt_sha256$$2b$99$x"),
            // Would take minutes.
            Some("bcrypt_sha256$$2b$22$fixturesaltEEEEEEEEEEOXIat5NuOgSU6WWkX8n2TB4GYhF5t9f6"),
        ] {
            let result = hasher.verify(String::new(), stored.map(str::to_owned), None);
            assert!(!result.await.unwrap().matches, "{stored:?}");
        }
    }

    #[tokio::test]
    async fn an_unknown_account_takes_as_long_as_some_other() {
        let hasher = Hasher::new(1);
        let time = async |other: Option<&str>| {
            let start = std::time::Instant::now();
            let result = hasher.verify("x".into(), None, other.map(str::to_owned));
            assert!(!result.await.unwrap().matches);
            start.elapsed()
        };
        let ours = time(None).await;
        let slow = time(Some("pbkdf2_sha256$1000000$salt$AAAA")).await;
        // One round takes no time. The quickest of some, since the machine may be busy
        // at any moment.
        let mut quick = slow;
        for _ in 0..10 {
            quick = quick.min(time(Some("pbkdf2_sha256$1$salt$AAAA")).await);
        }
        assert!(quick < ours.min(slow) / 4, "{quick:?}, {ours:?}, {slow:?}");
    }

    #[tokio::test]
    async fn only_some_run_and_wait_at_once() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::task::Poll;
        use std::time::Duration;
        let hasher = Hasher::new(2);
        let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let open = Arc::new(AtomicBool::new(false));
        let runs = (0..MAX_WAITING + 10).map(|_| {
            let (running, most, open) = (running.clone(), most.clone(), open.clone());
            Box::pin(hasher.run(move || {
                most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                // None ends before all have come.
                while !open.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::thread::sleep(Duration::from_millis(5));
                running.fetch_sub(1, Ordering::SeqCst);
            }))
        });
        let (mut waiting, mut refused) = (vec![], 0);
        for mut run in runs {
            match futures::poll!(&mut run) {
                Poll::Ready(result) => refused += usize::from(result.is_err()),
                Poll::Pending => waiting.push(run),
            }
        }
        open.store(true, Ordering::SeqCst);
        for result in futures::future::join_all(waiting).await {
            result.unwrap();
        }
        assert_eq!((most.load(Ordering::SeqCst), refused), (2, 10));
    }

    #[test]
    fn old_api_key_hashes_match_the_migration_vectors() {
        for vector in vectors()["api_keys"].as_array().unwrap() {
            let part = |name: &str| vector[name].as_str().unwrap();
            let (key, stored) = (part("prefix").to_owned() + part("body"), part("stored"));
            let expected = match stored.split('$').nth(1).unwrap() {
                "390000" => legacy_key_hash(&key, 390_000),
                "260000" => legacy_key_hash(&key, 260_000),
                _ => format!("sha256${}", hex(&Sha256::digest(key.as_bytes()))),
            };
            assert_eq!(expected, stored);
        }
    }

    #[test]
    fn weak_passwords_are_refused() {
        let too_long = "x".repeat(2000);
        for password in [
            "",
            "1234567",
            "robin.miller@example.com",
            &too_long,
            "password",
            "Password1",
            "P@ssw0rd",
            "12345678",
            "qwertyuiop",
            "iloveyou",
            "aaaaaaaaaaaa",
            "abcdefgh",
            "robin.miller1",
        ] {
            let result = validate("password", password, "Robin.Miller@example.com");
            assert!(result.is_err(), "{password}");
        }
        for password in [
            "correct horse battery",
            "another good password",
            "xK9#mQ2$vL",
        ] {
            let result = validate("password", password, "robin.miller@example.com");
            assert!(result.is_ok(), "{password}");
        }
        // Slow input for the estimate.
        let nasty = "a1@".repeat(300);
        let start = std::time::Instant::now();
        let _ = validate("password", &nasty, "robin.miller@example.com");
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }
}
