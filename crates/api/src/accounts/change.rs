//! Transactions for everything that a signed-in user or a key changes.
//!
//! A request is checked before its transaction starts. Until then the password can be
//! reset, the session ended or the member removed. So each change begins here: it
//! locks, and then checks the session or key, and the rights, once more. After that
//! nothing of it can change until the end of the transaction.
//!
//! Lock order, for every transaction in `accounts`. Whoever locks in another order can
//! wait for someone who waits for them:
//!
//! 1. organisations, by id
//! 2. projects, then environments, by id
//! 3. users
//! 4. all other rows
//!
//! Foreign keys lock as well: an entry in the activity log holds its organisation, and
//! deleting an environment changes the users who had it open. A `FOR KEY SHARE` on a
//! user only stops `FOR UPDATE`, so it can come before projects and environments.

use app_core::error::ApiError;
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, Credential, OrganizationAccess, Reach};
use super::activity::record_for_user;
use super::oauth;

/// What happens to the organisation or project.
#[derive(Clone, Copy, PartialEq)]
pub enum Hold {
    /// Only its members must stay as they are.
    Shared,
    /// Its settings, members or invites change.
    Changed,
    /// It goes, or an environment of it goes or gets another token.
    Deleted,
}

/// Locks projects and then their environments. `condition` names them by `$1`.
macro_rules! lock_projects {
    ($db:expr, $id:expr, $condition:literal, $lock:literal) => {
        for query in [
            concat!(
                "SELECT 1 FROM projects WHERE ",
                $condition,
                " ORDER BY id FOR ",
                $lock
            ),
            concat!(
                "SELECT 1 FROM teams WHERE project_id IN (SELECT id FROM projects WHERE ",
                $condition,
                ") ORDER BY id FOR ",
                $lock
            ),
        ] {
            sqlx::query(query).bind($id).execute(&mut *$db).await?;
        }
    };
}

pub async fn lock_organization(
    db: &mut PgConnection,
    id: Uuid,
    hold: Hold,
) -> Result<(), ApiError> {
    let query = match hold {
        Hold::Shared => "SELECT id FROM organizations WHERE id = $1 FOR SHARE",
        Hold::Changed => "SELECT id FROM organizations WHERE id = $1 FOR NO KEY UPDATE",
        Hold::Deleted => "SELECT id FROM organizations WHERE id = $1 FOR UPDATE",
    };
    let found: Option<Uuid> = sqlx::query_scalar(query)
        .bind(id)
        .fetch_optional(db)
        .await?;
    found.map(|_| ()).ok_or(ApiError::NotFound)
}

/// A change to the user's own account.
pub struct Own {
    pub db: Transaction<'static, Postgres>,
    pub user_id: i64,
    /// Of the user, when the change began. Only these can get entries in the log.
    pub organizations: Vec<Uuid>,
}

impl Own {
    pub async fn record(
        &mut self,
        scope: &str,
        item: impl ToString,
        action: &str,
        detail: Value,
    ) -> Result<(), sqlx::Error> {
        let item = item.to_string();
        let among = &self.organizations;
        record_for_user(
            &mut self.db,
            self.user_id,
            scope,
            &item,
            action,
            detail,
            among,
        )
        .await
    }

    /// Leaves out organisations that a key cannot reach.
    pub fn only(&mut self, limit: Option<&[Uuid]>) {
        if let Some(limit) = limit {
            self.organizations.retain(|id| limit.contains(id));
        }
    }
}

impl Accounts {
    /// Holds the account of a user, who may be not signed in. `leaving` are
    /// organisations that they leave in the same transaction, `team` is an environment
    /// that the change names.
    pub async fn hold_user(
        &self,
        user_id: i64,
        leaving: &[Uuid],
        team: Option<i64>,
    ) -> Result<Own, ApiError> {
        let mut db = self.pool.begin().await?;
        let all: Vec<Uuid> = sqlx::query_scalar(
            "SELECT organization_id FROM organization_members WHERE user_id = $1
             ORDER BY organization_id",
        )
        .bind(user_id)
        .fetch_all(&mut *db)
        .await?;
        let mut organizations = Vec::new();
        for id in all {
            let query = if leaving.contains(&id) {
                // It may be deleted.
                "SELECT id FROM organizations WHERE id = $1 FOR UPDATE"
            } else {
                "SELECT id FROM organizations WHERE id = $1 FOR KEY SHARE"
            };
            let found: Option<Uuid> = sqlx::query_scalar(query)
                .bind(id)
                .fetch_optional(&mut *db)
                .await?;
            organizations.extend(found);
        }
        for id in organizations.iter().filter(|id| leaving.contains(id)) {
            lock_projects!(db, id, "organization_id = $1", "UPDATE");
        }
        if let Some(team) = team {
            // One whose organisation is not held could be deleted at the same time.
            sqlx::query(
                "SELECT 1 FROM teams WHERE id = $1 AND project_id IN (
                     SELECT id FROM projects WHERE organization_id = ANY($2)) FOR KEY SHARE",
            )
            .bind(team)
            .bind(&organizations)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(ApiError::NotFound)?;
        }
        lock_user(&mut db, user_id, true).await?;
        Ok(Own {
            db,
            user_id,
            organizations,
        })
    }

    /// For the caller's password, second factor, keys, sessions and settings.
    pub async fn change_own(
        &self,
        caller: &mut Caller,
        team: Option<i64>,
    ) -> Result<Own, ApiError> {
        let mut own = self.hold_user(caller.user_id, &[], team).await?;
        recheck(&mut own.db, caller).await?;
        Ok(own)
    }

    /// For deleting the caller's account. `Own::organizations` are all that they are in.
    pub async fn leave_all(&self, caller: &mut Caller) -> Result<Own, ApiError> {
        let all = "SELECT organization_id FROM organization_members WHERE user_id = $1";
        let all: Vec<Uuid> = sqlx::query_scalar(all)
            .bind(caller.user_id)
            .fetch_all(&self.pool)
            .await?;
        let mut own = self.hold_user(caller.user_id, &all, None).await?;
        recheck(&mut own.db, caller).await?;
        // Nobody can add the user anywhere now, but could until a moment ago.
        let now: Vec<Uuid> = sqlx::query_scalar(
            "SELECT organization_id FROM organization_members WHERE user_id = $1",
        )
        .bind(caller.user_id)
        .fetch_all(&mut *own.db)
        .await?;
        if now.iter().any(|id| !all.contains(id)) {
            let detail = "You have just joined an organization. Try again.";
            return Err(ApiError::Conflict(detail.into()));
        }
        Ok(own)
    }

    /// For members, invites and settings of an organisation, and new projects.
    pub async fn change_organization(
        &self,
        access: OrganizationAccess,
        hold: Hold,
    ) -> Result<(Transaction<'static, Postgres>, OrganizationAccess), ApiError> {
        let mut db = self.pool.begin().await?;
        lock_organization(&mut db, access.id, hold).await?;
        let mut caller = access.caller;
        hold_caller(&mut db, &mut caller, false).await?;
        let (scope, min) = (access.scope, access.min);
        let access = self.organization_as(&mut *db, caller, access.id, scope, min);
        let access = access.await?;
        Ok((db, access))
    }

    /// For a project and its environments, one change at a time. Otherwise a project
    /// admin who is being removed could still do something.
    pub async fn change_project(
        &self,
        reach: Reach,
        hold: Hold,
    ) -> Result<(Transaction<'static, Postgres>, Reach), ApiError> {
        let mut db = self.pool.begin().await?;
        lock_organization(&mut db, reach.organization_id, Hold::Shared).await?;
        if hold == Hold::Deleted {
            lock_projects!(db, reach.project_id, "id = $1", "UPDATE");
        } else {
            lock_projects!(db, reach.project_id, "id = $1", "NO KEY UPDATE");
        }
        let mut caller = reach.caller;
        hold_caller(&mut db, &mut caller, false).await?;
        let (which, scope, min) = (reach.which, reach.scope, reach.min);
        let reach = self.reach(&mut *db, caller, which, scope, min).await?;
        Ok((db, reach))
    }
}

impl Accounts {
    /// For moving a project: both organisations and the project with its environments.
    pub async fn change_both(
        &self,
        reach: Reach,
        target: OrganizationAccess,
    ) -> Result<(Transaction<'static, Postgres>, Reach, OrganizationAccess), ApiError> {
        let mut db = self.pool.begin().await?;
        let mut organizations = [reach.organization_id, target.id];
        organizations.sort_unstable();
        for id in organizations {
            lock_organization(&mut db, id, Hold::Changed).await?;
        }
        lock_projects!(db, reach.project_id, "id = $1", "UPDATE");
        let mut caller = reach.caller;
        hold_caller(&mut db, &mut caller, false).await?;
        let (which, scope, min) = (reach.which, reach.scope, reach.min);
        let from = reach.organization_id;
        let reach = self.reach(&mut *db, caller.clone(), which, scope, min);
        let reach = reach.await?;
        // Somebody else was faster, and another organisation is locked than the one it is in.
        if reach.organization_id != from {
            return Err(ApiError::Conflict("The project was just moved.".into()));
        }
        let (scope, min) = (target.scope, target.min);
        let target = self.organization_as(&mut *db, caller, target.id, scope, min);
        let target = target.await?;
        Ok((db, reach, target))
    }
}

/// `own`: the account itself changes. That waits for all others that hold the user.
async fn lock_user(db: &mut PgConnection, user_id: i64, own: bool) -> Result<(), ApiError> {
    let query = if own {
        "SELECT id FROM users WHERE id = $1 AND is_active FOR UPDATE"
    } else {
        "SELECT id FROM users WHERE id = $1 AND is_active FOR KEY SHARE"
    };
    let found: Option<i64> = sqlx::query_scalar(query)
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    found.map(|_| ()).ok_or(ApiError::NotAuthenticated)
}

/// Locks the caller and checks again that they are signed in. For `own` see `lock_user`.
pub async fn hold_caller(
    db: &mut PgConnection,
    caller: &mut Caller,
    own: bool,
) -> Result<(), ApiError> {
    lock_user(db, caller.user_id, own).await?;
    recheck(db, caller).await
}

/// Whether the session or key still counts. A statement of its own: one that waited
/// for a lock does not see what was changed in the meantime.
async fn recheck(db: &mut PgConnection, caller: &mut Caller) -> Result<(), ApiError> {
    let (session, key) = match &caller.credential {
        Credential::Session(hash) => (Some(hash), None),
        Credential::Key(key) => (None, Some(&key.secure_value)),
    };
    let row: Option<(bool, bool)> = sqlx::query_as(
        "SELECT is_instance_admin,
             EXISTS (SELECT 1 FROM totp_devices
                 WHERE user_id = users.id AND confirmed_at IS NOT NULL)
         FROM users WHERE id = $1 AND is_active AND (
             EXISTS (SELECT 1 FROM sessions WHERE token_hash = $2 AND user_id = users.id
                 AND verified_at IS NOT NULL AND expires_at > now())
             OR EXISTS (SELECT 1 FROM personal_api_keys WHERE secure_value = $3
                 AND user_id = users.id AND (expires_at IS NULL OR expires_at > now()))
             OR EXISTS (SELECT 1 FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
                 WHERE t.token_hash = $3 AND NOT t.is_refresh AND t.expires_at > now()
                     AND g.user_id = users.id))",
    )
    .bind(caller.user_id)
    .bind(session)
    .bind(key)
    .fetch_optional(&mut *db)
    .await?;
    let (is_instance_admin, has_2fa) = row.ok_or(ApiError::NotAuthenticated)?;
    caller.is_instance_admin = is_instance_admin;
    caller.has_2fa = has_2fa;
    if let Credential::Key(key) = &mut caller.credential {
        // The user may have taken rights from the key.
        let limits = match key.id.starts_with(oauth::GRANT) {
            true => sqlx::query(
                "SELECT coalesce(t.scopes, g.scopes) AS scopes, g.scoped_teams,
                     g.scoped_organizations
                 FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
                 WHERE t.token_hash = $1",
            )
            .bind(&key.secure_value),
            false => sqlx::query(
                "SELECT scopes, scoped_teams, scoped_organizations
                 FROM personal_api_keys WHERE id = $1",
            )
            .bind(&key.id),
        };
        let limits = limits.fetch_optional(db).await?;
        let limits = limits.ok_or(ApiError::NotAuthenticated)?;
        key.scopes = limits.try_get("scopes")?;
        key.teams = limits.try_get("scoped_teams")?;
        key.organizations = limits.try_get("scoped_organizations")?;
    }
    Ok(())
}
