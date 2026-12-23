//! AI observability. The events come in like all others and are in the events table;
//! this module adds what they cost, takes OpenTelemetry spans, and reads them as traces.
//! It also has the prompts of a project and the MCP server.

mod cost;
pub mod enrich;
pub mod mcp;
mod otel;
mod prices;
mod prompts;
mod references;
mod traces;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

/// All HTTP endpoints of this module, except [`mcp::router`].
pub fn routes() -> OpenApiRouter<Context> {
    traces::routes()
        .merge(prompts::routes())
        .merge(otel::routes())
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![]
}

/// Background work, until `stop`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}

/// At least the number of values in a JSON text.
pub(crate) fn json_values(body: &[u8]) -> usize {
    let mut count = 1;
    let mut bytes = body.iter();
    while let Some(byte) = bytes.next() {
        match byte {
            b',' | b':' | b'[' | b'{' => count += 1,
            b'"' => {
                while let Some(byte) = bytes.next() {
                    match byte {
                        b'\\' => _ = bytes.next(),
                        b'"' => break,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    count
}

/// JSON inside of a text, as models and libraries send it. Small values take up to 40 times
/// the memory of their text, so no more than `left` are read, for all texts together.
pub(crate) fn parse_text(text: &str, left: &mut usize) -> Option<serde_json::Value> {
    let count = json_values(text.as_bytes());
    if count > *left {
        return None;
    }
    let value = serde_json::from_str(text).ok()?;
    *left -= count;
    Some(value)
}
