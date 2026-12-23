//! Logs and spans that another instance has stored, for `migrate copy --logs`.

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};

use app_core::clickhouse::{self, ClickHouse};
use app_core::ids::TeamId;
use chrono::{DateTime, Utc};
use serde_json::Value;
use siphasher::sip::SipHasher13;
use sqlx::PgPool;
use uuid::Uuid;

use crate::consumer::{self, Known};
pub use crate::mirror::{MIRRORED_BY, MIRRORED_ID};
pub use crate::otlp::attribute_text;
use crate::rows::{Rows, Target};
use crate::settings;

/// Ids are upper-case hex.
#[derive(Debug, Clone, Default)]
pub struct OldLog {
    pub uuid: Uuid,
    pub timestamp: DateTime<Utc>,
    pub observed: DateTime<Utc>,
    pub trace_id: String,
    pub span_id: String,
    pub trace_flags: u32,
    pub body: String,
    pub severity_text: String,
    pub severity_number: i32,
    pub attributes: BTreeMap<String, String>,
    pub resource_attributes: BTreeMap<String, String>,
    pub service_name: String,
    pub instrumentation_scope: String,
    pub event_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct OldSpan {
    pub uuid: Uuid,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: String,
    pub trace_state: String,
    pub name: String,
    pub kind: i32,
    pub flags: u32,
    pub timestamp: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
    pub observed: DateTime<Utc>,
    pub attributes: BTreeMap<String, String>,
    pub resource_attributes: BTreeMap<String, String>,
    pub service_name: String,
    pub instrumentation_scope: String,
    pub status_code: i32,
    /// With `name`, `timestamp` and `attributes`.
    pub events: Vec<Value>,
    pub links: Vec<Value>,
}

/// How many days a project keeps logs and spans.
pub async fn retention(postgres: &PgPool, team: TeamId) -> sqlx::Result<(u32, u32)> {
    let own: Option<Value> = sqlx::query_scalar("SELECT settings FROM teams WHERE id = $1")
        .bind(team)
        .fetch_optional(postgres)
        .await?;
    let settings = settings::of(postgres, team, &own.unwrap_or_default()).await?;
    Ok((settings.retention_days, settings.traces_retention_days))
}

/// Waits for inserts of a copy that was killed. Before it is asked what is here.
pub async fn wait_for_inserts(clickhouse: &ClickHouse) -> anyhow::Result<()> {
    consumer::wait_for_insert(clickhouse, "copy:").await
}

/// Stores them as copies. The caller has left out those that are here already, and only one
/// copy runs at a time.
pub async fn insert(
    clickhouse: &ClickHouse,
    team: TeamId,
    days: u32,
    logs: Vec<OldLog>,
    spans: Vec<OldSpan>,
) -> anyhow::Result<()> {
    let target = Target {
        team,
        logs_days: days,
        traces_days: days,
    };
    let mut hasher = SipHasher13::new();
    let ids = logs.iter().map(|log| log.uuid);
    ids.chain(spans.iter().map(|span| span.uuid))
        .for_each(|id| id.hash(&mut hasher));
    let token = format!(
        "copy:{team}:{:x}:{}",
        hasher.finish(),
        logs.len() + spans.len()
    );
    let mut rows = Rows::default();
    for log in logs {
        rows.old_log(&target, log)?;
    }
    for span in spans {
        rows.old_span(&target, span)?;
    }
    // Names for filters first: the rows say that the page is done.
    let suggestions = rows.suggestions();
    for (table, rows) in [
        ("log_attributes", suggestions),
        ("logs", rows.logs),
        ("trace_spans", rows.spans),
    ] {
        // ClickHouse can know the token of a page whose rows it has lost, and would drop it.
        let known = match table {
            "log_attributes" => Known::ByToken,
            _ => Known::ByRows,
        };
        consumer::insert(clickhouse, table, rows, &token, known).await?;
    }
    Ok(())
}

/// Errors of ClickHouse hold no data in their text.
pub fn clickhouse_error(error: &anyhow::Error) -> Option<&clickhouse::Error> {
    error.downcast_ref()
}
