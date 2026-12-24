//! Who is calling and what they may do. Read from the database for every
//! request, so that leaving an organisation ends access at once.

use std::sync::Arc;
use std::time::Duration;

use app_core::activity::{Entry, record};
use app_core::auth::{Authorizer, Level, ProjectAccess, Scope, TeamAccess};
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use axum::http::HeaderMap;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;
use sqlx::{PgConnection, PgExecutor};
use uuid::Uuid;

use super::crypto::{key_hash, mask, sha256};
use super::http::bearer;
use super::login::{SESSION_DAYS, SESSION_IDLE_DAYS};
use super::{Accounts, http, oauth};
use app_core::password::legacy_key_hash;

pub const TEAM_KEY_PREFIX: &str = "phs_";
/// Rounds that PostHog used for personal keys, most recent first.
const OLD_KEY_ROUNDS: [u32; 2] = [390_000, 260_000];

pub fn level(number: i16) -> Level {
    match number {
        15 => Level::Owner,
        8 => Level::Admin,
        _ => Level::Member,
    }
}

/// `object:write` includes reading.
pub fn has_scope(scopes: &[String], needed: Scope) -> bool {
    scopes.iter().any(|scope| {
        scope == "*"
            || scope.split_once(':').is_some_and(|(object, action)| {
                object == needed.object
                    && (action == "write" || (action == "read" && !needed.write))
            })
    })
}

/// Limits of a personal API key. `None` is no limit, an empty list allows nothing.
#[derive(Debug, Clone)]
pub struct KeyLimits {
    pub id: String,
    /// As it is stored.
    pub secure_value: String,
    pub scopes: Vec<String>,
    pub teams: Option<Vec<i64>>,
    pub organizations: Option<Vec<Uuid>>,
}

#[derive(Debug, Clone)]
pub enum Credential {
    /// Hash of the session token.
    Session(Vec<u8>),
    Key(KeyLimits),
}

#[derive(Debug, Clone)]
pub struct Caller {
    pub user_id: i64,
    pub is_instance_admin: bool,
    pub has_2fa: bool,
    /// Has to set up a second factor before they get in anywhere.
    pub second_factor_due: bool,
    pub last_organization: Option<Uuid>,
    pub last_team: Option<i64>,
    pub credential: Credential,
    /// A server SDK that reads flags. As in PostHog this also works with the key of a
    /// member whose organisation allows no such keys: flags would stop in production.
    pub reads_flags: bool,
}

impl Caller {
    pub fn key(&self) -> Option<&KeyLimits> {
        match &self.credential {
            Credential::Key(key) => Some(key),
            Credential::Session(_) => None,
        }
    }

    /// For what outlasts a key that was stolen and removed again.
    pub fn needs_session(&self) -> Result<(), ApiError> {
        match self.key() {
            Some(_) => Err(ApiError::Forbidden),
            None => Ok(()),
        }
    }

    fn allows(&self, scope: Scope) -> Result<(), ApiError> {
        match self.key() {
            Some(key) if !has_scope(&key.scopes, scope) => Err(ApiError::Forbidden),
            _ => Ok(()),
        }
    }

    pub fn reaches_organization(&self, organization: Uuid) -> bool {
        let limit = self.key().and_then(|key| key.organizations.as_ref());
        limit.is_none_or(|allowed| allowed.contains(&organization))
    }

    pub fn reaches_team(&self, team: i64) -> bool {
        let limit = self.key().and_then(|key| key.teams.as_ref());
        limit.is_none_or(|allowed| allowed.contains(&team))
    }

    fn is_limited_to_teams(&self) -> bool {
        self.key().is_some_and(|key| key.teams.is_some())
    }

    /// A key for some environments does not get to see their organisation.
    pub fn sees_organization(&self, organization: Uuid) -> bool {
        self.reaches_organization(organization) && !self.is_limited_to_teams()
    }
}

enum Principal {
    User(Caller),
    /// A secret key of one environment.
    Team {
        team: i64,
        scopes: Vec<String>,
    },
}

#[derive(sqlx::FromRow)]
struct CallerRow {
    id: i64,
    is_instance_admin: bool,
    has_2fa: bool,
    second_factor_due: bool,
    last_organization_id: Option<Uuid>,
    last_team_id: Option<i64>,
}

impl CallerRow {
    fn into_caller(self, credential: Credential) -> Caller {
        Caller {
            user_id: self.id,
            is_instance_admin: self.is_instance_admin,
            has_2fa: self.has_2fa,
            second_factor_due: self.second_factor_due,
            last_organization: self.last_organization_id,
            last_team: self.last_team_id,
            credential,
            reads_flags: false,
        }
    }
}

macro_rules! caller_from {
    ($columns:literal, $from:literal) => {
        concat!(
            "SELECT u.id, u.is_instance_admin, u.last_organization_id, u.last_team_id,
                u.second_factor_due,
                EXISTS (SELECT 1 FROM totp_devices d
                    WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL) AS has_2fa, ",
            $columns,
            " FROM ",
            $from
        )
    };
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    #[sqlx(flatten)]
    user: CallerRow,
    verified_at: Option<DateTime<Utc>>,
    last_seen_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    #[sqlx(flatten)]
    user: CallerRow,
    key_id: String,
    scopes: Vec<String>,
    scoped_teams: Option<Vec<i64>>,
    scoped_organizations: Option<Vec<Uuid>>,
    last_used_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct TeamKeyRow {
    id: Uuid,
    team_id: i64,
    scopes: Vec<String>,
    last_used_at: Option<DateTime<Utc>>,
}

/// Times of last use are only correct to the hour, to save writes.
fn is_stale(last: Option<DateTime<Utc>>, after: TimeDelta) -> bool {
    last.is_none_or(|last| Utc::now() - last > after)
}

/// Access to an organisation.
pub struct OrganizationAccess {
    pub caller: Caller,
    pub id: Uuid,
    pub level: Level,
    /// What was asked for, to check it again.
    pub scope: Scope,
    pub min: Level,
}

/// Access to a project, or to one of its environments.
pub struct Reach {
    pub caller: Caller,
    pub project_id: i64,
    pub organization_id: Uuid,
    /// Admin for project admins as well.
    pub level: Level,
    pub organization_level: Level,
    teams: Vec<i64>,
    /// What was asked for, to check it again.
    pub which: Which,
    pub scope: Scope,
    pub min: Level,
}

impl Reach {
    pub fn reachable_teams(&self) -> Vec<i64> {
        let teams = self.teams.iter().copied();
        teams.filter(|id| self.caller.reaches_team(*id)).collect()
    }

    /// For the activity log.
    pub async fn record(
        &self,
        db: &mut PgConnection,
        team: Option<i64>,
        scope: &str,
        item: impl ToString,
        action: &str,
        detail: Value,
    ) -> Result<(), sqlx::Error> {
        let entry = Entry {
            organization: self.organization_id,
            team: team.map(TeamId),
            user: Some(UserId(self.caller.user_id)),
            scope,
            item: &item.to_string(),
            action,
            detail,
        };
        record(db, entry).await
    }
}

/// What an organisation asks of its members, besides a level.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct Rules {
    enforce_2fa: bool,
    members_can_use_personal_api_keys: bool,
    /// The address of the caller has one of the domains that may join.
    address_allowed: bool,
}

impl Rules {
    pub fn check(self, caller: &Caller, member: Level) -> Result<(), ApiError> {
        // Their keys go on: those never needed a second factor.
        let is_due = caller.second_factor_due && caller.key().is_none();
        if (self.enforce_2fa || is_due) && !caller.has_2fa {
            return Err(ApiError::Forbidden);
        }
        if !self.address_allowed {
            return Err(ApiError::Refused(
                "This organization only lets in people with an e-mail address of its own domains. \
                 Ask an administrator.",
            ));
        }
        let with_key = caller.key().is_some() && !caller.reads_flags;
        if with_key && member < Level::Admin && !self.members_can_use_personal_api_keys {
            return Err(ApiError::Refused(
                "This organization does not let members use personal API keys. An administrator \
                 can allow it in the settings of the organization.",
            ));
        }
        Ok(())
    }
}

/// Which projects to look at.
#[derive(Default, Clone, Copy)]
pub struct Which {
    pub organization: Option<Uuid>,
    pub project: Option<i64>,
    /// The project of this environment.
    pub team: Option<i64>,
}

/// A project of an organisation of the user, with all that decides about access.
#[derive(sqlx::FromRow)]
pub struct ProjectRow {
    pub id: i64,
    pub organization_id: Uuid,
    pub name: String,
    pub is_private: bool,
    pub created_at: DateTime<Utc>,
    pub picture: Option<i32>,
    pub tags: Vec<String>,
    #[sqlx(flatten)]
    rules: Rules,
    member_level: i16,
    /// Null if the user is not in the list of project members.
    project_admin: Option<bool>,
    teams: Vec<i64>,
}

impl ProjectRow {
    /// `None`: the caller cannot see the project.
    pub fn level_of(&self, caller: &Caller) -> Option<Level> {
        let member = level(self.member_level);
        project_level(member, self.is_private, self.project_admin)
            .filter(|_| caller.reaches_organization(self.organization_id))
    }

    pub fn check(&self, caller: &Caller) -> Result<(), ApiError> {
        self.rules.check(caller, level(self.member_level))
    }
}

/// `None`: the user cannot see the project.
pub fn project_level(
    member: Level,
    is_private: bool,
    project_admin: Option<bool>,
) -> Option<Level> {
    if member >= Level::Admin {
        return Some(member);
    }
    match project_admin {
        Some(true) => Some(Level::Admin),
        Some(false) => Some(Level::Member),
        None => (!is_private).then_some(Level::Member),
    }
}

/// `None`: the caller is no member, or the organisation is deleted.
pub async fn rules_of(
    db: impl PgExecutor<'_>,
    caller: &Caller,
    organization: Uuid,
) -> Result<Option<(Level, Rules)>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Row {
        level: i16,
        #[sqlx(flatten)]
        rules: Rules,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT m.level, o.enforce_2fa, o.members_can_use_personal_api_keys,
             address_allowed(u.email, o.allowed_domains) AS address_allowed
         FROM organization_members m JOIN organizations o ON o.id = m.organization_id
         JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 AND m.user_id = $2 AND o.deletion_requested_at IS NULL",
    )
    .bind(organization)
    .bind(caller.user_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| (level(row.level), row.rules)))
}

fn teams_outside(caller: &Caller, teams: &[i64]) -> bool {
    teams.iter().any(|team| !caller.reaches_team(*team))
}

impl Accounts {
    /// Of the organisations of the caller, also those that `level_of` hides. Not what
    /// is marked as deleted: that is gone for everyone, though it can be brought back.
    pub async fn project_rows(
        &self,
        db: impl PgExecutor<'_>,
        caller: &Caller,
        which: Which,
    ) -> Result<Vec<ProjectRow>, sqlx::Error> {
        sqlx::query_as(
            "SELECT p.id, p.organization_id, p.name, p.is_private, p.created_at,
                 p.picture, p.tags, o.enforce_2fa,
                 o.members_can_use_personal_api_keys,
                 address_allowed(u.email, o.allowed_domains) AS address_allowed,
                 m.level AS member_level, pm.is_admin AS project_admin,
                 ARRAY(SELECT id FROM teams
                     WHERE project_id = p.id AND deletion_requested_at IS NULL) AS teams
             FROM projects p
             JOIN organizations o ON o.id = p.organization_id
             JOIN organization_members m
                 ON m.organization_id = p.organization_id AND m.user_id = $1
             JOIN users u ON u.id = m.user_id
             LEFT JOIN project_members pm ON pm.project_id = p.id AND pm.user_id = m.user_id
             WHERE p.deletion_requested_at IS NULL AND o.deletion_requested_at IS NULL
                 AND ($2::uuid IS NULL OR p.organization_id = $2)
                 AND ($3::bigint IS NULL OR p.id = $3)
                 AND ($4::bigint IS NULL OR p.id = (SELECT project_id FROM teams
                     WHERE id = $4 AND deletion_requested_at IS NULL))
             ORDER BY p.name, p.id",
        )
        .bind(caller.user_id)
        .bind(which.organization)
        .bind(which.project)
        .bind(which.team)
        .fetch_all(db)
        .await
    }

    async fn session(&self, headers: &HeaderMap, write: bool) -> Result<Caller, ApiError> {
        let token = self
            .session_token(headers)
            .ok_or(ApiError::NotAuthenticated)?;
        let hash = sha256(token);
        let row: Option<SessionRow> = sqlx::query_as(caller_from!(
            "s.verified_at, s.last_seen_at",
            "sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = $1 AND s.expires_at > now() AND u.is_active"
        ))
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?;
        let row = row.filter(|row| row.verified_at.is_some());
        let row = row.ok_or(ApiError::NotAuthenticated)?;
        if write {
            self.check_origin(headers)?;
        }
        if is_stale(Some(row.last_seen_at), TimeDelta::minutes(5)) {
            sqlx::query(
                "UPDATE sessions SET last_seen_at = now(), expires_at = least(
                     now() + make_interval(days => $2), created_at + make_interval(days => $3))
                 WHERE token_hash = $1",
            )
            .bind(&hash)
            .bind(SESSION_IDLE_DAYS)
            .bind(SESSION_DAYS as i32)
            .execute(&self.pool)
            .await?;
        }
        Ok(row.user.into_caller(Credential::Session(hash)))
    }

    async fn find_key(&self, secure_value: &str) -> Result<Option<KeyRow>, ApiError> {
        let row = sqlx::query_as(caller_from!(
            "k.id AS key_id, k.scopes, k.scoped_teams, k.scoped_organizations, k.last_used_at",
            "personal_api_keys k JOIN users u ON u.id = k.user_id
             WHERE k.secure_value = $1 AND u.is_active
                 AND (k.expires_at IS NULL OR k.expires_at > now())"
        ))
        .bind(secure_value)
        .fetch_optional(&self.pool);
        Ok(row.await?)
    }

    /// Keys from before 2024 have a slow hash. It is replaced at the first use.
    async fn find_old_key(
        &self,
        headers: &HeaderMap,
        key: &str,
        hash: &str,
    ) -> Result<Option<KeyRow>, ApiError> {
        let body = key.strip_prefix("phx_").unwrap_or(key);
        let is_key = body.len() >= 32
            && key.len() <= 100
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && (body.len() < key.len() || key.len() == 43);
        if !is_key || self.unknown_keys.contains_key(hash) {
            return Ok(None);
        }
        // Only the forms that exist, and only if the key can be one of them.
        let forms: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT split_part(secure_value, '$', 2) FROM personal_api_keys
             WHERE secure_value LIKE 'pbkdf2\\_sha256$%' AND mask_value IN ($1, '')
                 AND (expires_at IS NULL OR expires_at > now())",
        )
        .bind(mask(key))
        .fetch_all(&self.pool)
        .await?;
        let rounds = OLD_KEY_ROUNDS.into_iter();
        let rounds: Vec<_> = rounds.filter(|n| forms.contains(&n.to_string())).collect();
        if rounds.is_empty() {
            return Ok(None);
        }
        // For each address, so that made-up keys use up nobody else's checks.
        let address = self.address_of(headers, None);
        self.limits.old_keys.check(address)?;
        let _turn = self.old_key_queues.wait(address).await?;
        for rounds in rounds {
            let secret = key.to_owned();
            let old = move || legacy_key_hash(&secret, rounds);
            let old = self.key_hasher.run(old).await?;
            if let Some(row) = self.find_key(&old).await? {
                sqlx::query(
                    "UPDATE personal_api_keys SET secure_value = $1
                     WHERE id = $2 AND secure_value = $3",
                )
                .bind(hash)
                .bind(&row.key_id)
                .bind(old)
                .execute(&self.pool)
                .await?;
                self.limits.old_keys.refund(address);
                return Ok(Some(row));
            }
        }
        // Another request may have replaced the hash in the meantime.
        let row = self.find_key(hash).await?;
        if row.is_none() {
            self.unknown_keys.insert(hash.to_owned(), ()).await;
        }
        Ok(row)
    }

    async fn personal_key(&self, headers: &HeaderMap, key: &str) -> Result<Caller, ApiError> {
        let hash = key_hash(key);
        let row = match self.find_key(&hash).await? {
            Some(row) => Some(row),
            None => self.find_old_key(headers, key, &hash).await?,
        };
        let row = row.ok_or(ApiError::NotAuthenticated)?;
        if is_stale(row.last_used_at, TimeDelta::hours(1)) {
            sqlx::query("UPDATE personal_api_keys SET last_used_at = now() WHERE id = $1")
                .bind(&row.key_id)
                .execute(&self.pool)
                .await?;
        }
        Ok(row.user.into_caller(Credential::Key(KeyLimits {
            id: row.key_id,
            secure_value: hash,
            scopes: row.scopes,
            teams: row.scoped_teams,
            organizations: row.scoped_organizations,
        })))
    }

    /// An app that the user connected. Its token is like a key, with the limits that they
    /// chose.
    async fn app(&self, token: &str) -> Result<Caller, ApiError> {
        let hash = key_hash(token);
        let row: Option<KeyRow> = sqlx::query_as(caller_from!(
            "g.id::text AS key_id, coalesce(t.scopes, g.scopes) AS scopes, g.scoped_teams,
             g.scoped_organizations, g.last_used_at",
            "oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
             JOIN users u ON u.id = g.user_id
             WHERE t.token_hash = $1 AND NOT t.is_refresh AND t.expires_at > now()
                 AND u.is_active"
        ))
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await?;
        let row = row.ok_or(ApiError::NotAuthenticated)?;
        if is_stale(row.last_used_at, TimeDelta::hours(1)) {
            sqlx::query("UPDATE oauth_grants SET last_used_at = now() WHERE id = $1::text::uuid")
                .bind(&row.key_id)
                .execute(&self.pool)
                .await?;
        }
        Ok(row.user.into_caller(Credential::Key(KeyLimits {
            id: format!("{}{}", oauth::GRANT, row.key_id),
            secure_value: hash,
            scopes: row.scopes,
            teams: row.scoped_teams,
            organizations: row.scoped_organizations,
        })))
    }

    async fn team_key(&self, key: &str) -> Result<Principal, ApiError> {
        let row: Option<TeamKeyRow> = sqlx::query_as(
            "SELECT k.id, k.team_id, k.scopes, k.last_used_at
             FROM team_secret_keys k JOIN live_teams live ON live.id = k.team_id
             WHERE k.secure_value = $1 AND k.revoked_at IS NULL
                 AND (k.expires_at IS NULL OR k.expires_at > now())",
        )
        .bind(key_hash(key))
        .fetch_optional(&self.pool)
        .await?;
        let row = row.ok_or(ApiError::NotAuthenticated)?;
        if is_stale(row.last_used_at, TimeDelta::hours(1)) {
            sqlx::query("UPDATE team_secret_keys SET last_used_at = now() WHERE id = $1")
                .bind(row.id)
                .execute(&self.pool)
                .await?;
        }
        Ok(Principal::Team {
            team: row.team_id,
            scopes: row.scopes,
        })
    }

    /// A key in the header counts, even if the browser also sent a cookie.
    async fn principal(&self, headers: &HeaderMap, write: bool) -> Result<Principal, ApiError> {
        match bearer(headers) {
            Some(key) if key.starts_with(TEAM_KEY_PREFIX) => self.team_key(key).await,
            Some(key) if key.starts_with(oauth::ACCESS_PREFIX) => {
                self.app(key).await.map(Principal::User)
            }
            Some(key) => self.personal_key(headers, key).await.map(Principal::User),
            None => self.session(headers, write).await.map(Principal::User),
        }
    }

    /// Whether the session or the key counts, for whatever.
    pub async fn check_known(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        self.principal(headers, false).await.map(|_| ())
    }

    /// Any user, with a session or a personal key.
    pub async fn caller(&self, headers: &HeaderMap, scope: Scope) -> Result<Caller, ApiError> {
        match self.principal(headers, scope.write).await? {
            Principal::User(caller) => caller.allows(scope).map(|()| caller),
            Principal::Team { .. } => Err(ApiError::Forbidden),
        }
    }

    /// User and id of the personal key that the request is made with. Needs no
    /// scope, since it only shows the key to itself.
    pub async fn own_key(&self, headers: &HeaderMap) -> Result<(i64, String), ApiError> {
        let (user_id, id, _) = self.own_limits(headers).await?;
        Ok((user_id, id))
    }

    /// As `own_key`, with its scopes.
    pub async fn own_limits(
        &self,
        headers: &HeaderMap,
    ) -> Result<(i64, String, Vec<String>), ApiError> {
        match self.principal(headers, false).await? {
            Principal::User(caller) => match caller.credential {
                Credential::Key(key) => Ok((caller.user_id, key.id, key.scopes)),
                Credential::Session(_) => Err(ApiError::NotFound),
            },
            Principal::Team { .. } => Err(ApiError::Forbidden),
        }
    }

    /// Only someone signed in: for passwords, keys and sessions themselves.
    pub async fn signed_in(&self, headers: &HeaderMap, write: bool) -> Result<Caller, ApiError> {
        match self.principal(headers, write).await? {
            Principal::User(caller) if caller.key().is_none() => Ok(caller),
            _ => Err(ApiError::Forbidden),
        }
    }

    /// `id` is a uuid, or `@current` for the one that the user opened last.
    pub async fn organization(
        &self,
        headers: &HeaderMap,
        id: &str,
        scope: Scope,
        min: Level,
    ) -> Result<OrganizationAccess, ApiError> {
        let caller = self.caller_before_scope(headers, scope).await?;
        let id = match id {
            "@current" => self.current_organization(&caller).await?,
            id => id.parse().ok(),
        };
        let id = id.ok_or(ApiError::NotFound)?;
        self.organization_as(&self.pool, caller, id, scope, min)
            .await
    }

    /// The scope is checked after the object, because an object that the caller
    /// cannot see must look as if it did not exist.
    async fn caller_before_scope(
        &self,
        headers: &HeaderMap,
        scope: Scope,
    ) -> Result<Caller, ApiError> {
        match self.principal(headers, scope.write).await? {
            Principal::User(caller) => Ok(caller),
            Principal::Team { .. } => Err(ApiError::Forbidden),
        }
    }

    pub async fn organization_as(
        &self,
        db: impl PgExecutor<'_>,
        caller: Caller,
        id: Uuid,
        scope: Scope,
        min: Level,
    ) -> Result<OrganizationAccess, ApiError> {
        let (level, rules) = rules_of(db, &caller, id).await?.ok_or(ApiError::NotFound)?;
        if !caller.sees_organization(id) {
            return Err(ApiError::NotFound);
        }
        caller.allows(scope)?;
        rules.check(&caller, level)?;
        if level < min {
            return Err(ApiError::Forbidden);
        }
        Ok(OrganizationAccess {
            caller,
            id,
            level,
            scope,
            min,
        })
    }

    pub async fn current_organization(&self, caller: &Caller) -> Result<Option<Uuid>, ApiError> {
        let limit = caller.key().and_then(|key| key.organizations.clone());
        let id = sqlx::query_scalar(
            "SELECT m.organization_id
             FROM organization_members m JOIN organizations o ON o.id = m.organization_id
             WHERE m.user_id = $1 AND ($2::uuid[] IS NULL OR m.organization_id = ANY($2))
                 AND o.deletion_requested_at IS NULL
             ORDER BY m.organization_id IS NOT DISTINCT FROM $3 DESC, m.joined_at, m.id LIMIT 1",
        )
        .bind(caller.user_id)
        .bind(limit)
        .bind(caller.last_organization)
        .fetch_optional(&self.pool);
        Ok(id.await?)
    }

    pub async fn reach(
        &self,
        db: impl PgExecutor<'_>,
        caller: Caller,
        which: Which,
        scope: Scope,
        min: Level,
    ) -> Result<Reach, ApiError> {
        let team = which.team;
        let row = self.project_rows(db, &caller, which).await?.pop();
        let row = row.ok_or(ApiError::NotFound)?;
        let level_here = row.level_of(&caller).ok_or(ApiError::NotFound)?;
        let reaches = match team {
            Some(team) => caller.reaches_team(team),
            // What a project holds is shared by its environments. A key for some
            // of them may read it, but not change it for the others.
            None if !caller.is_limited_to_teams() => true,
            None => {
                let mut teams = row.teams.iter();
                teams.any(|team| caller.reaches_team(*team))
                    && !(scope.write && teams_outside(&caller, &row.teams))
            }
        };
        if !reaches {
            return Err(ApiError::NotFound);
        }
        caller.allows(scope)?;
        row.check(&caller)?;
        if level_here < min {
            return Err(ApiError::Forbidden);
        }
        Ok(Reach {
            caller,
            project_id: row.id,
            organization_id: row.organization_id,
            level: level_here,
            organization_level: level(row.member_level),
            teams: row.teams,
            which,
            scope,
            min,
        })
    }

    async fn project_as(
        &self,
        caller: Caller,
        project: i64,
        scope: Scope,
        min: Level,
    ) -> Result<Reach, ApiError> {
        let which = Which {
            project: Some(project),
            ..Which::default()
        };
        self.reach(&self.pool, caller, which, scope, min).await
    }

    async fn team_as(
        &self,
        caller: Caller,
        team: i64,
        scope: Scope,
        min: Level,
    ) -> Result<Reach, ApiError> {
        let which = Which {
            team: Some(team),
            ..Which::default()
        };
        self.reach(&self.pool, caller, which, scope, min).await
    }

    /// `id` is a number or `@current`.
    pub async fn project_access(
        &self,
        headers: &HeaderMap,
        id: &str,
        scope: Scope,
        min: Level,
    ) -> Result<Reach, ApiError> {
        let caller = self.caller_before_scope(headers, scope).await?;
        let id = match id {
            "@current" => self
                .current_team(&caller)
                .await?
                .map(|(_, project)| project),
            id => id.parse().ok(),
        };
        self.project_as(caller, id.ok_or(ApiError::NotFound)?, scope, min)
            .await
    }

    /// Returns the id of the environment as well, since `id` can be `@current`.
    pub async fn environment_access(
        &self,
        headers: &HeaderMap,
        id: &str,
        scope: Scope,
        min: Level,
    ) -> Result<(i64, Reach), ApiError> {
        let caller = self.caller_before_scope(headers, scope).await?;
        let id = match id {
            "@current" => self.current_team(&caller).await?.map(|(team, _)| team),
            id => id.parse().ok(),
        };
        let id = id.ok_or(ApiError::NotFound)?;
        Ok((id, self.team_as(caller, id, scope, min).await?))
    }

    /// The team and the environment again, for `TeamAccess`.
    async fn load_team(&self, id: i64) -> Result<Arc<Team>, ApiError> {
        if let Some(team) = self.directory.by_id(TeamId(id)).await? {
            return Ok(team);
        }
        // Another process may have created it a moment ago.
        self.directory.forget(id, &[]).await;
        let team = self.directory.by_id(TeamId(id)).await?;
        team.ok_or(ApiError::NotFound)
    }

    async fn team_for(
        &self,
        principal: Principal,
        team: i64,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        let (user_id, level) = match principal {
            Principal::Team { team: own, scopes } => {
                if own != team {
                    return Err(ApiError::NotFound);
                }
                if !has_scope(&scopes, scope) {
                    return Err(ApiError::Forbidden);
                }
                (None, Level::Member)
            }
            Principal::User(caller) => {
                let user = UserId(caller.user_id);
                let reach = self.team_as(caller, team, scope, Level::Member).await?;
                (Some(user), reach.level)
            }
        };
        Ok(TeamAccess {
            team: self.load_team(team).await?,
            user_id,
            level,
        })
    }
}

#[async_trait]
impl Authorizer for Accounts {
    async fn team(
        &self,
        headers: &HeaderMap,
        team: TeamId,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        let principal = self.principal(headers, scope.write).await?;
        self.team_for(principal, team.0, scope).await
    }

    async fn own_team(&self, headers: &HeaderMap) -> Result<TeamId, ApiError> {
        // The endpoint itself checks what the caller may do.
        let team = match self.principal(headers, false).await? {
            Principal::Team { team, .. } => Some(team),
            Principal::User(caller) => self.current_team(&caller).await?.map(|(team, _)| team),
        };
        team.map(TeamId).ok_or(ApiError::NotFound)
    }

    async fn project(
        &self,
        headers: &HeaderMap,
        project: ProjectId,
        scope: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        let caller = self.caller_before_scope(headers, scope).await?;
        let reach = self.project_as(caller, project.0, scope, Level::Member);
        let reach = reach.await?;
        Ok(ProjectAccess {
            project_id: ProjectId(reach.project_id),
            organization_id: reach.organization_id,
            user_id: UserId(reach.caller.user_id),
            level: reach.level,
        })
    }

    async fn instance_admin(&self, headers: &HeaderMap, write: bool) -> Result<UserId, ApiError> {
        let Principal::User(caller) = self.principal(headers, write).await? else {
            return Err(ApiError::Forbidden);
        };
        // The scope must be the whole of it: `*`, without any limit.
        let is_full = caller.key().is_none_or(|key| {
            let unlimited = key.teams.is_none() && key.organizations.is_none();
            unlimited && key.scopes.iter().any(|scope| scope == "*")
        });
        if !caller.is_instance_admin || !is_full {
            return Err(ApiError::Forbidden);
        }
        Ok(UserId(caller.user_id))
    }

    async fn sdk(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        // Cookies do not count here: these paths are open to every origin.
        if http::bearer(headers).is_none() {
            return Err(ApiError::NotAuthenticated);
        }
        let mut principal = self.principal(headers, scope.write).await?;
        if let Principal::User(caller) = &mut principal {
            caller.reads_flags = scope == Scope::read("feature_flag");
        }
        let named = match token {
            Some(token) => {
                let team = self.directory.by_token(token).await?;
                Some(team.ok_or(ApiError::NotAuthenticated)?.id.0)
            }
            None => None,
        };
        let team = match (&principal, named) {
            // A token of another team is a wrong set-up, not a request for it.
            (Principal::Team { team, .. }, named) if named.is_none_or(|id| id == *team) => *team,
            (Principal::User(_), Some(id)) => id,
            _ => return Err(ApiError::NotAuthenticated),
        };
        self.team_for(principal, team, scope).await
    }
}

/// How long a key that does not exist is remembered.
pub const UNKNOWN_KEY: Duration = Duration::from_secs(300);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_in_a_project() {
        use Level::{Admin, Member, Owner};
        for (member, is_private, project_admin, expected) in [
            (Member, false, None, Some(Member)),
            (Member, false, Some(false), Some(Member)),
            (Member, false, Some(true), Some(Admin)),
            (Member, true, None, None),
            (Member, true, Some(false), Some(Member)),
            (Member, true, Some(true), Some(Admin)),
            (Admin, true, None, Some(Admin)),
            (Admin, true, Some(false), Some(Admin)),
            (Owner, true, None, Some(Owner)),
        ] {
            assert_eq!(project_level(member, is_private, project_admin), expected);
        }
    }

    #[test]
    fn scopes_never_match_more_than_they_say() {
        let check = |scope: &str, needed| has_scope(&[scope.to_owned()], needed);
        let (read, write) = (Scope::read("insight"), Scope::write("insight"));
        for (scope, reads, writes) in [
            ("*", true, true),
            ("insight:write", true, true),
            ("insight:read", true, false),
            ("insight", false, false),
            ("insight:", false, false),
            ("insight:admin", false, false),
            ("insights:write", false, false),
            ("*:write", false, false),
            ("", false, false),
        ] {
            assert_eq!(
                (check(scope, read), check(scope, write)),
                (reads, writes),
                "{scope}"
            );
        }
        assert!(!has_scope(&[], read));
    }
}
