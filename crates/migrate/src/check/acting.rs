//! What acts by itself: destinations, reports, alerts and exports. Says before the copy
//! which of them the new instance cannot take over, and which wait for the cutover.

use std::collections::BTreeMap;

use serde_json::json;

use super::{CheckError, Ctx, answer};
use crate::copy::paused::channel;
use crate::copy::{OUR_TEMPLATES, template_name};
use crate::report::Section;

/// Live rows of a kind. A version without one of the columns does not have the kind.
async fn counted(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &'static str,
    columns: &[&str],
    sql: &str,
) -> Result<Vec<(Option<String>, i64)>, CheckError> {
    if !columns.iter().all(|column| ctx.schema.has(table, column)) {
        return Ok(Vec::new());
    }
    let rows = ctx.pg(table, sql.to_owned()).all().await;
    Ok(answer(section, table, rows)?.unwrap_or_default())
}

pub async fn acting(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let mut waiting: BTreeMap<&str, i64> = BTreeMap::new();

    // Those of alerts and issues are copied, so they are not among the lost ones.
    let filters = if ctx.schema.has("posthog_hogfunction", "filters") {
        "coalesce(filters::text, '')"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT CASE WHEN coalesce(type, 'destination') = 'destination' THEN coalesce(template_id, '') \
         WHEN type = 'internal_destination' AND ({filters} LIKE '%$insight_alert_%' \
             OR {filters} LIKE '%$logs_alert_%' \
             OR {filters} LIKE '%$error_tracking_issue_%') THEN coalesce(template_id, '') \
         ELSE '=' || type END, count(*) FROM posthog_hogfunction \
         WHERE enabled AND NOT deleted AND type IS DISTINCT FROM 'transformation' \
         GROUP BY 1 ORDER BY 1 LIMIT 1000"
    );
    let functions = counted(
        ctx,
        section,
        "posthog_hogfunction",
        &["type", "template_id", "enabled", "deleted"],
        &sql,
    )
    .await?;
    for (kind, count) in functions {
        let kind = kind.unwrap_or_default();
        if kind == "=internal_destination" {
            let reason =
                "tell of things inside PostHog other than alerts and issues. They are not copied";
            section.warn("destinations", "internal", reason, count);
        } else if kind.starts_with('=') {
            let reason = "run in the browser of visitors or elsewhere, and are not copied";
            section.warn("destinations", "site", reason, count);
        } else if OUR_TEMPLATES.contains(&kind.as_str()) {
            *waiting.entry("destinations").or_default() += count;
        } else {
            let reason = "send to a service for which the new instance has no template. They are \
                          not copied and stop when the old instance is turned off";
            section.warn("destinations", &template_name(&kind), reason, count);
        }
    }

    let reports = counted(
        ctx,
        section,
        "posthog_subscription",
        &["target_type", "deleted"],
        "SELECT target_type::text, count(*) FROM posthog_subscription WHERE NOT deleted \
         GROUP BY 1 ORDER BY 1 LIMIT 100",
    )
    .await?;
    for (kind, count) in reports {
        if kind.as_deref() == Some("email") {
            *waiting.entry("subscriptions").or_default() += count;
        } else {
            let reason = "go to a channel through an app of the old instance. Those to Slack are \
                          copied and stay off until somebody enters the address of an incoming webhook";
            section.warn("subscriptions", "", reason, count);
        }
    }

    let alerts = counted(
        ctx,
        section,
        "posthog_alertconfiguration",
        &["enabled"],
        "SELECT NULL::text, count(*) FROM posthog_alertconfiguration WHERE enabled",
    )
    .await?;
    let on_logs = counted(
        ctx,
        section,
        "logs_logsalertconfiguration",
        &["enabled"],
        "SELECT NULL::text, count(*) FROM logs_logsalertconfiguration WHERE enabled",
    )
    .await?;
    let alerts = alerts.iter().chain(&on_logs);
    *waiting.entry("alerts").or_default() += alerts.map(|(_, count)| count).sum::<i64>();

    let exports = counted(
        ctx,
        section,
        "posthog_batchexport",
        &["paused", "deleted"],
        "SELECT NULL::text, count(*) FROM posthog_batchexport WHERE NOT deleted AND NOT paused",
    )
    .await?;
    let exports = exports.iter().map(|(_, count)| count).sum::<i64>();
    if exports > 0 {
        let reason = "are copied if they go to S3, and stay switched off also after the migration. \
                      Switch them on by hand";
        section.warn("batch_exports", "", reason, exports);
    }
    export_times(ctx, section).await?;

    waiting.retain(|_, count| *count > 0);
    for (what, count) in &waiting {
        let reason = "are copied and wait: only `migrate cutover --finish` starts them, so that \
                      nobody gets the same from both instances";
        section.info(what, "", reason, *count);
    }
    let rows = waiting
        .iter()
        .map(|(what, count)| vec![json!(what), json!(count)]);
    section.table("Waits for the cutover", &["what", "on now"], rows.collect());
    by_name(ctx, section).await
}

/// Exports to S3 that do not just run for each hour or day in UTC. An older version does not
/// have all of the columns.
async fn export_times(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_batchexport";
    // As `copy::batch_exports::times` reads them.
    let settings = [
        (
            "timezone",
            "(\"interval\" IN ('day', 'week') AND coalesce(nullif(timezone, ''), 'UTC') <> 'UTC')",
        ),
        (
            "interval_offset",
            "(\"interval\" IN ('day', 'week') AND coalesce(interval_offset, 0) > 0)",
        ),
        ("start_at", "coalesce(start_at > now(), false)"),
        ("end_at", "end_at IS NOT NULL"),
    ];
    let settings = settings
        .iter()
        .filter(|(name, _)| ctx.schema.has(TABLE, name));
    let settings = settings.map(|(_, sql)| *sql).collect::<Vec<_>>();
    if settings.is_empty() {
        return Ok(());
    }
    let condition = format!(
        "NOT deleted AND NOT paused AND ({}) AND destination_id IN (SELECT id \
         FROM posthog_batchexportdestination WHERE type IN ('S3', 'AwsS3', 'S3Compatible'))",
        settings.join(" OR ")
    );
    let found = ctx.found(TABLE, &condition).await;
    if let Some(found) = answer(section, TABLE, found)? {
        let reason = "run at an hour of their own, in a time zone, or only from or until a day. That \
                      is not copied: here they run for whole hours or days in UTC, until somebody \
                      switches them off. `migrate cutover` lists them with their times";
        section.warn("batch_exports", "times", reason, found);
    }
    Ok(())
}

/// What somebody has to finish by hand, with its name and channel. Only in the report of this
/// run: findings are kept, and have no names.
async fn by_name(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    type Named = (String, String, String, Option<String>);
    /// Of each kind. More is not a list to read.
    const MOST: usize = 1000;
    let ours = OUR_TEMPLATES.map(|name| format!("'{name}'")).join(", ");
    let functions = format!(
        "SELECT CASE WHEN type = 'internal_destination' THEN 'channel of an alert' ELSE 'destination' END, \
             id::text, coalesce(nullif(name, ''), 'Untitled'), \
             CASE WHEN template_id = 'template-slack' THEN 'Slack|' || coalesce(inputs->'channel'->>'value', '') \
                  ELSE coalesce(template_id, 'own code') END \
         FROM posthog_hogfunction WHERE enabled AND NOT deleted AND (template_id = 'template-slack' \
             OR coalesce(template_id, '') NOT IN ({ours})) \
             AND coalesce(type, 'destination') IN ('destination', 'internal_destination') \
         ORDER BY 1, 3 LIMIT {}",
        MOST
    );
    let subscriptions = format!(
        "SELECT 'subscription', id::text, coalesce(nullif(title, ''), 'Untitled'), \
             CASE target_type WHEN 'slack' THEN 'Slack|' || coalesce(target_value, '') ELSE target_type END \
         FROM posthog_subscription WHERE NOT deleted AND target_type <> 'email' ORDER BY 3 LIMIT {}",
        MOST
    );
    let exports = format!(
        "SELECT 'batch export', b.id::text, coalesce(nullif(b.name, ''), 'Untitled'), d.type::text \
         FROM posthog_batchexport b JOIN posthog_batchexportdestination d ON d.id = b.destination_id \
         WHERE NOT b.deleted AND NOT b.paused ORDER BY 3 LIMIT {}",
        MOST
    );
    let mut rows = Vec::new();
    for (table, columns, sql) in [
        (
            "posthog_hogfunction",
            &[
                "type",
                "template_id",
                "enabled",
                "deleted",
                "inputs",
                "name",
            ][..],
            functions,
        ),
        (
            "posthog_subscription",
            &["target_type", "target_value", "deleted", "title"][..],
            subscriptions,
        ),
        (
            "posthog_batchexport",
            &["paused", "deleted", "name", "destination_id"][..],
            exports,
        ),
    ] {
        if !columns.iter().all(|column| ctx.schema.has(table, column)) {
            continue;
        }
        let found: Result<Vec<Named>, _> = ctx.pg(table, sql).all().await;
        let found = answer(section, table, found)?.unwrap_or_default();
        for (what, id, name, place) in found {
            let place = place.unwrap_or_default();
            let place = match place.strip_prefix("Slack|") {
                Some(name) => format!("Slack, {}", channel(name)),
                None => place,
            };
            rows.push(vec![json!(what), json!(name), json!(place), json!(id)]);
        }
    }
    let columns = ["what", "name", "goes to", "id"];
    section.whole_table("To finish by hand after the move", &columns, rows);
    Ok(())
}
