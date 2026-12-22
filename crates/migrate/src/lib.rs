//! Migration from an existing PostHog.

pub mod convert;

/// `analytics migrate <args>`. Runs beside the server, which owns the data
/// directory, so it must not open the disk log.
pub async fn cli(_args: Vec<String>) -> anyhow::Result<()> {
    anyhow::bail!("not implemented")
}
