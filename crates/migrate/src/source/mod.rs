//! The old PostHog. Everything here can only read: the types have no method that
//! writes, and the servers are told to refuse writes as well.

use std::time::Duration;

pub mod clickhouse;
pub mod gate;
pub mod objects;
pub mod paging;
pub mod postgres;

pub use clickhouse::ReadOnlyClickHouse;
pub use gate::Gate;
pub use objects::ReadOnlyStore;
pub use postgres::ReadOnlyPostgres;

use crate::config::Config;
use crate::secret::Redactor;

/// An error of the source. Its text is cleaned: no login, no parameter and no
/// value of a row.
#[derive(Debug, Clone, thiserror::Error)]
pub enum SourceError {
    #[error("{server} is not reachable: {detail}")]
    Unreachable { server: String, detail: String },
    #[error("{server} refused the request ({code}): {detail}")]
    Refused {
        server: String,
        code: String,
        detail: String,
    },
    /// The query ran into its time limit. Ask for less at once.
    #[error("{server} needed longer than the time limit of a query")]
    TimedOut { server: String },
    /// Somebody else holds a lock on the table. Asking for less does not help.
    #[error("{server} did not get the table in time, since something else has locked it")]
    Locked { server: String },
    /// The query ran into its limit for memory or result size.
    #[error("{server} needed more than the limit for memory or result size")]
    TooLarge { server: String },
    /// The query itself was small. Others use all the memory that the server may have.
    #[error("{server} has had no memory left for a minute. Try again when it has less to do")]
    Full { server: String },
    #[error("unexpected answer of {server}: {detail}")]
    Answer { server: String, detail: String },
    #[error("the source was too busy for {} minutes", .0.as_secs() / 60)]
    Busy(Duration),
    #[error("interrupted")]
    Cancelled,
    /// A mistake in this program: the source types run only statements that read.
    #[error("refused to send a statement that does not read")]
    NotARead,
}

impl SourceError {
    /// Too much for one query. Asking for a smaller part can work.
    pub fn is_limit(&self) -> bool {
        matches!(
            self,
            Self::TimedOut { .. } | Self::TooLarge { .. } | Self::Full { .. }
        )
    }

    /// The store has answered that it does not have it.
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Refused { code, .. } if code == "missing")
    }

    /// Ends the whole run. Other errors concern one question only.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            Self::Cancelled | Self::Busy(_) | Self::Unreachable { .. }
        )
    }
}

/// Connections to all parts of the source.
#[derive(Clone)]
pub struct Source {
    pub postgres: ReadOnlyPostgres,
    /// The same as `postgres` if the source has one database.
    pub persons: ReadOnlyPostgres,
    pub clickhouse: ReadOnlyClickHouse,
    pub stores: Vec<ReadOnlyStore>,
    pub gate: Gate,
}

impl Source {
    pub async fn connect(config: &Config, gate: Gate) -> Result<Self, SourceError> {
        let redactor = config.redactor();
        let limits = &config.limits;
        let open = |url, name| {
            ReadOnlyPostgres::connect(url, name, limits, gate.clone(), redactor.clone())
        };
        let postgres = open(&config.postgres.url, "Postgres").await?;
        let persons = match &config.persons {
            Some(persons) if persons.url != config.postgres.url => {
                let persons = open(&persons.url, "Postgres (persons)").await?;
                // One database can have two addresses.
                if persons.identity().await? == postgres.identity().await? {
                    postgres.clone()
                } else {
                    persons
                }
            }
            _ => postgres.clone(),
        };
        let clickhouse =
            ReadOnlyClickHouse::connect(&config.clickhouse, limits, gate.clone(), redactor.clone())
                .await?;
        gate.watch(clickhouse.probe());
        let stores = config
            .stores
            .iter()
            .map(|store| ReadOnlyStore::new(store, gate.clone(), redactor.clone()))
            .collect();
        Ok(Self {
            postgres,
            persons,
            clickhouse,
            stores,
            gate,
        })
    }

    pub fn has_own_persons_database(&self) -> bool {
        !self.persons.is_same(&self.postgres)
    }
}

/// Text of a server error without the values in it: quoted parts are data, except
/// where the server names a table or column.
fn without_values(redactor: &Redactor, message: &str, names_are_safe: bool) -> String {
    let mut out = String::new();
    let mut quote = None;
    for character in message.lines().next().unwrap_or_default().chars() {
        match quote {
            Some(open) if character == open => {
                quote = None;
                out.push(character);
            }
            Some(_) if !names_are_safe => {}
            None if matches!(character, '\'' | '"' | '`') => {
                quote = Some(character);
                out.push(character);
                if !names_are_safe {
                    out.push('…');
                }
            }
            _ => out.push(character),
        }
    }
    let short: String = out.chars().take(300).collect();
    redactor.clean(&short)
}

/// Quotes a name for SQL. Both databases read `"a""b"`.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\"\""))
}

/// Statements that can only read. The server has the last word: every statement
/// also runs in a read-only transaction or with `readonly`.
fn reads(sql: &str) -> bool {
    let word = sql
        .trim_start()
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    word.eq_ignore_ascii_case("select") || word.eq_ignore_ascii_case("with")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text_has_no_values() {
        let redactor = Redactor::new(["password-of-db"]);
        let text = "invalid input for type integer: \"alice\" and 'b@c.test'\nDETAIL: x";
        assert_eq!(
            without_values(&redactor, text, false),
            "invalid input for type integer: \"…\" and '…'"
        );
        let text = "relation \"posthog_x\" does not exist, password-of-db";
        assert_eq!(
            without_values(&redactor, text, true),
            "relation \"posthog_x\" does not exist, [secret]"
        );
    }

    #[test]
    fn only_reads_pass() {
        for sql in ["SELECT 1", "\n with a AS (SELECT 1) SELECT 1", "select(1)"] {
            assert!(reads(sql), "{sql}");
        }
        for sql in [
            "",
            "DELETE FROM x",
            "SET x = 1",
            "selected",
            "INSERT INTO x SELECT 1",
        ] {
            assert!(!reads(sql), "{sql}");
        }
        assert_eq!(ident("a\"b"), "\"a\"\"b\"");
    }
}
