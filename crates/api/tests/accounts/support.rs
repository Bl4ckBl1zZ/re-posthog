//! A server on the lane's Postgres, and people who use it. Every test makes its own
//! organisations, so tests can run at the same time.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_api::accounts::Accounts;
use app_api::accounts::clock::Clock;
use app_api::accounts::mail::{Mail, MailError, Mailer, SmtpMailer};
use app_core::context::Context;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::{Extension, Router};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use tokio::sync::watch;
use tower::ServiceExt as _;
use uuid::Uuid;

/// Looks, 20 ms or more apart, before a test gives up. Only one that fails gets there.
const PATIENCE: usize = 3000;
pub const ORIGIN: &str = "http://localhost:8000";
pub const PASSWORD: &str = "correct horse battery";
/// Of `PASSWORD`, from Django, with few rounds so that tests are fast.
pub fn fast_hash() -> String {
    use base64::engine::general_purpose::STANDARD;
    let hash = pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(PASSWORD.as_bytes(), b"salt", 10);
    format!("pbkdf2_sha256$10$salt${}", STANDARD.encode(hash))
}

/// Stands still, so that no limit recovers during a test. Who sleeps goes on at once,
/// or when the test lets them.
#[derive(Default)]
pub struct TestClock {
    held: watch::Sender<bool>,
    sleeps: watch::Sender<Vec<Duration>>,
}

#[async_trait::async_trait]
impl Clock for TestClock {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    async fn sleep(&self, time: Duration) {
        self.sleeps.send_modify(|sleeps| sleeps.push(time));
        let free = |held: &bool| !held;
        self.held.subscribe().wait_for(free).await.unwrap();
    }
}

impl TestClock {
    /// From now on, who sleeps does not go on.
    pub fn hold(&self) {
        self.held.send_replace(true);
    }

    pub fn release(&self) {
        self.held.send_replace(false);
    }

    /// Those in seconds since the last call.
    pub fn sleeps(&self) -> Vec<u64> {
        let sleeps = self.sleeps.send_replace(vec![]);
        sleeps.iter().map(Duration::as_secs).collect()
    }

    /// Waits until so many have begun to sleep.
    pub async fn until_asleep(&self, count: usize) {
        let enough = |sleeps: &Vec<Duration>| sleeps.len() >= count;
        self.sleeps.subscribe().wait_for(enough).await.unwrap();
    }
}

/// Keeps mails in memory. Those to an address that begins with `broken-` fail.
#[derive(Default)]
pub struct LogMailer(pub Mutex<Vec<Mail>>);

#[async_trait::async_trait]
impl Mailer for LogMailer {
    async fn send(&self, mail: Mail) -> Result<(), MailError> {
        if mail.to.starts_with("broken-") {
            return SmtpMailer::new("", "").map(drop);
        }
        self.0.lock().unwrap().push(mail);
        Ok(())
    }
}

pub struct Server {
    pub context: Context,
    pub accounts: Arc<Accounts>,
    pub pool: PgPool,
    pub router: Router,
    pub mails: Arc<LogMailer>,
    pub clock: Arc<TestClock>,
}

#[derive(Clone, Default)]
pub struct Reply {
    pub status: StatusCode,
    pub body: Value,
    pub headers: HeaderMap,
}

impl Reply {
    pub fn code(&self) -> &str {
        self.body["code"].as_str().unwrap_or_default()
    }

    /// `name=value` of the cookie that was set.
    pub fn cookie(&self) -> Option<String> {
        let cookie = self.headers.get(header::SET_COOKIE)?.to_str().unwrap();
        Some(cookie.split(';').next().unwrap().to_owned())
    }

    #[track_caller]
    pub fn expect(self, status: u16) -> Self {
        assert_eq!(self.status.as_u16(), status, "{}", self.body);
        self
    }
}

/// How a request identifies itself.
#[derive(Clone, Debug)]
pub enum As {
    Nobody,
    /// `session=...`
    Cookie(String),
    Key(String),
}

impl As {
    pub fn headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        match self {
            Self::Nobody => {}
            Self::Cookie(cookie) => {
                headers.insert(header::COOKIE, cookie.parse().unwrap());
                headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
            }
            Self::Key(key) => {
                let value = format!("Bearer {key}").parse().unwrap();
                headers.insert(header::AUTHORIZATION, value);
            }
        }
        headers
    }
}

#[derive(Clone, Debug)]
pub struct Person {
    pub id: i64,
    pub uuid: Uuid,
    pub email: String,
    pub cookie: As,
}

impl Server {
    /// On the database that all tests share.
    pub async fn new(mail: bool) -> Self {
        let context = app_core::testing::context();
        // Otherwise a person here gets the id 1, which other tests expect to be theirs.
        app_core::testing::seed(&context).await;
        Self::with(context, mail).await
    }

    pub async fn with(mut context: Context, mail: bool) -> Self {
        app_core::schema::migrate_postgres(&context.postgres)
            .await
            .unwrap();
        // Other tests expect the user with id 1 to be theirs.
        sqlx::query(
            "SELECT setval('users_id_seq', 100000) FROM users_id_seq WHERE last_value < 100000",
        )
        .execute(&context.postgres)
        .await
        .unwrap();
        let pool = context.postgres.clone();
        let mails = Arc::new(LogMailer::default());
        let accounts = Accounts::new(pool.clone(), &context.config, context.secrets.clone());
        let clock = Arc::new(TestClock::default());
        let mut accounts = accounts.unwrap().with_clock(clock.clone());
        if mail {
            accounts = accounts.with_mailer(mails.clone());
        }
        let accounts = Arc::new(accounts);
        context.auth = accounts.clone();
        context.teams = accounts.clone();
        let router = app_api::router(Some(context.clone())).layer(Extension(accounts.clone()));
        Self {
            context,
            accounts,
            pool,
            router,
            mails,
            clock,
        }
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        // A stream of events goes on for minutes.
        let kind = headers.get(header::CONTENT_TYPE);
        let bytes = if kind.is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream")) {
            Default::default()
        } else {
            response.into_body().collect().await.unwrap().to_bytes()
        };
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            body,
            headers,
        }
    }

    /// Without a body.
    pub fn request(&self, who: &As, method: &str, path: &str) -> Request<Body> {
        let request = Request::builder().method(method).uri(path);
        let mut request = request.body(Body::empty()).unwrap();
        *request.headers_mut() = who.headers();
        request
    }

    /// Runs the request until it waits for a lock of `db`, then commits `db`. A request
    /// that does not wait at all is fine for this, so that the caller sees its answer.
    pub async fn while_locked(
        &self,
        mut db: sqlx::Transaction<'static, sqlx::Postgres>,
        request: impl Future<Output = Reply>,
    ) -> Reply {
        let mut request = std::pin::pin!(request);
        tokio::select! {
            reply = &mut request => return reply,
            () = self.until_blocked(&mut db) => {}
        }
        db.commit().await.unwrap();
        request.await
    }

    /// Waits until some request waits for a lock of this connection.
    pub async fn until_blocked(&self, db: &mut sqlx::PgConnection) {
        let own: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(db)
            .await
            .unwrap();
        for _ in 0..PATIENCE {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                     WHERE $1 = ANY(pg_blocking_pids(pid)))",
            )
            .bind(own)
            .fetch_one(&self.pool)
            .await
            .unwrap();
            if blocked {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nothing waits");
    }

    /// Without a body if it is null. Borrows only the server, so that several
    /// calls can be prepared and then run at the same time.
    pub fn call<'a>(
        &'a self,
        who: &As,
        method: &str,
        path: &str,
        body: Value,
    ) -> impl Future<Output = Reply> + use<'a> {
        let mut request = Request::builder().method(method).uri(path);
        *request.headers_mut().unwrap() = who.headers();
        let body = if body.is_null() {
            Body::empty()
        } else {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        };
        self.send(request.body(body).unwrap())
    }

    pub fn get<'a>(&'a self, who: &As, path: &str) -> impl Future<Output = Reply> + use<'a> {
        self.call(who, "GET", path, Value::Null)
    }

    pub fn post<'a>(
        &'a self,
        who: &As,
        path: &str,
        body: Value,
    ) -> impl Future<Output = Reply> + use<'a> {
        self.call(who, "POST", path, body)
    }

    /// A POST without credentials from this address.
    pub fn call_from<'a>(
        &'a self,
        address: &str,
        path: &str,
        body: Value,
    ) -> impl Future<Output = Reply> + use<'a> {
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/json")
            .extension(peer(address))
            .body(Body::from(body.to_string()));
        self.send(request.unwrap())
    }

    pub async fn person(&self) -> Person {
        let email = format!("{}@example.com", random());
        let (id, uuid): (i64, Uuid) = sqlx::query_as(
            "INSERT INTO users (email, name, password_hash) VALUES ($1, 'Somebody', $2)
             RETURNING id, uuid",
        )
        .bind(&email)
        .bind(fast_hash())
        .fetch_one(&self.pool)
        .await
        .unwrap();
        Person {
            id,
            uuid,
            email,
            cookie: self.session(id).await,
        }
    }

    pub async fn session(&self, user: i64) -> As {
        let token = random();
        sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, verified_at, expires_at)
             VALUES ($1, $2, now(), now() + interval '1 day')",
        )
        .bind(Sha256::digest(&token).to_vec())
        .bind(user)
        .execute(&self.pool)
        .await
        .unwrap();
        As::Cookie(format!("session={token}"))
    }

    pub async fn organization(&self) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO organizations (name, slug) VALUES ('Acme', $1) RETURNING id",
        )
        .bind(random())
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    pub async fn join(&self, organization: Uuid, person: &Person, level: i16) {
        sqlx::query(
            "INSERT INTO organization_members (organization_id, user_id, level) VALUES ($1, $2, $3)",
        )
        .bind(organization)
        .bind(person.id)
        .bind(level)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub async fn member(&self, organization: Uuid, level: i16) -> Person {
        let person = self.person().await;
        self.join(organization, &person, level).await;
        person
    }

    /// Ids of the project and its environments.
    pub async fn project(
        &self,
        organization: Uuid,
        private: bool,
        teams: usize,
    ) -> (i64, Vec<i64>) {
        let project: i64 = sqlx::query_scalar(
            "INSERT INTO projects (id, organization_id, name, is_private)
             VALUES (nextval('teams_id_seq'), $1, 'Shop', $2) RETURNING id",
        )
        .bind(organization)
        .bind(private)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let mut ids = Vec::new();
        for _ in 0..teams {
            let id = sqlx::query_scalar(
                "INSERT INTO teams (project_id, name, api_token) VALUES ($1, 'Env', $2) RETURNING id",
            );
            let token = format!("phc_{}", random());
            let id = id.bind(project).bind(token).fetch_one(&self.pool).await;
            ids.push(id.unwrap());
        }
        (project, ids)
    }

    pub async fn project_member(&self, organization: Uuid, project: i64, user: i64, admin: bool) {
        sqlx::query(
            "INSERT INTO project_members (project_id, organization_id, user_id, is_admin)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(project)
        .bind(organization)
        .bind(user)
        .bind(admin)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub async fn token(&self, team: i64) -> String {
        sqlx::query_scalar("SELECT api_token FROM teams WHERE id = $1")
            .bind(team)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    pub async fn personal_key(
        &self,
        user: i64,
        scopes: &[&str],
        teams: Option<&[i64]>,
        organizations: Option<&[Uuid]>,
    ) -> As {
        let key = format!("phx_{}", random());
        self.stored_key(user, &sha256_form(&key), scopes, teams, organizations)
            .await;
        As::Key(key)
    }

    /// An old key with an empty mask allows slow checks for every key. Tests that have
    /// one, or need that there is none, hold this.
    pub async fn empty_masks(&self) -> sqlx::Transaction<'static, sqlx::Postgres> {
        let mut db = self.pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(1835102059)")
            .execute(&mut *db)
            .await
            .unwrap();
        db
    }

    /// The mask fits no key.
    pub async fn stored_key(
        &self,
        user: i64,
        stored: &str,
        scopes: &[&str],
        teams: Option<&[i64]>,
        organizations: Option<&[Uuid]>,
    ) {
        let scopes: Vec<_> = scopes.iter().map(|scope| (*scope).to_owned()).collect();
        sqlx::query(
            "INSERT INTO personal_api_keys
                 (user_id, label, secure_value, mask_value, scopes, scoped_teams,
                  scoped_organizations)
             VALUES ($1, 'test', $2, 'phx_...!!!!', $3, $4, $5)",
        )
        .bind(user)
        .bind(stored)
        .bind(scopes)
        .bind(teams)
        .bind(organizations)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    pub async fn set_mask(&self, user: i64, mask: &str) {
        sqlx::query("UPDATE personal_api_keys SET mask_value = $2 WHERE user_id = $1")
            .bind(user)
            .bind(mask)
            .execute(&self.pool)
            .await
            .unwrap();
    }

    pub async fn team_key(&self, team: i64, scopes: &[&str]) -> As {
        let key = format!("phs_{}", random());
        let scopes: Vec<_> = scopes.iter().map(|scope| (*scope).to_owned()).collect();
        sqlx::query(
            "INSERT INTO team_secret_keys (team_id, secure_value, scopes) VALUES ($1, $2, $3)",
        )
        .bind(team)
        .bind(sha256_form(&key))
        .bind(scopes)
        .execute(&self.pool)
        .await
        .unwrap();
        As::Key(key)
    }

    /// Turns the second factor on and returns the secret.
    pub async fn second_factor(&self, user: i64) -> Vec<u8> {
        let secret = Sha256::digest(random()).to_vec();
        let sealed = self.context.secrets.seal(&format!("totp:{user}"), &secret);
        sqlx::query(
            "INSERT INTO totp_devices (user_id, encrypted_secret, confirmed_at) VALUES ($1, $2, now())",
        )
        .bind(user)
        .bind(sealed)
        .execute(&self.pool)
        .await
        .unwrap();
        secret
    }

    pub async fn backup_codes(&self, user: i64, codes: &[&str]) {
        for code in codes {
            let secrets = &self.context.secrets;
            let hash = secrets.code_hash(app_core::ids::UserId(user), code);
            sqlx::query("INSERT INTO backup_codes (user_id, code_hash) VALUES ($1, $2)")
                .bind(user)
                .bind(hash)
                .execute(&self.pool)
                .await
                .unwrap();
        }
    }

    /// The session between the password and the code.
    pub async fn pending(&self, user: i64) -> As {
        let token = random();
        sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, expires_at)
             VALUES ($1, $2, now() + interval '10 minutes')",
        )
        .bind(Sha256::digest(&token).to_vec())
        .bind(user)
        .execute(&self.pool)
        .await
        .unwrap();
        As::Cookie(format!("session={token}"))
    }

    pub fn mails_to(&self, address: &str) -> Vec<Mail> {
        let mails = self.mails.0.lock().unwrap().clone();
        mails
            .into_iter()
            .filter(|mail| mail.to == address)
            .collect()
    }

    /// The one after the first `before`.
    pub async fn next_mail_to(&self, address: &str, before: usize) -> Mail {
        for _ in 0..PATIENCE {
            if let Some(mail) = self.mails_to(address).into_iter().nth(before) {
                return mail;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no mail came");
    }

    /// Waits for mail that is sent in the background.
    pub async fn mail_to(&self, address: &str) -> Mail {
        for _ in 0..PATIENCE {
            let mails = self.mails.0.lock().unwrap().clone();
            if let Some(mail) = mails.into_iter().rfind(|mail| mail.to == address) {
                return mail;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no mail came");
    }
}

/// For a request from this address.
pub fn peer(address: &str) -> ConnectInfo<std::net::SocketAddr> {
    ConnectInfo((address.parse::<std::net::IpAddr>().unwrap(), 1234).into())
}

/// Made by an admin on a server without mail.
pub async fn reset_link(
    server: &Server,
    organization: Uuid,
    admin: &Person,
    user: &Person,
) -> String {
    let path = format!(
        "/api/organizations/{organization}/members/{}/password_reset/",
        user.uuid
    );
    let link = server.post(&admin.cookie, &path, Value::Null).await;
    link_token(link.expect(200).body["link"].as_str().unwrap())
}

pub fn sha256_form(key: &str) -> String {
    let hash = Sha256::digest(key);
    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256${hex}")
}

pub fn random() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let random: [u8; 24] = rand::random();
    let random = URL_SAFE_NO_PAD.encode(random).replace(['-', '_'], "x");
    format!("{}{number}", random.to_lowercase())
}

/// The last part of the link in a mail or answer.
pub fn link_token(text: &str) -> String {
    let start = text.find("http").unwrap();
    let link = text[start..].split_whitespace().next().unwrap();
    link.rsplit('/').next().unwrap().to_owned()
}

/// The code that an app shows, `shift` steps from now.
pub fn code(secret: &[u8], shift: i64) -> String {
    let step = chrono::Utc::now().timestamp() / 30 + shift;
    use hmac::{Hmac, KeyInit as _, Mac as _};
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret).unwrap();
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let at = usize::from(hash[19] & 15);
    let word = u32::from_be_bytes(hash[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", word % 1_000_000)
}

pub fn login(email: &str, password: &str) -> Value {
    json!({ "email": email, "password": password })
}
