//! `ingestion_warnings`: counts of what could not be used, for the project's users.

use std::collections::BTreeMap;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Map, Value};
use sqlx::PgPool;

/// Added up per batch. The sample never holds personal data.
#[derive(Default)]
pub struct Warnings {
    counts: BTreeMap<(Option<TeamId>, NaiveDate, &'static str), Warning>,
}

struct Warning {
    count: i64,
    sample: Map<String, Value>,
    last: DateTime<Utc>,
}

impl Warnings {
    /// `at` must be the same when the batch is done again, so not the current time.
    pub fn add(
        &mut self,
        team: Option<TeamId>,
        kind: &'static str,
        at: DateTime<Utc>,
        count: u64,
        sample: Value,
    ) {
        let key = (team, at.date_naive(), kind);
        let warning = self.counts.entry(key).or_insert_with(|| Warning {
            count: 0,
            sample: if let Value::Object(sample) = sample {
                sample
            } else {
                Map::new()
            },
            last: at,
        });
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        warning.count = warning.count.saturating_add(count);
        warning.last = warning.last.max(at);
    }

    /// Adds the counts once per batch: the row keeps the name of the last one.
    pub async fn save(&self, postgres: &PgPool, batch: &str) -> Result<(), ApiError> {
        if self.counts.is_empty() {
            return Ok(());
        }
        let (mut teams, mut days, mut kinds) = (vec![], vec![], vec![]);
        let (mut counts, mut samples, mut last) = (vec![], vec![], vec![]);
        for ((team, day, kind), warning) in &self.counts {
            teams.push(*team);
            days.push(*day);
            kinds.push(*kind);
            counts.push(warning.count);
            let mut sample = warning.sample.clone();
            sample.insert("batch".into(), batch.into());
            samples.push(Value::from(sample));
            last.push(warning.last);
        }
        sqlx::query(
            "INSERT INTO ingestion_warnings AS w (team_id, day, type, count, sample, last_seen_at) \
             SELECT * FROM unnest($1::bigint[], $2::date[], $3::text[], $4::bigint[], $5::jsonb[], \
             $6::timestamptz[]) ON CONFLICT (team_id, day, type) DO UPDATE SET \
             count = w.count + excluded.count, sample = excluded.sample, \
             last_seen_at = greatest(w.last_seen_at, excluded.last_seen_at) \
             WHERE w.sample->>'batch' IS DISTINCT FROM excluded.sample->>'batch'",
        )
        .bind(teams)
        .bind(days)
        .bind(kinds)
        .bind(counts)
        .bind(samples)
        .bind(last)
        .execute(postgres)
        .await?;
        Ok(())
    }
}

/// Adds a range of the log to the list of the day. It is all that is known later about
/// records that are gone, so none replaces another.
pub async fn add_range(
    postgres: &PgPool,
    kind: &str,
    range: &Value,
    count: u64,
) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO ingestion_warnings AS w (team_id, day, type, count, sample, last_seen_at) \
         VALUES (NULL, (now() AT TIME ZONE 'UTC')::date, $1, $2, \
         jsonb_build_object('ranges', jsonb_build_array($3::jsonb)), now()) \
         ON CONFLICT (team_id, day, type) DO UPDATE SET count = w.count + excluded.count, \
         sample = jsonb_build_object('ranges', \
         coalesce(w.sample->'ranges', '[]') || (excluded.sample->'ranges')), \
         last_seen_at = excluded.last_seen_at \
         WHERE NOT coalesce(w.sample->'ranges', '[]') @> (excluded.sample->'ranges')",
    )
    .bind(kind)
    .bind(i64::try_from(count).unwrap_or(i64::MAX))
    .bind(range)
    .execute(postgres)
    .await?;
    Ok(())
}
