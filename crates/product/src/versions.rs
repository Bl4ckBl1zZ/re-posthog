//! The versions of insights that are made with SQL. The history of activity has no values, as
//! they can be customer data. These go away with their insight.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::UserId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Params, access, add};

const READ: Scope = Scope::read("insight");
/// So many are kept of each insight.
const MOST: i64 = 200;

pub fn routes() -> OpenApiRouter<Context> {
    add(OpenApiRouter::new(), routes!(list))
}

/// The SQL of a stored query, if it is one.
pub fn sql_of(query: &Value) -> Option<&str> {
    let is_sql = |node: &Value| node["kind"] == "HogQLQuery";
    let node = if is_sql(query) {
        query
    } else {
        Some(&query["source"]).filter(|node| is_sql(node))?
    };
    node["query"].as_str()
}

/// Keeps the SQL of an insight after it was saved. Does nothing if it is the same as before.
pub async fn keep(
    connection: &mut PgConnection,
    insight: i64,
    user: Option<UserId>,
    sql: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO insight_versions (insight_id, sql, user_id)
         SELECT $1::bigint, $2::text, $3::bigint WHERE $2::text IS DISTINCT FROM
            (SELECT sql FROM insight_versions WHERE insight_id = $1 ORDER BY id DESC LIMIT 1)",
    )
    .bind(insight)
    .bind(sql)
    .bind(user)
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "DELETE FROM insight_versions WHERE insight_id = $1 AND id <=
            (SELECT id FROM insight_versions WHERE insight_id = $1
             ORDER BY id DESC OFFSET $2 LIMIT 1)",
    )
    .bind(insight)
    .bind(MOST)
    .execute(connection)
    .await?;
    Ok(())
}

/// Before the first change of an insight that has no versions: what is there now, by whoever
/// changed it last.
pub async fn keep_first(connection: &mut PgConnection, insight: i64) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO insight_versions (insight_id, sql, user_id, created_at)
         SELECT i.id, node ->> 'query', i.last_modified_by, i.last_modified_at
         FROM insights i, LATERAL (SELECT CASE i.query ->> 'kind' WHEN 'HogQLQuery'
            THEN i.query ELSE i.query -> 'source' END AS node) found
         WHERE i.id = $1 AND node ->> 'kind' = 'HogQLQuery' AND node ->> 'query' IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM insight_versions v WHERE v.insight_id = i.id)",
    )
    .bind(insight)
    .execute(connection)
    .await?;
    Ok(())
}

/// The versions of the SQL of an insight, the newest first. Empty for one that was not changed
/// since versions are kept, and for one without SQL.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/{id}/versions/",
    operation_id = "listInsightVersions", tag = "insights",
    params(("team_id" = i64, Path), ("id" = String, Path)),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    const FIND: &str = concat!(
        "SELECT jsonb_build_object('id', v.id::text, 'sql', v.sql, 'created_at', v.created_at, ",
        "'user', ",
        crate::http::user_json!("v.user_id"),
        ") FROM insight_versions v WHERE v.insight_id = $1 ORDER BY v.id DESC"
    );
    let access = access(&context, &headers, team, READ).await?;
    let insight: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM insights WHERE team_id = $1 AND (short_id = $2 OR id = $3)
            AND deleted_at IS NULL ORDER BY short_id <> $2 LIMIT 1",
    )
    .bind(access.owner)
    .bind(&id)
    .bind(id.parse::<i64>().ok())
    .fetch_optional(&context.postgres)
    .await?;
    let insight = insight.ok_or(ApiError::NotFound)?;
    let all: Vec<Value> = sqlx::query_scalar(FIND)
        .bind(insight)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(json!({
        "count": all.len(), "next": null, "previous": null, "results": all,
    })))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::sql_of;

    #[test]
    fn sql_is_found_in_both_forms() {
        let node = json!({"kind": "HogQLQuery", "query": "select 1"});
        assert_eq!(sql_of(&node), Some("select 1"));
        let wrapped = json!({"kind": "DataVisualizationNode", "source": node});
        assert_eq!(sql_of(&wrapped), Some("select 1"));
        let trends = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery"}});
        assert_eq!(sql_of(&trends), None);
    }
}
