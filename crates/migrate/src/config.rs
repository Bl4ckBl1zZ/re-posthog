//! Configuration from the environment or from files with `NAME=value` lines.
//!
//! Secrets are never command line arguments, since other users of the machine can
//! see those. The settings of the source itself (`SECRET_KEY` and so on) come from
//! `MIGRATE_SOURCE_<name>`, or from a copy of PostHog's own `.env`. They are never
//! read from the plain name in our environment: there it belongs to our server, and
//! is how the target is found.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use hmac::{Hmac, Mac as _};
use sha2::Sha256;

use crate::left_out;
use crate::secret::{Redactor, Secret, percent_decode};

/// All settings, for `migrate --help`.
pub const HELP: &str = "\
Settings, from the environment or a file given with --config (the environment wins):
  MIGRATE_SOURCE_NAME                 label of this source in the progress tables [posthog]
  MIGRATE_SOURCE_POSTGRES_URL         main database (required)
  MIGRATE_SOURCE_PERSONS_URL          persons database, if it is another one
  MIGRATE_SOURCE_CLICKHOUSE_URL       for example http://127.0.0.1:8123 (required)
  MIGRATE_SOURCE_CLICKHOUSE_USER, MIGRATE_SOURCE_CLICKHOUSE_PASSWORD
  MIGRATE_SOURCE_CLICKHOUSE_DATABASE  [posthog]
  MIGRATE_SOURCE_STORE_<1-9>_ENDPOINT object stores. 1 is the one that takes new recordings
  MIGRATE_SOURCE_STORE_<1-9>_NAME, _ACCESS_KEY, _SECRET_KEY, _REGION [us-east-1],
                             _BUCKETS [posthog], comma separated
  MIGRATE_SOURCE_SECRET_KEY, _SECRET_KEY_FALLBACKS, _ENCRYPTION_SALT_KEYS, _SALT_KEY,
                 _FLAGS_SECRET_KEYS, _SITE_URL, ...
                                      settings of PostHog by their own name; or give its
                                      .env file with --source-env
  MIGRATE_SOURCE_API_URL              address of the old server, for `verify`. Not the public
                                      name if that leads to the new one by then
  MIGRATE_SOURCE_API_KEY              personal API key of the old instance that may read all
                                      projects, to compare the numbers of insights
  MIGRATE_TARGET_API_URL [http://127.0.0.1:<port of LISTEN>], MIGRATE_TARGET_API_KEY
                                      the same for the new server. Keys that were copied work
                                      there too, so the second one is seldom needed
  MIGRATE_MAX_THREADS [2], MIGRATE_MAX_MEMORY_MB [1024], MIGRATE_QUERY_SECONDS [120]
                                      limits of each query at the source
  MIGRATE_COUNT_SECONDS [20]          limit of one count in Postgres, up to 60
  MIGRATE_MAX_OBJECTS [50000000], MIGRATE_LISTING_SECONDS [180]
                                      limits of one listing of an object store
  MIGRATE_MAX_LOAD [1.0]              pause while the load per core of the source is higher
  MIGRATE_MAX_MERGES [20]             pause while ClickHouse runs more merges than this
  MIGRATE_MIN_FREE_MEMORY_MB [3072]   pause while the ClickHouse machine has less memory left
  MIGRATE_MAX_PAUSE_MINUTES [15]      give up after pausing this long
  MIGRATE_WAIT_SECONDS [120]          at the end, between two looks for data that has not
                                      arrived here yet
  MIGRATE_RECENT_MINUTES [15]         a recording that the source has stored later than this
                                      is left for the next copy. With less time than our
                                      server needs to store its own part, that part would be
                                      here twice
  MIGRATE_COPY_MB_PER_SECOND [15]     speed limit for reading
  MIGRATE_LARGEST_AI_EVENT_MB [none]  up to 128, for a server with little memory: AI events that
                                      are larger with their texts and files are put aside, if the
                                      source keeps the texts apart. Each is named and blocks the
                                      end, until a copy with a higher value, or without one,
                                      brings them. The source forgets the texts after 30 days
  MIGRATE_LEAVE_OUT_EVENTS            names of events that are not copied, with commas between
                                      them: app log,other name. Or a list in JSON. No quotes in
                                      migrate.env. `check`, `copy` and `verify` count them, and
                                      `check` lists the insights and cohorts that use them. What
                                      the apps send to the new instance is kept as always.
                                      Names of AI events ($ai_...) are not possible

Logins that can read everything and write nothing:
  Postgres, in each database:
    CREATE ROLE migrate LOGIN PASSWORD '...';
    GRANT USAGE ON SCHEMA public TO migrate;
    GRANT SELECT ON ALL TABLES IN SCHEMA public TO migrate;
  ClickHouse (posthog is MIGRATE_SOURCE_CLICKHOUSE_DATABASE):
    CREATE USER migrate IDENTIFIED BY '...' SETTINGS readonly = 2;
    GRANT SELECT ON posthog.* TO migrate;
    GRANT SELECT ON system.* TO migrate;
    GRANT SHOW TABLES, SHOW COLUMNS, SHOW ROW POLICIES ON *.* TO migrate;
  ClickHouse hides tables from a login that may not read them, so `check` calls a question
  unanswered if a right is missing.

The new instance is found by its own settings (DATABASE_URL, CLICKHOUSE_URL, PUBLIC_URL and
so on, see docs/configuration.md). Run this command where the server runs. Without them,
`check` works too, but it cannot go on after an interruption.";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(String),
    /// Names the setting and never shows its value.
    #[error("{name} is not valid: {problem}")]
    Invalid { name: String, problem: String },
    #[error("cannot read {path}: {problem}")]
    File { path: String, problem: String },
    #[error("settings of the new instance: {0}")]
    Target(#[from] app_core::config::ConfigError),
}

#[derive(Debug, Clone)]
pub struct Database {
    pub url: Secret,
}

#[derive(Debug, Clone)]
pub struct ClickHouseConfig {
    pub url: String,
    pub user: String,
    pub password: Secret,
    pub database: String,
}

#[derive(Debug, Clone)]
pub struct StoreConfig {
    pub name: String,
    /// `http(s)://host:port`, or `file:///path` for a directory with one
    /// subdirectory per bucket.
    pub endpoint: String,
    pub access_key: Secret,
    pub secret_key: Secret,
    pub region: String,
    pub buckets: Vec<String>,
}

/// Limits for reading from the source, which also serves production.
#[derive(Debug, Clone)]
pub struct Limits {
    pub max_threads: u32,
    pub max_memory_bytes: u64,
    pub query_time: Duration,
    /// Longest time for one count in Postgres.
    pub count_time: Duration,
    /// Of one listing of an object store.
    pub max_objects: usize,
    pub listing_time: Duration,
    /// Memory that the machine of ClickHouse must have left, or we pause.
    pub min_free_memory_bytes: u64,
    /// Load average per core above which we pause.
    pub max_load: f64,
    pub max_merges: u64,
    pub max_pause: Duration,
    /// Between two looks for data that has not arrived at the new instance yet.
    pub wait: Duration,
    /// How long our own part of a recording may take until it is stored.
    pub recent: Duration,
    pub bytes_per_second: u64,
    /// AI events that are larger are left for a later copy.
    pub largest_ai_event: Option<usize>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_threads: 2,
            max_memory_bytes: 1024 << 20,
            query_time: Duration::from_secs(120),
            count_time: Duration::from_secs(20),
            max_objects: 50_000_000,
            listing_time: Duration::from_secs(180),
            min_free_memory_bytes: 3072 << 20,
            max_load: 1.0,
            max_merges: 20,
            max_pause: Duration::from_secs(15 * 60),
            wait: Duration::from_secs(120),
            recent: Duration::from_secs(15 * 60),
            bytes_per_second: 15 << 20,
            largest_ai_event: None,
        }
    }
}

/// Settings of the source that decide how to decrypt. See page 04.
#[derive(Debug, Clone, Default)]
pub struct SourceKeys {
    /// `SECRET_KEY`, then its fallbacks.
    pub secret_keys: Vec<Secret>,
    pub encryption_salt_keys: Vec<Secret>,
    pub salt_keys: Vec<Secret>,
    pub flags_secret_keys: Vec<Secret>,
}

/// A server that answers over HTTP.
#[derive(Debug, Clone)]
pub struct Api {
    /// Without a slash at the end.
    pub url: String,
    pub key: Option<Secret>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub source_name: String,
    pub postgres: Database,
    /// None: persons are in the main database.
    pub persons: Option<Database>,
    pub clickhouse: ClickHouseConfig,
    /// In search order. The first one takes new recordings.
    pub stores: Vec<StoreConfig>,
    pub keys: SourceKeys,
    pub source_site_url: Option<String>,
    /// The new instance. None: only a first look at the source.
    pub target: Option<app_core::config::Config>,
    pub source_api: Option<Api>,
    pub target_api: Option<Api>,
    pub limits: Limits,
    /// Names of events that stay at the source.
    pub left_out_events: Vec<String>,
    settings: Settings,
}

/// Raw settings: ours, and PostHog's.
#[derive(Clone, Default)]
struct Settings {
    ours: HashMap<String, String>,
    posthog: HashMap<String, String>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[settings]")
    }
}

impl Settings {
    fn get(&self, name: &str) -> Option<&str> {
        let value = self.ours.get(name)?.trim();
        (!value.is_empty()).then_some(value)
    }

    fn need(&self, name: &str) -> Result<&str, ConfigError> {
        self.get(name)
            .ok_or_else(|| ConfigError::Missing(name.into()))
    }

    fn list(&self, name: &str) -> Vec<String> {
        split(self.get(name).unwrap_or_default())
    }

    fn number<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, ConfigError> {
        self.get(name).map_or(Ok(default), |value| {
            value.parse().map_err(|_| invalid(name, "not a number"))
        })
    }

    fn clickhouse(&self, prefix: &str) -> Result<ClickHouseConfig, ConfigError> {
        let name = format!("{prefix}_URL");
        let (url, user, password) = split_login(&name, self.need(&name)?)?;
        let get = |part: &str| self.get(&format!("{prefix}_{part}")).map(str::to_owned);
        Ok(ClickHouseConfig {
            url,
            user: get("USER").or(user).unwrap_or_else(|| "default".into()),
            password: Secret::new(get("PASSWORD").or(password).unwrap_or_default()),
            database: get("DATABASE").unwrap_or_else(|| "posthog".into()),
        })
    }

    /// A setting of PostHog by its own name.
    fn posthog(&self, name: &str) -> Option<&str> {
        let ours = self.get(&format!("MIGRATE_SOURCE_{name}"));
        ours.or_else(|| {
            let value = self.posthog.get(name)?.as_str();
            (!value.is_empty()).then_some(value)
        })
    }
}

fn invalid(name: &str, problem: &str) -> ConfigError {
    ConfigError::Invalid {
        name: name.into(),
        problem: problem.into(),
    }
}

fn split(list: &str) -> Vec<String> {
    let parts = list.split(',').map(str::trim);
    parts
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Takes the login out of `http://user:password@host`, so that no error message
/// that names the address can show it.
fn split_login(
    name: &str,
    url: &str,
) -> Result<(String, Option<String>, Option<String>), ConfigError> {
    let (scheme, rest) = url
        .split_once("://")
        .filter(|(scheme, _)| matches!(*scheme, "http" | "https"))
        .ok_or_else(|| invalid(name, "must start with http:// or https://"))?;
    let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let Some((login, host)) = host.rsplit_once('@') else {
        return Ok((url.trim_end_matches('/').into(), None, None));
    };
    let (user, password) = login.split_once(':').unwrap_or((login, ""));
    let url = format!("{scheme}://{host}{}", path.trim_end_matches('/'));
    Ok((
        url,
        Some(percent_decode(user)),
        Some(percent_decode(password)),
    ))
}

/// Reads `NAME=value` lines, as Docker Compose does, without interpolation.
fn parse_env(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=').filter(|_| !line.starts_with('#')) else {
            continue;
        };
        let value = value.trim();
        let quoted = ['"', '\''].iter().find_map(|&quote| {
            let inner = value.strip_prefix(quote)?;
            inner.find(quote).map(|end| &inner[..end])
        });
        let plain = || value.split(" #").next().unwrap_or_default().trim_end();
        out.insert(
            name.trim().to_owned(),
            quoted.unwrap_or_else(plain).to_owned(),
        );
    }
    out
}

fn read_env(path: &Path) -> Result<HashMap<String, String>, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|error| ConfigError::File {
        path: path.display().to_string(),
        problem: error.kind().to_string(),
    })?;
    Ok(parse_env(&text))
}

impl Config {
    /// `environment` is usually `std::env::vars()`. `file` holds our settings and
    /// `source_env` is a copy of PostHog's `.env`.
    pub fn load(
        environment: impl IntoIterator<Item = (String, String)>,
        file: Option<&Path>,
        source_env: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        let mut settings = Settings::default();
        if let Some(path) = file {
            settings.ours = read_env(path)?;
        }
        let (ours, others): (HashMap<_, _>, HashMap<_, _>) = environment
            .into_iter()
            .partition(|(name, _)| name.starts_with("MIGRATE_"));
        settings.ours.extend(ours);
        if let Some(path) = source_env {
            settings.posthog = read_env(path)?;
        }
        // Half a configuration is a mistake, none is fine.
        let target = match app_core::config::Config::read(|name| others.get(name).cloned()) {
            Ok(target) => Some(target),
            Err(_)
                if ["DATABASE_URL", "CLICKHOUSE_URL"]
                    .iter()
                    .all(|name| others.get(*name).is_none_or(String::is_empty)) =>
            {
                None
            }
            Err(error) => return Err(error.into()),
        };
        Self::from_settings(settings, target)
    }

    fn from_settings(
        settings: Settings,
        target: Option<app_core::config::Config>,
    ) -> Result<Self, ConfigError> {
        let database = |name: &str| -> Result<Option<Database>, ConfigError> {
            let Some(url) = settings.get(name) else {
                return Ok(None);
            };
            if !url.starts_with("postgres://") && !url.starts_with("postgresql://") {
                return Err(invalid(name, "must start with postgres://"));
            }
            Ok(Some(Database {
                url: Secret::new(url),
            }))
        };
        let postgres = "MIGRATE_SOURCE_POSTGRES_URL";
        let postgres = database(postgres)?.ok_or_else(|| ConfigError::Missing(postgres.into()))?;
        let persons = database("MIGRATE_SOURCE_PERSONS_URL")?;
        let mut stores = Vec::new();
        for n in 1..=9 {
            let name = |part: &str| format!("MIGRATE_SOURCE_STORE_{n}_{part}");
            let Some(endpoint) = settings.get(&name("ENDPOINT")) else {
                continue;
            };
            let endpoint = endpoint.trim_end_matches('/').to_owned();
            if !endpoint.starts_with("file:///") {
                let (_, login, _) = split_login(&name("ENDPOINT"), &endpoint)?;
                if login.is_some() {
                    let problem = "put the login in _ACCESS_KEY and _SECRET_KEY";
                    return Err(invalid(&name("ENDPOINT"), problem));
                }
            }
            let secret = |part: &str| Secret::new(settings.get(&name(part)).unwrap_or_default());
            let mut buckets = settings.list(&name("BUCKETS"));
            if buckets.is_empty() {
                buckets.push("posthog".into());
            }
            stores.push(StoreConfig {
                name: settings
                    .get(&name("NAME"))
                    .map_or_else(|| format!("store {n}"), str::to_owned),
                endpoint,
                access_key: secret("ACCESS_KEY"),
                secret_key: secret("SECRET_KEY"),
                region: settings
                    .get(&name("REGION"))
                    .unwrap_or("us-east-1")
                    .to_owned(),
                buckets,
            });
        }
        let secrets = |name: &str| -> Vec<Secret> {
            let list = split(settings.posthog(name).unwrap_or_default());
            list.into_iter().map(Secret::new).collect()
        };
        let secret_key = settings
            .posthog("SECRET_KEY")
            .or_else(|| settings.posthog("POSTHOG_SECRET"));
        let mut secret_keys: Vec<Secret> = secret_key.map(Secret::new).into_iter().collect();
        secret_keys.extend(secrets("SECRET_KEY_FALLBACKS"));
        let default = Limits::default();
        let megabytes = |name: &str, default: u64| -> Result<u64, ConfigError> {
            Ok(settings.number(name, default >> 20)?.max(1) << 20)
        };
        let max_load = settings.number("MIGRATE_MAX_LOAD", default.max_load)?;
        if !max_load.is_finite() || max_load <= 0.0 {
            return Err(invalid("MIGRATE_MAX_LOAD", "must be above 0"));
        }
        let count_seconds =
            settings.number("MIGRATE_COUNT_SECONDS", default.count_time.as_secs())?;
        if !(1..=60).contains(&count_seconds) {
            return Err(invalid("MIGRATE_COUNT_SECONDS", "must be from 1 to 60"));
        }
        let limits = Limits {
            max_threads: settings
                .number("MIGRATE_MAX_THREADS", default.max_threads)?
                .max(1),
            max_memory_bytes: megabytes("MIGRATE_MAX_MEMORY_MB", default.max_memory_bytes)?,
            query_time: Duration::from_secs(
                settings
                    .number("MIGRATE_QUERY_SECONDS", default.query_time.as_secs())?
                    .max(1),
            ),
            count_time: Duration::from_secs(count_seconds),
            max_objects: settings
                .number("MIGRATE_MAX_OBJECTS", default.max_objects)?
                .max(1),
            listing_time: Duration::from_secs(
                settings.number("MIGRATE_LISTING_SECONDS", default.listing_time.as_secs())?,
            ),
            min_free_memory_bytes: settings.number(
                "MIGRATE_MIN_FREE_MEMORY_MB",
                default.min_free_memory_bytes >> 20,
            )? << 20,
            max_load,
            max_merges: settings.number("MIGRATE_MAX_MERGES", default.max_merges)?,
            max_pause: Duration::from_secs(
                60 * settings.number(
                    "MIGRATE_MAX_PAUSE_MINUTES",
                    default.max_pause.as_secs() / 60,
                )?,
            ),
            wait: Duration::from_secs(
                settings
                    .number("MIGRATE_WAIT_SECONDS", default.wait.as_secs())?
                    .max(1),
            ),
            recent: Duration::from_secs(
                60 * settings.number("MIGRATE_RECENT_MINUTES", default.recent.as_secs() / 60)?,
            ),
            bytes_per_second: megabytes("MIGRATE_COPY_MB_PER_SECOND", default.bytes_per_second)?,
            // 0 is the same as none.
            largest_ai_event: Some(settings.number("MIGRATE_LARGEST_AI_EVENT_MB", 0_usize)?)
                .filter(|size| *size > 0)
                .map(|size| size.saturating_mul(1 << 20)),
        };
        let left_out_events = settings.get(left_out::SETTING).unwrap_or_default();
        let left_out_events = left_out::names(left_out_events).ok_or_else(|| {
            invalid(
                left_out::SETTING,
                "must be names with commas between them, or a list in JSON, without $ai_ events",
            )
        })?;
        let api = |prefix: &str, default: Option<String>| -> Result<Option<Api>, ConfigError> {
            let name = format!("{prefix}_URL");
            let Some(url) = settings.get(&name).map(str::to_owned).or(default) else {
                return Ok(None);
            };
            let (url, login, _) = split_login(&name, &url)?;
            if login.is_some() {
                return Err(invalid(&name, "must not have a login"));
            }
            let key = settings.get("MIGRATE_SOURCE_API_KEY");
            let key = settings.get(&format!("{prefix}_KEY")).or(key);
            Ok(Some(Api {
                url: url.trim_end_matches('/').to_owned(),
                key: key.map(Secret::new),
            }))
        };
        let source_api = api("MIGRATE_SOURCE_API", None)?;
        let port = { target.as_ref() }
            .and_then(|target| target.listen.rsplit_once(':'))
            .map(|(_, port)| format!("http://127.0.0.1:{port}"));
        let target_api = api("MIGRATE_TARGET_API", port)?;
        Ok(Self {
            source_name: settings
                .get("MIGRATE_SOURCE_NAME")
                .unwrap_or("posthog")
                .to_owned(),
            postgres,
            persons,
            clickhouse: settings.clickhouse("MIGRATE_SOURCE_CLICKHOUSE")?,
            stores,
            keys: SourceKeys {
                secret_keys,
                encryption_salt_keys: secrets("ENCRYPTION_SALT_KEYS"),
                salt_keys: secrets("SALT_KEY"),
                flags_secret_keys: secrets("FLAGS_SECRET_KEYS"),
            },
            source_site_url: settings.posthog("SITE_URL").map(str::to_owned),
            target,
            source_api,
            target_api,
            limits,
            left_out_events,
            settings,
        })
    }

    /// A setting of PostHog that is not a secret, such as `PERSON_TABLE_NAME`.
    pub fn posthog_setting(&self, name: &str) -> Option<&str> {
        self.settings.posthog(name)
    }

    /// Changes with every setting that can change an answer, secrets included. It can
    /// be stored: without the target's `SECRET_KEY` nobody can test a guess with it.
    pub fn fingerprint(&self) -> String {
        self.fingerprint_for(env!("MIGRATE_CODE"))
    }

    /// `code` stands for the sources of this program: other code asks other questions.
    fn fingerprint_for(&self, code: &str) -> String {
        let key = self.target.as_ref().map(|target| &target.secret_key.0);
        let key = key.map_or(&[][..], |key| key.as_bytes());
        let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key)
            .unwrap_or_else(|_| unreachable!("HMAC takes keys of any length"));
        // Limits change how fast an answer comes, not what it is.
        let limits = [
            "MIGRATE_MAX_",
            "MIGRATE_MIN_",
            "MIGRATE_QUERY_SECONDS",
            "MIGRATE_COUNT_SECONDS",
            "MIGRATE_LISTING_SECONDS",
            "MIGRATE_WAIT_SECONDS",
            "MIGRATE_RECENT_MINUTES",
            "MIGRATE_COPY_",
            "MIGRATE_LARGEST_",
            "MIGRATE_MEMORY_MB",
            // Only for `verify`, which saves no answers.
            "MIGRATE_SOURCE_API_",
            "MIGRATE_TARGET_API_",
        ];
        let ours = self.settings.ours.iter();
        let ours = ours.filter(|(name, _)| !limits.iter().any(|limit| name.starts_with(limit)));
        let mut parts: Vec<(&str, &str, &str)> = ours
            .map(|(name, value)| ("ours", name.as_str(), value.as_str()))
            .collect();
        let posthog = self.settings.posthog.iter();
        parts.extend(posthog.map(|(name, value)| ("posthog", name.as_str(), value.as_str())));
        if let Some(target) = &self.target {
            parts.extend([
                ("target", "DATABASE_URL", target.database_url.0.as_str()),
                ("target", "CLICKHOUSE_URL", target.clickhouse.url.as_str()),
                (
                    "target",
                    "CLICKHOUSE_DATABASE",
                    target.clickhouse.database.as_str(),
                ),
                ("target", "PUBLIC_URL", target.public_url.as_str()),
            ]);
        }
        parts.sort_unstable();
        parts.push(("tool", "code", code));
        for (kind, name, value) in parts {
            for text in [kind, name, value] {
                mac.update(&(text.len() as u64).to_le_bytes());
                mac.update(text.as_bytes());
            }
        }
        let hash = mac.finalize().into_bytes();
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Knows every secret of this configuration.
    pub fn redactor(&self) -> Redactor {
        let mut secrets: Vec<String> = Vec::new();
        let mut database = |url: &str| {
            secrets.push(url.into());
            let login = url.split_once("://").and_then(|(_, rest)| {
                let end = rest.find('/').unwrap_or(rest.len());
                rest[..end].rsplit_once('@')
            });
            if let Some((_, password)) = login.and_then(|(login, _)| login.split_once(':')) {
                secrets.push(password.into());
            }
        };
        for source in [Some(&self.postgres), self.persons.as_ref()] {
            source
                .into_iter()
                .for_each(|source| database(source.url.expose()));
        }
        if let Some(target) = &self.target {
            database(&target.database_url.0);
            secrets.push(target.secret_key.0.clone());
            secrets.push(target.clickhouse.password.0.clone());
            secrets.push(target.clickhouse_read.password.0.clone());
            if let Some(s3) = &target.s3 {
                secrets.push(s3.secret_access_key.0.clone());
            }
        }
        for api in [&self.source_api, &self.target_api].into_iter().flatten() {
            secrets.extend(api.key.iter().map(|key| key.expose().to_owned()));
        }
        secrets.push(self.clickhouse.password.expose().into());
        for store in &self.stores {
            secrets.push(store.access_key.expose().into());
            secrets.push(store.secret_key.expose().into());
        }
        let keys = &self.keys;
        for list in [
            &keys.secret_keys,
            &keys.encryption_salt_keys,
            &keys.salt_keys,
            &keys.flags_secret_keys,
        ] {
            secrets.extend(list.iter().map(|key| key.expose().to_owned()));
        }
        Redactor::new(secrets.iter().map(String::as_str))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let pairs = list.iter();
        pairs.map(|(a, b)| ((*a).into(), (*b).into())).collect()
    }

    const MINIMUM: [(&str, &str); 2] = [
        ("MIGRATE_SOURCE_POSTGRES_URL", "postgres://u:hidden-pw@h/db"),
        (
            "MIGRATE_SOURCE_CLICKHOUSE_URL",
            "http://reader:s%40cret-ch@h:8123/",
        ),
    ];

    #[test]
    fn reads_files_and_lets_the_environment_win() {
        let dir = tempfile::tempdir().unwrap();
        let ours = dir.path().join("migrate.env");
        let text =
            "# comment\nMIGRATE_SOURCE_NAME='from file'\nexport MIGRATE_MAX_THREADS=1 # few\n";
        std::fs::write(&ours, text).unwrap();
        let theirs = dir.path().join("posthog.env");
        let text = "POSTHOG_SECRET=old-secret-key\nENCRYPTION_SALT_KEYS=a1,b2\nSITE_URL=\"https://old.test\"\n";
        std::fs::write(&theirs, text).unwrap();
        let mut environment = vars(&MINIMUM);
        environment.extend(vars(&[
            ("MIGRATE_MAX_THREADS", "4"),
            // Belongs to our own server and must not be taken for the source's.
            ("SECRET_KEY", "ours"),
        ]));
        let config = Config::load(environment, Some(&ours), Some(&theirs)).unwrap();
        assert_eq!(config.source_name, "from file");
        assert_eq!(config.limits.max_threads, 4);
        assert_eq!(config.keys.secret_keys, [Secret::new("old-secret-key")]);
        assert_eq!(config.keys.encryption_salt_keys.len(), 2);
        assert_eq!(config.source_site_url.as_deref(), Some("https://old.test"));
        assert_eq!(config.clickhouse.url, "http://h:8123");
        assert_eq!(config.clickhouse.user, "reader");
        assert_eq!(config.clickhouse.password.expose(), "s@cret-ch");
        assert!(config.target.is_none());
        let shown = format!("{config:?}");
        for secret in ["hidden-pw", "cret-ch", "old-secret-key"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        let clean = config
            .redactor()
            .clean("x hidden-pw y s@cret-ch old-secret-key");
        assert_eq!(clean, "x [secret] y [secret] [secret]");
    }

    #[test]
    fn events_can_be_left_out_and_need_a_new_check() {
        let read = |name: &str, value: &str| {
            let mut settings = vars(&MINIMUM);
            settings.extend(vars(&[(name, value)]));
            Config::load(settings, None, None)
        };
        let none = Config::load(vars(&MINIMUM), None, None).unwrap();
        assert!(none.left_out_events.is_empty());
        let some = read("MIGRATE_LEAVE_OUT_EVENTS", "app log,other one").unwrap();
        assert_eq!(some.left_out_events, ["app log", "other one"]);
        assert_ne!(some.fingerprint(), none.fingerprint());
        read("MIGRATE_LEAVE_OUT_EVENTS", "$ai_span").unwrap_err();
        // How large an event may be changes no answer of `check`.
        let small = read("MIGRATE_LARGEST_AI_EVENT_MB", "25").unwrap();
        assert_eq!(small.limits.largest_ai_event, Some(25 << 20));
        assert_eq!(small.fingerprint(), none.fingerprint());
        let small = read("MIGRATE_MEMORY_MB", "1024").unwrap();
        assert_eq!(small.fingerprint(), none.fingerprint());
    }

    #[test]
    fn other_code_has_another_fingerprint() {
        let config = Config::load(vars(&MINIMUM), None, None).unwrap();
        assert_eq!(
            config.fingerprint(),
            config.fingerprint_for(env!("MIGRATE_CODE"))
        );
        assert_ne!(config.fingerprint(), config.fingerprint_for("other"));
        assert_eq!(env!("MIGRATE_CODE").len(), 16);
    }

    #[test]
    fn errors_name_the_setting_and_not_the_value() {
        let error = Config::load(vars(&[]), None, None).unwrap_err();
        assert_eq!(error.to_string(), "MIGRATE_SOURCE_POSTGRES_URL is not set");
        for (name, value) in [
            ("MIGRATE_SOURCE_POSTGRES_URL", "mysql://u:secret-value@h"),
            ("MIGRATE_MAX_THREADS", "secret-value"),
            ("MIGRATE_SOURCE_STORE_1_ENDPOINT", "http://a:secret-value@h"),
            // Half a target.
            ("DATABASE_URL", "postgres://u:secret-value@h"),
        ] {
            let mut environment = vars(&MINIMUM);
            environment.push((name.into(), value.into()));
            let error = Config::load(environment, None, None)
                .unwrap_err()
                .to_string();
            let named = error.contains(name) || error.contains("new instance");
            assert!(named && !error.contains("secret-value"), "{error}");
        }
    }
}
