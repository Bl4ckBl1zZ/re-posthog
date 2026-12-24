//! One search over everything that people have made.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Access, Params, QueryOf, access, add, contains};

const LIMIT: usize = 25;
/// Of one kind.
const MOST: usize = 100;

pub fn routes() -> OpenApiRouter<Context> {
    add(OpenApiRouter::new(), routes!(search))
}

/// A kind of object. To search in a new one, add it here.
pub struct Entity {
    /// PostHog's name.
    pub name: &'static str,
    pub scope: &'static str,
    /// `$1` is the environment that has the insights, `$2` the one that was asked, `$3`
    /// the project.
    rows: &'static str,
    id: &'static str,
    title: &'static str,
    more: &'static str,
    extra: &'static str,
    /// Who made it and when, if it has that.
    made: Option<&'static str>,
    /// The folder of those that nobody has moved. `None`: it does not lie in folders.
    pub folder: Option<&'static str>,
}

impl Entity {
    /// All of them as a table with `ref`, `number` (another id that names it), `title`,
    /// `more`, `extra`, `made_by` and `made_at`. It needs the first three parameters of
    /// `rows`.
    pub fn items(&self) -> String {
        let Self {
            rows,
            id,
            title,
            more,
            extra,
            ..
        } = self;
        let made = self.made.unwrap_or("NULL::bigint, NULL::timestamptz");
        let number = match *id {
            "short_id" => "id::text",
            id => id,
        };
        format!(
            "(SELECT * FROM (SELECT {id}, {number}, coalesce({title}, ''), coalesce({more}, ''),
                 jsonb_build_object({extra}), {made} FROM {rows})
              AS given (ref, number, title, more, extra, made_by, made_at))"
        )
    }
}

/// The kinds that the caller may see, or change, and who it is. Fails if they may see none.
pub async fn allowed<'a>(
    context: &Context,
    headers: &HeaderMap,
    team: i64,
    kinds: impl IntoIterator<Item = &'a Entity>,
    write: bool,
) -> Result<(Access, Vec<&'a Entity>), ApiError> {
    let mut found: Option<Access> = None;
    let mut may = Vec::new();
    let mut refused = None;
    for entity in kinds {
        let object = entity.scope;
        let scope = Scope { object, write };
        // A key may see only some of the kinds.
        let answer = match &found {
            None => access(context, headers, team, scope).await.map(Some),
            Some(_) => {
                let answer = context.auth.team(headers, TeamId(team), scope).await;
                answer.map(|_| None)
            }
        };
        match answer {
            Ok(first) => {
                found = found.or(first);
                may.push(entity);
            }
            Err(ApiError::Forbidden) => refused = Some(ApiError::Forbidden),
            Err(error) => return Err(error),
        }
    }
    match (found, refused) {
        (Some(access), _) => Ok((access, may)),
        (None, Some(refused)) => Err(refused),
        // No kind has this name.
        (None, None) => {
            let scope = Scope {
                object: "insight",
                write,
            };
            Ok((access(context, headers, team, scope).await?, may))
        }
    }
}

pub const ENTITIES: [Entity; 15] = [
    Entity {
        name: "insight",
        scope: "insight",
        rows: "insights WHERE team_id = $1 AND deleted_at IS NULL AND saved AND $2 > 0 AND $3 > 0",
        id: "short_id",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description, 'query', query",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Insights"),
    },
    Entity {
        name: "dashboard",
        scope: "dashboard",
        rows: "dashboards WHERE team_id = $1 AND deleted_at IS NULL AND $2 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Dashboards"),
    },
    Entity {
        name: "feature_flag",
        scope: "feature_flag",
        rows: "feature_flags WHERE team_id = $2 AND deleted_at IS NULL AND archived_at IS NULL \
               AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "key",
        more: "name",
        extra: "'key', key, 'name', name, 'active', active",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Feature flags"),
    },
    Entity {
        name: "cohort",
        scope: "cohort",
        rows: "cohorts WHERE project_id = $3 AND deleted_at IS NULL AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Cohorts"),
    },
    Entity {
        name: "action",
        scope: "action",
        rows: "actions WHERE project_id = $3 AND deleted_at IS NULL AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Actions"),
    },
    Entity {
        name: "event_definition",
        scope: "event_definition",
        rows: "event_definitions WHERE project_id = $3 AND NOT hidden AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name",
        made: None,
        folder: None,
    },
    Entity {
        name: "property_definition",
        scope: "property_definition",
        rows: "property_definitions WHERE project_id = $3 AND NOT hidden AND $1 > 0 AND $2 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'type', type",
        made: None,
        folder: None,
    },
    Entity {
        name: "session_recording_playlist",
        scope: "session_recording_playlist",
        rows: "recording_playlists WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "short_id",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Collections"),
    },
    Entity {
        name: "experiment",
        scope: "experiment",
        rows: "experiments WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Experiments"),
    },
    Entity {
        name: "survey",
        scope: "survey",
        rows: "surveys WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Surveys"),
    },
    Entity {
        name: "early_access_feature",
        scope: "early_access_feature",
        rows: "early_access_features WHERE team_id = $2 AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'stage', stage",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Early access"),
    },
    Entity {
        name: "destination",
        scope: "hog_function",
        rows: "destinations WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'enabled', enabled",
        made: Some("created_by, created_at"),
        folder: Some("Unfiled/Destinations"),
    },
    Entity {
        name: "batch_export",
        scope: "batch_export",
        rows: "batch_exports WHERE team_id = $2 AND deleted_at IS NULL AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "NULL::text",
        extra: "'name', name, 'enabled', enabled",
        made: Some("created_by, created_at"),
        folder: None,
    },
    Entity {
        name: "error_tracking_issue",
        scope: "error_tracking",
        rows: "error_issues WHERE team_id = $2 AND $1 > 0 AND $3 > 0",
        id: "id::text",
        title: "name",
        more: "description",
        extra: "'name', name, 'description', description, 'status', status",
        made: None,
        folder: None,
    },
    Entity {
        name: "prompt",
        scope: "llm_prompt",
        // The newest version of each.
        rows: "(SELECT DISTINCT ON (name) name, coalesce(description, '') AS description \
               FROM ai_prompts WHERE team_id = $2 AND archived_at IS NULL \
               ORDER BY name, version DESC) prompts WHERE $1 > 0 AND $3 > 0",
        id: "name",
        title: "name",
        more: "description",
        extra: "'name', name",
        made: None,
        folder: None,
    },
];

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SearchQuery {
    /// All words must be in the name or the description. Without it, what was made last.
    q: Option<String>,
    /// Words that must not be in them.
    not_q: Option<String>,
    /// Names of the kinds to search in, with commas. All without it.
    entities: Option<String>,
    not_entities: Option<String>,
    /// `me`, or a part of a name or address. Several with commas.
    created_by: Option<String>,
    not_created_by: Option<String>,
    /// The path of a folder, or its last part. What lies in folders inside of it counts.
    folder: Option<String>,
    not_folder: Option<String>,
    /// Must be in the name itself.
    name: Option<String>,
    not_name: Option<String>,
    /// How many of each kind.
    limit: Option<usize>,
}

/// The parts between commas.
fn list(text: Option<&String>) -> Vec<&str> {
    let parts = text.into_iter().flat_map(|text| text.split(','));
    parts
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Of members whose name or address has one of these texts. `None` if nothing is asked for.
async fn people(
    context: &Context,
    access: &Access,
    wanted: Option<&String>,
) -> Result<Option<Vec<i64>>, ApiError> {
    let wanted = list(wanted);
    if wanted.is_empty() {
        return Ok(None);
    }
    let mut ids: Vec<i64> = Vec::new();
    let mut names = Vec::new();
    for person in wanted {
        match (person, access.user) {
            ("me", Some(user)) => ids.push(user.0),
            ("me", None) => {}
            (person, _) => names.push(contains(person)),
        }
    }
    let found: Vec<i64> = sqlx::query_scalar(
        "SELECT u.id FROM users u JOIN organization_members m ON m.user_id = u.id
         WHERE m.organization_id = $1 AND (u.name ILIKE ANY($2) OR u.email ILIKE ANY($2))",
    )
    .bind(access.team.organization_id)
    .bind(names)
    .fetch_all(&context.postgres)
    .await?;
    ids.extend(found);
    Ok(Some(ids))
}

/// Patterns for a folder by its path or its last part, with all that is inside of it.
fn folder_patterns(folder: Option<&String>) -> Option<Vec<String>> {
    let folder = folder.map(|folder| folder.trim().trim_matches('/'))?;
    if folder.is_empty() {
        return None;
    }
    let pattern = contains(folder);
    let exact = &pattern[1..pattern.len() - 1];
    Some(vec![
        exact.to_owned(),
        format!("{exact}/%"),
        format!("%/{exact}"),
        format!("%/{exact}/%"),
    ])
}

/// Searches in names and descriptions. The best matches come first.
#[utoipa::path(get, path = "/api/projects/{team_id}/search/", operation_id = "search",
    tag = "search", params(("team_id" = i64, Path), SearchQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn search(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<SearchQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let wanted = list(query.entities.as_ref());
    let unwanted = list(query.not_entities.as_ref());
    let is_wanted = |entity: &&Entity| {
        (wanted.is_empty() || wanted.contains(&entity.name)) && !unwanted.contains(&entity.name)
    };
    let kinds = ENTITIES.iter().filter(is_wanted);
    let (access, kinds) = allowed(&context, &headers, team, kinds, false).await?;
    for (key, text) in [
        ("q", &query.q),
        ("not_q", &query.not_q),
        ("created_by", &query.created_by),
        ("not_created_by", &query.not_created_by),
        ("folder", &query.folder),
        ("not_folder", &query.not_folder),
        ("name", &query.name),
        ("not_name", &query.not_name),
    ] {
        let text = text.as_deref().unwrap_or_default();
        if text.trim().chars().count() > 200 {
            return Err(ApiError::invalid(key, "Too long."));
        }
        if text.contains('\0') {
            return Err(ApiError::invalid(key, "Not a valid text."));
        }
    }
    let text = query.q.as_deref().unwrap_or_default().trim();
    let words = |text: &str| text.split_whitespace().map(contains).collect::<Vec<_>>();
    let without = words(query.not_q.as_deref().unwrap_or_default());
    let by = people(&context, &access, query.created_by.as_ref()).await?;
    let not_by = people(&context, &access, query.not_created_by.as_ref()).await?;
    let limit = query.limit.unwrap_or(LIMIT).clamp(1, MOST);
    let mut found: Vec<(f32, Value)> = Vec::new();
    let mut counts = Map::new();
    for entity in kinds {
        let (name, items) = (entity.name, entity.items());
        // What lies in no folder does not fit any folder.
        let place = format!(
            "coalesce(place.folder, '{}')",
            entity.folder.unwrap_or_default()
        );
        let sql = format!(
            "SELECT (CASE WHEN $5 = '' THEN 1 WHEN lower(item.title) = lower($5) THEN 4
                WHEN item.ref = $5 THEN 4 WHEN item.title ILIKE substr($4, 2) THEN 3
                WHEN item.title ILIKE $4 THEN 2 ELSE 1 END)::float4 AS rank,
                item.ref, item.extra, count(*) OVER ()
             FROM {items} item LEFT JOIN folder_items place
                ON place.project_id = $3 AND place.type = '{name}' AND place.ref = item.ref
             WHERE (item.title || ' ' || item.more ILIKE ALL($6) OR item.ref = $5)
                AND NOT item.title || ' ' || item.more ILIKE ANY($7)
                AND ($8::bigint[] IS NULL OR item.made_by = ANY($8))
                AND ($9::bigint[] IS NULL OR item.made_by <> ALL($9) OR item.made_by IS NULL)
                AND ($10::text[] IS NULL OR {place} ILIKE ANY($10))
                AND ($11::text[] IS NULL OR NOT {place} ILIKE ANY($11))
                AND ($12::text IS NULL OR item.title ILIKE $12)
                AND ($13::text IS NULL OR item.title NOT ILIKE $13)
             ORDER BY rank DESC, CASE WHEN $5 = '' THEN item.made_at END DESC NULLS LAST,
                lower(item.title), item.ref LIMIT $14"
        );
        let in_name = |text: &Option<String>| {
            let text = text.as_deref().map(str::trim);
            text.filter(|text| !text.is_empty()).map(contains)
        };
        let rows: Vec<(f32, String, Value, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(access.owner)
            .bind(access.team.id)
            .bind(access.team.project_id)
            .bind(contains(text))
            .bind(text)
            .bind(words(text))
            .bind(&without)
            .bind(&by)
            .bind(&not_by)
            .bind(folder_patterns(query.folder.as_ref()))
            .bind(folder_patterns(query.not_folder.as_ref()))
            .bind(in_name(&query.name))
            .bind(in_name(&query.not_name))
            .bind(limit as i64)
            .fetch_all(&context.postgres)
            .await?;
        counts.insert(name.into(), rows.first().map_or(0, |row| row.3).into());
        found.extend(rows.into_iter().map(|(rank, id, extra, _)| {
            let row = json!({"type": name, "result_id": id, "extra_fields": extra, "rank": rank});
            (rank, row)
        }));
    }
    // Stable, so kinds stay in their order among equals.
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(limit * 4);
    let results: Vec<_> = found.into_iter().map(|(_, row)| row).collect();
    Ok(Json(json!({"results": results, "counts": counts})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_fits_by_its_path_or_its_last_part() {
        let patterns = |text: &str| folder_patterns(Some(&text.to_owned()));
        assert_eq!(
            patterns(" /Growth/Q1_/ ").unwrap(),
            [
                r"Growth/Q1\_",
                r"Growth/Q1\_/%",
                r"%/Growth/Q1\_",
                r"%/Growth/Q1\_/%"
            ]
        );
        assert_eq!((patterns("/"), folder_patterns(None)), (None, None));
    }

    #[test]
    fn lists_have_no_empty_parts() {
        assert_eq!(list(Some(&" a,, b ,".to_owned())), ["a", "b"]);
        assert_eq!(list(None), [""; 0]);
    }
}
