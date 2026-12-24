//! Feature flags: actions that PostHog has as addresses, and ours as fields.

use axum::http::Method;
use serde_json::{Value, json};

use super::{Answer, Asked, invalid, only};

/// Of one request, as in PostHog.
const MOST: usize = 100;

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    Set(String, &'static str, bool),
    Everyone(String),
    Rollout(String),
    Status(String),
    Dependent(String),
    Mine,
    Delete,
    Keys,
    Tags,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    let ["feature_flags", rest @ ..] = rest else {
        return None;
    };
    Some(match (method.as_str(), rest) {
        ("GET", ["my_flags"]) => Plan::Mine,
        ("POST", ["bulk_delete"]) => Plan::Delete,
        ("POST", ["bulk_keys"]) => Plan::Keys,
        ("POST", ["bulk_update_tags"]) => Plan::Tags,
        ("POST", [id, "enable"]) => Plan::Set((*id).into(), "active", true),
        ("POST", [id, "disable"]) => Plan::Set((*id).into(), "active", false),
        ("POST", [id, "archive"]) => Plan::Set((*id).into(), "archived", true),
        ("POST", [id, "unarchive"]) => Plan::Set((*id).into(), "archived", false),
        ("POST", [id, "roll_out_to_everyone"]) => Plan::Everyone((*id).into()),
        ("POST", [id, "set_release_condition_rollout"]) => Plan::Rollout((*id).into()),
        ("GET", [id, "status"]) => Plan::Status((*id).into()),
        ("GET", [id, "dependent_flags"]) => Plan::Dependent((*id).into()),
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let all = format!("/api/projects/{team}/feature_flags");
    let one = |id: &str| format!("{all}/{id}");
    match plan {
        Plan::Set(id, field, value) => asked.patch(&one(&id), json!({field: value})).await,
        Plan::Everyone(id) => {
            let flag = asked.get(&one(&id)).await?;
            let variant = asked.body["variant"].as_str();
            let filters = for_everyone(flag["filters"].clone(), variant);
            let filters = filters.map_err(|why| invalid("variant", why))?;
            let change = json!({"active": true, "filters": filters, "version": flag["version"]});
            asked.patch(&one(&id), change).await
        }
        Plan::Rollout(id) => {
            let flag = asked.get(&one(&id)).await?;
            let filters = with_rollout(flag["filters"].clone(), &asked.body);
            let filters = filters.map_err(|why| invalid("rollout_percentage", why))?;
            let change = json!({"filters": filters, "version": flag["version"]});
            asked.patch(&one(&id), change).await
        }
        Plan::Status(id) => Ok(status(&asked.get(&one(&id)).await?)),
        Plan::Dependent(id) => {
            // Whoever may not see the flag learns nothing about it.
            asked.get(&one(&id)).await?;
            let mut flags = asked.all(&all).await?;
            flags.retain(|flag| depends_on(&flag["filters"], &id));
            let flags = flags.iter();
            let flags = flags.map(|flag| only(flag, &["id", "key", "name", "active"]).into());
            Ok(flags.collect())
        }
        Plan::Mine => {
            let person = asked.given("distinct_id").unwrap_or_default();
            let person = match person.is_empty() {
                true => {
                    let me = asked.get("/api/users/@me/").await?;
                    me["distinct_id"].as_str().unwrap_or_default().to_owned()
                }
                false => person.to_owned(),
            };
            let reasons = format!(
                "{all}/evaluation_reasons?distinct_id={}",
                super::encoded(&person)
            );
            let reasons = asked.get(&reasons).await?;
            let flags = asked.all(&all).await?.into_iter().map(|flag| {
                let key = flag["key"].as_str().unwrap_or_default();
                let value = match &reasons[key]["value"] {
                    Value::Null => json!(false),
                    value => value.clone(),
                };
                json!({"feature_flag": flag, "value": value})
            });
            Ok(flags.collect())
        }
        Plan::Delete => {
            let (mut deleted, mut errors) = (vec![], vec![]);
            for id in ids(asked)? {
                let change = json!({"deleted": true});
                match asked.patch(&one(&id.to_string()), change).await {
                    Ok(flag) => deleted.push(json!({"id": id, "key": flag["key"]})),
                    Err(why) => errors.push(failed(id, *why)),
                }
            }
            Ok(json!({"deleted": deleted, "errors": errors}))
        }
        Plan::Keys => {
            let wanted = ids(asked)?;
            let flags = asked.all(&all).await?.into_iter();
            let flags =
                flags.filter(|flag| flag["id"].as_i64().is_some_and(|id| wanted.contains(&id)));
            let keys = flags.map(|flag| (flag["id"].to_string(), flag["key"].clone()));
            Ok(json!({"keys": serde_json::Map::from_iter(keys)}))
        }
        Plan::Tags => {
            let action = asked.body["action"].as_str().unwrap_or("add");
            let tags = asked.body["tags"].as_array().cloned().unwrap_or_default();
            if !["add", "remove", "set"].contains(&action) {
                return Err(invalid("action", "add, remove or set"));
            }
            let (mut updated, mut skipped) = (vec![], vec![]);
            for id in ids(asked)? {
                let place = one(&id.to_string());
                let change = async {
                    let flag = asked.get(&place).await?;
                    let old = flag["tags"].as_array().cloned().unwrap_or_default();
                    let new = changed(old, &tags, action);
                    asked.patch(&place, json!({"tags": new})).await
                };
                match change.await {
                    Ok(flag) => updated.push(json!({"id": id, "tags": flag["tags"]})),
                    Err(why) => skipped.push(failed(id, *why)),
                }
            }
            Ok(json!({"updated": updated, "skipped": skipped}))
        }
    }
}

fn ids(asked: &Asked) -> Result<Vec<i64>, Box<axum::response::Response>> {
    let ids = asked.body["ids"].as_array().into_iter().flatten();
    let ids: Vec<_> = ids.filter_map(Value::as_i64).collect();
    match ids.len() {
        0 => Err(invalid("ids", "A list of ids is needed.")),
        1..=MOST => Ok(ids),
        _ => Err(invalid("ids", "At most 100 at a time.")),
    }
}

fn failed(id: i64, why: axum::response::Response) -> Value {
    let reason = why.status().canonical_reason().unwrap_or("Not done");
    json!({"id": id, "reason": reason})
}

fn changed(old: Vec<Value>, tags: &[Value], action: &str) -> Vec<Value> {
    let mut new = match action {
        "set" => vec![],
        _ => old,
    };
    match action {
        "remove" => new.retain(|tag| !tags.contains(tag)),
        _ => {
            for tag in tags {
                if !new.contains(tag) {
                    new.push(tag.clone());
                }
            }
        }
    }
    new
}

/// One condition that fits everybody. With a variant, that one alone.
fn for_everyone(mut filters: Value, variant: Option<&str>) -> Result<Value, &'static str> {
    let mut variants = filters["multivariate"]["variants"].as_array_mut();
    match (variant, &mut variants) {
        (None, _) => {}
        (Some(variant), Some(variants)) if variants.iter().any(|one| one["key"] == variant) => {
            for one in variants.iter_mut() {
                let is_it = one["key"] == variant;
                one["rollout_percentage"] = json!(if is_it { 100 } else { 0 });
            }
        }
        _ => return Err("The flag has no such variant."),
    }
    let group = filters["groups"][0]["aggregation_group_type_index"].clone();
    let mut everyone = json!({"properties": [], "rollout_percentage": 100});
    if !group.is_null() {
        everyone["aggregation_group_type_index"] = group;
    }
    filters["groups"] = json!([everyone]);
    Ok(filters)
}

fn with_rollout(mut filters: Value, body: &Value) -> Result<Value, &'static str> {
    let percent = &body["rollout_percentage"];
    if !percent
        .as_f64()
        .is_some_and(|percent| (0.0..=100.0).contains(&percent))
    {
        return Err("rollout_percentage is a number from 0 to 100.");
    }
    let place = body["condition_index"].as_u64().unwrap_or(0) as usize;
    let groups = filters["groups"].as_array_mut();
    let group = groups.and_then(|groups| groups.get_mut(place));
    let group = group.ok_or("The flag has no condition with this number.")?;
    group["rollout_percentage"] = percent.clone();
    Ok(filters)
}

fn status(flag: &Value) -> Value {
    let (status, reason) = if flag["deleted"] == true {
        ("deleted", "The flag is deleted.")
    } else if flag["archived"] == true {
        ("archived", "The flag is archived.")
    } else {
        match flag["status"].as_str() {
            Some("STALE") => (
                "stale",
                "Nobody asked for the flag lately, or it is the same for all.",
            ),
            Some("INACTIVE") => ("inactive", "The flag is off."),
            _ if flag["active"] == false => ("inactive", "The flag is off."),
            _ => ("active", "The flag is in use."),
        }
    };
    json!({"status": status, "reason": reason})
}

/// Conditions on other flags name them by id or by key.
fn depends_on(filters: &Value, id: &str) -> bool {
    let groups = filters["groups"].as_array().into_iter().flatten();
    let mut conditions =
        groups.flat_map(|group| group["properties"].as_array().into_iter().flatten());
    conditions.any(|one| {
        let key = &one["key"];
        one["type"] == "flag"
            && (key == id || key.as_i64().is_some_and(|key| key.to_string() == id))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_what_it_says() {
        let filters = json!({
            "groups": [{"properties": [{"key": "a"}], "rollout_percentage": 5}, {"rollout_percentage": 7}],
            "multivariate": {"variants": [
                {"key": "control", "rollout_percentage": 50}, {"key": "test", "rollout_percentage": 50}]},
            "payloads": {"test": "1"},
        });
        let all = for_everyone(filters.clone(), Some("test")).unwrap_or_default();
        assert_eq!(
            all["groups"],
            json!([{"properties": [], "rollout_percentage": 100}])
        );
        assert_eq!(all["multivariate"]["variants"][0]["rollout_percentage"], 0);
        assert_eq!(
            all["multivariate"]["variants"][1]["rollout_percentage"],
            100
        );
        assert_eq!(all["payloads"], filters["payloads"]);
        assert!(for_everyone(filters.clone(), Some("other")).is_err());

        let change = json!({"condition_index": 1, "rollout_percentage": 30});
        let changed = with_rollout(filters.clone(), &change).unwrap_or_default();
        assert_eq!(changed["groups"][1]["rollout_percentage"], 30);
        assert_eq!(changed["groups"][0], filters["groups"][0]);
        for wrong in [
            json!({"rollout_percentage": 101}),
            json!({"rollout_percentage": "5"}),
            json!({"condition_index": 2, "rollout_percentage": 5}),
        ] {
            assert!(with_rollout(filters.clone(), &wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn finds_flags_in_conditions() {
        let on = |key: Value| json!({"groups": [{"properties": [{"type": "flag", "key": key}]}]});
        assert!(depends_on(&on(json!("5")), "5") && depends_on(&on(json!(5)), "5"));
        assert!(!depends_on(&on(json!("55")), "5"));
        assert!(!depends_on(
            &json!({"groups": [{"properties": [{"key": "5"}]}]}),
            "5"
        ));
    }

    #[test]
    fn tags() {
        let (old, new) = (vec![json!("a"), json!("b")], [json!("b"), json!("c")]);
        assert_eq!(changed(old.clone(), &new, "add").len(), 3);
        assert_eq!(changed(old.clone(), &new, "remove"), [json!("a")]);
        assert_eq!(changed(old, &new, "set"), new);
    }
}
