//! Reads large tables page by page, with a cursor that can be saved. See 1.10 and
//! 3.4 of `docs/compat/migration`.

use std::fmt::Write as _;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::Row as _;
use sqlx::postgres::PgRow;

use super::{ReadOnlyClickHouse, ReadOnlyPostgres, SourceError, ident};

/// Position after the last row that was read. Save it with the unit
/// ([`crate::progress`]) once the page is stored at the target.
pub type Cursor = Vec<String>;

/// Pages of a Postgres table in the order of a unique key.
#[derive(Debug, Clone)]
pub struct Keyset {
    table: String,
    columns: String,
    key: Vec<(String, String)>,
    equal: Vec<(String, String, String)>,
    size: usize,
}

pub struct Page {
    pub rows: Vec<PgRow>,
    /// Where the next page starts. `None`: this was the last one.
    pub next: Option<Cursor>,
}

impl Keyset {
    /// `columns` are names, always listed. `key` has the name and SQL type of each
    /// key column, such as `("id", "bigint")`.
    pub fn new(table: &str, columns: &[&str], key: &[(&str, &str)], size: usize) -> Self {
        let columns: Vec<String> = columns.iter().map(|name| ident(name)).collect();
        Self {
            table: ident(table),
            columns: columns.join(", "),
            key: key.iter().map(|(a, b)| (ident(a), (*b).into())).collect(),
            equal: Vec::new(),
            size: size.max(1),
        }
    }

    /// Only rows with this value, such as one team.
    pub fn only(mut self, column: &str, sql_type: &str, value: impl ToString) -> Self {
        let filter = (ident(column), sql_type.into(), value.to_string());
        self.equal.push(filter);
        self
    }

    fn sql(&self, after: Option<&Cursor>, size: usize) -> String {
        let mut sql = format!("SELECT {}", self.columns);
        for (n, (name, _)) in self.key.iter().enumerate() {
            let _ = write!(sql, ", {name}::text AS __key{n}");
        }
        let _ = write!(sql, " FROM {} WHERE true", self.table);
        let mut n = 0;
        for (name, kind, _) in &self.equal {
            n += 1;
            let _ = write!(sql, " AND {name} = ${n}::text::{kind}");
        }
        let names: Vec<&str> = self.key.iter().map(|(name, _)| name.as_str()).collect();
        if after.is_some() {
            let values = self.key.iter().map(|(_, kind)| {
                n += 1;
                format!("${n}::text::{kind}")
            });
            let values: Vec<String> = values.collect();
            let _ = write!(sql, " AND ({}) > ({})", names.join(", "), values.join(", "));
        }
        let _ = write!(sql, " ORDER BY {} LIMIT {size}", names.join(", "));
        sql
    }

    /// Reads one page. A page that is too large or slow is tried again with fewer
    /// rows.
    pub async fn page(
        &self,
        source: &ReadOnlyPostgres,
        after: Option<&Cursor>,
    ) -> Result<Page, SourceError> {
        let mut size = self.size;
        let rows = loop {
            let mut query = source.query(self.sql(after, size));
            for (_, _, value) in &self.equal {
                query = query.bind(value.clone());
            }
            for value in after.into_iter().flatten() {
                query = query.bind(value.clone());
            }
            match query.rows().await {
                Err(error) if error.is_limit() && size > 1 => size = (size / 4).max(1),
                result => break result?,
            }
        };
        let next = match rows.last().filter(|_| rows.len() == size) {
            None => None,
            Some(last) => {
                let key = (0..self.key.len())
                    .map(|n| last.try_get::<String, _>(format!("__key{n}").as_str()));
                let key = key.collect::<Result<Cursor, _>>();
                Some(key.map_err(|_| SourceError::Answer {
                    server: source.name().into(),
                    detail: "a key column is null".into(),
                })?)
            }
        };
        Ok(Page { rows, next })
    }
}

/// Position in one day of events: the rest of the sort key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventCursor {
    /// Event name as hex, since names need not be valid UTF-8.
    pub event: String,
    pub distinct_id_hash: u64,
    pub uuid_hash: u64,
}

/// Events of one team and one day in the order of the sort key, one row per key:
/// of several versions only the one with the highest `_timestamp`.
#[derive(Debug, Clone)]
pub struct EventPages {
    /// Database and table with the rows, such as `sharded_events`.
    pub table: String,
    /// What to select. Write expressions as `expression AS name`.
    pub columns: String,
    pub size: usize,
}

#[derive(Deserialize)]
struct Keyed<T> {
    __event: String,
    __h1: u64,
    __h2: u64,
    #[serde(flatten)]
    row: T,
}

pub struct EventPage<T> {
    pub rows: Vec<T>,
    /// Rows left out because the same page has a newer version of the event.
    pub older_versions: usize,
    /// `None`: the day is complete.
    pub next: Option<EventCursor>,
}

const EVENT_ORDER: &str =
    "team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)";

impl EventPages {
    /// Days with events, as `toDate(timestamp)`. That wraps outside 1970 to 2149,
    /// and the sort key does the same, so take the days only from here.
    pub async fn days(
        &self,
        source: &ReadOnlyClickHouse,
        team: i64,
    ) -> Result<Vec<String>, SourceError> {
        #[derive(Deserialize)]
        struct Day {
            day: String,
        }
        let sql = format!(
            "SELECT DISTINCT toString(toDate(timestamp)) AS day FROM {} \
             WHERE team_id = {{team:Int64}} ORDER BY day",
            self.table
        );
        let days = source.query(sql).param("team", team).all::<Day>().await?;
        Ok(days.into_iter().map(|row| row.day).collect())
    }

    pub async fn page<T: DeserializeOwned>(
        &self,
        source: &ReadOnlyClickHouse,
        team: i64,
        day: &str,
        after: &EventCursor,
    ) -> Result<EventPage<T>, SourceError> {
        let select = format!(
            "SELECT hex(event) AS __event, cityHash64(distinct_id) AS __h1, \
             cityHash64(uuid) AS __h2, {} FROM {} \
             WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}}",
            self.columns, self.table
        );
        let query = |rest: &str, key: &EventCursor| {
            source
                .query(format!("{select} {rest}"))
                .param("team", team)
                .param("day", day)
                .param("e", &key.event)
                .param("h1", key.distinct_id_hash)
                .param("h2", key.uuid_hash)
                .setting("optimize_read_in_order", 1)
                .setting("max_block_size", 2000)
        };
        let key = "(event, cityHash64(distinct_id), cityHash64(uuid))";
        // ClickHouse does not use the comparison of tuples for its index. The
        // condition on `event` is what keeps a page from reading the whole day.
        let next = format!(
            "AND event >= unhex({{e:String}}) \
             AND (event > unhex({{e:String}}) OR cityHash64(distinct_id) >= {{h1:UInt64}}) \
             AND {key} > (unhex({{e:String}}), {{h1:UInt64}}, {{h2:UInt64}}) \
             ORDER BY {EVENT_ORDER}, _timestamp DESC LIMIT "
        );
        let mut size = self.size.max(2);
        let mut rows = loop {
            let page = query(&format!("{next}{size}"), after).max_rows(size as u64);
            match page.all::<Keyed<T>>().await {
                Err(error) if error.is_limit() && size > 2 => size = (size / 4).max(2),
                result => break result?,
            }
        };
        let full = rows.len() == size;
        let cursor = |row: &Keyed<T>| EventCursor {
            event: row.__event.clone(),
            distinct_id_hash: row.__h1,
            uuid_hash: row.__h2,
        };
        let mut next = None;
        if full && let Some(last) = rows.last().map(cursor) {
            // Older versions of the last key can follow in the next page. If other
            // keys come before it, leave it for that page. Otherwise the page holds
            // this key only. Its first row is the newest version, so go on behind it.
            let mut other_keys = rows.iter().map(cursor);
            if other_keys.any(|key| key != last) {
                rows.retain(|row| cursor(row) != last);
            }
            next = rows.last().map(cursor);
        }
        let read = rows.len();
        // Newest version first within a key.
        rows.dedup_by(|b, a| cursor(a) == cursor(b));
        Ok(EventPage {
            older_versions: read - rows.len(),
            rows: rows.into_iter().map(|row| row.row).collect(),
            next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_keyset_queries() {
        let key = [("team_id", "integer"), ("id", "bigint")];
        let pages =
            Keyset::new("posthog_person", &["uuid"], &key, 10).only("team_id", "integer", 1);
        assert_eq!(
            pages.sql(None, 10),
            "SELECT \"uuid\", \"team_id\"::text AS __key0, \"id\"::text AS __key1 \
             FROM \"posthog_person\" WHERE true AND \"team_id\" = $1::text::integer \
             ORDER BY \"team_id\", \"id\" LIMIT 10"
        );
        let next = pages.sql(Some(&vec!["1".into(), "7".into()]), 10);
        assert!(
            next.contains("(\"team_id\", \"id\") > ($2::text::integer, $3::text::bigint)"),
            "{next}"
        );
    }
}
