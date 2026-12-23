//! Running insight and HogQL queries.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::ids::{TeamId, UserId};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// A cached result, if it is recent enough for the date range.
    #[default]
    CacheAllowed,
    Recalculate,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct QueryRequest {
    /// A query node in PostHog's format, with its `kind`.
    pub query: Value,
    /// Dashboard filters, laid over those of the query.
    #[serde(default)]
    pub filters_override: Option<Value>,
    #[serde(default)]
    pub variables_override: Option<Value>,
    #[serde(default)]
    pub freshness: Freshness,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct QueryResponse {
    /// Shape depends on the kind of query.
    pub results: Value,
    /// Column names and types, for HogQL.
    pub columns: Option<Vec<String>>,
    pub types: Option<Vec<String>>,
    pub has_more: bool,
    pub is_cached: bool,
    pub calculated_at: chrono::DateTime<chrono::Utc>,
    /// What only some kinds have, such as `resolved_date_range`.
    #[serde(default, flatten)]
    pub more: serde_json::Map<String, Value>,
}

#[async_trait]
pub trait QueryEngine: Send + Sync {
    /// The caller has checked access to `team`. The engine itself makes sure that
    /// the query reads no other team.
    async fn run(&self, team: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError>;

    /// The same for one person. When many queries wait, everyone gets a turn, so the
    /// dashboard of one person does not hold up the others.
    async fn run_for(
        &self,
        team: TeamId,
        _user: Option<UserId>,
        request: QueryRequest,
    ) -> Result<QueryResponse, ApiError> {
        self.run(team, request).await
    }
}
