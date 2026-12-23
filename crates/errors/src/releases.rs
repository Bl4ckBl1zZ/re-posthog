//! The version of the app that an exception comes from.

use std::collections::{BTreeMap, HashMap};

use app_core::ids::TeamId;
use chrono::{DateTime, Utc};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use uuid::Uuid;

use crate::stack::hex;

/// In characters. The API has no such limit, but every event gets these.
const MAX_TEXT: usize = 255;
/// Of the JSON.
const MAX_METADATA: i32 = 8 * 1024;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Release {
    id: Uuid,
    hash_id: String,
    version: String,
    project: String,
    created_at: DateTime<Utc>,
    metadata: Option<Value>,
}

/// How an event names its release, from the best to the last.
#[derive(Default)]
pub struct Wanted {
    /// Put into the bundle by the plugins and the command line.
    pub id: Option<Uuid>,
    /// Made from the name and version that mobile SDKs send.
    pub hash: Option<String>,
    /// Source maps that were used.
    pub symbols: Vec<String>,
}

/// As the command line makes it: from the name of the app, and its version and build.
pub fn hash(app: &str, version: Option<&str>, build: Option<&str>) -> Option<String> {
    let version = match (version, build) {
        (Some(version), Some(build)) => format!("{version}+{build}"),
        (Some(one), None) | (None, Some(one)) => one.to_owned(),
        (None, None) => return None,
    };
    Some(hex(&Sha512::digest(format!("{app}{version}"))))
}

/// The releases of these events.
pub async fn find(
    db: &sqlx::PgPool,
    team: TeamId,
    wanted: &[Wanted],
) -> sqlx::Result<Vec<Option<Release>>> {
    let ids: Vec<Uuid> = wanted.iter().filter_map(|one| one.id).collect();
    let hashes: Vec<&String> = wanted.iter().filter_map(|one| one.hash.as_ref()).collect();
    let symbols: Vec<&String> = wanted.iter().flat_map(|one| &one.symbols).collect();
    const COLUMNS: &str = "r.id, r.hash_id, left(r.version, $3) AS version, \
        left(r.project, $3) AS project, r.created_at, \
        CASE WHEN length(r.metadata::text) <= $4 THEN r.metadata END AS metadata";
    let mut named: Vec<Release> = vec![];
    if !ids.is_empty() || !hashes.is_empty() {
        let sql = format!(
            "SELECT {COLUMNS} FROM error_releases r \
             WHERE r.team_id = $1 AND (r.id = ANY($2) OR r.hash_id = ANY($5))"
        );
        named = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(team)
            .bind(ids)
            .bind(MAX_TEXT as i32)
            .bind(MAX_METADATA)
            .bind(hashes)
            .fetch_all(db)
            .await?;
    }
    #[derive(sqlx::FromRow)]
    struct Of {
        #[sqlx(rename = "ref")]
        symbols: String,
        #[sqlx(flatten)]
        release: Release,
    }
    let mut of_symbols: Vec<Of> = vec![];
    if !symbols.is_empty() {
        let sql = format!(
            "SELECT s.ref, {COLUMNS} FROM error_symbol_sets s \
             JOIN error_releases r ON r.id = s.release_id AND r.team_id = s.team_id \
             WHERE s.team_id = $1 AND s.ref = ANY($2)"
        );
        of_symbols = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(team)
            .bind(symbols)
            .bind(MAX_TEXT as i32)
            .bind(MAX_METADATA)
            .fetch_all(db)
            .await?;
    }
    let of_symbols: HashMap<&str, &Release> = of_symbols
        .iter()
        .map(|of| (of.symbols.as_str(), &of.release))
        .collect();
    let found = wanted.iter().map(|one| {
        let own = match (one.id, &one.hash) {
            (Some(id), _) => named.iter().find(|release| release.id == id),
            (None, Some(hash)) => named.iter().find(|release| release.hash_id == *hash),
            (None, None) => None,
        };
        let symbols = one.symbols.iter();
        let symbols = symbols.filter_map(|name| of_symbols.get(name.as_str()).copied());
        let newest = symbols.max_by_key(|release| (release.created_at, release.id));
        own.or(newest).cloned()
    });
    Ok(found.collect())
}

impl Release {
    /// What the event gets. The second part only if it has none of its own: mobile SDKs send
    /// it, and so filters mean the same for all.
    pub fn properties(&self) -> (Value, BTreeMap<&'static str, Value>) {
        let mut info = json!({
            "id": self.id,
            "version": self.version,
            "project": self.project,
            "timestamp": self.created_at,
        });
        if let Some(metadata) = &self.metadata {
            info["metadata"] = without_secrets(metadata);
        }
        let (version, build) = match self.version.rsplit_once('+') {
            Some((version, build)) if !version.is_empty() && !build.is_empty() => {
                (version, Some(build))
            }
            _ => (self.version.as_str(), None),
        };
        let mut app = BTreeMap::from([
            ("$app_namespace", json!(self.project)),
            ("$app_version", json!(version)),
        ]);
        if let Some(build) = build {
            app.insert("$app_build", json!(build));
        }
        (info, app)
    }
}

/// The address of a repository can have a token in it.
fn without_secrets(metadata: &Value) -> Value {
    let mut metadata = metadata.clone();
    if let Some(git) = metadata.get_mut("git").and_then(Value::as_object_mut)
        && let Some(url) = git.get("remote_url").and_then(Value::as_str)
    {
        match safe_address(url) {
            Some(url) => git.insert("remote_url".to_owned(), url.into()),
            None => git.remove("remote_url"),
        };
    }
    metadata
}

/// `None` if it is not clear where the secret ends.
fn safe_address(url: &str) -> Option<String> {
    let plain = url.split(['?', '#']).next().unwrap_or_default();
    if url.contains('@') && !plain.contains('@') {
        return None;
    }
    // An `@` at the start of a part is a name, as in npm.
    let is_safe = |path: &str| {
        path.split('/')
            .all(|part| part.rfind('@').unwrap_or(0) == 0)
    };
    if !plain.contains("://") {
        let (host, path) = plain.split_once(':').unwrap_or((plain, ""));
        let user = host.split_once('@').map_or("git", |(user, _)| user);
        return (user == "git" && is_safe(path)).then(|| plain.to_owned());
    }
    let Ok(mut parsed) = Url::parse(plain) else {
        return (!plain.contains('@')).then(|| plain.to_owned());
    };
    if !is_safe(parsed.path()) {
        return None;
    }
    if parsed.username().is_empty() && parsed.password().is_none() {
        return Some(plain.to_owned());
    }
    parsed.set_username("").ok()?;
    parsed.set_password(None).ok()?;
    Some(parsed.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_without_secrets() {
        for (url, safe) in [
            (
                "https://github.com/o/r.git",
                Some("https://github.com/o/r.git"),
            ),
            (
                "https://u:secret@github.com/o/r.git",
                Some("https://github.com/o/r.git"),
            ),
            (
                "https://github.com/o/r?token=secret",
                Some("https://github.com/o/r"),
            ),
            ("git@github.com:o/r.git", Some("git@github.com:o/r.git")),
            (
                "https://github.com/@scope/r",
                Some("https://github.com/@scope/r"),
            ),
            ("secret@github.com:o/r.git", None),
            ("https://github.com/secret@github.com/o/r", None),
            ("https://u:secret?x@github.com/o/r", None),
        ] {
            assert_eq!(safe_address(url).as_deref(), safe, "{url}");
        }
    }

    #[test]
    fn hashes_of_mobile_apps() {
        let known = hash("shop", Some("1.0"), None);
        assert_eq!(known, Some(hex(&Sha512::digest("shop1.0"))));
        let build = hash("shop", Some("1.0"), Some("42"));
        assert_eq!(build, Some(hex(&Sha512::digest("shop1.0+42"))));
        assert_eq!(hash("shop", None, None), None);
    }
}
