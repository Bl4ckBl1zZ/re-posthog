//! Accounts and access: users, sessions, organisations, projects, environments
//! and API keys. Implements `Authorizer` and `TeamDirectory`.
//!
//! The server builds one [`Accounts`], puts it in the context as `auth` and
//! `teams`, and adds it to the router as an `Extension(Arc<Accounts>)`, where the
//! handlers find it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::config::Config;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use app_core::network::Network;
use app_core::secrets::Secrets;
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;
use moka::future::Cache;
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouter};
use utoipa_axum::routes;

mod access;
mod activity;
mod change;
pub mod clock;
mod comments;
mod crypto;
mod http;
mod invites;
mod keys;
mod limits;
mod login;
mod me;
mod oauth;
mod organizations;
mod people;
mod pictures;
mod projects;
mod teams;

pub use app_core::mail;
use app_core::password::Hasher;
use clock::{Clock, RealClock};
pub(crate) use http::body_limit;
pub use http::{check_large, remember_peer};
pub use keys::SCOPE_OBJECTS;
use limits::{Limits, Place, Queues, Running};
pub use login::{make_instance_admin, reset_link};
use mail::{Mailer, SmtpMailer};

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("PUBLIC_URL must look like https://analytics.example.com, without a path")]
    PublicUrl,
    #[error("SMTP_URL or EMAIL_FROM: {0}")]
    Mail(#[from] mail::MailError),
}

pub struct Accounts {
    pool: PgPool,
    /// Address in the browser, as it stands in `Origin`.
    site: String,
    trusted_proxies: usize,
    client_ip_header: Option<HeaderName>,
    signup_enabled: bool,
    clock: Arc<dyn Clock>,
    /// Without one, links are shown to an admin.
    mailer: Option<Arc<dyn Mailer>>,
    secrets: Secrets,
    /// For documents of apps.
    network: Network,
    hasher: Hasher,
    /// For old API keys, so that they do not hold up logins.
    key_hasher: Hasher,
    /// In front of it. No more than can wait there, so that nobody is refused.
    old_key_queues: Queues,
    limits: Limits,
    logins: Running,
    /// Where users have signed in from. The attempts of others do not slow them down.
    known: Cache<Place, ()>,
    /// Random, see `check_login`.
    seed: i64,
    directory: teams::Directory,
    /// Hashes of keys that were looked for in every old format.
    unknown_keys: Cache<String, ()>,
}

impl Accounts {
    pub fn new(pool: PgPool, config: &Config, secrets: Secrets) -> Result<Self, SetupError> {
        let mailer = match &config.email {
            Some(email) => {
                let mailer = SmtpMailer::new(&email.smtp_url.0, &email.from)?;
                Some(Arc::new(mailer) as Arc<dyn Mailer>)
            }
            None => None,
        };
        let clock: Arc<dyn Clock> = Arc::new(RealClock(Instant::now()));
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        Ok(Self {
            directory: teams::Directory::new(pool.clone(), config.cache_bytes / 8),
            site: origin(&config.public_url).ok_or(SetupError::PublicUrl)?,
            trusted_proxies: config.trusted_proxies,
            client_ip_header: config.client_ip_header.clone(),
            signup_enabled: config.signup_enabled,
            hasher: Hasher::new(cpus.div_ceil(2).min(4)),
            key_hasher: Hasher::new(cpus.div_ceil(4).min(2)),
            old_key_queues: Queues::new(app_core::password::MAX_WAITING),
            limits: Limits::new(&clock),
            clock,
            logins: Running::default(),
            seed: rand::random(),
            known: Cache::builder()
                .max_capacity(100_000)
                .time_to_idle(Duration::from_secs(30 * 24 * 60 * 60))
                .support_invalidation_closures()
                .build(),
            unknown_keys: Cache::builder()
                .max_capacity(5_000)
                .time_to_live(access::UNKNOWN_KEY)
                .build(),
            pool,
            secrets,
            network: config.network(),
            mailer,
        })
    }

    /// Instead of the mail server from the configuration.
    #[must_use]
    pub fn with_mailer(mut self, mailer: Arc<dyn Mailer>) -> Self {
        self.mailer = Some(mailer);
        self
    }

    /// For tests. All limits start again.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.limits = Limits::new(&clock);
        self.clock = clock;
        self
    }
}

/// How long the activity log is kept.
const KEEP_ACTIVITY_DAYS: i32 = 365;

/// Deletes sessions, links, invites and tokens that have ended, which do not work any more in
/// any case, old activity, and what people have deleted and not brought back.
struct DeleteExpired;

#[async_trait]
impl JobHandler for DeleteExpired {
    fn kind(&self) -> &'static str {
        "accounts.delete_expired"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(24 * 60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: serde_json::Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        for query in [
            "DELETE FROM sessions WHERE expires_at < now()",
            "DELETE FROM one_time_tokens WHERE expires_at < now()",
            "DELETE FROM organization_invites WHERE expires_at < now() - interval '30 days'",
            "DELETE FROM oauth_tokens WHERE expires_at < now()",
            "DELETE FROM oauth_grants g WHERE created_at < now() - interval '1 day'
                 AND NOT EXISTS (SELECT 1 FROM oauth_tokens t WHERE t.grant_id = g.id)",
            // Those that registered and that nobody connected, or not for more than a year.
            "DELETE FROM oauth_clients c
             WHERE coalesce(used_at + interval '400 days', created_at + interval '2 days') < now()
                 AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = c.id)",
            // Its answers go with the first of a thread. They are hidden since then.
            "DELETE FROM comments WHERE deleted_at < now() - interval '30 days'",
            "DELETE FROM annotations WHERE deleted_at < now() - interval '30 days'",
            "DELETE FROM surveys WHERE deleted_at < now() - interval '30 days'",
        ] {
            let done = sqlx::query(query).execute(&context.postgres).await;
            done.map_err(|error| JobError::Retry(error.to_string()))?;
        }
        let old = "DELETE FROM activity_log WHERE created_at < now() - make_interval(days => $1)";
        let done = sqlx::query(old).bind(KEEP_ACTIVITY_DAYS);
        let done = done.execute(&context.postgres).await;
        done.map_err(|error| JobError::Retry(error.to_string()))?;
        Ok(())
    }
}

pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(DeleteExpired)]
}

#[async_trait]
impl TeamDirectory for Accounts {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        self.directory.by_token(token).await
    }

    async fn by_token_to_store(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        self.directory.by_token_to_store(token).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        self.directory.by_id(id).await
    }

    async fn forget(&self, teams: &[TeamId]) {
        self.directory.forget_ids(teams).await;
    }
}

/// The address as browsers send it in `Origin`, or `None` if it has a path.
fn origin(site: &str) -> Option<String> {
    let site = site.trim_end_matches('/').to_ascii_lowercase();
    let uri: axum::http::Uri = site.parse().ok()?;
    let scheme = uri.scheme_str()?;
    let host = uri.host()?;
    if !matches!(scheme, "http" | "https") || uri.path() != "/" || uri.query().is_some() {
        return None;
    }
    if uri.authority()?.as_str().contains('@') {
        return None;
    }
    match uri.port_u16() {
        Some(port) if (scheme, port) != ("https", 443) && (scheme, port) != ("http", 80) => {
            Some(format!("{scheme}://{host}:{port}"))
        }
        _ => Some(format!("{scheme}://{host}")),
    }
}

/// The address of this server without a path at the end, as the metadata for apps has it.
pub(crate) fn site(public_url: &str) -> String {
    origin(public_url).unwrap_or_else(|| public_url.trim_end_matches('/').to_owned())
}

/// Adds the path without its last slash as well, for tools that leave it out.
/// The description only has the form with the slash.
fn add(
    router: OpenApiRouter<Context>,
    route: UtoipaMethodRouter<Context>,
) -> OpenApiRouter<Context> {
    let path = route.1.paths.keys().next().cloned().unwrap_or_default();
    let router = match path.strip_suffix('/') {
        Some(short) => router.route(short, route.2.clone()),
        None => router,
    };
    router.routes(route)
}

/// Background work, until `stop`. All of it is in `jobs`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    let routes: Vec<UtoipaMethodRouter<Context>> = vec![
        routes!(login::preflight),
        routes!(login::sign_up),
        routes!(login::show_invite, login::accept_invite),
        routes!(login::login),
        routes!(login::second_factor),
        routes!(login::logout),
        routes!(login::request_reset),
        routes!(login::check_reset),
        routes!(login::complete_reset),
        routes!(me::get_me, me::update_me, me::delete_me),
        routes!(invites::list),
        routes!(invites::accept, invites::decline),
        routes!(me::request_email_verification),
        routes!(me::verify_email),
        routes!(me::change_email),
        routes!(me::cancel_email_change),
        routes!(me::two_factor_status),
        routes!(me::two_factor_start),
        routes!(me::two_factor_validate),
        routes!(me::two_factor_backup_codes),
        routes!(me::two_factor_disable),
        routes!(me::list_sessions),
        routes!(me::end_session),
        routes!(me::end_other_sessions),
        routes!(organizations::list, organizations::create),
        routes!(
            organizations::retrieve,
            organizations::update,
            organizations::delete
        ),
        routes!(organizations::list_members),
        routes!(organizations::update_member, organizations::remove_member),
        routes!(organizations::reset_member_password),
        routes!(people::project_access),
        routes!(people::belongings),
        routes!(organizations::list_invites, organizations::create_invite),
        routes!(organizations::create_invites),
        routes!(organizations::delete_invite),
        routes!(organizations::resend_invite),
        routes!(
            projects::list_in_organization,
            projects::create_in_organization
        ),
        routes!(activity::organization_activity),
        routes!(activity::export_organization_activity),
        routes!(projects::list, projects::create),
        routes!(projects::retrieve, projects::update, projects::delete),
        routes!(projects::move_project),
        routes!(projects::list_members),
        routes!(projects::put_member, projects::remove_member),
        routes!(projects::list_environments, projects::create_environment),
        routes!(activity::project_activity),
        routes!(activity::export_project_activity),
        routes!(comments::list, comments::create),
        routes!(comments::count),
        routes!(comments::items),
        routes!(comments::update),
        routes!(comments::complete),
        routes!(comments::reopen),
        routes!(comments::react),
        routes!(
            pictures::get_user,
            pictures::put_user,
            pictures::delete_user
        ),
        routes!(
            pictures::get_organization,
            pictures::put_organization,
            pictures::delete_organization
        ),
        routes!(
            pictures::get_project,
            pictures::put_project,
            pictures::delete_project
        ),
        routes!(
            projects::get_environment,
            projects::update_environment,
            projects::delete_environment
        ),
        routes!(projects::reset_token),
        routes!(projects::apply_test_account_filter),
        routes!(keys::list_secret, keys::create_secret),
        routes!(keys::update_secret, keys::revoke_secret),
        routes!(keys::roll_secret),
        routes!(keys::list_personal, keys::create_personal),
        routes!(
            keys::get_personal,
            keys::update_personal,
            keys::delete_personal
        ),
        routes!(keys::roll_personal),
        routes!(oauth::consent::show, oauth::consent::decide),
        routes!(oauth::consent::list),
        routes!(oauth::consent::disconnect),
    ];
    let router = routes.into_iter().fold(OpenApiRouter::new(), add);
    let router = oauth::routes(router);
    router.layer(map_response(no_store))
}

/// Answers hold tokens and addresses.
async fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    // Pictures say something else.
    let control = headers.entry(header::CACHE_CONTROL);
    control.or_insert(HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_addresses_become_origins() {
        for (site, expected) in [
            ("https://A.example.com/", Some("https://a.example.com")),
            ("https://a.example.com:443", Some("https://a.example.com")),
            ("http://localhost:8000", Some("http://localhost:8000")),
            ("https://a.example.com/path", None),
            ("https://user@a.example.com", None),
            ("a.example.com", None),
            ("ftp://a.example.com", None),
        ] {
            assert_eq!(origin(site).as_deref(), expected, "{site}");
        }
    }
}
