//! Who is calling, and what they may do. Every handler calls one of these first.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ids::{ProjectId, TeamId, UserId};
use crate::teams::Team;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Member = 1,
    Admin = 8,
    Owner = 15,
}

/// What a personal API key needs, in PostHog's names: `insight:read`. Someone
/// signed in to the web app has every scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub object: &'static str,
    pub write: bool,
}

impl Scope {
    pub const fn read(object: &'static str) -> Self {
        let write = false;
        Self { object, write }
    }

    pub const fn write(object: &'static str) -> Self {
        let write = true;
        Self { object, write }
    }
}

#[derive(Debug, Clone)]
pub struct TeamAccess {
    pub team: Arc<Team>,
    /// `None` for a secret key of the team.
    pub user_id: Option<UserId>,
    /// Admin for project admins as well.
    pub level: Level,
}

#[derive(Debug, Clone)]
pub struct ProjectAccess {
    pub project_id: ProjectId,
    pub organization_id: Uuid,
    pub user_id: UserId,
    pub level: Level,
}

/// Fails with `NotAuthenticated` without valid credentials, `NotFound` if the
/// object does not exist or the caller cannot see it, and `Forbidden` if the
/// caller can see it but the key lacks the scope. Requests that change something
/// with a session cookie are also checked for their origin.
#[async_trait]
pub trait Authorizer: Send + Sync {
    async fn team(
        &self,
        headers: &HeaderMap,
        team: TeamId,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError>;

    async fn project(
        &self,
        headers: &HeaderMap,
        project: ProjectId,
        scope: Scope,
    ) -> Result<ProjectAccess, ApiError>;

    /// The team that the caller opened last, or that of a secret key of a team. For
    /// addresses that name no team. It says nothing about access to it.
    async fn own_team(&self, _headers: &HeaderMap) -> Result<TeamId, ApiError> {
        Err(ApiError::NotFound)
    }

    /// Someone who manages the whole installation. `Forbidden` for everyone else, and
    /// for keys without the scope `*` or limited to some organisations or teams, also
    /// for reading. `write`: the request changes something. It must be true then, or
    /// a session cookie is not checked for its origin.
    async fn instance_admin(&self, headers: &HeaderMap, write: bool) -> Result<UserId, ApiError>;

    /// For server SDKs: a secret key of the team, or a personal key together
    /// with the public `token`.
    async fn sdk(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError>;
}
