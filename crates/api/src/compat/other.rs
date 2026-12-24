//! Lists of recordings, parts of other lists, and what stands at an organisation in PostHog.

use app_core::auth::Scope;
use axum::http::Method;
use axum::response::Response;
use serde_json::{Value, json};

use super::{Answer, Asked, encoded, invalid, is_number, not_found, page, refuse, refused, rows};

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    /// The same request at another address of the project.
    Moved(String),
    Delivery(String, String),
    Template(String),
    PersonCohorts,
    ByFlagKey,
    DescribeEvent,
}

#[derive(Debug, PartialEq)]
pub(super) enum Shared {
    Project(String, Method),
    Domains,
    /// We never know it.
    GithubLogin(String),
    CopyFlags,
    /// What copying a flag would do to those that it depends on.
    NeededFlags,
    DeleteFlags,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    let moved = |to: &str, more: &[&str]| {
        let parts = std::iter::once(&to).chain(more).copied();
        Plan::Moved(parts.collect::<Vec<_>>().join("/"))
    };
    Some(match (method.as_str(), rest) {
        (_, ["session_recording_playlists", more @ ..]) if more.len() < 4 => {
            moved("session_recordings/playlists", more)
        }
        ("GET", ["session_recordings", id, "console_logs"]) => {
            moved("session_recordings", &[id, "console"])
        }
        ("GET", ["advanced_activity_logs"]) => moved("activity_log/", &[]),
        ("GET", ["subscriptions", id, "deliveries", delivery]) => {
            Plan::Delivery((*id).into(), (*delivery).into())
        }
        ("GET", ["dashboard_templates", id]) => Plan::Template((*id).into()),
        ("GET", ["persons", "cohorts"]) => Plan::PersonCohorts,
        ("GET", ["experiments", "by_flag_key"]) => Plan::ByFlagKey,
        ("POST", ["event_definitions"]) => Plan::DescribeEvent,
        _ => return None,
    })
}

pub(super) fn shared(method: &Method, rest: &[&str]) -> Option<Shared> {
    Some(match (method.as_str(), rest) {
        ("GET" | "PATCH", ["projects", id]) => Shared::Project((*id).into(), method.clone()),
        ("GET", ["domains"]) => Shared::Domains,
        ("GET", ["members", user, "github_login"]) => Shared::GithubLogin((*user).into()),
        ("POST", ["feature_flags", "copy_flags"]) => Shared::CopyFlags,
        ("POST", ["feature_flags", "copy_flags", "dependency_requirements"]) => Shared::NeededFlags,
        ("POST", ["feature_flags", "delete_in_projects"]) => Shared::DeleteFlags,
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}");
    match plan {
        Plan::Moved(path) => {
            let path = asked.again(&format!("{base}/{path}"));
            let body = (!asked.body.is_null()).then(|| asked.body.clone());
            let answer = asked.ask(asked.method.clone(), &path, body).await?;
            // Lists of ours do not all say how many they have.
            Ok(
                match answer["results"].is_array() && answer["count"].is_null() {
                    true => page(rows(answer)),
                    false => answer,
                },
            )
        }
        Plan::Delivery(id, delivery) => {
            let all = asked
                .all(&format!("{base}/subscriptions/{id}/deliveries/"))
                .await?;
            let mut all = all.into_iter();
            all.find(|one| one["id"] == *delivery).ok_or_else(not_found)
        }
        Plan::Template(id) => {
            let all = rows(asked.get(&format!("{base}/dashboard_templates/")).await?);
            let mut all = all.into_iter();
            all.find(|one| one["id"] == *id || is_number(&one["id"], &id))
                .ok_or_else(not_found)
        }
        Plan::PersonCohorts => {
            let person = asked.given("person_id");
            let person = person.ok_or_else(|| invalid("person_id", "person_id is needed."))?;
            let answer = asked
                .get(&format!("{base}/persons/{}/cohorts", encoded(person)))
                .await?;
            Ok(json!({"results": rows(answer)}))
        }
        Plan::ByFlagKey => {
            let key = asked.given("flag_key").or(asked.given("feature_flag_key"));
            let key = key.ok_or_else(|| invalid("flag_key", "flag_key is needed."))?;
            let mut all = asked.all(&format!("{base}/experiments")).await?;
            all.retain(|one| one["feature_flag_key"] == *key || one["feature_flag"]["key"] == *key);
            Ok(page(all))
        }
        Plan::DescribeEvent => describe_event(asked, team).await,
    }
}

/// Events get their row with the first one that arrives. Someone who plans one can describe
/// it before.
async fn describe_event(asked: &Asked, team: &str) -> Answer {
    let scope = Scope::write("event_definition");
    let (context, access) = asked.access(team, scope).await?;
    let name = asked.body["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() || name.len() > 400 || name.contains('\0') {
        return Err(invalid("name", "The name has 1 to 400 letters."));
    }
    let description = asked.body["description"].as_str().unwrap_or_default();
    let tags = asked.body["tags"].as_array().cloned().unwrap_or_default();
    let made = sqlx::query(
        "INSERT INTO event_definitions (project_id, name) VALUES ($1, $2)
         ON CONFLICT (project_id, name) DO NOTHING",
    );
    let made = made.bind(access.team.project_id.0).bind(name);
    let made = made.execute(&context.postgres).await;
    let made = made.map_err(|error| refused(error.into()))?;
    if made.rows_affected() == 0 {
        let status = axum::http::StatusCode::CONFLICT;
        return Err(refuse(
            status,
            "conflict",
            "There is an event with this name already.",
        ));
    }
    // The rest goes the usual way, with its checks and its entry in the activity log.
    let base = format!("/api/projects/{team}/event_definitions");
    let one = asked
        .get(&format!("{base}/by_name?name={}", encoded(name)))
        .await?;
    let id = one["id"].as_str().unwrap_or_default();
    let change = json!({"description": description, "tags": tags});
    asked.patch(&format!("{base}/{id}"), change).await
}

pub(super) async fn run_shared(asked: &Asked, id: &str, plan: Shared) -> Answer {
    let organization = format!("/api/organizations/{id}/");
    match plan {
        Shared::Project(project, method) => {
            // Settings belong to the environment, which PostHog's tools call the project.
            let place = format!("/api/environments/{}/", encoded(&project));
            let body = (method == Method::PATCH).then(|| asked.body.clone());
            asked.ask(method, &place, body).await
        }
        Shared::Domains => {
            let organization = asked.get(&organization).await?;
            let domains = organization["allowed_domains"]
                .as_array()
                .into_iter()
                .flatten();
            let domains = domains.map(|domain| {
                json!({"id": domain, "domain": domain, "is_verified": true,
                    "sso_enforcement": "", "jit_provisioning_enabled": false})
            });
            Ok(page(domains.collect()))
        }
        Shared::GithubLogin(user) => {
            let members = asked.all(&format!("{organization}members/")).await?;
            let is_it = |one: &&Value| one["user"]["uuid"] == *user || one["user"]["id"] == *user;
            members.iter().find(is_it).ok_or_else(not_found)?;
            Ok(json!({"github_login": null}))
        }
        Shared::CopyFlags => {
            let (from, flag) = source(asked).await?;
            let flags = format!("/api/projects/{from}/feature_flags");
            let fields = [
                "target_project_ids",
                "copy_schedule",
                "disable_copied_flag",
                "copy_dependencies",
            ];
            let copy = super::only(&asked.body, &fields);
            asked
                .post(&format!("{flags}/{}/copy", flag["id"]), copy.into())
                .await
        }
        Shared::NeededFlags => needed_flags(asked).await,
        Shared::DeleteFlags => {
            let key = flag_key(asked)?;
            let (mut deleted, mut failed) = (vec![], vec![]);
            for project in projects(asked, "project_ids")? {
                let done = async {
                    let flag = flag_by_key(asked, project, key).await?;
                    let path = format!("/api/projects/{project}/feature_flags/{}", flag["id"]);
                    asked.patch(&path, json!({"deleted": true})).await
                };
                match done.await {
                    Ok(flag) => deleted.push(json!({"project_id": project, "flag_id": flag["id"]})),
                    Err(why) => {
                        let why = super::query::detail(*why).await;
                        failed.push(json!({"project_id": project, "error_message": why}));
                    }
                }
            }
            Ok(json!({"deleted": deleted, "failed": failed}))
        }
    }
}

/// Of one request, as in PostHog.
const MOST_PROJECTS: usize = 50;

fn projects(asked: &Asked, name: &str) -> Result<Vec<i64>, Box<Response>> {
    let ids = asked.body[name].as_array().into_iter().flatten();
    let mut ids: Vec<_> = ids.filter_map(Value::as_i64).collect();
    ids.sort_unstable();
    ids.dedup();
    match ids.len() {
        1..=MOST_PROJECTS => Ok(ids),
        _ => Err(invalid(name, "Give the ids of 1 to 50 projects.")),
    }
}

fn flag_key(asked: &Asked) -> Result<&str, Box<Response>> {
    let key = asked.body["feature_flag_key"].as_str();
    key.ok_or_else(|| invalid("feature_flag_key", "feature_flag_key is needed."))
}

async fn flag_by_key(asked: &Asked, project: i64, key: &str) -> Answer {
    let path = format!("/api/projects/{project}/feature_flags?key={}", encoded(key));
    let mut found = rows(asked.get(&path).await?).into_iter();
    found.find(|flag| flag["key"] == *key).ok_or_else(not_found)
}

/// The flag that is to be copied, and its project.
async fn source(asked: &Asked) -> Result<(i64, Value), Box<Response>> {
    let from = asked.body["from_project"].as_i64();
    let from = from.ok_or_else(|| invalid("from_project", "from_project is needed."))?;
    Ok((from, flag_by_key(asked, from, flag_key(asked)?).await?))
}

async fn needed_flags(asked: &Asked) -> Answer {
    let (from, flag) = source(asked).await?;
    let targets = projects(asked, "target_project_ids")?;
    let all = asked
        .all(&format!("/api/projects/{from}/feature_flags"))
        .await?;
    let needed = needs(&flag, &all);
    let keys: Vec<_> = needed
        .iter()
        .filter_map(|flag| flag["key"].as_str())
        .collect();
    let (mut copied, mut warnings) = (vec![], vec![]);
    for target in targets {
        let there = asked
            .all(&format!("/api/projects/{target}/feature_flags"))
            .await?;
        for key in &keys {
            match there.iter().find(|flag| flag["key"] == **key) {
                None if !copied.contains(key) => copied.push(*key),
                Some(flag) if flag["active"] == false => {
                    warnings.push(format!("{key} is disabled in project {target}."));
                }
                _ => {}
            }
        }
    }
    let reused: Vec<_> = keys.iter().filter(|key| !copied.contains(key)).collect();
    let reason = match (keys.is_empty(), copied.is_empty()) {
        (true, _) => "This feature flag doesn't have dependencies to copy.",
        (_, true) => "All projects have flags with the keys of its dependencies.",
        _ => "Dependencies can be copied together with the flag.",
    };
    Ok(json!({
        "can_copy_dependencies": !keys.is_empty(),
        "dependency_count": keys.len(),
        "copied_dependency_keys": copied,
        "reused_dependency_keys": reused,
        "warnings": warnings,
        "reason": reason,
    }))
}

/// The flags that the conditions of a flag name, and those that these need.
fn needs<'a>(flag: &Value, all: &'a [Value]) -> Vec<&'a Value> {
    let mut needed: Vec<&Value> = vec![];
    let mut open = named(&flag["filters"]);
    while let Some(id) = open.pop() {
        let is_new = flag["id"] != id && !needed.iter().any(|known| known["id"] == id);
        if is_new && let Some(found) = all.iter().find(|one| one["id"] == id) {
            open.extend(named(&found["filters"]));
            needed.push(found);
        }
    }
    needed
}

/// The ids of flags in conditions, which are texts there.
fn named(filters: &Value) -> Vec<i64> {
    let groups = filters["groups"].as_array().into_iter().flatten();
    let conditions = groups.flat_map(|group| group["properties"].as_array().into_iter().flatten());
    let flags = conditions.filter(|one| one["type"] == "flag");
    let ids = flags.filter_map(|one| match &one["key"] {
        Value::String(id) => id.parse().ok(),
        id => id.as_i64(),
    });
    ids.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_flags_that_others_need() {
        let flag = |id: i64, needs: &[i64]| {
            let on = needs
                .iter()
                .map(|id| json!({"type": "flag", "key": id.to_string()}));
            json!({"id": id, "filters": {"groups": [{"properties": on.collect::<Vec<_>>()}]}})
        };
        // One names itself over another, which must not go round for ever.
        let all = [
            flag(1, &[2, 9]),
            flag(2, &[3]),
            flag(3, &[1, 2]),
            flag(4, &[]),
        ];
        let ids: Vec<_> = needs(&all[0], &all)
            .iter()
            .map(|flag| flag["id"].clone())
            .collect();
        assert_eq!(ids, [2, 3]);
        assert!(needs(&all[3], &all).is_empty());
    }
}
