//! Kinds of queries that other crates answer, such as the results of experiments. Their
//! answers have a shape of their own.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::ApiError;
use async_trait::async_trait;
use axum::http::HeaderMap;
use serde_json::Value;

#[async_trait]
pub trait Node: Send + Sync {
    /// The caller may read queries of the team. What else they need, the node checks.
    async fn run(
        &self,
        context: &Context,
        headers: &HeaderMap,
        access: &TeamAccess,
        query: &Value,
    ) -> Result<Value, ApiError>;
}

type Nodes = RwLock<HashMap<&'static str, Arc<dyn Node>>>;

static NODES: std::sync::LazyLock<Nodes> = std::sync::LazyLock::new(Nodes::default);

/// Call this where the crate gives its routes. Again is fine.
pub fn register(kind: &'static str, node: Arc<dyn Node>) {
    let mut nodes = NODES.write().unwrap_or_else(PoisonError::into_inner);
    nodes.insert(kind, node);
}

pub(crate) fn find(kind: &str) -> Option<Arc<dyn Node>> {
    let nodes = NODES.read().unwrap_or_else(PoisonError::into_inner);
    nodes.get(kind).cloned()
}
