//! Just enough HogQL for the test tools: their queries
//! run almost unchanged, on views of the real tables.

use std::sync::LazyLock;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fancy_regex::{Captures, Regex};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Failure, Shared};

pub fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key);
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256${hex}")
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// Only checks that the key exists. The product checks access per environment.
async fn authorized(app: &Shared, headers: &HeaderMap) -> Result<bool> {
    let Some(key) = bearer(headers) else {
        return Ok(false);
    };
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
    format!(
        "replaceRegexpAll(nullIf(nullIf(JSONExtractRaw({column}, '{name}'), ''), 'null'), '^\"|\"$', '')"
    )
}

fn translate(team: u64, sql: &str) -> String {
    static PERSON: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bperson\.properties\.([$\w]+)").expect("pattern"));
    static EVENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bproperties\.([$\w]+)").expect("pattern"));
    static TABLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bFROM (events|persons|groups)\b").expect("pattern"));
    let with_person = sql.contains("person");
    let sql = PERSON.replace_all(sql, |found: &Captures| property("person_props", &found[1]));
    let sql = EVENT.replace_all(&sql, |found: &Captures| property("properties", &found[1]));
    let sql = sql.replace("toInt(", "toInt64OrNull(");
    let columns = "uuid, event, distinct_id, timestamp, properties, elements_chain, session_id, \
                   group_0 AS `$group_0`, group_1 AS `$group_1`";
    let sql = TABLE.replace_all(&sql, |found: &Captures| match &found[1] {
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
    let Some(sql) = body["query"]["query"]
        .as_str()
        .filter(|_| body["query"]["kind"] == "HogQLQuery")
    else {
        return Ok((StatusCode::BAD_REQUEST, "only HogQLQuery").into_response());
    };
    if app.faults.empty_query {
        return Ok(Json(json!({"results": [], "columns": []})).into_response());
    }
    let statement = app.clickhouse.statement(translate(team, sql));
    let statement = statement
        .setting("output_format_json_quote_64bit_integers", 0)
        .setting("readonly", 2);
    let result: Value = serde_json::from_slice(&statement.execute().await?)?;
    let meta = result["meta"].as_array().cloned().unwrap_or_default();
    let columns: Vec<_> = meta.iter().map(|column| column["name"].clone()).collect();
    Ok(
        Json(json!({"results": result["data"], "columns": columns, "has_more": false}))
            .into_response(),
    )
}

pub async fn snapshots(
    State(app): State<Shared>,
    Path((team, session)): Path<(u64, uuid::Uuid)>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    if !authorized(&app, &headers).await? {
        return Ok(unauthorized());
    }
    let statement = app.clickhouse.statement(
        "SELECT window_id, items FROM standin_replay FINAL \
         WHERE team_id = {team:Int64} AND session_id = {session:String} ORDER BY received_at",
    );
    let rows: Vec<Value> = statement
        .param("team", team)
        .param("session", session)
        .rows()
        .await?;
    let mut all = String::new();
    for row in rows {
        let items: Vec<Value> = serde_json::from_str(row["items"].as_str().unwrap_or("[]"))?;
        for item in items {
            all.push_str(&format!("{}\n", json!([row["window_id"], item])));
        }
    }
    if all.is_empty() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    Ok(([(header::CONTENT_TYPE, "application/x-ndjson")], all).into_response())
}

#[cfg(test)]
mod tests {
    #[test]
    fn translates_only_what_it_knows() {
        let sql = super::translate(
            7,
            "SELECT toInt(properties.lt_seq) FROM events WHERE properties.lt_run = 'r'",
        );
        assert!(sql.contains("toInt64OrNull(replaceRegexpAll("), "{sql}");
        assert!(sql.contains("events FINAL WHERE team_id = 7"));
        assert!(!sql.contains("person_overrides"));
        let sql = super::translate(7, "SELECT person.properties.plan FROM events");
        assert!(
            sql.contains("JSONExtractRaw(person_props, 'plan')")
                && sql.contains("person_overrides")
        );
    }
}
