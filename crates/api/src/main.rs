use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use app_core::config::Config;
use app_core::error::ApiError;
use tokio_util::sync::CancellationToken;

/// The usual one keeps the memory of a flood of requests.
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() -> anyhow::Result<ExitCode> {
    // The server starts itself as this. It gets no settings and no other threads.
    if std::env::args().nth(1).as_deref() == Some(app_errors::READER) {
        return Ok(app_errors::read_source_map());
    }
    run()?;
    Ok(ExitCode::SUCCESS)
}

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env();
    // Standard output is for results, such as those of `migrate`.
    tracing_subscriber::fmt()
        .with_env_filter(filter.unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    // Without the message, which can hold data of customers.
    std::panic::set_hook(Box::new(|panic| {
        let place = panic.location().map(ToString::to_string);
        tracing::error!(place, "panic");
    }));
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["serve"] => serve().await,
        ["health"] => health().await,
        ["--version" | "version"] => {
            writeln!(std::io::stdout(), "{}", app_api::selftest::version())?;
            Ok(())
        }
        ["selftest"] => {
            write!(std::io::stdout(), "{}", app_api::selftest::run()?)?;
            Ok(())
        }
        ["openapi"] => {
            let doc = app_api::openapi().to_pretty_json()?;
            writeln!(std::io::stdout(), "{doc}")?;
            Ok(())
        }
        ["migrate", ..] => app_migrate::cli(args[1..].to_vec()).await,
        ["reset-password", email] => reset_password(email).await,
        ["make-admin", email] => make_admin(email).await,
        ["log", "reset", "--to-copy", copy] => reset_log(copy).await,
        ["log", "accept"] => accept_log().await,
        ["sessions", "rebuild"] => rebuild_sessions().await,
        _ => bail!(
            "unknown command; use `serve`, `health`, `--version`, `selftest`, `migrate`, `openapi`, \
             `reset-password <email>`, `make-admin <email>`, `log accept`, `log reset --to-copy <directory>` or \
             `sessions rebuild`"
        ),
    }
}

async fn serve() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let listener = tokio::net::TcpListener::bind(&config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        commit = app_api::commit(),
        "listening on {}",
        listener.local_addr()?
    );
    let stop = CancellationToken::new();
    tokio::spawn({
        let stop = stop.clone();
        async move {
            shutdown().await;
            tracing::info!("shutting down");
            stop.cancel();
        }
    });
    app_api::server::run(config, listener, stop).await
}

/// For the container runtime: is the server on this machine up? The image has no curl.
async fn health() -> anyhow::Result<()> {
    let listen = std::env::var("LISTEN").unwrap_or_default();
    let port = listen.rsplit(':').next().filter(|port| !port.is_empty());
    let url = format!("http://127.0.0.1:{}/_health", port.unwrap_or("8000"));
    let time = std::time::Duration::from_secs(4);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(time)
        .build()?;
    client.get(url).send().await?.error_for_status()?;
    Ok(())
}

/// Prints a link for someone who cannot sign in and gets no mail.
async fn reset_password(email: &str) -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let pool = sqlx::PgPool::connect(&config.database_url.0).await;
    let pool = pool.context("cannot connect to DATABASE_URL")?;
    let link = app_api::accounts::reset_link(&pool, &config.public_url, email).await;
    let link = link.map_err(|error| match error {
        ApiError::NotFound => anyhow::anyhow!("no active user has this e-mail address"),
        error => error.into(),
    })?;
    writeln!(std::io::stdout(), "{link}")?;
    eprintln!("It works once, within an hour. The second factor and API keys stay.");
    Ok(())
}

/// The first account manages the server. This is for others.
async fn make_admin(email: &str) -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let pool = sqlx::PgPool::connect(&config.database_url.0).await;
    let pool = pool.context("cannot connect to DATABASE_URL")?;
    let made = app_api::accounts::make_instance_admin(&pool, email).await;
    made.map_err(|error| match error {
        ApiError::NotFound => anyhow::anyhow!("no active user has this e-mail address"),
        error => error.into(),
    })?;
    eprintln!("This user can manage the server now, and create organizations.");
    Ok(())
}

/// After a backup of the databases was restored: processes again what came later.
async fn reset_log(copy: &str) -> anyhow::Result<()> {
    let data = std::env::var("DATA_DIR").unwrap_or_default();
    let data = PathBuf::from(if data.is_empty() { "/data" } else { &data });
    let positions = app_capture::disk_log::reset_to_copy(data.join("log"), copy).await?;
    for (stream, position) in positions {
        let (stream, offset) = (stream.name(), position.committed);
        writeln!(std::io::stdout(), "{stream}: continues at {offset}")?;
    }
    Ok(())
}

/// Sessions are made from the events, so nothing is lost. The server does the work.
async fn rebuild_sessions() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let clickhouse = app_core::clickhouse::ClickHouse::new(config.clickhouse)?;
    app_persons::sessions::forget(&clickhouse).await?;
    eprintln!(
        "The server makes all sessions again from the events. It begins within five minutes. \
         Until it is done, queries read the events, which is slower."
    );
    Ok(())
}

/// After the log was lost, or replaced on purpose. The server that refused goes on by
/// itself.
async fn accept_log() -> anyhow::Result<()> {
    let id = app_api::disk::accept(&Config::from_env()?).await?;
    writeln!(
        std::io::stdout(),
        "the log {id} belongs to this database now"
    )?;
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
