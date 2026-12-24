//! Settings from the environment. All variables are read here and nowhere else.
//! `docs/configuration.md` describes them.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use axum::http::HeaderName;

use crate::clickhouse;
use crate::network::{Network, PrivateHosts};

/// A value that must not reach the logs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Hidden(pub String);

impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(hidden)")
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// `LISTEN`
    pub listen: String,
    /// `PUBLIC_URL`, without a slash at the end. Used in links and for checking the
    /// origin of requests with a cookie.
    pub public_url: String,
    /// `DATA_DIR`: the disk log is in `log`, files in `blobs`.
    pub data_dir: PathBuf,
    /// `SECRET_KEY`: 32 random bytes in base64, for [`Secrets`](crate::secrets::Secrets).
    pub secret_key: Hidden,
    /// `DATABASE_URL`
    pub database_url: Hidden,
    /// `CLICKHOUSE_URL`, `CLICKHOUSE_DATABASE`, `CLICKHOUSE_USER`, `CLICKHOUSE_PASSWORD`
    pub clickhouse: clickhouse::Config,
    /// The same with `CLICKHOUSE_READ_USER` and `CLICKHOUSE_READ_PASSWORD`, if set.
    pub clickhouse_read: clickhouse::Config,
    /// `TRUSTED_PROXIES`: how many proxies stand in front of the server. The client
    /// address is that many places from the end of `X-Forwarded-For`.
    pub trusted_proxies: usize,
    /// `CLIENT_IP_HEADER`: where a tunnel writes the address of the client. See
    /// [`behind_tunnel`](crate::client::behind_tunnel).
    pub client_ip_header: Option<HeaderName>,
    /// `GEOIP_DATABASE`: a file in MaxMind's format.
    pub geoip_database: Option<PathBuf>,
    /// `CACHE_BYTES`: limit for all in-process caches together.
    pub cache_bytes: u64,
    /// `LOG_NAME`: under which the database knows the disk log. Only for tests, in which
    /// many servers share a database.
    pub log_name: String,
    /// `LOG_MAX_BYTES`: size at which the disk log stops accepting data.
    pub log_max_bytes: u64,
    /// `SIGNUP_ENABLED`: anyone may make an account. The first one always works.
    pub signup_enabled: bool,
    /// `ALLOW_PRIVATE_NETWORK`: webhooks and the like may call private addresses.
    pub allow_private_network: bool,
    /// `ALLOWED_PRIVATE_HOSTS`: they may call these.
    pub private_hosts: PrivateHosts,
    /// Set if `MIRROR_URL` is.
    pub mirror: Option<Mirror>,
    /// Set if `SMTP_URL` is. Without it, links are shown to admins instead of sent.
    pub email: Option<Email>,
    /// Set if `S3_BUCKET` is. Without it, files are on the local disk.
    pub s3: Option<S3>,
}

#[derive(Debug, Clone)]
pub struct Mirror {
    /// `MIRROR_URL`: the old instance that gets a copy of every event.
    pub url: String,
    /// `MIRROR_MARKER`: value of `$mirrored_by`. Must not change during a migration.
    pub marker: String,
}

#[derive(Debug, Clone)]
pub struct Email {
    /// `SMTP_URL`, such as `smtps://user:password@mail.example.com:465`.
    pub smtp_url: Hidden,
    /// `EMAIL_FROM`
    pub from: String,
}

#[derive(Debug, Clone)]
pub struct S3 {
    /// `S3_BUCKET`
    pub bucket: String,
    /// `S3_REGION`
    pub region: String,
    /// `S3_ENDPOINT`, for stores other than AWS.
    pub endpoint: Option<String>,
    /// `S3_ACCESS_KEY_ID`
    pub access_key_id: Hidden,
    /// `S3_SECRET_ACCESS_KEY`
    pub secret_access_key: Hidden,
}

/// Never holds the value, which may be a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(&'static str),
    #[error("{0} is not valid")]
    Invalid(&'static str),
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::read(|name| std::env::var(name).ok())
    }

    /// An empty value is the same as none, as Compose files often pass those.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |name: &str| get(name).filter(|value| !value.is_empty());
        let need = |name| get(name).ok_or(ConfigError::Missing(name));
        let or = |name, default: &str| get(name).unwrap_or_else(|| default.into());
        let url = |name, value: String| {
            if value.starts_with("http://") || value.starts_with("https://") {
                Ok(value.trim_end_matches('/').to_owned())
            } else {
                Err(ConfigError::Invalid(name))
            }
        };

        let clickhouse = clickhouse::Config {
            url: url("CLICKHOUSE_URL", need("CLICKHOUSE_URL")?)?,
            database: or("CLICKHOUSE_DATABASE", "analytics"),
            user: or("CLICKHOUSE_USER", "default"),
            password: Hidden(or("CLICKHOUSE_PASSWORD", "")),
            read_only: false,
        };
        let mut clickhouse_read = clickhouse.clone();
        clickhouse_read.read_only = true;
        if let Some(user) = get("CLICKHOUSE_READ_USER") {
            clickhouse_read.user = user;
            clickhouse_read.password = Hidden(or("CLICKHOUSE_READ_PASSWORD", ""));
        }
        let mirror = get("MIRROR_URL").map(|value| {
            Ok(Mirror {
                url: url("MIRROR_URL", value)?,
                marker: need("MIRROR_MARKER")?,
            })
        });
        let email = get("SMTP_URL").map(|value| {
            Ok(Email {
                smtp_url: Hidden(value),
                from: need("EMAIL_FROM")?,
            })
        });
        let client_ip_header = get("CLIENT_IP_HEADER").map(|name| {
            let name = name.parse::<HeaderName>();
            name.map_err(|_| ConfigError::Invalid("CLIENT_IP_HEADER"))
        });
        let s3 = get("S3_BUCKET").map(|bucket| {
            Ok(S3 {
                bucket,
                region: or("S3_REGION", "us-east-1"),
                endpoint: get("S3_ENDPOINT"),
                access_key_id: Hidden(need("S3_ACCESS_KEY_ID")?),
                secret_access_key: Hidden(need("S3_SECRET_ACCESS_KEY")?),
            })
        });
        Ok(Self {
            listen: or("LISTEN", "0.0.0.0:8000"),
            public_url: url("PUBLIC_URL", need("PUBLIC_URL")?)?,
            data_dir: or("DATA_DIR", "/data").into(),
            secret_key: Hidden(need("SECRET_KEY")?),
            database_url: Hidden(need("DATABASE_URL")?),
            clickhouse,
            clickhouse_read,
            trusted_proxies: parse("TRUSTED_PROXIES", get("TRUSTED_PROXIES"), 0)?,
            client_ip_header: client_ip_header.transpose()?,
            geoip_database: get("GEOIP_DATABASE").map(PathBuf::from),
            cache_bytes: parse("CACHE_BYTES", get("CACHE_BYTES"), 64 << 20)?,
            log_name: or("LOG_NAME", "main"),
            log_max_bytes: parse("LOG_MAX_BYTES", get("LOG_MAX_BYTES"), 20 << 30)?,
            signup_enabled: parse("SIGNUP_ENABLED", get("SIGNUP_ENABLED"), false)?,
            allow_private_network: parse(
                "ALLOW_PRIVATE_NETWORK",
                get("ALLOW_PRIVATE_NETWORK"),
                false,
            )?,
            private_hosts: parse(
                "ALLOWED_PRIVATE_HOSTS",
                get("ALLOWED_PRIVATE_HOSTS"),
                PrivateHosts::default(),
            )?,
            mirror: mirror.transpose()?,
            email: email.transpose()?,
            s3: s3.transpose()?,
        })
    }
}

impl Config {
    /// For requests to addresses that people typed in.
    pub fn network(&self) -> Network {
        Network {
            any: self.allow_private_network,
            hosts: self.private_hosts.clone(),
        }
    }
}

fn parse<T: FromStr>(
    name: &'static str,
    value: Option<String>,
    default: T,
) -> Result<T, ConfigError> {
    let parse = |value: String| value.parse().map_err(|_| ConfigError::Invalid(name));
    value.map_or(Ok(default), parse)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(extra: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let base = [
            ("PUBLIC_URL", "https://a.example/"),
            ("SECRET_KEY", "s3cret"),
            ("DATABASE_URL", "postgres://u:s3cret@db/a"),
            ("CLICKHOUSE_URL", "http://ch:8123"),
            ("CLICKHOUSE_PASSWORD", "s3cret"),
        ];
        Config::read(|name| {
            let mut all = extra.iter().chain(&base);
            all.find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).into())
        })
    }

    #[test]
    fn defaults_and_empty_values() {
        let config = read(&[("SMTP_URL", ""), ("CACHE_BYTES", "")]).unwrap();
        assert_eq!(config.public_url, "https://a.example");
        assert_eq!(config.cache_bytes, 64 << 20);
        assert!(config.email.is_none() && config.mirror.is_none() && config.s3.is_none());
        assert!(config.client_ip_header.is_none());
        assert!(config.clickhouse_read.read_only && !config.clickhouse.read_only);
        assert_eq!(config.clickhouse_read.password, config.clickhouse.password);
    }

    #[test]
    fn mistakes_name_the_variable() {
        let error = |extra: &[(&str, &str)]| read(extra).unwrap_err();
        assert_eq!(
            error(&[("PUBLIC_URL", "")]),
            ConfigError::Missing("PUBLIC_URL")
        );
        assert_eq!(
            error(&[("PUBLIC_URL", "a.b")]),
            ConfigError::Invalid("PUBLIC_URL")
        );
        assert_eq!(
            error(&[("CACHE_BYTES", "1G")]),
            ConfigError::Invalid("CACHE_BYTES")
        );
        assert_eq!(
            error(&[("ALLOWED_PRIVATE_HOSTS", "a.lan:80")]),
            ConfigError::Invalid("ALLOWED_PRIVATE_HOSTS")
        );
        assert_eq!(
            error(&[("CLIENT_IP_HEADER", "CF-Connecting-IP: 1")]),
            ConfigError::Invalid("CLIENT_IP_HEADER")
        );
        let mirror = error(&[("MIRROR_URL", "https://old.example")]);
        assert_eq!(mirror, ConfigError::Missing("MIRROR_MARKER"));
    }

    #[test]
    fn secrets_are_not_printed() {
        let config = read(&[
            ("SMTP_URL", "smtps://u:s3cret@mail"),
            ("EMAIL_FROM", "a@b.example"),
        ]);
        assert!(!format!("{:?}", config.unwrap()).contains("s3cret"));
    }
}
