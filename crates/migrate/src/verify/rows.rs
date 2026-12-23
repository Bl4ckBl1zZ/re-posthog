//! Compares every copied row with what was written: a hash of each column is known from the
//! copy, which has just read the source. So nobody has to use a key, a token or a flag to
//! find out that it is another one here.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use app_core::secrets::Secrets;
use futures::StreamExt as _;
use serde_json::{Value, json};

use crate::check::Ctx;
use crate::copy::{self, CopyError};
use crate::progress::TargetProgress;
use crate::report::{Found, Section};

/// Entities where a difference locks clients out, lets somebody in, or changes what they
/// get, with the columns that do it.
const VITAL: &[(&str, &[&str])] = &[
    (
        "organizations",
        &[
            "enforce_2fa",
            "members_can_create_projects",
            "members_can_invite",
            "members_can_use_personal_api_keys",
            "members_can_see_org_members",
            "allow_publicly_shared_resources",
            "allowed_domains",
            "default_anonymize_ips",
        ],
    ),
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
    ("cohorts", &["project_id", "filters", "query", "is_static"]),
    // Clients read these.
    (
        "ai_prompts",
        &[
            "team_id",
            "name",
            "version",
            "prompt",
            "config",
            "archived_at",
        ],
    ),
    ("ai_prompt_labels", &["prompt_id"]),
    ("early_access_features", &["team_id", "flag_id", "stage"]),
    // These say who is counted where.
    ("experiments", &["team_id", "feature_flag_id"]),
    ("error_fingerprints", &["issue_id", "is_moved"]),
    ("error_grouping_rules", &["team_id", "kind", "filters"]),
    ("error_suppression_rules", &["team_id", "kind", "filters"]),
    ("error_assignment_rules", &["team_id", "kind", "filters"]),
    (
        "error_severity_rules",
        &["team_id", "kind", "filters", "severity"],
    ),
    ("error_tag_rules", &["team_id", "kind", "filters", "tag"]),
    (
        "surveys",
        &[
            "team_id",
            "type",
            "questions",
            "linked_flag_id",
            "targeting_flag_id",
            "internal_targeting_flag_id",
        ],
    ),
    // These say where data goes.
    (
        "destinations",
        &["team_id", "template_id", "inputs", "filters"],
    ),
    (
        "batch_exports",
        &[
            "team_id",
            "interval",
            "format",
            "bucket",
            "endpoint",
            "prefix",
            "include_events",
            "exclude_events",
        ],
    ),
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
    secrets(ctx, target, section).await?;
    files(ctx, target, section).await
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
                closed
                    .entry("feature_flags")
                    .or_default()
                    .push(flag.to_string());
            }
        }
    }
    for (table, column, purpose) in [
        ("destinations", "secret_inputs", "destination:"),
        ("batch_exports", "credentials", "batch_export:"),
        ("alert_destinations", "sealed_url", app_alerts::URL_PURPOSE),
    ] {
        // Empty: an export whose key was not at the source.
        let sql = format!(
            "SELECT id::text, {column} FROM {table} WHERE nullif({column}, '') IS NOT NULL"
        );
        let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .fetch_all(target.pool())
            .await?;
        for (id, sealed) in rows {
            count += 1;
            let purpose = match purpose.ends_with(':') {
                true => format!("{purpose}{id}"),
                false => purpose.to_owned(),
            };
            if secrets.open_text(&purpose, &sealed).is_err() {
                closed.entry(table).or_default().push(id);
            }
        }
    }
    section.fact("secrets opened", count);
    for (entity, ids) in closed {
        let reason = "have a secret that the SECRET_KEY of the new instance does not open. Was it \
                      changed after the copy?";
        section.block(entity, "secret", reason, Found::of(ids));
    }
    Ok(())
}

/// Every row that names a file must have it in the store of the new instance.
async fn files(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let Some(ours) = &ctx.config.target else {
        return Ok(());
    };
    let blobs = app_replay::blob::open_later(ours).map_err(|_| {
        CopyError::Stop("the store for files of the target cannot be opened".into())
    })?;
    let mut count = 0;
    for (entity, sql) in [
        (
            "uploaded_media",
            "SELECT id::text, location, NULL::bigint FROM uploaded_media",
        ),
        (
            "error_symbol_sets",
            "SELECT id::text, file_key, size FROM error_symbol_sets \
             WHERE file_key IS NOT NULL AND content_hash IS NOT NULL",
        ),
    ] {
        let rows: Vec<(String, String, Option<i64>)> =
            sqlx::query_as(sql).fetch_all(target.pool()).await?;
        count += rows.len();
        let blobs = &blobs;
        let bad = futures::stream::iter(rows)
            .map(async |(id, key, size)| match blobs.size(&key).await {
                Ok(there) => {
                    let is_same = size.is_none_or(|size| u64::try_from(size) == Ok(there));
                    (!is_same).then_some(id)
                }
                Err(_) => Some(id),
            })
            .buffer_unordered(16)
            .filter_map(async |bad| bad)
            .collect::<Vec<String>>()
            .await;
        let reason = "have no file in the store of the new instance, or a part of it";
        section.block(entity, "file", reason, Found::of(bad));
    }
    section.fact("files looked for", count);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vital_names_are_of_copied_things() {
        for (name, _) in VITAL {
            assert!(copy::written(name).is_some(), "{name}");
        }
    }
}
