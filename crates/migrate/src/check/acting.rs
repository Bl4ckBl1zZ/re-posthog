//! What acts by itself: destinations, reports, alerts and exports. Says before the copy
//! which of them the new instance cannot take over, and which wait for the cutover.

use std::collections::BTreeMap;

use serde_json::json;

use super::{CheckError, Ctx, answer};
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
            let reason = "go to a channel through an app of the old instance. They are not copied: \
                          make them again with the address of an incoming webhook";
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
    *waiting.entry("alerts").or_default() += alerts.iter().map(|(_, count)| count).sum::<i64>();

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
    Ok(())
}
