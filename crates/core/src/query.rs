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

/// Columns of a query that can say which person a row is about, the best one first.
/// The last one has distinct ids, the others ids of persons.
pub const PERSON_COLUMNS: [&str; 6] = [
    "person_id",
    "actor_id",
    "id",
    "actor",
    "person",
    "distinct_id",
];

/// The persons in the result of a query, each once.
#[derive(Debug, Clone, Default)]
pub struct People {
    pub ids: Vec<String>,
    /// They are distinct ids, and not the uuids of persons.
    pub are_distinct_ids: bool,
}

/// Why a query has not started yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Waits {
    /// Others are before it.
    ForTurn,
    /// Another query that takes minutes has to end first. Only one runs at a time.
    ForLong,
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

    /// What the request with this name of the same person waits for. `None` if it runs,
    /// or if there is no such request.
    fn waits(&self, _team: TeamId, _user: Option<UserId>, _name: &str) -> Option<Waits> {
        None
    }

    /// The server stops: queries that wait end at once, and no more begin.
    fn stop(&self) {}

    /// Writes down which events were queried since the last time. Without errors: these
    /// counts may get lost.
    async fn save_usage(&self) {}

    /// All persons of an `ActorsQuery` or of a `HogQLQuery` that has one of
    /// [`PERSON_COLUMNS`], in one run and without the limits of a page.
    async fn people(&self, team: TeamId, query: &Value) -> Result<People, ApiError> {
        let _ = (team, query);
        Err(ApiError::invalid("query", "This needs the query engine."))
    }

    /// An `ActorsQuery` with the overrides of the request inside, which finds the same
    /// persons as the request. To keep a query apart from its dashboard.
    fn with_overrides(&self, request: &QueryRequest) -> Result<Value, ApiError> {
        let _ = request;
        Err(ApiError::invalid("query", "This needs the query engine."))
    }
}
