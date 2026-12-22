//! ClickHouse over HTTP, and just enough HogQL for the test tools: their queries
//! run almost unchanged, on views of the real tables.

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Result, bail};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Failure, Shared};

pub struct ClickHouse {
    http: reqwest::Client,
    url: String,
    user: String,
    password: String,
    database: String,
}

impl ClickHouse {
    pub fn new(url: &str, user: &str, password: &str, database: &str) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(60))
            .build()?;
        let [url, user, password, database] = [url, user, password, database].map(str::to_owned);
        Ok(Self { http, url, user, password, database })
    }

    /// The statement is in the URL when data follows.
    pub async fn run(&self, sql: &str, data: Option<Vec<u8>>, extra: &[(&str, &str)]) -> Result<String> {
        let mut request = self
            .http
            .post(&self.url)
            .header("X-ClickHouse-User", &self.user)
            .header("X-ClickHouse-Key", &self.password)
            .query(&[("database", self.database.as_str()), ("wait_end_of_query", "1")])
            .query(extra);
        request = match data {
            Some(data) => request.query(&[("query", sql)]).body(data),
            None => request.body(sql.to_owned()),
        };
        let response = request.send().await?;
        let failed = response.headers().contains_key("X-ClickHouse-Exception-Code");
        let failed = failed || !response.status().is_success();
        let text = response.text().await?;
        if failed {
            bail!("ClickHouse: {}", text.chars().take(600).collect::<String>());
        }
        Ok(text)
    }

    pub async fn insert(&self, table: &str, rows: &[Value], token: &str) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let mut data = Vec::new();
        for row in rows {
            serde_json::to_writer(&mut data, row)?;
            data.push(b'\n');
        }
        let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
        let extra = [("insert_deduplication_token", token), ("date_time_input_format", "best_effort")];
        self.run(&sql, Some(data), &extra).await?;
        Ok(())
    }
}

pub fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256${hex}")
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}

/// Only checks that the key exists. The product checks access per environment.
async fn authorized(app: &Shared, headers: &HeaderMap) -> Result<bool> {
    let Some(key) = bearer(headers) else { return Ok(false) };
    let found: Option<(i64,)> =
        sqlx::query_as("SELECT user_id FROM personal_api_keys WHERE secure_value = $1")
            .bind(key_hash(key))
            .fetch_optional(&app.postgres)
            .await?;
    Ok(found.is_some())
}

fn unauthorized() -> Response {
    let body = json!({"type": "authentication_error", "code": "not_authenticated"});
    (StatusCode::UNAUTHORIZED, Json(body)).into_response()
}

/// `properties.x` as HogQL reads it: text without quotes.
fn property(column: &str, name: &str) -> String {
    format!("replaceRegexpAll(nullIf(nullIf(JSONExtractRaw({column}, '{name}'), ''), 'null'), '^\"|\"$', '')")
}

fn translate(team: u64, sql: &str) -> String {
    static PERSON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bperson\.properties\.([$\w]+)").unwrap());
    static EVENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bproperties\.([$\w]+)").unwrap());
    static TABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bFROM (events|persons|groups)\b").unwrap());
    let with_person = sql.contains("person");
    let sql = PERSON.replace_all(sql, |found: &regex::Captures| property("person_props", &found[1]));
    let sql = EVENT.replace_all(&sql, |found: &regex::Captures| property("properties", &found[1]));
    let sql = sql.replace("toInt(", "toInt64OrNull(");
    let columns = "uuid, event, distinct_id, timestamp, properties, elements_chain, session_id, \
                   group_0 AS `$group_0`, group_1 AS `$group_1`";
    let sql = TABLE.replace_all(&sql, |found: &regex::Captures| match &found[1] {
        "events" if !with_person => {
            format!("FROM (SELECT {columns} FROM events FINAL WHERE team_id = {team}) AS events")
        }
        "events" => format!(
            "FROM (SELECT {columns}, owner AS person_id, p.properties AS person_props FROM \
             (SELECT e.*, if(o.version > 0, o.person_id, e.person_id) AS owner FROM \
             (SELECT * FROM events FINAL WHERE team_id = {team}) AS e LEFT JOIN \
             (SELECT * FROM person_overrides FINAL WHERE team_id = {team} AND is_deleted = 0) AS o \
             ON o.distinct_id = e.distinct_id) AS joined LEFT JOIN \
             (SELECT * FROM persons FINAL WHERE team_id = {team} AND is_deleted = 0) AS p \
             ON p.id = joined.owner) AS events"
        ),
        "persons" => format!(
            "FROM (SELECT id, properties, is_identified FROM persons FINAL \
             WHERE team_id = {team} AND is_deleted = 0) AS persons"
        ),
        _ => format!(
            "FROM (SELECT type_index AS index, group_key AS key, properties FROM groups FINAL \
             WHERE team_id = {team} AND is_deleted = 0) AS groups"
        ),
    });
    format!("{sql} FORMAT JSONCompact")
}

pub async fn handle(
    State(app): State<Shared>,
    Path(team): Path<u64>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, Failure> {
    if !authorized(&app, &headers).await? {
        return Ok(unauthorized());
    }
    let Some(sql) = body["query"]["query"].as_str().filter(|_| body["query"]["kind"] == "HogQLQuery") else {
        return Ok((StatusCode::BAD_REQUEST, "only HogQLQuery").into_response());
    };
    if app.faults.empty_query {
        return Ok(Json(json!({"results": [], "columns": []})).into_response());
    }
    let settings = [("output_format_json_quote_64bit_integers", "0"), ("readonly", "2")];
    let text = app.clickhouse.run(&translate(team, sql), None, &settings).await?;
    let result: Value = serde_json::from_str(&text)?;
    let meta = result["meta"].as_array().cloned().unwrap_or_default();
    let columns: Vec<_> = meta.iter().map(|column| column["name"].clone()).collect();
    Ok(Json(json!({"results": result["data"], "columns": columns, "has_more": false})).into_response())
}

pub async fn snapshots(
    State(app): State<Shared>,
    Path((team, session)): Path<(u64, uuid::Uuid)>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if !authorized(&app, &headers).await? {
        return Ok(unauthorized());
    }
    let sql = format!(
        "SELECT window_id, items FROM standin_replay FINAL \
         WHERE team_id = {team} AND session_id = '{session}' ORDER BY received_at FORMAT JSONEachRow"
    );
    let text = app.clickhouse.run(&sql, None, &[]).await?;
    let mut all = Vec::new();
    for line in text.lines() {
        let row: Value = serde_json::from_str(line)?;
        let items: Value = serde_json::from_str(row["items"].as_str().unwrap_or("[]"))?;
        all.push(json!({"window_id": row["window_id"], "data": items}));
    }
    if all.is_empty() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    Ok(Json(json!({"snapshots": all})).into_response())
}

#[cfg(test)]
mod tests {
    #[test]
    fn translates_only_what_it_knows() {
        let sql = super::translate(7, "SELECT toInt(properties.lt_seq) FROM events WHERE properties.lt_run = 'r'");
        assert!(sql.contains("toInt64OrNull(replaceRegexpAll("), "{sql}");
        assert!(sql.contains("events FINAL WHERE team_id = 7"));
        assert!(!sql.contains("person_overrides"));
        let sql = super::translate(7, "SELECT person.properties.plan FROM events");
        assert!(sql.contains("JSONExtractRaw(person_props, 'plan')") && sql.contains("person_overrides"));
    }
}
