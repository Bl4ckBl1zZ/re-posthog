//! Changes of many flags. Each one is a change of its own, with all checks: one that cannot be
//! changed does not hold up the others, and the answer says why.

use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::ApiError;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::api::{Input, Params, access};
use crate::edit::{self, FlagChange};
use crate::record::Record;
use crate::store::store;

const TAG: &str = "feature_flags";
const MOST: usize = 500;

#[derive(Debug, Deserialize, ToSchema)]
pub struct ManyFlags {
    /// Between 1 and 500.
    ids: Vec<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Changed {
    id: i64,
    key: String,
    #[serde(skip)]
    tags: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NotChanged {
    id: i64,
    /// None if there is no such flag.
    key: Option<String>,
    reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FlagsChanged)]
pub struct ManyChanged {
    changed: Vec<Changed>,
    failed: Vec<NotChanged>,
}

/// As in PostHog.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlagsDeleted {
    deleted: Vec<Changed>,
    errors: Vec<NotChanged>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaggedFlag {
    id: i64,
    key: String,
    /// All that it has now.
    tags: Vec<String>,
}

/// As in PostHog.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlagsTagged {
    updated: Vec<TaggedFlag>,
    skipped: Vec<NotChanged>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlagTagAction {
    Add,
    Remove,
    /// These instead of all others.
    Set,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ManyFlagTags {
    /// Between 1 and 500.
    ids: Vec<i64>,
    action: FlagTagAction,
    tags: Vec<String>,
}

/// `change` makes the change of one flag, `None` if there is nothing to change, or says why it
/// cannot be.
async fn each(
    context: &Context,
    access: &TeamAccess,
    mut ids: Vec<i64>,
    change: impl Fn(&Record) -> Result<Option<FlagChange>, String>,
) -> Result<ManyChanged, ApiError> {
    if ids.is_empty() || ids.len() > MOST {
        let detail = format!("Between 1 and {MOST} ids are needed.");
        return Err(ApiError::invalid("ids", detail));
    }
    ids.sort_unstable();
    ids.dedup();
    let team = &access.team;
    let mut result = ManyChanged {
        changed: vec![],
        failed: vec![],
    };
    for id in ids {
        let mut transaction = context.postgres.begin().await?;
        let flag = match edit::lock_flag(&mut transaction, team, id).await {
            Ok(flag) if !flag.deleted => flag,
            Ok(_) | Err(ApiError::NotFound) => {
                let reason = "There is no such flag.".into();
                let key = None;
                result.failed.push(NotChanged { id, key, reason });
                continue;
            }
            Err(error) => return Err(error),
        };
        let key = flag.key.clone();
        let done = match change(&flag) {
            Ok(None) => Ok(flag.tags),
            Ok(Some(change)) => {
                let user = access.user_id;
                let done = edit::update(&mut transaction, context, team, user, id, change).await;
                match done {
                    Ok(flag) => {
                        transaction.commit().await?;
                        Ok(flag.tags)
                    }
                    Err(error @ (ApiError::Invalid { .. } | ApiError::Conflict(_))) => {
                        Err(error.to_string())
                    }
                    Err(error) => return Err(error),
                }
            }
            Err(reason) => Err(reason),
        };
        match done {
            Ok(tags) => result.changed.push(Changed { id, key, tags }),
            Err(reason) => {
                let key = Some(key);
                result.failed.push(NotChanged { id, key, reason });
            }
        }
        store().changed(team.id);
    }
    Ok(result)
}

/// Changes the tags of many flags.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/bulk_update_tags",
    operation_id = "bulkUpdateFeatureFlagTags", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ManyFlagTags, responses((status = 200, body = FlagsTagged)))]
pub async fn update_tags(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(request): Input<ManyFlagTags>,
) -> Result<Json<FlagsTagged>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let given = request.tags.iter().map(|tag| tag.trim().to_lowercase());
    let given: Vec<String> = given.filter(|tag| !tag.is_empty()).collect();
    if given.is_empty() && request.action != FlagTagAction::Set {
        let detail = "tags must not be empty for this action.";
        return Err(ApiError::invalid("tags", detail));
    }
    let change = |flag: &Record| {
        let mut tags = match request.action {
            FlagTagAction::Set => given.clone(),
            FlagTagAction::Add => flag.tags.iter().chain(&given).cloned().collect(),
            FlagTagAction::Remove => {
                let mut tags = flag.tags.clone();
                tags.retain(|tag| !given.contains(tag));
                tags
            }
        };
        tags.sort();
        tags.dedup();
        Ok((tags != flag.tags).then(|| FlagChange {
            tags: Some(tags),
            ..FlagChange::default()
        }))
    };
    let done = each(&context, &access, request.ids, change).await?;
    let updated = done.changed.into_iter();
    let updated = updated.map(|Changed { id, key, tags }| TaggedFlag { id, key, tags });
    Ok(Json(FlagsTagged {
        updated: updated.collect(),
        skipped: done.failed,
    }))
}

/// Archives many flags. Those that are enabled are disabled with it.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/bulk_archive",
    operation_id = "bulkArchiveFeatureFlags", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ManyFlags, responses((status = 200, body = ManyChanged)))]
pub async fn archive(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(request): Input<ManyFlags>,
) -> Result<Json<ManyChanged>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let change = |flag: &Record| {
        if let Some(running) = flag.running_experiments() {
            return Err(format!("It is linked to running experiment(s): {running}."));
        }
        Ok((!flag.archived).then(|| FlagChange {
            active: Some(false),
            archived: Some(true),
            ..FlagChange::default()
        }))
    };
    each(&context, &access, request.ids, change).await.map(Json)
}

/// Deletes many flags. They can be restored one by one.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/bulk_delete",
    operation_id = "bulkDeleteFeatureFlags", tag = TAG, params(("team_id" = i64, Path)),
    request_body = ManyFlags, responses((status = 200, body = FlagsDeleted)))]
pub async fn delete(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(request): Input<ManyFlags>,
) -> Result<Json<FlagsDeleted>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let change = |flag: &Record| {
        if !flag.surveys.is_empty() {
            let names = flag.surveys.iter().filter_map(|one| one["name"].as_str());
            let names = names.collect::<Vec<_>>().join(", ");
            return Err(format!("It decides who sees survey(s): {names}."));
        }
        Ok(Some(FlagChange {
            deleted: Some(true),
            ..FlagChange::default()
        }))
    };
    let done = each(&context, &access, request.ids, change).await?;
    Ok(Json(FlagsDeleted {
        deleted: done.changed,
        errors: done.failed,
    }))
}
