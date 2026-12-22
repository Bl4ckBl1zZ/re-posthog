use std::io::Write as _;

use anyhow::{Context as _, bail};
use tokio_util::sync::CancellationToken;

/// Time for open requests to finish at shutdown.
const DRAIN: std::time::Duration = std::time::Duration::from_secs(5);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => serve().await,
        Some("openapi") => {
            let doc = app_api::openapi().to_pretty_json()?;
            writeln!(std::io::stdout(), "{doc}")?;
            Ok(())
        }
        Some("migrate") => app_migrate::cli(std::env::args().skip(2).collect()).await,
        Some(other) => bail!("unknown command `{other}`; use `serve`, `migrate` or `openapi`"),
    }
}

async fn serve() -> anyhow::Result<()> {
    let address = std::env::var("LISTEN").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    tracing::info!("listening on {}", listener.local_addr()?);
    let stop = CancellationToken::new();
    tokio::spawn({
        let stop = stop.clone();
        async move {
            shutdown().await;
            tracing::info!("shutting down");
            stop.cancel();
        }
    });
    let server = axum::serve(listener, app_api::router(None))
        .with_graceful_shutdown(stop.clone().cancelled_owned());
    // A client that never finishes its request must not hold up the shutdown:
    // container runtimes kill the process after 10 seconds.
    let deadline = async {
        stop.cancelled().await;
        tokio::time::sleep(DRAIN).await;
    };
    tokio::select! {
        result = server => result?,
        () = deadline => tracing::warn!("closed the remaining connections"),
    }
    Ok(())
}

/// Resolves on Ctrl-C or, on Unix, SIGTERM.
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
