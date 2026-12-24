//! Creates and changes flags. Every way to change one goes through [`create`] or
//! [`update`]: the API, copies and scheduled changes.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::UserId;
use app_core::teams::Team;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::types::Json;
use sqlx::{PgConnection, Row};
use utoipa::ToSchema;

use crate::record::{Document, Record, columns, log_change};
use crate::sdk::REDACTED;
use crate::store::{Deadline, store};
use crate::{PAYLOAD_PURPOSE, filters, model, turns};

/// As in PostHog.
const MAX_FLAGS: i64 = 2000;
const MAX_KEY: usize = 400;
/// Tags and contexts of one flag.
const MAX_LABELS: usize = 50;

/// What to change. What is absent or null stays as it is.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct FlagChange {
    /// Letters, digits, `-` and `_`.
    pub key: Option<String>,
    /// Description for people.
    pub name: Option<String>,
    /// The given top-level keys replace the stored ones.
    #[schema(value_type = Option<Object>)]
    pub filters: Option<Map<String, Value>>,
    pub active: Option<bool>,
    pub archived: Option<bool>,
    pub deleted: Option<bool>,
    pub ensure_experience_continuity: Option<bool>,
    /// `all`, `client` or `server`.
    pub evaluation_runtime: Option<String>,
    /// `distinct_id` or `device_id`.
    pub bucketing_identifier: Option<String>,
    pub evaluation_contexts: Option<Vec<String>>,
    pub tags: Option<Vec<String>>,
    pub is_remote_configuration: Option<bool>,
    pub has_encrypted_payloads: Option<bool>,
    /// The version that was edited. With `original_flag`, a change that somebody
    /// else made in between is not overwritten.
    pub version: Option<i32>,
    /// The flag as it was before the edit.
    #[schema(value_type = Option<Object>)]
    pub original_flag: Option<Map<String, Value>>,
}

fn invalid(code: &'static str, attr: Option<&str>, detail: impl Into<String>) -> ApiError {
    ApiError::Invalid {
        code,
        detail: detail.into(),
        attr: attr.map(str::to_owned),
    }
}

fn refused(detail: impl Into<String>) -> ApiError {
    invalid("invalid_input", None, detail)
}

/// Trimmed, in lower case, sorted, and each only once.
fn labels(names: Vec<String>, attr: &str) -> Result<Vec<String>, ApiError> {
    let names = names.iter().map(|name| name.trim().to_lowercase());
    let mut names: Vec<String> = names.filter(|name| !name.is_empty()).collect();
    names.sort();
    names.dedup();
    if names.len() > MAX_LABELS || names.iter().any(|name| name.chars().count() > 255) {
        let detail = format!("At most {MAX_LABELS} names with at most 255 characters each.");
        return Err(ApiError::invalid(attr, detail));
    }
    Ok(names)
}

fn one_of(value: String, choices: &[&str], attr: &str) -> Result<String, ApiError> {
    match choices.contains(&value.as_str()) {
        true => Ok(value),
        false => Err(ApiError::invalid(
            attr,
            format!("\"{value}\" is not a valid choice."),
        )),
    }
}

fn check_key(key: &str) -> Result<(), ApiError> {
    if key.is_empty() {
        return Err(invalid(
            "blank",
            Some("key"),
            "This field may not be blank.",
        ));
    }
    if key.len() > MAX_KEY {
        let detail = format!("Ensure this field has no more than {MAX_KEY} characters.");
        return Err(invalid("max_length", Some("key"), detail));
    }
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
    if !key.bytes().all(allowed) {
        let detail = "Only letters, numbers, hyphens (-) & underscores (_) are allowed.";
        return Err(invalid("invalid_key", Some("key"), detail));
    }
    Ok(())
}

/// Only one change of a team's flags at a time. They refer to each other, so a
/// check of one flag is about others too.
async fn lock(connection: &mut PgConnection, team: &Team) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('feature_flags', $1))")
        .bind(team.id)
        .execute(connection)
        .await?;
    Ok(())
}

/// The flag, which nobody else changes until the transaction ends.
pub async fn lock_flag(
    connection: &mut PgConnection,
    team: &Team,
    id: i64,
) -> Result<Record, ApiError> {
    lock(connection, team).await?;
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        " FROM feature_flags WHERE team_id = $1 AND id = $2 FOR UPDATE"
    );
    let flag = sqlx::query_as(FIND)
        .bind(team.id)
        .bind(id)
        .fetch_optional(connection)
        .await?;
    flag.ok_or(ApiError::NotFound)
}

/// The caller commits, and then calls `store().changed`.
pub async fn create(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    change: FlagChange,
) -> Result<Record, ApiError> {
    let Some(key) = &change.key else {
        return Err(invalid("required", Some("key"), "This field is required."));
    };
    check_key(key)?;
    lock(connection, team).await?;
    let count = "SELECT count(*) FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL";
    let count: i64 = sqlx::query_scalar(count)
        .bind(team.id)
        .fetch_one(&mut *connection)
        .await?;
    if count >= MAX_FLAGS {
        let detail = format!(
            "Maximum of {MAX_FLAGS} feature flags allowed per team. Please delete unused flags."
        );
        return Err(refused(detail));
    }
    let now = chrono::Utc::now();
    let blank = Record {
        id: 0,
        team_id: team.id.0,
        key: String::new(),
        name: String::new(),
        filters: json!({}),
        active: true,
        ensure_experience_continuity: false,
        evaluation_runtime: "all".into(),
        bucketing_identifier: "distinct_id".into(),
        is_remote_configuration: false,
        has_encrypted_payloads: false,
        evaluation_contexts: vec![],
        tags: vec![],
        version: 0,
        created_at: now,
        updated_at: now,
        archived: false,
        deleted: false,
        created_by: None,
        features: vec![],
        experiments: json!([]),
        surveys: vec![],
    };
    let change = FlagChange {
        deleted: None,
        filters: Some(change.filters.unwrap_or_default()),
        ..change
    };
    let next = Edit::new(connection, context, team, blank, true)
        .await?
        .apply(change)
        .await?;
    const INSERT: &str = concat!(
        "INSERT INTO feature_flags (team_id, key, name, filters, active, ",
        "ensure_experience_continuity, evaluation_runtime, bucketing_identifier, ",
        "is_remote_configuration, has_encrypted_payloads, evaluation_contexts, tags, archived_at, ",
        "created_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, ",
        "CASE WHEN $13 THEN now() END, $14) RETURNING ",
        columns!()
    );
    let created = bind(
        sqlx::query_as(INSERT).bind(team.id),
        &next,
        Some(&next.filters),
    )
    .bind(user);
    let created: Record = created.fetch_one(&mut *connection).await.map_err(taken)?;
    log_change(connection, team, user, None, &created).await?;
    Ok(created)
}

/// As [`create`]. Deleted flags can be changed too, so that they can be restored.
pub async fn update(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    id: i64,
    change: FlagChange,
) -> Result<Record, ApiError> {
    let current = lock_flag(connection, team, id).await?;
    let change = without_conflicts(change, &current)?;
    if let Some(key) = change.key.as_ref().filter(|key| **key != current.key) {
        check_key(key)?;
    }
    let edit = Edit::new(connection, context, team, current.clone(), false).await?;
    let next = edit.apply(change).await?;
    const UPDATE: &str = concat!(
        "UPDATE feature_flags SET key = $2, name = $3, filters = coalesce($4, filters), active = $5, ",
        "ensure_experience_continuity = $6, evaluation_runtime = $7, bucketing_identifier = $8, ",
        "is_remote_configuration = $9, has_encrypted_payloads = $10, evaluation_contexts = $11, ",
        "tags = $12, archived_at = CASE WHEN $13 THEN coalesce(archived_at, now()) END, ",
        "deleted_at = CASE WHEN $14 THEN coalesce(deleted_at, now()) END, ",
        "version = version + 1, updated_at = now() WHERE team_id = $1 AND id = $15 RETURNING ",
        columns!()
    );
    // What cannot be read stays as it is until somebody replaces it.
    let new_filters = Some(&next.filters).filter(|new| **new != current.filters);
    let updated = bind(sqlx::query_as(UPDATE).bind(team.id), &next, new_filters)
        .bind(next.deleted)
        .bind(id);
    let updated: Record = updated.fetch_one(&mut *connection).await.map_err(taken)?;
    log_change(connection, team, user, Some(&current), &updated).await?;
    Ok(updated)
}

type Query<'q> = sqlx::query::QueryAs<'q, sqlx::Postgres, Record, sqlx::postgres::PgArguments>;

/// `$2` to `$13`.
fn bind<'q>(query: Query<'q>, flag: &'q Record, filters: Option<&'q Value>) -> Query<'q> {
    query
        .bind(&flag.key)
        .bind(&flag.name)
        .bind(filters)
        .bind(flag.active)
        .bind(flag.ensure_experience_continuity)
        .bind(&flag.evaluation_runtime)
        .bind(&flag.bucketing_identifier)
        .bind(flag.is_remote_configuration)
        .bind(flag.has_encrypted_payloads)
        .bind(&flag.evaluation_contexts)
        .bind(&flag.tags)
        .bind(flag.archived)
}

fn taken(error: sqlx::Error) -> ApiError {
    let constraint = error
        .as_database_error()
        .and_then(|error| error.constraint());
    match constraint {
        Some("feature_flags_key") => invalid(
            "unique",
            Some("key"),
            "There is already a feature flag with this key.",
        ),
        _ => error.into(),
    }
}

/// Whether two values of a field mean the same. Lists of names have no order.
fn same(field: &str, a: &Value, b: &Value) -> bool {
    let comparable = |value: &Value| match value {
        Value::Array(names) if matches!(field, "tags" | "evaluation_contexts") => {
            let names = names
                .iter()
                .filter_map(Value::as_str)
                .map(|name| name.trim().to_lowercase());
            let mut names: Vec<String> = names.collect();
            names.sort();
            names.dedup();
            json!(names)
        }
        Value::Object(filters) if field == "filters" => {
            filters::check(filters, Some(value)).unwrap_or_else(|_| value.clone())
        }
        other => other.clone(),
    };
    a == b || comparable(a) == comparable(b)
}

/// For an edit of an older version: fails if it changes what somebody else
/// changed, and leaves out what it does not change.
fn without_conflicts(change: FlagChange, current: &Record) -> Result<FlagChange, ApiError> {
    let is_stale = change
        .version
        .is_some_and(|version| version != current.version);
    let Some(original) = change.original_flag.as_ref().filter(|_| is_stale) else {
        return Ok(change);
    };
    let stored = current.fields();
    let unchanged = |field: &str, new: Option<Value>| -> Result<bool, ApiError> {
        let (Some(new), Some(original)) = (new, original.get(field)) else {
            return Ok(false);
        };
        if same(field, &new, original) {
            return Ok(true);
        }
        let stored = &stored[field];
        if !same(field, original, stored) && !same(field, &new, stored) {
            let detail = "This feature flag changed since you started editing it. \
                          Load the latest version and save again.";
            return Err(ApiError::Conflict(detail.into()));
        }
        Ok(false)
    };
    let mut result = change.clone();
    macro_rules! compare {
        ($($field:ident)*) => {
            $(if unchanged(stringify!($field), change.$field.as_ref().map(|new| json!(new)))? {
                result.$field = None;
            })*
        };
    }
    compare!(key name filters active archived deleted ensure_experience_continuity
             evaluation_runtime bucketing_identifier evaluation_contexts tags
             is_remote_configuration has_encrypted_payloads);
    Ok(result)
}

/// Another flag of the team, as far as dependencies need it.
struct Other {
    key: String,
    active: bool,
    runtime: String,
    depends_on: Vec<i64>,
}

fn dependencies(filters: &Value) -> impl Iterator<Item = (&str, Option<i64>)> {
    let flags = filters::properties(filters).filter(|property| property["type"] == "flag");
    flags.map(|property| {
        let key = property["key"].as_str().unwrap_or_default();
        (key, key.parse::<i32>().ok().map(i64::from))
    })
}

struct Edit<'a> {
    connection: &'a mut PgConnection,
    context: &'a Context,
    team: &'a Team,
    current: Record,
    is_new: bool,
    /// By id, without the flag itself.
    others: BTreeMap<i64, Other>,
}

impl<'a> Edit<'a> {
    async fn new(
        connection: &'a mut PgConnection,
        context: &'a Context,
        team: &'a Team,
        current: Record,
        is_new: bool,
    ) -> Result<Self, ApiError> {
        let rows = sqlx::query(
            "SELECT id, key, active, evaluation_runtime, jsonb_path_query_array(filters, \
             '$.groups[*].properties[*] ? (@.type == \"flag\").key \
             ? (@.type() == \"string\")') AS flags \
             FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL AND id <> $2",
        );
        let rows = rows
            .bind(team.id)
            .bind(current.id)
            .fetch_all(&mut *connection)
            .await?;
        let mut others = BTreeMap::new();
        for row in rows {
            let flags: Vec<String> = row.try_get::<Json<_>, _>("flags")?.0;
            let id = |key: &String| key.parse::<i32>().ok().map(i64::from);
            let other = Other {
                key: row.try_get("key")?,
                active: row.try_get("active")?,
                runtime: row.try_get("evaluation_runtime")?,
                depends_on: flags.iter().filter_map(id).collect(),
            };
            others.insert(row.try_get("id")?, other);
        }
        Ok(Self {
            connection,
            context,
            team,
            current,
            is_new,
            others,
        })
    }

    async fn apply(mut self, change: FlagChange) -> Result<Record, ApiError> {
        let current = &self.current;
        let mut next = current.clone();
        // The stored payloads come back at the end.
        next.filters = current.visible_filters();
        next.key = change.key.unwrap_or(next.key);
        next.name = change.name.unwrap_or(next.name);
        next.active = change.active.unwrap_or(next.active);
        next.archived = change.archived.unwrap_or(next.archived);
        next.deleted = change.deleted.unwrap_or(next.deleted);
        next.is_remote_configuration = change
            .is_remote_configuration
            .unwrap_or(next.is_remote_configuration);
        next.has_encrypted_payloads = change
            .has_encrypted_payloads
            .unwrap_or(next.has_encrypted_payloads);
        next.ensure_experience_continuity = change
            .ensure_experience_continuity
            .unwrap_or(next.ensure_experience_continuity);
        if let Some(runtime) = change.evaluation_runtime {
            let choices = ["server", "client", "all"];
            next.evaluation_runtime = one_of(runtime, &choices, "evaluation_runtime")?;
        }
        if let Some(bucketing) = change.bucketing_identifier {
            let choices = ["distinct_id", "device_id"];
            next.bucketing_identifier = one_of(bucketing, &choices, "bucketing_identifier")?;
        }
        if let Some(names) = change.evaluation_contexts {
            next.evaluation_contexts = labels(names, "evaluation_contexts")?;
        }
        if let Some(names) = change.tags {
            next.tags = labels(names, "tags")?;
        }

        if next.deleted && !current.deleted && !current.features.is_empty() {
            return Err(refused(
                "Cannot delete a feature flag that is in use with early access features. \
                 Please delete the early access feature before deleting the flag.",
            ));
        }
        if next.archived && next.active {
            return Err(refused(match change.archived {
                Some(true) => {
                    "Cannot archive an enabled feature flag. Disable it first, or send \
                     active: false in the same request."
                }
                _ => "Cannot enable an archived feature flag. Unarchive it first.",
            }));
        }
        if next.has_encrypted_payloads && !next.is_remote_configuration {
            let detail = "Encrypted payloads require the flag to be a remote configuration.";
            return Err(refused(detail));
        }
        let persists = |flag: &Record| {
            flag.ensure_experience_continuity && flag.bucketing_identifier == "device_id"
        };
        if persists(&next) && !persists(current) {
            let detail = "Cannot enable 'persist across authentication steps' when using device \
                          ID bucketing. These features are incompatible.";
            return Err(refused(detail));
        }

        // Without any key there is nothing to change, as in PostHog.
        let filters = change
            .filters
            .filter(|filters| self.is_new || !filters.is_empty());
        let has_new_filters = filters.is_some();
        if let Some(filters) = filters {
            let stored = next.filters.clone();
            filters::check_reserved(&filters, &stored)?;
            let mut merged = stored.as_object().cloned().unwrap_or_default();
            merged.extend(filters);
            next.filters = filters::check_apart(merged, Some(stored)).await?;
            if self.is_new && next.is_remote_configuration {
                serve_to_everybody(&mut next.filters);
            }
            if self.is_new && next.filters["groups"].as_array().is_none_or(Vec::is_empty) {
                let detail = "Feature flags must have at least one condition set (group).";
                return Err(ApiError::invalid("filters", detail));
            }
            self.check_dependencies(&next)?;
        }
        self.check_patterns(&next).await?;
        self.check_state(&next, has_new_filters)?;
        self.check_runtime(&next)?;
        // A restored or enabled flag must not refer to a cohort that is gone.
        let returns =
            (next.active && !self.current.active) || (self.current.deleted && !next.deleted);
        if has_new_filters || returns {
            self.check_cohorts(&next.filters).await?;
        }
        self.store_payloads(&mut next)?;
        Ok(next)
    }

    /// The patterns of all enabled flags must fit into memory, or some would fail. The
    /// API refuses that when somebody adds patterns or enables a flag that has them.
    async fn check_patterns(&self, next: &Record) -> Result<(), ApiError> {
        let evaluated = |flag: &Record| match flag {
            Record {
                active: true,
                deleted: false,
                has_encrypted_payloads: false,
                ..
            } => flag.filters.clone(),
            _ => json!({}),
        };
        let (before, after) = (evaluated(&self.current), evaluated(next));
        if filters::patterns(&after).is_subset(&filters::patterns(&before)) {
            return Ok(());
        }
        let turn = turns::check(turns::are_large([&before, &after])).await?;
        let sizes = move || {
            let _turn = turn;
            (model::pattern_bytes(&before), model::pattern_bytes(&after))
        };
        let sizes = tokio::task::spawn_blocking(sizes).await;
        let (before, after) = sizes.map_err(ApiError::internal)?;
        let definitions = store()
            .definitions(self.context, self.team, Deadline::default())
            .await?;
        let others = definitions
            .pattern_bytes
            .saturating_sub(before.unwrap_or_default());
        match after {
            Some(after) if others + after <= model::MAX_TEAM_PATTERNS => Ok(()),
            _ => {
                let detail = "The regex patterns of this project's enabled flags need too much \
                              memory. Use shorter patterns, or disable flags that nobody needs.";
                Err(ApiError::invalid("filters", detail))
            }
        }
    }

    /// The flags it depends on exist, are enabled, and do not depend on it.
    fn check_dependencies(&self, next: &Record) -> Result<(), ApiError> {
        let fail = |detail: String| Err(ApiError::invalid("filters", detail));
        let mut found = Vec::new();
        for (text, id) in dependencies(&next.filters) {
            let Some(id) = id else {
                return fail(format!(
                    "Flag dependencies must reference flag IDs (integers), not flag keys. \
                     Invalid reference: '{text}'"
                ));
            };
            if id == self.current.id && !self.is_new {
                return fail(format!(
                    "Feature flag '{}' cannot depend on itself",
                    next.key
                ));
            }
            let Some(other) = self.others.get(&id) else {
                return fail(format!(
                    "Flag dependency references non-existent flag with ID {id}"
                ));
            };
            if !other.active {
                return fail(format!(
                    "Cannot create dependency on disabled flag '{}' (ID: {id}). Flag dependencies \
                     must reference active flags only.",
                    other.key
                ));
            }
            found.push(id);
        }
        // The shortest way from one of them back to this flag.
        let mut reached_from: HashMap<i64, Option<i64>> =
            found.iter().map(|id| (*id, None)).collect();
        let mut pending = VecDeque::from(found);
        while let Some(id) = pending.pop_front() {
            let depends_on = self
                .others
                .get(&id)
                .map_or(&[][..], |other| &other.depends_on);
            if depends_on.contains(&self.current.id) {
                let mut keys = vec![next.key.as_str()];
                let mut step = Some(id);
                while let Some(id) = step {
                    keys.push(&self.others[&id].key);
                    step = reached_from[&id];
                }
                keys.push(&next.key);
                keys.reverse();
                return fail(format!(
                    "Circular dependency detected: {}",
                    keys.join(" → ")
                ));
            }
            for &dependency in depends_on {
                reached_from.entry(dependency).or_insert_with(|| {
                    pending.push_back(dependency);
                    Some(id)
                });
            }
        }
        Ok(())
    }

    /// The enabled flags that depend on this one.
    fn dependents(&self) -> impl Iterator<Item = (&i64, &Other)> {
        let id = self.current.id;
        self.others
            .iter()
            .filter(move |(_, other)| other.active && other.depends_on.contains(&id))
    }

    fn check_state(&self, next: &Record, has_new_filters: bool) -> Result<(), ApiError> {
        let current = &self.current;
        let action = match () {
            () if self.is_new => None,
            () if next.deleted && !current.deleted => Some("delete"),
            () if !next.active && current.active => Some("disable"),
            () => None,
        };
        if let Some(action) = action {
            let mut dependents: Vec<_> = self.dependents().collect();
            if !dependents.is_empty() {
                dependents.sort_by_key(|(_, other)| &other.key);
                return Err(refused(format!(
                    "Cannot {action} this feature flag because other flags depend on it: {}. \
                     Please update or disable the dependent flags first.",
                    describe(&dependents)
                )));
            }
        }
        // Their results need the flag as it is.
        if let Some(running) = current.running_experiments() {
            if action == Some("delete") {
                return Err(refused(format!(
                    "Cannot delete a feature flag that is linked to running experiment(s): \
                     {running}. Please stop the experiment(s) before deleting the flag."
                )));
            }
            let kept = variant_keys(&next.filters);
            let mut removed = variant_keys(&current.filters);
            removed.retain(|key| !kept.contains(key));
            if !removed.is_empty() {
                return Err(ApiError::invalid(
                    "filters",
                    format!(
                        "Cannot remove variant(s) '{}' from a feature flag that is linked to \
                         running experiment(s): {running}. Please stop the experiment(s) before \
                         removing variants.",
                        removed.join("', '")
                    ),
                ));
            }
        }
        let is_live = |flag: &Record| flag.active && !flag.deleted;
        if !self.is_new && !has_new_filters && is_live(next) && !is_live(current) {
            let needed: HashSet<i64> = dependencies(&next.filters)
                .filter_map(|(_, id)| id)
                .collect();
            if let Some(id) = needed.iter().find(|id| !self.others.contains_key(id)) {
                let detail = format!("Flag dependency references non-existent flag with ID {id}");
                return Err(ApiError::invalid("filters", detail));
            }
            let disabled = self
                .others
                .iter()
                .filter(|(id, other)| needed.contains(id) && !other.active);
            let mut disabled: Vec<_> = disabled.collect();
            if !disabled.is_empty() {
                disabled.sort_by_key(|(_, other)| &other.key);
                return Err(refused(format!(
                    "Cannot enable this feature flag because it depends on disabled flags: {}. \
                     Please enable the dependency flags first.",
                    describe(&disabled)
                )));
            }
            // A flag that was deleted can come back into a circle.
            self.check_dependencies(next)?;
        }
        Ok(())
    }

    /// Where a dependency is not evaluated it counts as false, so it has to be
    /// evaluated wherever the flag is.
    fn check_runtime(&self, next: &Record) -> Result<(), ApiError> {
        let current = &self.current;
        let (runtime, before) = (&next.evaluation_runtime, &current.evaluation_runtime);
        let changed = !self.is_new && runtime != before;
        let supports =
            |dependent: &str, dependency: &str| dependency == "all" || dependency == dependent;
        if changed {
            let broken = self
                .dependents()
                .filter(|(_, other)| !supports(&other.runtime, runtime));
            let broken = broken.count();
            if broken > 0 {
                let detail = format!(
                    "Cannot make this flag evaluate {} because {broken} flag(s) that evaluate \
                     elsewhere depend on it. Remove the dependency from those flags, or set this \
                     flag to evaluate {}.",
                    describe_runtime(runtime),
                    describe_runtime("all")
                );
                let code = "dependency_runtime_mismatch";
                return Err(invalid(code, Some("evaluation_runtime"), detail));
            }
        }
        let ids = |filters| {
            dependencies(filters)
                .filter_map(|(_, id)| id)
                .collect::<HashSet<_>>()
        };
        let stored = ids(&current.filters);
        let check_all = next.active && (changed || !current.active || current.deleted);
        for id in ids(&next.filters) {
            let Some(other) = self.others.get(&id) else {
                continue;
            };
            let is_new = !stored.contains(&id);
            if !(is_new || check_all) || supports(runtime, &other.runtime) {
                continue;
            }
            let theirs = describe_runtime(&other.runtime);
            let detail = format!(
                "Cannot depend on flag (ID: {id}) because it evaluates {theirs} and this flag \
                 evaluates {}. Where flag {id} doesn't evaluate, this flag reads it as false. Set \
                 flag {id} to evaluate {}, or set this flag to evaluate {theirs}.",
                describe_runtime(runtime),
                describe_runtime("all"),
            );
            let attr = match () {
                () if is_new => "filters",
                () if changed => "evaluation_runtime",
                () => "active",
            };
            return Err(invalid("dependency_runtime_mismatch", Some(attr), detail));
        }
        Ok(())
    }

    /// The cohorts exist, and can be answered without events.
    async fn check_cohorts(&mut self, filters: &Value) -> Result<(), ApiError> {
        let used = filters::properties(filters).filter(|property| property["type"] == "cohort");
        let used: Vec<&Value> = used.map(|property| &property["value"]).collect();
        if used.is_empty() {
            return Ok(());
        }
        let rows = sqlx::query(
            "SELECT id, name, is_static, deleted_at IS NOT NULL AS deleted \
             FROM cohorts WHERE project_id = $1",
        );
        let rows = rows
            .bind(self.team.project_id)
            .fetch_all(&mut *self.connection)
            .await?;
        let mut cohorts = HashMap::new();
        for row in &rows {
            let name: String = row.try_get("name")?;
            let is_static: bool = row.try_get("is_static")?;
            let deleted: bool = row.try_get("deleted")?;
            cohorts.insert(row.try_get::<i64, _>("id")?, (name, is_static, deleted));
        }
        let fail = |code, detail| Err(invalid(code, Some("filters"), detail));
        let mut pending = Vec::new();
        for value in used {
            let id = model::cohort_id(value);
            let Some((id, (name, _, deleted))) = id.and_then(|id| Some((id, cohorts.get(&id)?)))
            else {
                let shown = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                let detail = format!("Cohort with id {shown} does not exist");
                return fail("cohort_does_not_exist", detail);
            };
            if *deleted {
                let detail = format!(
                    "Cohort '{name}' has been deleted. Choose another cohort, or remove this condition."
                );
                return fail("cohort_does_not_exist", detail);
            }
            pending.push(id);
        }
        let mut seen: HashSet<i64> = pending.iter().copied().collect();
        let mut pending: Vec<i64> = seen.iter().copied().collect();
        // One after the other, as all of them can take much memory.
        while let Some(id) = pending.pop() {
            let Some((name, false, _)) = cohorts.get(&id) else {
                continue;
            };
            let filters = "SELECT filters FROM cohorts WHERE project_id = $1 AND id = $2";
            let filters: Option<Document> = sqlx::query_scalar(filters)
                .bind(self.team.project_id)
                .bind(id)
                .fetch_optional(&mut *self.connection)
                .await?;
            let Some(Document(filters)) = filters else {
                continue;
            };
            if model::has_behavioral_filter(&filters) {
                let detail = format!(
                    "Cohort '{name}' has an event-based condition and cannot be used in feature flags."
                );
                return fail("behavioral_cohort_found", detail);
            }
            let referenced = model::referenced_cohorts(&filters);
            pending.extend(referenced.into_iter().filter(|id| seen.insert(*id)));
        }
        Ok(())
    }

    /// Encrypts new payloads, and puts the stored ones back where the caller sent
    /// what stands for them.
    fn store_payloads(&self, next: &mut Record) -> Result<(), ApiError> {
        let (current, encrypt) = (&self.current, next.has_encrypted_payloads);
        if !encrypt && !current.has_encrypted_payloads {
            return Ok(());
        }
        let Some(Value::Object(payloads)) = next.filters.get_mut("payloads") else {
            return Ok(());
        };
        for (key, payload) in payloads {
            if *payload == REDACTED {
                let stored = current.filters["payloads"].get(key);
                match stored.filter(|_| encrypt && current.has_encrypted_payloads) {
                    Some(stored) => *payload = stored.clone(),
                    None => {
                        let detail = "Send the payload itself. The encrypted one is not shown.";
                        return Err(ApiError::invalid("filters", detail));
                    }
                }
            } else if encrypt {
                let plain = payload.as_str().unwrap_or_default();
                *payload = self
                    .context
                    .secrets
                    .seal_text(PAYLOAD_PURPOSE, plain)
                    .into();
            }
        }
        Ok(())
    }
}

fn variant_keys(filters: &Value) -> Vec<&str> {
    let variants = filters["multivariate"]["variants"].as_array();
    let keys = variants.into_iter().flatten();
    keys.filter_map(|variant| variant["key"].as_str()).collect()
}

/// Remote configuration is for everybody unless its conditions say otherwise.
fn serve_to_everybody(filters: &mut Value) {
    let Some(Value::Array(conditions)) = filters.get_mut("groups") else {
        return;
    };
    if conditions.is_empty() {
        conditions.push(json!({
            "properties": [], "rollout_percentage": 100, "variant": null,
            "aggregation_group_type_index": null,
        }));
    }
    for condition in conditions {
        if condition["rollout_percentage"].as_f64().unwrap_or(0.0) == 0.0 {
            condition["rollout_percentage"] = json!(100);
        }
    }
}

fn describe(flags: &[(&i64, &Other)]) -> String {
    let names = flags
        .iter()
        .take(5)
        .map(|(id, other)| format!("{} (ID: {id})", other.key));
    let mut names: Vec<String> = names.collect();
    if flags.len() > 5 {
        names.push(format!("and {} more", flags.len() - 5));
    }
    names.join(", ")
}

fn describe_runtime(runtime: &str) -> &'static str {
    match runtime {
        "client" => "client-side only",
        "server" => "server-side only",
        _ => "on both client and server",
    }
}
