//! Reads large tables page by page, with a cursor that can be saved. See 1.10 and
//! 3.4 of `docs/compat/migration`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use tokio::sync::OnceCell;

use super::clickhouse::ChQuery;
use super::{ReadOnlyClickHouse, ReadOnlyPostgres, SourceError, ident};

/// Position after the last row that was read. Save it with the unit
/// ([`crate::progress`]) once the page is stored at the target.
pub type Cursor = Vec<String>;

/// Result of one page. A page that is larger is read in smaller parts.
const PAGE_BYTES: u64 = 64 << 20;
/// The same for properties. Everybody who knows the public token can send them, and small values
/// take up to a hundred times their text in memory.
const SENT_BYTES: u64 = 4 << 20;

/// Pages of a Postgres table in the order of a unique key. The first page checks that
/// the key is unique and never null: otherwise rows would be left out.
#[derive(Debug, Clone)]
pub struct Keyset {
    table: String,
    columns: String,
    key: Vec<(String, String)>,
    equal: Vec<(String, String, String)>,
    /// Names of the columns of `key` and `equal`, not quoted.
    names: (Vec<String>, Vec<String>),
    size: usize,
    bytes: u64,
    /// How many rows of the last pages fit into `bytes`. A page that is cut costs its connection.
    fitting: Arc<AtomicUsize>,
    checked: OnceCell<()>,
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
            names: (
                key.iter().map(|(name, _)| (*name).into()).collect(),
                Vec::new(),
            ),
            size: size.max(1),
            bytes: PAGE_BYTES,
            fitting: Arc::new(AtomicUsize::new(size.max(1))),
            checked: OnceCell::new(),
        }
    }

    /// Whole rows as JSON text in the column `__row`, whatever columns the source has.
    pub fn whole(table: &str, key: &[(&str, &str)], size: usize) -> Self {
        let mut all = Self::new(table, &[], key, size);
        all.columns = format!("to_jsonb({})::text AS __row", all.table);
        all
    }

    /// For rows with properties of persons or groups.
    pub fn of_strangers(mut self) -> Self {
        self.bytes = SENT_BYTES;
        self
    }

    /// Only rows with this value, such as one team.
    pub fn only(mut self, column: &str, sql_type: &str, value: impl ToString) -> Self {
        let filter = (ident(column), sql_type.into(), value.to_string());
        self.equal.push(filter);
        self.names.1.push(column.to_owned());
        self
    }

    /// Together with the columns of [`Keyset::only`], the key must hold a whole unique
    /// index, and none of its columns may be null.
    async fn check_key(&self, source: &ReadOnlyPostgres) -> Result<(), SourceError> {
        let (key, equal) = &self.names;
        let all: Vec<String> = key.iter().chain(equal).cloned().collect();
        let (unique, filled): (bool, bool) = source
            .query(
                "SELECT EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = to_regclass($1) \
                 AND i.indisunique AND i.indisvalid AND i.indpred IS NULL \
                 AND i.indexprs IS NULL AND NOT EXISTS \
                   (SELECT 1 FROM unnest(i.indkey::int[]) WITH ORDINALITY k (attnum, n) \
                    JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum \
                    WHERE k.n <= i.indnkeyatts AND a.attname::text <> ALL($2))), \
                 (SELECT count(*) = cardinality($3::text[]) FROM pg_attribute a \
                  WHERE a.attrelid = to_regclass($1) AND a.attnotnull \
                  AND a.attname::text = ANY($3))",
            )
            .bind(self.table.clone())
            .bind(all)
            .bind(key.clone())
            .one()
            .await?;
        if unique && filled {
            return Ok(());
        }
        let problem = if unique {
            "can be null"
        } else {
            "is not unique"
        };
        Err(SourceError::Answer {
            server: source.name().into(),
            detail: format!(
                "the key ({}) of {} {problem}, so pages would leave rows out",
                key.join(", "),
                self.table
            ),
        })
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

    /// Reads one page. It ends early when its rows are large, and is tried again with
    /// fewer rows when it is too slow.
    pub async fn page(
        &self,
        source: &ReadOnlyPostgres,
        after: Option<&Cursor>,
    ) -> Result<Page, SourceError> {
        self.checked
            .get_or_try_init(|| self.check_key(source))
            .await?;
        let mut size = self.fitting.load(Ordering::Relaxed);
        let (rows, more) = loop {
            let mut query = source.query(self.sql(after, size));
            for (_, _, value) in &self.equal {
                query = query.bind(value.clone());
            }
            for value in after.into_iter().flatten() {
                query = query.bind(value.clone());
            }
            match query.page(self.bytes).await {
                Err(error) if error.is_limit() && size > 1 => size = (size / 4).max(1),
                Err(error) => return Err(error),
                // As many as were asked for this time, which can be less than `self.size`.
                Ok((rows, cut)) => {
                    let more = cut || rows.len() >= size;
                    // A little less than fitted, and then slowly more again.
                    let next = match cut {
                        true => rows.len() - rows.len() / 4,
                        false => self.size.min(size + size / 8 + 1),
                    };
                    self.fitting.store(next.max(1), Ordering::Relaxed);
                    break (rows, more);
                }
            }
        };
        let next = match rows.last().filter(|_| more) {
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

/// Events that are not read.
#[derive(Debug, Clone)]
pub struct Without {
    pub names: Vec<String>,
    /// Those with this `$mirrored_by` are read all the same.
    pub marker: Option<String>,
}

impl Without {
    /// A condition for the events that are read.
    pub fn sql(&self) -> &'static str {
        if self.marker.is_some() {
            "AND (event NOT IN {without:Array(String)} \
             OR JSONExtractString(properties, '$mirrored_by') = {marker:String})"
        } else {
            "AND event NOT IN {without:Array(String)}"
        }
    }

    pub fn bind<'a>(&self, query: ChQuery<'a>) -> ChQuery<'a> {
        let query = query.param_array("without", self.names.iter().cloned());
        match &self.marker {
            Some(marker) => query.param("marker", marker),
            None => query,
        }
    }
}

/// Events of one team and one day in the order of the sort key, one row per key:
/// of several versions only the one with the highest `_timestamp`.
#[derive(Debug, Clone)]
pub struct EventPages {
    /// Database and table with the rows, such as `sharded_events`.
    pub table: String,
    /// What to select. Write expressions as `expression AS name`. A name may be the one
    /// of a column: everything else in the query still means the column.
    pub columns: String,
    pub size: usize,
    pub without: Option<Without>,
}

#[derive(Deserialize)]
struct Keyed<T> {
    __event: String,
    __h1: u64,
    __h2: u64,
    __version: i64,
    #[serde(flatten)]
    row: T,
}

impl<T> Keyed<T> {
    fn cursor(&self) -> EventCursor {
        EventCursor {
            event: self.__event.clone(),
            distinct_id_hash: self.__h1,
            uuid_hash: self.__h2,
        }
    }

    fn map<U, E>(self, change: impl FnOnce(T) -> Result<U, E>) -> Result<Keyed<U>, E> {
        Ok(Keyed {
            __event: self.__event,
            __h1: self.__h1,
            __h2: self.__h2,
            __version: self.__version,
            row: change(self.row)?,
        })
    }
}

/// Every selected column as text, in hex. None is `NULL`.
pub type Hexed = BTreeMap<String, Option<String>>;

/// An event with bytes that are not UTF-8, so it does not fit into JSON. It must be
/// reported: it is not in the rows of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableEvent {
    pub key: EventCursor,
    pub columns: Hexed,
}

pub struct EventPage<T> {
    pub rows: Vec<T>,
    pub unreadable: Vec<UnreadableEvent>,
    /// Rows left out because there is a newer version of the event.
    pub older_versions: usize,
    /// `None`: the day is complete.
    pub next: Option<EventCursor>,
}

/// A day of one team, as [`EventPages::days`] names it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LateDay {
    pub team: i64,
    pub day: String,
    /// Of them, how many are new.
    pub events: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateDays {
    pub days: Vec<LateDay>,
    /// For the next call.
    pub watermark: String,
}

const EVENT_ORDER: &str =
    "team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)";

/// Splits a list of columns at its commas into expression and name.
fn split_columns(list: &str) -> Vec<(String, String)> {
    let mut parts = vec![String::new()];
    let (mut depth, mut quote, mut escaped) = (0_i32, None, false);
    for c in list.chars() {
        let is_split = c == ',' && depth == 0 && quote.is_none();
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            },
        }
        if is_split {
            parts.push(String::new());
        } else if let Some(part) = parts.last_mut() {
            part.push(c);
        }
    }
    let parts = parts.iter().map(|part| part.trim());
    let split = parts.filter(|part| !part.is_empty()).map(|part| {
        let name = |text: &str| text.trim().trim_matches(['`', '"']).to_owned();
        // `CAST(x AS String)` has its `AS` inside of brackets.
        match part.to_ascii_uppercase().rfind(" AS ") {
            Some(at) if !part[at..].contains(')') => {
                (part[..at].trim().to_owned(), name(&part[at + 4..]))
            }
            _ => (part.to_owned(), name(part)),
        }
    });
    split.collect()
}

/// One day of one team.
struct Day<'a> {
    source: &'a ReadOnlyClickHouse,
    team: i64,
    day: &'a str,
}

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

    /// Days with events that arrived after `since`, which is the watermark of an earlier
    /// call, for one team or for all. Copy these days again, and save the new watermark
    /// only when that is done.
    ///
    /// The clock is that of the source. An event is stamped before it can be read, so the
    /// new watermark lies `overlap` in the past, and some days come up twice.
    pub async fn late_days(
        &self,
        source: &ReadOnlyClickHouse,
        arrival: &str,
        since: Option<&str>,
        overlap: Duration,
    ) -> Result<LateDays, SourceError> {
        #[derive(Deserialize)]
        struct Clock {
            now: String,
        }
        // Before the search: what arrives during it is for the next call.
        let sql = "SELECT toString(now64(6, 'UTC') - toIntervalSecond({overlap:UInt32})) AS now";
        let clock: Clock = source
            .query(sql)
            .param("overlap", overlap.as_secs())
            .one()
            .await?;
        let since = since.unwrap_or("1970-01-01 00:00:00.000000");
        let sql = format!(
            "SELECT team_id AS team, toString(toDate(timestamp)) AS day, count() AS events \
             FROM {} WHERE {arrival} > toDateTime64({{since:String}}, 6, 'UTC') \
             GROUP BY team, day ORDER BY team, day",
            self.table
        );
        let days = source.query(sql).param("since", since).all().await?;
        Ok(LateDays {
            days,
            watermark: clock.now,
        })
    }

    fn query<'a>(
        &self,
        day: &Day<'a>,
        columns: &str,
        rest: &str,
        key: &EventCursor,
    ) -> ChQuery<'a> {
        let without = self.without.as_ref().map_or("", Without::sql);
        let sql = format!(
            "SELECT hex(event) AS __event, cityHash64(distinct_id) AS __h1, \
             cityHash64(uuid) AS __h2, toInt64(toUnixTimestamp(_timestamp)) AS __version, \
             {columns} FROM {} \
             WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} {without} {rest}",
            self.table
        );
        let mut query = day.source.query(sql);
        if let Some(without) = &self.without {
            query = without.bind(query);
        }
        query
            .param("team", day.team)
            .param("day", day.day)
            .param("e", &key.event)
            .param("h1", key.distinct_id_hash)
            .param("h2", key.uuid_hash)
            .max_bytes(PAGE_BYTES)
            .setting("optimize_read_in_order", 1)
            .setting("max_block_size", 2000)
            // `toString(uuid) AS uuid` must not change what the sort key means here:
            // the table could no longer be read in its own order.
            .setting("prefer_column_name_to_alias", 1)
    }

    /// Rows of one query. If one of them is not UTF-8, they are read again, that row
    /// with its columns in hex.
    async fn rows<T: DeserializeOwned>(
        &self,
        day: &Day<'_>,
        rest: &str,
        key: &EventCursor,
        size: usize,
    ) -> Result<Vec<Keyed<Result<T, Hexed>>>, SourceError> {
        let query = self.query(day, &self.columns, rest, key);
        let error = match query.max_rows(size as u64).all::<Keyed<T>>().await {
            Ok(rows) => {
                let rows = rows.into_iter().map(|row| row.map(|row| Ok(Ok(row))));
                return rows.collect();
            }
            Err(error @ SourceError::Answer { .. }) => error,
            Err(error) => return Err(error),
        };
        let columns = split_columns(&self.columns);
        let good: Vec<String> = columns
            .iter()
            .map(|(value, _)| format!("ifNull(isValidUTF8(toString({value})), 1)"))
            .collect();
        let good = format!("({})", good.join(" AND "));
        let mut select = vec![format!("toUInt8({good}) AS __good")];
        select.extend(columns.iter().map(|(value, name)| {
            let empty = format!("defaultValueOfTypeName(toTypeName({value}))");
            format!("if({good}, {value}, {empty}) AS {}", ident(name))
        }));
        let hex: Vec<String> = columns
            .iter()
            .map(|(value, _)| format!("hex(toString({value}))"))
            .collect();
        let hex = hex.join(", ");
        select.push(format!(
            "if({good}, [], CAST([{hex}] AS Array(Nullable(String)))) AS __hex"
        ));
        #[derive(Deserialize)]
        struct Checked {
            __good: u8,
            __hex: Vec<Option<String>>,
            #[serde(flatten)]
            row: Map<String, Value>,
        }
        let query = self.query(day, &select.join(", "), rest, key);
        let rows = query.max_rows(size as u64).all::<Keyed<Checked>>().await?;
        let rows = rows.into_iter().map(|row| {
            row.map(|row| {
                if row.__good == 0 {
                    let names = columns.iter().map(|(_, name)| name.clone());
                    return Ok(Err(names.zip(row.__hex).collect()));
                }
                // If this fails too, the caller asked for another type.
                let row = serde_json::from_value(Value::Object(row.row));
                row.map(Ok).map_err(|_| error.clone())
            })
        });
        rows.collect()
    }

    pub async fn page<T: DeserializeOwned>(
        &self,
        source: &ReadOnlyClickHouse,
        team: i64,
        day: &str,
        after: &EventCursor,
    ) -> Result<EventPage<T>, SourceError> {
        let day = Day { source, team, day };
        // ClickHouse does not use the comparison of tuples for its index. The
        // condition on `event` is what keeps a page from reading the whole day. More
        // than the sort key in ORDER BY would do that too.
        let next = format!(
            "AND event >= unhex({{e:String}}) \
             AND (event > unhex({{e:String}}) OR cityHash64(distinct_id) >= {{h1:UInt64}}) \
             AND (event, cityHash64(distinct_id), cityHash64(uuid)) \
               > (unhex({{e:String}}), {{h1:UInt64}}, {{h2:UInt64}}) \
             ORDER BY {EVENT_ORDER} LIMIT "
        );
        let mut size = self.size.max(2);
        let mut rows = loop {
            match self
                .rows::<T>(&day, &format!("{next}{size}"), after, size)
                .await
            {
                Err(error) if error.is_limit() && size > 2 => size = (size / 4).max(2),
                result => break result?,
            }
        };
        let mut read = rows.len();
        let mut next = None;
        if rows.len() == size
            && let Some(last) = rows.last().map(Keyed::cursor)
        {
            // More versions of the last key can follow. If other keys come before it,
            // leave it for the next page. Otherwise the page holds this key only.
            if rows.iter().any(|row| row.cursor() != last) {
                rows.retain(|row| row.cursor() != last);
                read = rows.len();
                next = rows.last().map(Keyed::cursor);
            } else {
                (rows, read) = self.newest(&day, &last).await?;
                next = Some(last);
            }
        }
        let mut newest: Vec<Keyed<_>> = Vec::with_capacity(rows.len());
        for row in rows {
            match newest.last_mut() {
                Some(old) if old.cursor() == row.cursor() => {
                    // Of equal versions ClickHouse also keeps the last one.
                    if row.__version >= old.__version {
                        *old = row;
                    }
                }
                _ => newest.push(row),
            }
        }
        let mut page = EventPage {
            older_versions: read - newest.len(),
            rows: Vec::with_capacity(newest.len()),
            unreadable: Vec::new(),
            next,
        };
        for row in newest {
            let key = row.cursor();
            match row.row {
                Ok(row) => page.rows.push(row),
                Err(columns) => page.unreadable.push(UnreadableEvent { key, columns }),
            }
        }
        Ok(page)
    }

    /// The newest version of one event that has more versions than fit in a page, and
    /// how many there are.
    #[allow(clippy::type_complexity)]
    async fn newest<T: DeserializeOwned>(
        &self,
        day: &Day<'_>,
        key: &EventCursor,
    ) -> Result<(Vec<Keyed<Result<T, Hexed>>>, usize), SourceError> {
        const KEY: &str = "AND event = unhex({e:String}) \
             AND cityHash64(distinct_id) = {h1:UInt64} AND cityHash64(uuid) = {h2:UInt64}";
        #[derive(Deserialize)]
        struct Versions {
            count: usize,
            newest: i64,
        }
        let sql = format!(
            "SELECT count() AS count, toInt64(toUnixTimestamp(max(_timestamp))) AS newest \
             FROM {} WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} {KEY}",
            self.table
        );
        let query = day.source.query(sql).param("team", day.team);
        let query = query.param("day", day.day).param("e", &key.event);
        let query = query.param("h1", key.distinct_id_hash);
        let versions: Versions = query.param("h2", key.uuid_hash).one().await?;
        let rest = format!(
            "{KEY} AND toUnixTimestamp(_timestamp) = {} LIMIT 1",
            versions.newest
        );
        Ok((self.rows(day, &rest, key, 1).await?, versions.count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_columns() {
        let list = "uuid, toString(a, 'x, y') AS `b`, CAST(c AS String), if(d, [1, 2], []) as e";
        let columns = split_columns(list);
        let columns: Vec<(&str, &str)> = columns
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let expected = [
            ("uuid", "uuid"),
            ("toString(a, 'x, y')", "b"),
            ("CAST(c AS String)", "CAST(c AS String)"),
            ("if(d, [1, 2], [])", "e"),
        ];
        assert_eq!(columns, expected);
    }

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
