//! What belongs to one person or to the order of a project: comments, reminders, the home page
//! and folders.

use app_core::auth::Scope;
use axum::http::Method;
use axum::response::Response;
use chrono::{Months, Utc};
use serde_json::{Map, Value, json};

use super::{Answer, Asked, encoded, invalid, not_found, only, page, part, refused, rows};

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    /// The answers to a comment.
    Thread(String),
    Files,
    MostViewed,
    Move(String),
}

/// At the top of the API, without a project.
#[derive(Debug, PartialEq)]
pub(super) enum Own {
    Reminders,
    Remind,
    Reminder(String),
    ChangeReminder(String),
    Home,
    ChangeHome,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    Some(match (method.as_str(), rest) {
        ("GET", ["comments", id, "thread"]) => Plan::Thread((*id).into()),
        ("GET", ["file_system"]) => Plan::Files,
        ("GET", ["file_system", "most_viewed"]) => Plan::MostViewed,
        ("POST", ["file_system", id, "move"]) => Plan::Move((*id).into()),
        _ => return None,
    })
}

pub(super) fn own(method: &Method, rest: &[&str]) -> Option<Own> {
    Some(match (method.as_str(), rest) {
        ("GET", ["reminders"]) => Own::Reminders,
        ("POST", ["reminders"]) => Own::Remind,
        ("GET", ["reminders", id]) => Own::Reminder((*id).into()),
        ("PATCH" | "PUT" | "DELETE", ["reminders", id]) => Own::ChangeReminder((*id).into()),
        ("GET", ["user_home_settings", _]) => Own::Home,
        ("PATCH", ["user_home_settings", _]) => Own::ChangeHome,
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}");
    match plan {
        Plan::Thread(id) => {
            asked.get(&format!("{base}/comments/{id}/")).await?;
            let path = format!("{base}/comments/?source_comment={id}");
            let mut thread = rows(asked.get(&path).await?);
            thread.retain(|one| one["source_comment"] == *id);
            Ok(page(thread))
        }
        Plan::Files => {
            let mut query = vec!["sort=name".to_owned()];
            for (theirs, ours) in [("parent", "folder"), ("search", "search"), ("type", "type")] {
                if let Some(value) = asked.given(theirs) {
                    query.push(format!("{ours}={}", encoded(value)));
                }
            }
            let path = format!("{base}/folders/entries/?{}", query.join("&"));
            let mut files: Vec<_> = rows(asked.get(&path).await?).iter().map(file).collect();
            for name in ["path", "ref"] {
                if let Some(value) = asked.given(name) {
                    files.retain(|file| file[name] == *value);
                }
            }
            Ok(part(
                files,
                asked.number("offset", 0),
                asked.number("limit", 100),
            ))
        }
        Plan::MostViewed => most_viewed(asked, team, &base).await,
        Plan::Move(id) => {
            let (kind, reference) = id.split_once('~').ok_or_else(not_found)?;
            let new = asked.body["new_path"].as_str().unwrap_or_default();
            let (folder, _) = split(new);
            let items = json!([{"type": kind, "ref": reference}]);
            let body = json!({"items": items, "folder": folder});
            asked.post(&format!("{base}/folders/move/"), body).await?;
            let kind = encoded(kind);
            let path = format!("{base}/folders/entries/?type={kind}");
            let all = rows(asked.get(&path).await?);
            let found = all.iter().find(|one| one["ref"] == *reference);
            found.map(file).ok_or_else(not_found)
        }
    }
}

/// The folder and the name of a path. A `/` in a name has a `\` before it.
fn split(path: &str) -> (&str, &str) {
    let bytes = path.as_bytes();
    let last = (0..bytes.len()).rev().find(|at| {
        let slashes = bytes[..*at].iter().rev().take_while(|byte| **byte == b'\\');
        bytes[*at] == b'/' && slashes.count() % 2 == 0
    });
    last.map_or(("", path), |at| (&path[..at], &path[at + 1..]))
}

/// Something in a folder, as PostHog's tree has it. The id is made of what it points to.
fn file(entry: &Value) -> Value {
    let text = |name: &str| entry[name].as_str().unwrap_or_default();
    let (folder, name) = (text("folder"), text("name"));
    let name = name.replace('\\', "\\\\").replace('/', "\\/");
    let path = match folder {
        "" => name,
        folder => format!("{folder}/{name}"),
    };
    json!({
        "id": format!("{}~{}", text("type"), text("ref")),
        "depth": folder.split('/').filter(|part| !part.is_empty()).count() + 1,
        "path": path,
        "type": entry["type"],
        "ref": entry["ref"],
        "shortcut": !entry["shortcut"].is_null(),
        "created_at": entry["created_at"],
    })
}

/// Dashboards and insights that most people opened. The server only knows when somebody last
/// did, so it cannot say who came back.
async fn most_viewed(asked: &Asked, team: &str, base: &str) -> Answer {
    let (context, access) = asked.access(team, Scope::read("insight")).await?;
    asked.access(team, Scope::read("dashboard")).await?;
    let days = asked.number("days", 30).clamp(1, 365);
    let found: Vec<(String, String, i64, chrono::DateTime<Utc>)> = sqlx::query_as(
        "SELECT 'dashboard', d.id::text, count(*), max(v.viewed_at)
         FROM dashboard_views v JOIN dashboards d ON d.id = v.dashboard_id
             AND d.deleted_at IS NULL JOIN teams t ON t.id = d.team_id
         WHERE t.project_id = $1 AND v.viewed_at > now() - make_interval(days => $2)
         GROUP BY d.id
         UNION ALL SELECT 'insight', i.short_id, count(*), max(v.viewed_at)
         FROM insight_views v JOIN insights i ON i.id = v.insight_id
             AND i.deleted_at IS NULL JOIN teams t ON t.id = i.team_id
         WHERE t.project_id = $1 AND v.viewed_at > now() - make_interval(days => $2)
         GROUP BY i.id
         ORDER BY 3 DESC, 4 DESC LIMIT 500",
    )
    .bind(access.team.project_id)
    .bind(days as i32)
    .fetch_all(&context.postgres)
    .await
    .map_err(|error| refused(error.into()))?;
    let entries = rows(asked.get(&format!("{base}/folders/entries/")).await?);
    let kind = asked.given("type");
    let shown = found.into_iter().filter_map(|(of, id, viewers, last)| {
        let entry = entries
            .iter()
            .find(|one| one["type"] == *of && one["ref"] == *id)?;
        let mut file = file(entry);
        file["viewers"] = viewers.into();
        file["last_viewed_at"] = json!(last);
        kind.is_none_or(|kind| kind == of).then_some(file)
    });
    let shown = shown.take(asked.number("limit", 20).min(100)).collect();
    Ok(page(shown))
}

pub(super) async fn run_own(asked: &Asked, plan: Own) -> Answer {
    let given = asked.body["team"].as_i64().map(|team| team.to_string());
    let team = match given.or(asked.given("team").map(str::to_owned)) {
        Some(team) => encoded(&team),
        None => asked.own_team().await?,
    };
    let base = format!("/api/projects/{team}");
    let all = format!("{base}/reminders/");
    let find = async |id: &str| {
        let all = rows(asked.get(&all).await?);
        let mut all = all.into_iter();
        all.find(|one| one["id"].to_string() == id)
            .ok_or_else(not_found)
    };
    match plan {
        Own::Reminders => {
            let mut list = rows(asked.get(&all).await?);
            // Those that are over stand last, without a next time.
            let list = list.drain(..).map(|one| shown(&one, &team));
            Ok(part(
                list.collect(),
                asked.number("offset", 0),
                asked.number("limit", 100),
            ))
        }
        Own::Remind => {
            let mut wanted = wanted(&asked.body)?;
            // One that comes again needs no first time at PostHog.
            if !wanted.contains_key("next_at") {
                let frequency = wanted.get("frequency").and_then(Value::as_str);
                let now = Utc::now();
                let next = match frequency.unwrap_or_default() {
                    "daily" => Some(now + chrono::Duration::days(1)),
                    "weekly" => Some(now + chrono::Duration::days(7)),
                    "monthly" => now.checked_add_months(Months::new(1)),
                    _ => None,
                };
                let next = next.ok_or_else(|| invalid("scheduled_at", "A time is needed."))?;
                wanted.insert("next_at".into(), json!(next));
            }
            let made = asked.post(&all, wanted.into()).await?;
            Ok(shown(&made, &team))
        }
        Own::Reminder(id) => Ok(shown(&find(&id).await?, &team)),
        Own::ChangeReminder(id) => {
            let deletes = asked.method == Method::DELETE || asked.body["deleted"] == true;
            let path = format!("{all}{id}/");
            if deletes {
                let mut old = shown(&find(&id).await?, &team);
                asked.ask(Method::DELETE, &path, None).await?;
                old["deleted"] = true.into();
                return Ok(old);
            }
            let changed = asked.patch(&path, wanted(&asked.body)?.into()).await?;
            Ok(shown(&changed, &team))
        }
        Own::Home => Ok(home(&asked.get(&format!("{base}/home/")).await?)),
        Own::ChangeHome => {
            for name in ["tabs", "homepage"] {
                if !asked.body[name].is_null() {
                    let detail = "Pinned tabs and other pages as the first one are not there. \
                        primary_dashboard can be changed.";
                    return Err(invalid(name, detail));
                }
            }
            let change = match asked.body.get("primary_dashboard") {
                None => return Err(invalid("primary_dashboard", "This field is needed.")),
                Some(Value::Null) => json!({"use_project": true}),
                Some(id) => json!({"primary_dashboard": id}),
            };
            Ok(home(&asked.patch(&format!("{base}/home/"), change).await?))
        }
    }
}

/// A reminder in our form. Ours have a title and come once or in a simple rhythm.
fn wanted(body: &Value) -> Result<Map<String, Value>, Box<Response>> {
    for name in ["cron_expression", "end_date"] {
        if body[name].as_str().is_some_and(|text| !text.is_empty()) {
            let detail = "Reminders come once, daily, weekly or monthly, without an end.";
            return Err(invalid(name, detail));
        }
    }
    let mut out = Map::new();
    let message = body["message"].as_str().unwrap_or_default().trim();
    match body["title"].as_str() {
        Some(title) if message.is_empty() => out.insert("title".into(), title.into()),
        Some(title) => out.insert("title".into(), format!("{title}: {message}").into()),
        None => None,
    };
    if !body["scheduled_at"].is_null() {
        out.insert("next_at".into(), body["scheduled_at"].clone());
    }
    match body.get("recurrence_interval") {
        None => {}
        Some(Value::Null) => {
            out.insert("frequency".into(), "once".into());
        }
        Some(Value::String(often)) if ["daily", "weekly", "monthly"].contains(&often.as_str()) => {
            out.insert("frequency".into(), often.clone().into());
        }
        Some(_) => {
            return Err(invalid(
                "recurrence_interval",
                "Use daily, weekly or monthly.",
            ));
        }
    }
    Ok(out)
}

fn shown(one: &Value, team: &str) -> Value {
    let is_once = one["frequency"] == "once";
    let next = &one["next_at"];
    let mut out = Value::Object(only(one, &["title", "created_at"]));
    out["id"] = one["id"].to_string().into();
    out["team"] = team.parse::<i64>().ok().into();
    out["message"] = "".into();
    out["scheduled_at"] = if is_once { next.clone() } else { Value::Null };
    out["recurrence_interval"] = match is_once {
        true => Value::Null,
        false => one["frequency"].clone(),
    };
    out["next_fire_at"] = next.clone();
    out["timezone"] = "UTC".into();
    out["status"] = if next.is_null() {
        "completed"
    } else {
        "active"
    }
    .into();
    out["deleted"] = false.into();
    out
}

fn home(home: &Value) -> Value {
    json!({
        "tabs": [],
        "homepage": null,
        "primary_dashboard": home["primary_dashboard"],
        "primary_dashboard_is_personal": !home["own_dashboard"].is_null(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_of_files() {
        assert_eq!(split("a/b/c"), ("a/b", "c"));
        assert_eq!(split("c"), ("", "c"));
        assert_eq!(split(r"a/b\/c"), ("a", r"b\/c"));
        assert_eq!(split(r"a\\/c"), (r"a\\", "c"));
        let entry = json!({"type": "insight", "ref": "x1", "name": "A/B", "folder": "Team/Web"});
        let file = file(&entry);
        assert_eq!(file["path"], r"Team/Web/A\/B");
        assert_eq!(
            (&file["id"], &file["depth"]),
            (&json!("insight~x1"), &json!(3))
        );
        assert_eq!(split(r"Team/Web/A\/B").0, "Team/Web");
    }

    #[test]
    fn reminders() {
        let body = json!({"title": "Look", "message": "at it", "scheduled_at": "2030-01-01T09:00:00Z",
            "recurrence_interval": null, "cron_expression": null});
        let ours = wanted(&body).unwrap_or_default();
        assert_eq!(
            Value::from(ours),
            json!({"title": "Look: at it", "next_at": "2030-01-01T09:00:00Z", "frequency": "once"})
        );
        for wrong in [
            json!({"cron_expression": "0 9 * * 1"}),
            json!({"recurrence_interval": "yearly"}),
            json!({"end_date": "2030-01-01"}),
        ] {
            assert!(wanted(&wrong).is_err(), "{wrong}");
        }
        let one = json!({"id": 5, "title": "Look", "frequency": "weekly", "next_at": "2030"});
        let shown = shown(&one, "7");
        assert_eq!((&shown["id"], &shown["team"]), (&json!("5"), &json!(7)));
        assert_eq!(shown["recurrence_interval"], "weekly");
        assert!(shown["scheduled_at"].is_null());
    }
}
