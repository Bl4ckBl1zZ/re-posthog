//! What rows of many tables need, read once.

use std::collections::{BTreeMap, BTreeSet};

use app_core::secrets::Secrets;
use chrono::{DateTime, Utc};

use super::CopyError;
use super::access::{self, Project};
use super::row::Old;
use crate::check::Ctx;
use crate::check::accounts::default_mode;
use crate::convert::OldForms;
use crate::crypto::KeyRing;

pub struct Team {
    pub project: i64,
    pub organisation: String,
}

/// Of PostHog's access control. Here they only matter as assignees.
pub struct Role {
    pub name: String,
    /// Those who can log in.
    pub members: Vec<i64>,
}

pub struct Env {
    pub now: DateTime<Utc>,
    pub secrets: Secrets,
    pub payload_keys: KeyRing,
    /// For encrypted columns.
    pub field_keys: KeyRing,
    pub teams: BTreeMap<i64, Team>,
    pub access: BTreeMap<i64, Project>,
    /// How filters see persons in environments that do not say it.
    pub person_mode: &'static str,
    /// Organisations and environments that are being deleted at the source.
    pub leaving: BTreeSet<String>,
    pub deleted_teams: BTreeSet<i64>,
    pub roles: BTreeMap<String, Role>,
    /// Organisations that have public links turned off.
    pub no_links: BTreeSet<String>,
    /// Hashes of secret tokens that were taken back.
    pub revoked: BTreeSet<String>,
    pub tags: BTreeMap<String, String>,
    pub contexts: BTreeMap<String, String>,
    /// Old forms of flags that the source still reads.
    pub old_flags: OldForms,
    /// Number and model name.
    pub content_types: BTreeMap<i64, String>,
}

/// A whole table that is small in every PostHog. Larger answers are an error.
async fn whole(ctx: &Ctx<'_>, table: &str) -> Result<Vec<Old>, CopyError> {
    if !ctx.has_table(table) {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT to_jsonb(t)::text FROM {} t",
        crate::source::ident(table)
    );
    let rows: Vec<(String,)> = ctx.pg(table, sql).all().await?;
    Ok(rows
        .iter()
        .filter_map(|(text,)| Some(Old::read(text)?.0))
        .collect())
}

fn names(rows: &[Old], name: &str) -> BTreeMap<String, String> {
    let list = rows
        .iter()
        .filter_map(|row| Some((row.id("id"), row.text(name)?.to_owned())));
    list.collect()
}

impl Env {
    pub async fn read(ctx: &Ctx<'_>, secret_key: &str) -> Result<Self, CopyError> {
        let secrets = Secrets::new(secret_key)
            .map_err(|_| CopyError::Stop("SECRET_KEY cannot be used".into()))?;
        let access = access::read(ctx).await?;
        let project = if ctx.schema.has("posthog_team", "project_id") {
            "project_id"
        } else {
            "id"
        };
        let sql = format!(
            "SELECT id::bigint, {project}::bigint, organization_id::text FROM posthog_team"
        );
        let teams: Vec<(i64, i64, String)> = ctx.pg("posthog_team", sql).all().await?;
        let teams = teams.into_iter().map(|(id, project, organisation)| {
            let team = Team {
                project,
                organisation,
            };
            (id, team)
        });
        let organisations = whole(ctx, "posthog_organization").await?;
        let those = |check: fn(&Old) -> bool| {
            let list = organisations.iter().filter(|row| check(row));
            list.map(|row| row.id("id")).collect()
        };
        let mut deleted_teams = BTreeSet::new();
        if ctx.has_table("posthog_asyncdeletion") {
            let sql = "SELECT DISTINCT key::text FROM posthog_asyncdeletion \
                       WHERE deletion_type = 0 AND delete_verified_at IS NULL";
            let rows: Vec<(String,)> = ctx.pg("posthog_asyncdeletion", sql).all().await?;
            deleted_teams.extend(rows.into_iter().filter_map(|(id,)| id.parse::<i64>().ok()));
        }
        let mut roles = BTreeMap::new();
        for role in whole(ctx, "ee_role").await? {
            let of = Role {
                name: role.any_text(&["name"]).to_owned(),
                members: Vec::new(),
            };
            roles.insert(role.id("id"), of);
        }
        if ctx.has_table("ee_rolemembership") {
            let sql = "SELECT DISTINCT m.role_id::text, m.user_id::bigint FROM ee_rolemembership m \
                       JOIN posthog_user u ON u.id = m.user_id WHERE u.is_active ORDER BY 1, 2";
            let rows: Vec<(String, i64)> = ctx.pg("ee_rolemembership", sql).all().await?;
            for (role, user) in rows {
                if let Some(role) = roles.get_mut(&role) {
                    role.members.push(user);
                }
            }
        }
        let revoked = whole(ctx, "posthog_revokedteamsecrettoken").await?;
        let content_types = whole(ctx, "django_content_type").await?;
        Ok(Self {
            now: Utc::now(),
            secrets,
            payload_keys: KeyRing::flag_payloads(&ctx.config.keys),
            field_keys: KeyRing::fields(&ctx.config.keys),
            teams: teams.collect(),
            access,
            person_mode: default_mode(ctx).await?,
            leaving: those(|row| row.is("is_pending_deletion")),
            deleted_teams,
            roles,
            no_links: those(|row| {
                row.get("allow_publicly_shared_resources").as_bool() == Some(false)
            }),
            revoked: revoked.iter().map(|row| row.id("secure_value")).collect(),
            tags: names(&whole(ctx, "posthog_tag").await?, "name"),
            contexts: names(&whole(ctx, "posthog_evaluationcontext").await?, "name"),
            old_flags: OldForms::read(ctx).await?,
            content_types: content_types
                .iter()
                .filter_map(|row| Some((row.number("id")?, row.text("model")?.to_owned())))
                .collect(),
        })
    }

    pub fn environments(&self, project: i64) -> usize {
        let of_project = self.teams.values().filter(|team| team.project == project);
        of_project.count()
    }
}
