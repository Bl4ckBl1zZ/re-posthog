//! Puts all modules together and serves them.
//!
//! The server accepts events as soon as the log on disk is open. The databases may come
//! later: it waits for them, updates their schema, and then starts the background work.

use std::borrow::Cow;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use app_core::clickhouse::ClickHouse;
use app_core::config::Config;
use app_core::context::Context;
use app_core::live::LiveEvents;
use app_core::schema;
use app_core::secrets::Secrets;
use app_ingest::MaxMind;
use app_jobs::PgQueue;
use app_persons::PgPersons;
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse as _;
use axum::routing::get;
use axum::{Extension, Router};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use hyper_util::server::graceful::GracefulShutdown;
use tokio::io::Interest;
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;
use tower_http::compression::CompressionLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::accounts::{self, Accounts};
use crate::connections::{self, Connection, Incoming, Outgoing, Room};
use crate::disk::{self, Disk, Opened, Owner, ServerLog};

/// Time for the background work to finish at shutdown. Compose gives 40 seconds in all.
const FINISH: Duration = Duration::from_secs(20);
/// Then, for open requests.
const DRAIN: Duration = Duration::from_secs(5);
/// For clients that connect and send no request.
const HEADER_TIME: Duration = Duration::from_secs(30);
const RETRY: Duration = Duration::from_secs(2);
/// For a schema that somebody has to repair. A failed update may have cost work.
const STUCK_RETRY: Duration = Duration::from_secs(15);

/// Why the databases cannot be used yet. `None` once their schemas are up to date.
type Waiting = watch::Receiver<Option<String>>;

/// The app has no scripts from elsewhere and none in the page itself. Styles set by
/// scripts are allowed, because charts and lists place their parts that way. Styles, pictures
/// and fonts of other servers are for recorded pages: their frame inherits this policy.
pub(crate) const CONTENT_POLICY: &str = "default-src 'self'; script-src 'self'; \
    style-src 'self' 'unsafe-inline' https:; img-src 'self' data: blob: https:; \
    font-src 'self' data: https:; media-src 'self' data: blob: https:; connect-src 'self'; \
    worker-src 'self' blob:; frame-src 'self' blob:; object-src 'none'; base-uri 'none'; \
    form-action 'self'; frame-ancestors 'self'";

/// What all modules share. Needs no database yet, and the log is not open.
fn context(config: Config) -> anyhow::Result<(Context, Arc<Accounts>, Arc<ServerLog>)> {
    let config = Arc::new(config);
    let secrets = Secrets::new(&config.secret_key.0).context("SECRET_KEY")?;
    let postgres = sqlx::postgres::PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(10))
        .connect_lazy(&config.database_url.0)
        .context("DATABASE_URL")?;
    let clickhouse = ClickHouse::new(config.clickhouse.clone())?;
    let clickhouse_read = ClickHouse::new(config.clickhouse_read.clone())?.limited();
    let log = Arc::new(ServerLog::default());
    let accounts = Arc::new(Accounts::new(postgres.clone(), &config, secrets.clone())?);
    let persons = Arc::new(PgPersons::new(postgres.clone()));
    let database = Database {
        read: clickhouse_read.clone(),
        control: clickhouse.clone(),
    };
    let query = Engine::new(
        postgres.clone(),
        database,
        accounts.clone(),
        persons.clone(),
        config.cache_bytes / 4,
    );
    let context = Context {
        secrets,
        clickhouse,
        clickhouse_read,
        log: log.clone(),
        blobs: app_replay::blob::open_later(&config)?,
        auth: accounts.clone(),
        teams: accounts.clone(),
        geoip: Arc::new(MaxMind::open(config.geoip_database.as_deref())),
        persons,
        jobs: Arc::new(PgQueue(postgres.clone())),
        query: Arc::new(query),
        live: LiveEvents::default(),
        postgres,
        config,
    };
    Ok((context, accounts, log))
}

/// Runs until `stop`. An error in any part ends all of it, so that the process is
/// started again.
pub async fn run(
    config: Config,
    listener: TcpListener,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    run_with(config, listener, stop, disk::RETRY).await
}

/// `retry` is the time between two attempts to use a disk that did not work.
pub async fn run_with(
    config: Config,
    listener: TcpListener,
    stop: CancellationToken,
    retry: Duration,
) -> anyhow::Result<()> {
    let (context, accounts, log) = context(config)?;
    let disk = Disk {
        data: context.config.data_dir.clone(),
        log_max_bytes: context.config.log_max_bytes,
        log: log.clone(),
        blobs: context.blobs.clone(),
        owner: Owner {
            postgres: context.postgres.clone(),
            name: context.config.log_name.clone(),
        },
    };
    let mut last = disk.start().await;
    let (opened, is_open) = watch::channel(last == Opened::Yes);
    tokio::spawn({
        let (disk, stop) = (disk.clone(), stop.clone());
        async move {
            while !*opened.borrow() {
                let pause = match last {
                    Opened::Waits => retry.min(Duration::from_secs(1)),
                    _ => retry,
                };
                let wait = stop.run_until_cancelled(tokio::time::sleep(pause));
                if wait.await.is_none() {
                    return;
                }
                last = disk.open().await;
                if last == Opened::Yes {
                    tracing::info!("the log is open, so events are accepted");
                    opened.send_replace(true);
                }
            }
        }
    });
    let (tell, waiting) = watch::channel(Some("the databases are not ready yet".to_owned()));
    let router = router(context.clone(), accounts, waiting, log.clone()).layer(Extension(log));
    // Each proxy adds an address, and the connections are those of the last one.
    let is_behind_proxy = context.config.trusted_proxies > 0;
    let room = Arc::new(Room::new(connections::ROOM, is_behind_proxy));
    let mut work = tokio::spawn(background(
        context,
        disk.clone(),
        tell,
        is_open,
        stop.clone(),
    ));
    // Events are accepted until the background work has ended, which can take a while: some
    // SDKs give up within a second when nobody answers. What comes now waits in the log.
    let closing = CancellationToken::new();
    let mut broken = false;
    let ended = {
        let mut http = pin!(serve(listener, router, room, closing.clone()));
        let mut early = None;
        tokio::select! {
            // It only ends when told to.
            () = &mut http => {}
            () = stop.cancelled() => {}
            ended = &mut work => {
                stop.cancel();
                early = Some(ended);
            }
            why = disk.fails() => {
                tracing::error!(
                    "STOPPING BECAUSE OF THE DISK: {why}. What was acknowledged before is \
                     stored. The next start checks it. Look at the disk"
                );
                disk.note_end();
                broken = true;
                stop.cancel();
                closing.cancel();
            }
        }
        let ended = async {
            let ended = match early {
                Some(ended) => ended,
                None => match tokio::time::timeout(FINISH, &mut work).await {
                    Ok(ended) => ended,
                    Err(_) => {
                        tracing::warn!("background work did not end in time");
                        work.abort();
                        Ok(Ok(()))
                    }
                },
            };
            closing.cancel();
            ended
        };
        tokio::join!(ended, http).0
    };
    if broken {
        bail!("the disk failed");
    }
    ended.context("background work")?
}

fn router(
    context: Context,
    accounts: Arc<Accounts>,
    waiting: Waiting,
    log: Arc<ServerLog>,
) -> Router {
    let ready = {
        let context = context.clone();
        move || {
            let (context, waiting) = (context.clone(), waiting.clone());
            let refuses = log.refusal().is_some();
            async move {
                if refuses {
                    let what = "no events are accepted: the disk failed, or the log is not the \
                         right one. The output of the server says more\n";
                    return (StatusCode::SERVICE_UNAVAILABLE, what.to_owned());
                }
                match is_ready(&context, &waiting).await {
                    Ok(()) => (StatusCode::OK, "ready\n".to_owned()),
                    Err(what) => (StatusCode::SERVICE_UNAVAILABLE, format!("{what}\n")),
                }
            }
        }
    };
    let set = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    crate::router(Some(context))
        .route("/_ready", get(ready))
        .layer(Extension(accounts))
        .layer(axum::middleware::map_response(connections::note_size))
        .layer(CompressionLayer::new())
        .layer(set(header::CONTENT_SECURITY_POLICY, CONTENT_POLICY))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        // Links to a password reset have a secret in their path.
        .layer(set(header::REFERRER_POLICY, "same-origin"))
}

async fn is_ready(context: &Context, waiting: &Waiting) -> Result<(), Cow<'static, str>> {
    if let Some(what) = waiting.borrow().clone() {
        return Err(what.into());
    }
    let limit = Duration::from_secs(3);
    let postgres = sqlx::query("SELECT 1").execute(&context.postgres);
    if !matches!(tokio::time::timeout(limit, postgres).await, Ok(Ok(_))) {
        return Err("Postgres does not answer".into());
    }
    let clickhouse = context.clickhouse.statement("SELECT 1").timeout(limit);
    if clickhouse.execute().await.is_err() {
        return Err("ClickHouse does not answer".into());
    }
    Ok(())
}

/// `axum::serve` cannot set `half_close`. Without it hyper drops the request of a
/// browser that leaves the page while it sends its last events. For requests that only
/// read, [`connection`] looks itself whether the client has gone.
async fn serve(listener: TcpListener, router: Router, room: Arc<Room>, stop: CancellationToken) {
    let mut builder = auto::Builder::new(TokioExecutor::new());
    builder
        .http1()
        .half_close(true)
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIME)
        .max_buf_size(connections::AHEAD);
    // Nobody in front speaks HTTP/2 without TLS, and strangers could make it buffer much.
    let builder = builder.http1_only();
    let graceful = GracefulShutdown::new();
    let watching = tokio::spawn(room.clone().watch());
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                // Such as too many open files, which ends when others are closed.
                tracing::warn!(%error, "cannot accept a connection");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let guard = tokio::select! {
            () = stop.cancelled() => break,
            guard = room.enter(Some(peer.ip())) => guard,
        };
        let Some(guard) = guard else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let (read, write) = stream.into_split();
        let read = Arc::new(read);
        let open = guard.0.clone();
        let service = connection(router.clone(), peer, read.clone(), open.clone());
        let write = Outgoing::new(write, open.clone());
        let (client, room) = (read.clone(), room.clone());
        let read = Incoming {
            read,
            connection: open,
        };
        let stream = TokioIo::new(tokio::io::join(read, write));
        let connection = builder.serve_connection_with_upgrades(stream, service);
        let connection = graceful.watch(connection.into_owned());
        tokio::spawn(async move {
            // Clients that went away. Nothing to do about them.
            let _ = connection.await;
            room.leave(&guard.0, client.as_ref().as_ref());
            drop((client, guard));
        });
    }
    drop(listener);
    if tokio::time::timeout(DRAIN, graceful.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("closed the remaining connections");
    }
    watching.abort();
}

fn connection(
    router: Router,
    peer: SocketAddr,
    client: Arc<OwnedReadHalf>,
    open: Arc<Connection>,
) -> impl hyper::service::Service<
    Request<hyper::body::Incoming>,
    Response = axum::response::Response,
    Error = Infallible,
    Future: Send + 'static,
> + Clone {
    service_fn(move |mut request: Request<hyper::body::Incoming>| {
        request.extensions_mut().insert(ConnectInfo(peer));
        // Not of SDKs: they can send events with GET too.
        let path = request.uri().path();
        // Tools that change something finish on their own when `/mcp` is left.
        let only_reads = path.trim_end_matches('/') == "/mcp"
            || path.starts_with("/api/")
                && (request.method() == Method::GET || path.contains("/query"));
        let (router, client, open) = (router.clone(), client.clone(), open.clone());
        let request = request.map(|body| open.begin(Body::new(body)));
        async move {
            let answer = async {
                let answer = router.oneshot(request).await?;
                Ok(open.answer(answer))
            };
            if !only_reads {
                return answer.await;
            }
            // Dropping the answer stops its query, or takes it out of the queue.
            tokio::select! {
                biased;
                answer = answer => answer,
                () = gone(client.as_ref().as_ref()) => {
                    Ok(StatusCode::REQUEST_TIMEOUT.into_response())
                }
            }
        }
    })
}

/// Returns once the client has closed the connection.
async fn gone(client: &TcpStream) {
    while let Ok(ready) = client.ready(Interest::READABLE).await {
        if ready.is_read_closed() {
            return;
        }
        // It has sent its next request already.
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Runs a part on a thread of its own. The compiler cannot prove that some of them may
/// move between threads, and this way they do not have to.
async fn on_thread<F>(
    name: &'static str,
    start: impl FnOnce() -> F + Send + 'static,
) -> (&'static str, anyhow::Result<()>)
where
    F: Future<Output = anyhow::Result<()>>,
{
    let runtime = tokio::runtime::Handle::current();
    let (send, done) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new().name(name.to_owned());
    let spawned = thread.spawn(move || {
        let _ = send.send(runtime.block_on(start()));
    });
    if let Err(error) = spawned {
        return (name, Err(error.into()));
    }
    let result = done.await.unwrap_or_else(|_| Err(anyhow!("panicked")));
    (name, result)
}

/// Waits for both databases, updates them, then runs the work of all modules.
async fn background(
    context: Context,
    disk: Disk,
    tell: watch::Sender<Option<String>>,
    mut is_open: watch::Receiver<bool>,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let migrated = stop.run_until_cancelled(migrate(&context, &tell)).await;
    if migrated.is_none() {
        return Ok(());
    }
    tell.send_replace(None);
    // The pages work without the log, but what reads it does not.
    let opened = stop.run_until_cancelled(is_open.wait_for(|is_open| *is_open));
    if !matches!(opened.await, Some(Ok(_))) {
        return Ok(());
    }
    let belongs = async {
        loop {
            match disk.belongs().await {
                Ok(belongs) => return belongs,
                Err(error) => tracing::warn!(%error, "cannot ask Postgres which log is its own"),
            }
            tokio::time::sleep(RETRY).await;
        }
    };
    if stop.run_until_cancelled(belongs).await != Some(true) {
        // If it does not, the server ends, and the next start does not open it.
        stop.cancelled().await;
        return Ok(());
    }
    tracing::info!("ready");

    let mut handlers = accounts::jobs();
    handlers.extend(app_alerts::jobs());
    handlers.extend(app_ai::jobs());
    handlers.extend(app_capture::jobs());
    handlers.extend(app_cohorts::jobs());
    handlers.extend(app_deletion::jobs());
    handlers.extend(app_errors::jobs());
    handlers.extend(app_destinations::jobs());
    handlers.extend(app_experiments::jobs());
    handlers.extend(app_flags::jobs());
    handlers.extend(app_ingest::jobs());
    handlers.extend(app_jobs::jobs());
    handlers.extend(app_logs::jobs());
    handlers.extend(app_persons::jobs());
    handlers.extend(app_product::jobs());
    handlers.extend(app_query::jobs());
    handlers.extend(app_replay::jobs());
    handlers.extend(app_surveys::jobs());

    let mut parts = JoinSet::new();
    macro_rules! start {
        ($name:literal, $run:path $(, $handlers:ident)?) => {
            let (context, stop) = (context.clone(), stop.clone());
            parts.spawn(on_thread($name, move || $run(context, $($handlers,)? stop)));
        };
    }
    start!("accounts", accounts::run);
    start!("alerts", app_alerts::run);
    start!("ai", app_ai::run);
    start!("capture", app_capture::run);
    start!("destinations", app_destinations::run);
    start!("experiments", app_experiments::run);
    start!("flags", app_flags::run);
    start!("ingestion", app_ingest::run);
    start!("logs", app_logs::run);
    start!("persons", app_persons::run);
    start!("insights", app_product::run);
    start!("queries", app_query::run);
    start!("recordings", app_replay::run);
    start!("jobs", app_jobs::run, handlers);
    {
        let stop = stop.clone();
        parts.spawn(async move { ("the log", disk.remember(stop).await) });
    }
    while let Some(ended) = parts.join_next().await {
        let (name, result): (&str, _) = ended.context("a part panicked")?;
        result.with_context(|| name)?;
        if !stop.is_cancelled() {
            bail!("{name} ended");
        }
    }
    Ok(())
}

/// `deploy/lib.sh` waits as long as the app says this.
const UPDATING: &str = "updating the database";

/// Until both schemas are up to date. The log on disk accepts events all the time.
async fn migrate(context: &Context, tell: &watch::Sender<Option<String>>) {
    let mut last = String::new();
    loop {
        let result = async {
            schema::migrate_postgres(&context.postgres).await?;
            // Also while another process does it, or ClickHouse rewrites a table.
            tell.send_replace(Some(UPDATING.into()));
            schema::migrate_clickhouse(&context.postgres, &context.clickhouse).await
        };
        let Err(error) = result.await else { return };
        tell.send_replace(Some(error.public()));
        // Once for each cause, as this repeats until it is gone.
        let text = error.to_string();
        let is_new = text != last;
        last.clone_from(&text);
        let retry = match error {
            schema::Error::Away { .. } => {
                if is_new {
                    tracing::warn!("waiting: {text}");
                }
                RETRY
            }
            schema::Error::Stuck { .. } => {
                if is_new {
                    tracing::error!(
                        "NOTHING IS PROCESSED: {text}. Events are accepted and kept on disk \
                         until this is solved"
                    );
                }
                STUCK_RETRY
            }
        };
        tokio::time::sleep(retry).await;
    }
}

#[cfg(test)]
mod tests {
    use axum::routing::post;
    use futures::StreamExt as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    async fn start(router: Router, size: usize) -> (SocketAddr, Arc<Room>, CancellationToken) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (room, stop) = (Arc::new(Room::new(size, false)), CancellationToken::new());
        tokio::spawn(serve(listener, router, room.clone(), stop.clone()));
        (address, room, stop)
    }

    async fn ask(address: SocketAddr, request: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = vec![0; 4096];
        let count = stream.read(&mut answer).await.unwrap_or(0);
        let text = String::from_utf8_lossy(&answer[..count]).into_owned();
        (stream, text)
    }

    /// It has sent everything, so it is not slow, however long this server takes.
    #[tokio::test]
    async fn a_request_that_waits_for_us_is_not_closed_for_others() {
        let handler = async |body: Body| {
            tokio::time::sleep(Duration::from_secs(3)).await;
            axum::body::to_bytes(body, 100).await.unwrap()
        };
        // For the request with its body, and a few more.
        let (address, _room, stop) =
            start(Router::new().route("/", post(handler)), 200 * 1024).await;
        let request = "POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 5\r\n\r\nhello";
        let first = tokio::spawn(async move { ask(address, request).await.1 });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut others = vec![];
        for _ in 0..60 {
            others.push(TcpStream::connect(address).await.unwrap());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        let answer = first.await.unwrap();
        assert!(
            answer.starts_with("HTTP/1.1 200") && answer.ends_with("hello"),
            "{answer}"
        );
        let mut byte = [0];
        let first = tokio::time::timeout(Duration::from_secs(1), others[0].read(&mut byte)).await;
        assert!(matches!(first, Ok(Ok(0) | Err(_))), "the oldest made room");
        stop.cancel();
    }

    /// An SDK drops its events after a 400, and sends them again if there is no answer.
    #[tokio::test]
    async fn who_is_closed_for_others_gets_no_answer() {
        let handler = async |body: Body| match axum::body::to_bytes(body, 1 << 20).await {
            Ok(_) => StatusCode::OK,
            Err(_) => StatusCode::BAD_REQUEST,
        };
        let (address, _room, stop) =
            start(Router::new().route("/", post(handler)), 200 * 1024).await;
        let request = "POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 500000\r\n\r\nhello";
        let slow = tokio::spawn(async move { ask(address, request).await.1 });
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut others = vec![];
        for _ in 0..12 {
            others.push(TcpStream::connect(address).await.unwrap());
        }
        let answer = tokio::time::timeout(Duration::from_secs(5), slow).await;
        assert_eq!(answer.expect("it is closed").unwrap(), "");
        stop.cancel();
    }

    #[tokio::test]
    async fn connections_rest_after_any_answer() {
        let streamed = async || {
            let parts = futures::stream::iter(["ab", "cd"]).map(Ok::<_, std::io::Error>);
            ([(header::CONTENT_LENGTH, "4")], Body::from_stream(parts))
        };
        let router = Router::new()
            .route("/text", get(async || "text"))
            .route("/streamed", get(streamed))
            .route("/none", get(async || StatusCode::NO_CONTENT));
        let (address, room, stop) = start(router, 1 << 20).await;
        let mut open = vec![];
        for (method, path) in [
            ("HEAD", "/text"),
            ("GET", "/text"),
            ("HEAD", "/streamed"),
            ("GET", "/streamed"),
            ("GET", "/none"),
            ("GET", "/unknown"),
        ] {
            let request = format!("{method} {path} HTTP/1.1\r\nhost: a\r\n\r\n");
            let (stream, answer) = ask(address, &request).await;
            assert!(answer.starts_with("HTTP/1.1 "), "{answer}");
            open.push(stream);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(room.idle(), open.len(), "{method} {path}");
        }
        stop.cancel();
    }

    /// SDKs can send events with GET, and a page that closes does not wait for the answer.
    #[tokio::test]
    async fn only_queries_stop_when_the_client_leaves() {
        let slow = || async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            "done"
        };
        let router = Router::new()
            .route("/e/", get(slow))
            .route("/api/slow", get(slow));
        let (address, _room, stop) = start(router, 1 << 20).await;
        for (path, status) in [("/e/?data=x", "200"), ("/api/slow", "408")] {
            let mut client = TcpStream::connect(address).await.unwrap();
            let request = format!("GET {path} HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n");
            client.write_all(request.as_bytes()).await.unwrap();
            client.shutdown().await.unwrap();
            let mut answer = String::new();
            client.read_to_string(&mut answer).await.unwrap();
            let start = format!("HTTP/1.1 {status}");
            assert!(answer.starts_with(&start), "{path}: {answer}");
        }
        stop.cancel();
    }
}
