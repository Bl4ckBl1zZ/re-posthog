//! Prompts that contain other prompts, in PostHog's notation:
//! `@@@prompt:name=tone|label=production@@@` or `@@@prompt:name=tone|version=3@@@`.
//! Only one level deep, so there are no circles.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;

const MAX_REFERENCES: usize = 20;
/// Of those that name a prompt.
const MAX_LISTED: usize = 100;

#[expect(clippy::unwrap_used, reason = "a constant, and the tests use it")]
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    let version = "version=(?P<version>[1-9][0-9]{0,8})";
    let label = "label=(?P<label>[a-z0-9](?:[a-z0-9._-]{0,126}[a-z0-9])?)";
    let tag = format!(r"@@@prompt:name=(?P<name>[A-Za-z0-9_-]{{1,255}})\|(?:{version}|{label})@@@");
    Regex::new(&tag).unwrap()
});

/// Either a version or a label.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
pub struct Reference {
    /// For `resolved_references` the prompt that was put in. For `referenced_by` the one
    /// that contains this one.
    pub name: String,
    pub version: Option<i32>,
    pub label: Option<String>,
}

fn read(tag: &regex::Captures) -> Reference {
    let part = |name| tag.name(name).map(|part| part.as_str().to_owned());
    Reference {
        name: part("name").unwrap_or_default(),
        version: part("version").and_then(|version| version.parse().ok()),
        label: part("label"),
    }
}

fn plain(prompt: &Value) -> String {
    prompt
        .as_str()
        .map_or_else(|| prompt.to_string(), str::to_owned)
}

pub fn has_references(prompt: &Value) -> bool {
    TAG.is_match(&plain(prompt))
}

/// One change of the prompts of a project at a time, so that what a prompt refers to
/// cannot go away in between.
pub async fn lock(connection: &mut PgConnection, team: TeamId) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('ai_prompts', $1))")
        .bind(team)
        .execute(connection)
        .await?;
    Ok(())
}

/// Who contains this prompt, in the newest version or in one with a label. Programs cannot
/// get at other versions without knowing their number.
pub async fn referenced_by(
    connection: &mut PgConnection,
    team: TeamId,
    name: &str,
) -> Result<Vec<Reference>, ApiError> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        // Only the references, as the texts can be long and many.
        "SELECT DISTINCT p.name, tag[1] FROM ai_prompts p \
             CROSS JOIN LATERAL regexp_matches(p.prompt #>> '{}', \
                 '@@@prompt:name=[A-Za-z0-9_-]+\\|[a-z]+=[a-z0-9._-]+@@@', 'g') tag \
         WHERE p.team_id = $1 AND p.archived_at IS NULL AND p.name <> $2 \
             AND strpos(p.prompt #>> '{}', '@@@prompt:name=' || $2 || '|') > 0 \
             AND (EXISTS (SELECT FROM ai_prompt_labels l WHERE l.prompt_id = p.id) \
                 OR NOT EXISTS (SELECT FROM ai_prompts n WHERE n.team_id = p.team_id \
                     AND n.name = p.name AND n.archived_at IS NULL AND n.version > p.version))",
    )
    .bind(team)
    .bind(name)
    .fetch_all(connection)
    .await?;
    let mut found = BTreeSet::new();
    for (parent, tags) in &rows {
        for tag in TAG.captures_iter(tags).map(|tag| read(&tag)) {
            if tag.name == name {
                let name = parent.clone();
                found.insert(Reference { name, ..tag });
            }
        }
    }
    Ok(found.into_iter().take(MAX_LISTED).collect())
}

pub fn names(references: &[Reference]) -> Vec<&str> {
    let names: BTreeSet<_> = references.iter().map(|one| one.name.as_str()).collect();
    names.into_iter().collect()
}

struct Target {
    prompt: Value,
    version: i32,
}

async fn target(
    connection: &mut PgConnection,
    team: TeamId,
    reference: &Reference,
) -> Result<Option<Target>, ApiError> {
    let row: Option<(Value, i32)> = sqlx::query_as(
        "SELECT p.prompt, p.version FROM ai_prompts p \
         WHERE p.team_id = $1 AND p.name = $2 AND p.archived_at IS NULL AND (p.version = $3 \
             OR p.id = (SELECT prompt_id FROM ai_prompt_labels \
                 WHERE team_id = $1 AND prompt_name = $2 AND label = $4))",
    )
    .bind(team)
    .bind(&reference.name)
    .bind(reference.version)
    .bind(&reference.label)
    .fetch_optional(connection)
    .await?;
    Ok(row.map(|(prompt, version)| Target { prompt, version }))
}

/// Refuses a new version whose references lead nowhere. After [`lock`].
pub async fn check(
    connection: &mut PgConnection,
    team: TeamId,
    name: &str,
    prompt: &Value,
) -> Result<(), ApiError> {
    if !has_references(prompt) {
        return Ok(());
    }
    let parents = referenced_by(connection, team, name).await?;
    if !parents.is_empty() {
        let parents = names(&parents).join(", ");
        return Err(wrong(
            "referenced_prompt_cannot_reference",
            format!("{parents} contains this prompt, so this prompt cannot contain others."),
        ));
    }
    check_targets(connection, team, name, prompt).await
}

fn wrong(code: &'static str, detail: String) -> ApiError {
    ApiError::Invalid {
        code,
        detail,
        attr: Some("prompt".into()),
    }
}

pub async fn check_targets(
    connection: &mut PgConnection,
    team: TeamId,
    name: &str,
    prompt: &Value,
) -> Result<(), ApiError> {
    if !has_references(prompt) {
        return Ok(());
    }
    // In JSON the text that is put in would need another form.
    let Value::String(text) = prompt else {
        let detail = "Only a prompt that is a text can contain other prompts.";
        return Err(wrong("reference_in_non_text_prompt", detail.into()));
    };
    let mut references = BTreeMap::<Reference, usize>::new();
    let mut bytes = text.len();
    for tag in TAG.captures_iter(text) {
        bytes -= tag[0].len();
        *references.entry(read(&tag)).or_default() += 1;
    }
    if references.len() > MAX_REFERENCES {
        let detail = format!("A prompt can contain at most {MAX_REFERENCES} others.");
        return Err(wrong("too_many_references", detail));
    }
    for (reference, count) in &references {
        let other = &reference.name;
        if other == name {
            let detail = "A prompt cannot contain itself.";
            return Err(wrong("self_reference", detail.into()));
        }
        let Some(target) = target(connection, team, reference).await? else {
            return Err(missing(connection, team, reference).await?);
        };
        let Value::String(content) = &target.prompt else {
            let detail = format!("The prompt {other} is not a text.");
            return Err(wrong("reference_not_text", detail));
        };
        if TAG.is_match(content) {
            let detail = format!("The prompt {other} contains others itself.");
            return Err(wrong("nested_reference", detail));
        }
        bytes += content.len() * count;
    }
    if bytes > crate::prompts::MAX_BYTES {
        let detail = "The prompt is over 1 MB with all that it contains.";
        return Err(wrong("assembled_too_large", detail.into()));
    }
    Ok(())
}

async fn missing(
    connection: &mut PgConnection,
    team: TeamId,
    reference: &Reference,
) -> Result<ApiError, ApiError> {
    let other = &reference.name;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM ai_prompts \
         WHERE team_id = $1 AND name = $2 AND archived_at IS NULL)",
    )
    .bind(team)
    .bind(other)
    .fetch_one(connection)
    .await?;
    let detail = |what: String| format!("The prompt {other} has no {what}.");
    Ok(match (exists, reference.version, &reference.label) {
        (false, ..) => wrong(
            "reference_not_found",
            format!("There is no prompt {other}."),
        ),
        (true, Some(version), _) => wrong(
            "reference_version_not_found",
            detail(format!("version {version}")),
        ),
        (true, None, label) => {
            let label = label.as_deref().unwrap_or_default();
            wrong(
                "reference_label_not_found",
                detail(format!("label {label}")),
            )
        }
    })
}

/// What cannot be put together for a program. Never a text with a hole or a tag in it.
#[derive(Debug)]
pub enum Broken {
    Reference(StatusCode, String, String),
    Other(ApiError),
}

impl From<ApiError> for Broken {
    fn from(error: ApiError) -> Self {
        Self::Other(error)
    }
}

impl Broken {
    pub fn answer(self) -> Result<Response, ApiError> {
        match self {
            Self::Other(error) => Err(error),
            Self::Reference(status, name, detail) => {
                Ok(refused(status, &detail, "reference_name", &name.into()))
            }
        }
    }
}

/// An error with one more field, as in PostHog's API.
pub fn refused(status: StatusCode, detail: &str, field: &str, value: &Value) -> Response {
    let code = match status {
        StatusCode::NOT_FOUND => "not_found",
        _ => "conflict",
    };
    let mut body = json!({"type": "invalid_request", "code": code, "detail": detail, "attr": null});
    body[field] = value.clone();
    (status, Json(body)).into_response()
}

/// Puts the content of the other prompts in the place of the tags.
pub async fn assemble(
    connection: &mut PgConnection,
    team: TeamId,
    prompt: &mut Value,
) -> Result<Vec<Reference>, Broken> {
    let mut resolved = vec![];
    let Value::String(text) = prompt else {
        return Ok(resolved);
    };
    let mut known = BTreeMap::<Reference, String>::new();
    let mut out = String::new();
    let mut from = 0;
    for tag in TAG.captures_iter(text) {
        let reference = read(&tag);
        let name = reference.name.clone();
        let broken = |status, detail| Broken::Reference(status, name.clone(), detail);
        if !known.contains_key(&reference) {
            let Some(target) = target(connection, team, &reference).await? else {
                let which = match (&reference.version, &reference.label) {
                    (Some(version), _) => format!("version {version}"),
                    (None, label) => format!("label {}", label.as_deref().unwrap_or_default()),
                };
                let detail = format!("This prompt contains {name} at {which}, which is gone.");
                return Err(broken(StatusCode::NOT_FOUND, detail));
            };
            let content = target.prompt.as_str().filter(|text| !TAG.is_match(text));
            let Some(content) = content else {
                let detail = format!("The prompt {name} is no text, or contains others itself.");
                return Err(broken(StatusCode::CONFLICT, detail));
            };
            known.insert(reference.clone(), content.to_owned());
            resolved.push(Reference {
                version: Some(target.version),
                ..reference.clone()
            });
        }
        let place = tag.get(0).map(|all| all.range()).unwrap_or_default();
        out.push_str(&text[from..place.start]);
        out.push_str(&known[&reference]);
        from = place.end;
        if out.len() > crate::prompts::MAX_BYTES {
            let detail = "The prompt is over 1 MB with all that it contains.";
            return Err(broken(StatusCode::CONFLICT, detail.into()));
        }
    }
    if from > 0 {
        out.push_str(&text[from..]);
        *text = out;
    }
    Ok(resolved)
}
