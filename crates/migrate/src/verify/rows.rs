//! Compares every copied row with what was written: a hash of each column is known from the
//! copy, which has just read the source. So nobody has to use a key, a token or a flag to
//! find out that it is another one here.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use app_core::secrets::Secrets;
use serde_json::{Value, json};

use crate::check::Ctx;
use crate::copy::{self, CopyError};
use crate::progress::TargetProgress;
use crate::report::{Found, Section};

/// Entities where a difference locks clients out, lets somebody in, or changes what they
/// get, with the columns that do it.
const VITAL: &[(&str, &[&str])] = &[
    ("teams", &["api_token", "project_id"]),
    (
        "personal_api_keys",
        &[
            "user_id",
            "secure_value",
            "scopes",
            "scoped_teams",
            "scoped_organizations",
            "expires_at",
        ],
    ),
    (
        "team_secret_keys",
        &["team_id", "secure_value", "scopes", "revoked_at"],
    ),
    (
        "team_secret_tokens",
        &["team_id", "secure_value", "scopes", "revoked_at"],
    ),
    (
        "feature_flags",
        &[
            "team_id",
            "key",
            "filters",
            "active",
            "ensure_experience_continuity",
            "evaluation_runtime",
            "bucketing_identifier",
            "is_remote_configuration",
            "has_encrypted_payloads",
            "evaluation_contexts",
        ],
    ),
    ("cohorts", &["project_id", "filters", "is_static"]),
];

/// More changes than this are one finding.
const ONE_BY_ONE: usize = 50;

pub async fn compare(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let mut table = Vec::new();
    for entity in copy::entities() {
        let entity = entity.trim_start_matches(copy::PREFIX);
        let Some(of) = copy::written(entity) else {
            continue;
        };
        let vital = VITAL.iter().find(|(name, _)| *name == entity);
        let vital = vital.map_or(&[][..], |(_, columns)| columns);
        let mut others: BTreeSet<String> = BTreeSet::new();
        for (column, mut ids) in of.changed(target).await? {
            table.push(vec![json!(entity), json!(column), json!(ids.len())]);
            if !vital.contains(&column.as_str()) {
                if !of.quiet.contains(&column.as_str()) {
                    others.extend(ids);
                }
                continue;
            }
            if entity == "personal_api_keys" && column == "secure_value" {
                let old = older_form(ctx, &ids).await?;
                let (used, other): (Vec<String>, _) =
                    ids.into_iter().partition(|id| old.contains(id));
                let reason = "had an older form of hash, which is replaced when the key is used";
                section.info(entity, &column, reason, Found::of(used));
                ids = other;
            }
            let reason = "are not as they were copied. If somebody has changed them here on \
                          purpose, accept it";
            // One each, so that a person can decide about each one.
            let more = ids.split_off(ids.len().min(ONE_BY_ONE));
            for id in with_author(target, entity, &column, ids).await? {
                section.block(entity, &id, reason, 1);
            }
            section.block(entity, &column, reason, Found::of(more));
        }
        let reason = "were changed at the new instance since the copy";
        section.info(entity, "", reason, Found::of(others));
    }
    section.table("Changed columns", &["what", "column", "rows"], table);
    secrets(ctx, target, section).await
}

/// `5 filters (Ann, 2026-12-20 10:00 UTC)`, if the log says who has changed it last. Without a
/// person in the log nobody did it on purpose, or it was not done in the app.
async fn with_author(
    target: &TargetProgress,
    entity: &str,
    column: &str,
    ids: Vec<String>,
) -> Result<Vec<String>, CopyError> {
    // `feature_flags` is `feature_flag` or `FeatureFlag` in the log.
    let scope = match entity {
        "teams" => "project".to_owned(),
        _ => entity.trim_end_matches('s').replace('_', ""),
    };
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (l.item_id) l.item_id, \
             coalesce(nullif(u.name, ''), 'user ' || l.user_id, 'nobody named'), \
             to_char(l.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') \
         FROM activity_log l LEFT JOIN users u ON u.id = l.user_id \
         WHERE l.item_id = ANY($1) AND lower(replace(l.scope, '_', '')) = $2 \
         ORDER BY l.item_id, l.id DESC",
    )
    .bind(&ids)
    .bind(scope)
    .fetch_all(target.pool())
    .await?;
    let known: BTreeMap<String, String> = { rows.into_iter() }
        .map(|(id, name, at)| (id, format!("{name}, {at} UTC")))
        .collect();
    let named = ids.into_iter().map(|id| match known.get(&id) {
        Some(who) => format!("{id} {column} ({who})"),
        None => format!("{id} {column}"),
    });
    Ok(named.collect())
}

/// Which of these keys the source has in a form that is replaced when a key is used.
async fn older_form(ctx: &Ctx<'_>, ids: &[String]) -> Result<HashSet<String>, CopyError> {
    const TABLE: &str = "posthog_personalapikey";
    if !ctx.schema.has(TABLE, "secure_value") {
        return Ok(HashSet::new());
    }
    let sql = "SELECT id::text FROM posthog_personalapikey WHERE id::text = ANY($1) \
               AND secure_value IS NOT NULL AND secure_value NOT LIKE 'sha256$%'";
    let rows: Vec<(String,)> = ctx.pg(TABLE, sql).bind(ids.to_vec()).all().await?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Everything that was sealed must open with the `SECRET_KEY` that is set now. Another one
/// would lock people out only when they log in.
async fn secrets(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let Some(ours) = &ctx.config.target else {
        return Ok(());
    };
    let secrets = Secrets::new(&ours.secret_key.0)
        .map_err(|_| CopyError::Stop("SECRET_KEY cannot be used".into()))?;
    let mut closed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let sql = "SELECT user_id, encrypted_secret FROM totp_devices";
    let devices: Vec<(i64, Vec<u8>)> = sqlx::query_as(sql).fetch_all(target.pool()).await?;
    let mut count = devices.len();
    for (user, sealed) in devices {
        if secrets.open(&format!("totp:{user}"), &sealed).is_err() {
            closed
                .entry("totp_devices")
                .or_default()
                .push(user.to_string());
        }
    }
    let sql = "SELECT id, filters->'payloads' FROM feature_flags \
               WHERE has_encrypted_payloads AND deleted_at IS NULL";
    let flags: Vec<(i64, Option<Value>)> = sqlx::query_as(sql).fetch_all(target.pool()).await?;
    for (flag, payloads) in flags {
        let payloads = payloads.as_ref().and_then(Value::as_object);
        for payload in payloads.into_iter().flat_map(|all| all.values()) {
            let Some(sealed) = payload.as_str() else {
                continue;
            };
            count += 1;
            if secrets.open_text("flag_payload", sealed).is_err() {
                let ids = closed.entry("feature_flags").or_default();
                ids.push(flag.to_string());
            }
        }
    }
    // Entity, id, purpose and what is sealed.
    let sql = "SELECT 'alert_destinations', id::text, 'alert_url', sealed_url FROM alert_destinations \
               UNION ALL SELECT 'subscriptions', id::text, 'alert_url', sealed_url FROM subscriptions \
                   WHERE sealed_url IS NOT NULL AND NOT deleted \
               UNION ALL SELECT 'destinations', id::text, 'destination:' || id, secret_inputs \
                   FROM destinations WHERE secret_inputs IS NOT NULL AND deleted_at IS NULL \
               UNION ALL SELECT 'batch_exports', id::text, 'batch_export:' || id, credentials \
                   FROM batch_exports WHERE credentials <> '' AND deleted_at IS NULL";
    let sealed: Vec<(String, String, String, String)> =
        sqlx::query_as(sql).fetch_all(target.pool()).await?;
    count += sealed.len();
    let mut of_products: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (entity, id, purpose, text) in sealed {
        if secrets.open_text(&purpose, &text).is_err() {
            of_products.entry(entity).or_default().push(id);
        }
    }
    let closed = closed
        .into_iter()
        .map(|(entity, ids)| (entity.to_owned(), ids))
        .chain(of_products);
    section.fact("secrets opened", count);
    for (entity, ids) in closed {
        let reason = "have a secret that the SECRET_KEY of the new instance does not open. Was it \
                      changed after the copy?";
        section.block(&entity, "secret", reason, Found::of(ids));
    }
    Ok(())
}
