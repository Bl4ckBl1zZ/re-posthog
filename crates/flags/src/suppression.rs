//! Exceptions that SDKs do not even send, from the suppression rules of error tracking.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::teams::Team;
use moka::sync::Cache;
use serde_json::Value;
use sqlx::types::Json;

use crate::store::Deadline;

/// Rules in memory are as good as new for this long.
const FRESH: Duration = Duration::from_secs(2);
/// SDKs start without the rules rather than late. The server drops the same events.
const PATIENCE: Duration = Duration::from_millis(500);

/// What posthog-js compares in the same way as the server.
const PROPERTIES: [&str; 2] = ["$exception_types", "$exception_values"];
const OPERATORS: [&str; 4] = ["exact", "is_not", "icontains", "not_icontains"];

type Rules = Arc<Vec<Value>>;

static KNOWN: LazyLock<Cache<TeamId, (Instant, Rules)>> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(10_000)
        .time_to_idle(Duration::from_secs(3600))
        .build()
});

/// The last known ones if the database does not answer.
pub async fn rules(context: &Context, team: &Team, deadline: Deadline) -> Rules {
    let known = KNOWN.get(&team.id);
    if let Some((read, rules)) = &known
        && read.elapsed() < FRESH
    {
        return Arc::clone(rules);
    }
    let read = sqlx::query_scalar::<_, Json<Value>>(
        "SELECT filters FROM error_rules \
         WHERE team_id = $1 AND kind = 'suppression' AND sampling_rate >= 1 \
         ORDER BY order_key, created_at, id",
    )
    .bind(team.id)
    .fetch_all(&context.postgres);
    let read = tokio::time::timeout(PATIENCE, deadline.wait(read)).await;
    let rules = match read {
        Ok(Ok(rules)) => {
            let rules = rules.into_iter().map(|rule| rule.0);
            Arc::new(rules.filter(is_for_sdks).collect())
        }
        // Also remembered, so that not every request waits.
        _ => known.map(|(_, rules)| rules).unwrap_or_default(),
    };
    KNOWN.insert(team.id, (Instant::now(), Arc::clone(&rules)));
    rules
}

/// Others stay on the server: SDKs would throw or decide otherwise.
fn is_for_sdks(rule: &Value) -> bool {
    let is_group = rule["type"] == "AND" || rule["type"] == "OR";
    let one_of = |value: &Value, all: &[&str]| value.as_str().is_some_and(|it| all.contains(&it));
    let is_simple = |filter: &Value| {
        let value = &filter["value"];
        let is_list = |list: &Vec<Value>| list.iter().all(Value::is_string);
        filter.get("values").is_none()
            && filter["type"].is_string()
            && one_of(&filter["key"], &PROPERTIES)
            && one_of(&filter["operator"], &OPERATORS)
            && (value.is_string() || value.as_array().is_some_and(is_list))
    };
    let filters = rule["values"].as_array();
    is_group && filters.is_some_and(|all| !all.is_empty() && all.iter().all(is_simple))
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::testing;
    use serde_json::json;

    fn rule(key: &str, operator: &str, value: Value) -> Value {
        json!({"type": "OR", "values": [
            {"type": "event", "key": key, "operator": operator, "value": value}]})
    }

    #[test]
    fn only_what_sdks_can_decide() {
        let good = rule("$exception_types", "exact", json!(["ChunkLoadError"]));
        assert!(is_for_sdks(&good));
        assert!(is_for_sdks(&rule(
            "$exception_values",
            "icontains",
            json!("x")
        )));
        for bad in [
            rule("$exception_types", "regex", json!("x")),
            rule("$lib", "exact", json!("web")),
            rule("$exception_types", "exact", json!([1])),
            rule("$exception_types", "exact", Value::Null),
            json!({"type": "AND", "values": []}),
            json!({"type": "AND", "values": [good.clone()]}),
            json!({"values": good["values"]}),
            json!([]),
        ] {
            assert!(!is_for_sdks(&bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn rules_of_a_team() {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let other = testing::new_team(&context).await;
        let good = rule("$exception_types", "exact", json!(["ChunkLoadError"]));
        for (kind, share, filters) in [
            ("suppression", 1.0, &good),
            (
                "suppression",
                0.5,
                &rule("$exception_types", "exact", json!("half")),
            ),
            ("suppression", 1.0, &rule("$lib", "exact", json!("web"))),
            (
                "grouping",
                1.0,
                &rule("$exception_types", "exact", json!("group")),
            ),
        ] {
            sqlx::query(
                "INSERT INTO error_rules (team_id, kind, filters, sampling_rate) \
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(team.id)
            .bind(kind)
            .bind(filters)
            .bind(share)
            .execute(&context.postgres)
            .await
            .unwrap();
        }
        let found = rules(&context, &team, Deadline::default()).await;
        assert_eq!(*found, vec![good]);
        assert!(
            rules(&context, &other, Deadline::default())
                .await
                .is_empty()
        );
    }
}
