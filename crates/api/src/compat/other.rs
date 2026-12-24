//! Lists of recordings, parts of other lists, and what stands at an organisation in PostHog.

use app_core::auth::Scope;
use app_core::ids::TeamId;
use axum::http::Method;
use axum::response::IntoResponse as _;
use serde_json::{Value, json};

use super::{Answer, Asked, encoded, invalid, not_found, page, refuse, rows};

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
            all.find(|one| one["id"] == *id || one["id"].to_string() == id)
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
    let Some(context) = &asked.context else {
        return Err(not_found());
    };
    let refused = |error: app_core::error::ApiError| Box::new(error.into_response());
    let team: i64 = team.parse().map_err(|_| not_found())?;
    let scope = Scope::write("event_definition");
    let access = context.auth.team(&asked.headers, TeamId(team), scope).await;
    let access = access.map_err(refused)?;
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
            let from = asked.body["from_project"].as_i64();
            let from = from.ok_or_else(|| invalid("from_project", "from_project is needed."))?;
            let key = asked.body["feature_flag_key"].as_str();
            let key =
                key.ok_or_else(|| invalid("feature_flag_key", "feature_flag_key is needed."))?;
            let flags = format!("/api/projects/{from}/feature_flags");
            let found = asked.get(&format!("{flags}?key={}", encoded(key))).await?;
            let found = rows(found);
            let flag = found.iter().find(|flag| flag["key"] == *key);
            let flag = flag.ok_or_else(not_found)?;
            let fields = ["target_project_ids", "copy_schedule", "disable_copied_flag"];
            let copy = super::only(&asked.body, &fields);
            asked
                .post(&format!("{flags}/{}/copy", flag["id"]), copy.into())
                .await
        }
    }
}
