//! Tells people by mail that a metric of an experiment has a result that is not chance.

use std::collections::BTreeMap;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::outgoing::{Letter, Message, sender};
use serde_json::Value;
use sqlx::PgExecutor;

use crate::results::Subject;

/// Those of the given users who may see the project, with their addresses.
pub async fn readers(
    db: impl PgExecutor<'_>,
    team: TeamId,
    users: &[i64],
) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT u.id, u.email FROM teams t JOIN projects p ON p.id = t.project_id \
         JOIN organizations o ON o.id = p.organization_id \
         JOIN organization_members m ON m.organization_id = o.id \
         JOIN users u ON u.id = m.user_id WHERE t.id = $1 AND u.id = ANY($2) AND u.is_active \
         AND (NOT p.is_private OR m.level >= 8 OR EXISTS (SELECT FROM project_members pm \
            WHERE pm.project_id = p.id AND pm.user_id = u.id)) \
         AND address_allowed(u.email, o.allowed_domains) \
         AND (NOT o.enforce_2fa OR EXISTS (SELECT FROM totp_devices d \
            WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL)) ORDER BY u.id",
    )
    .bind(team)
    .bind(users)
    .fetch_all(db)
    .await
}

/// The variants with a significant difference in the result of a metric.
pub fn significant(result: &Value) -> Vec<String> {
    let variants = result["variant_results"].as_array().into_iter().flatten();
    let found = variants.filter(|variant| variant["significant"] == true);
    found
        .filter_map(|variant| variant["key"].as_str().map(str::to_owned))
        .collect()
}

/// Each metric and variant is told once, until the experiment is reset. `results` has the
/// last stored day of each metric: its id, its name and the result.
pub async fn tell(
    context: &Context,
    subject: &Subject,
    results: &[(String, String, Value)],
) -> Result<(), ApiError> {
    let experiment = &subject.experiment;
    if experiment.notify_user_ids.is_empty() || context.config.email.is_none() {
        return Ok(());
    }
    let told: Value = sqlx::query_scalar("SELECT told_significant FROM experiments WHERE id = $1")
        .bind(experiment.id)
        .fetch_one(&context.postgres)
        .await?;
    let mut told: BTreeMap<String, Vec<String>> = serde_json::from_value(told).unwrap_or_default();
    let mut lines = Vec::new();
    for (id, name, result) in results {
        let known = told.entry(id.clone()).or_default();
        for variant in significant(result) {
            if !known.contains(&variant) {
                lines.push(format!("- {name}: variant \"{variant}\""));
                known.push(variant);
            }
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    let team = subject.team().id;
    let readers = readers(&context.postgres, team, &experiment.notify_user_ids).await?;
    if !readers.is_empty() {
        let letter = Letter {
            to: readers.into_iter().map(|(_, address)| address).collect(),
            subject: format!(
                "Experiment \"{}\" has a significant result",
                experiment.name
            ),
            text: format!(
                "The experiment \"{}\" has a significant difference to its baseline:\n\n{}\n\n\
                 See the results: {}/project/{}/experiments/{}\n",
                experiment.name,
                lines.join("\n"),
                context.config.public_url.trim_end_matches('/'),
                team,
                experiment.id
            ),
            html: None,
        };
        let sent = sender().send(&context.config, &Message::Mail(letter)).await;
        if let Some(error) = sent.error {
            tracing::warn!(experiment = experiment.id, error = error.message, "no mail");
            // Tried again in an hour, unless it may have arrived.
            if error.is_temporary && !error.may_have_arrived {
                return Ok(());
            }
        }
    }
    let told = serde_json::to_value(told).map_err(ApiError::internal)?;
    sqlx::query("UPDATE experiments SET told_significant = $2 WHERE id = $1")
        .bind(experiment.id)
        .bind(told)
        .execute(&context.postgres)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn only_certain_differences() {
        let result = json!({"variant_results": [
            {"key": "a", "significant": true}, {"key": "b", "significant": false}, {"key": "c"},
        ]});
        assert_eq!(super::significant(&result), ["a"]);
        assert!(super::significant(&json!({})).is_empty());
    }
}
