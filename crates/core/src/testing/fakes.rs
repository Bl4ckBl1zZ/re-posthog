use std::collections::BTreeMap;
use std::net::IpAddr;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::{HeaderMap, header};
use bytes::Bytes;
use serde_json::json;
use uuid::Uuid;

use super::{MemoryLog, MemoryPersons};
use crate::auth::{Authorizer, Level, ProjectAccess, Scope, TeamAccess};
use crate::blob::{BlobError, BlobStore, validate_key};
use crate::clickhouse::ClickHouse;
use crate::config::Config;
use crate::context::Context;
use crate::error::ApiError;
use crate::geoip::GeoIp;
use crate::ids::{ProjectId, TeamId, UserId};
use crate::jobs::{JobQueue, NewJob};
use crate::live::LiveEvents;
use crate::persons::Properties;
use crate::query::{QueryEngine, QueryRequest, QueryResponse};
use crate::secrets::Secrets;
use crate::teams::{Team, TeamDirectory};

/// A team with default settings, the project `1000 + id`, and the token
/// `phc_test_<id>`.
pub fn team(id: i64) -> Team {
    Team {
        id: TeamId(id),
        project_id: ProjectId(1000 + id),
        organization_id: Uuid::from_u128(1),
        api_token: format!("phc_test_{id}"),
        timezone: "UTC".into(),
        week_starts_monday: false,
        anonymize_ips: false,
        person_properties_current: true,
        person_processing_opt_out: false,
        cookieless_enabled: false,
        drop_events_older_than_seconds: None,
        replay_enabled: true,
        replay_retention_days: 30,
        test_account_filters: json!([]),
        path_cleaning_filters: json!([]),
        app_urls: vec![],
        settings: json!({}),
    }
}

/// Knows the teams it is given.
#[derive(Clone)]
pub struct FakeTeams(pub Vec<Arc<Team>>);

#[async_trait]
impl TeamDirectory for FakeTeams {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        Ok(self.0.iter().find(|team| team.api_token == token).cloned())
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        Ok(self.0.iter().find(|team| team.id == id).cloned())
    }
}

/// Reads who is calling from the test's own header, `Authorization: Test <teams>`,
/// such as `Test 1,2` for access to teams 1 and 2 and their projects. After it can
/// come ` member` or ` admin`, otherwise it is an owner, and then ` readonly` for a
/// key without write scopes, ` only=insight,project` for a key with these scopes, or
/// ` instance` for someone who manages the installation.
pub struct FakeAuth(pub FakeTeams);

struct Caller {
    teams: Vec<TeamId>,
    level: Level,
    readonly: bool,
    /// Objects of the scopes. `None`: all.
    only: Option<Vec<String>>,
    instance: bool,
}

impl Caller {
    fn read(headers: &HeaderMap) -> Result<Self, ApiError> {
        let value = headers.get(header::AUTHORIZATION);
        let value = value.and_then(|value| value.to_str().ok()?.strip_prefix("Test "));
        let mut words = value.ok_or(ApiError::NotAuthenticated)?.split(' ');
        let teams = words.next().unwrap_or_default().split(',');
        let mut caller = Self {
            teams: teams.filter_map(|id| id.parse().ok().map(TeamId)).collect(),
            level: Level::Owner,
            readonly: false,
            only: None,
            instance: false,
        };
        for word in words {
            if let Some(objects) = word.strip_prefix("only=") {
                caller.only = Some(objects.split(',').map(str::to_owned).collect());
                continue;
            }
            match word {
                "member" => caller.level = Level::Member,
                "admin" => caller.level = Level::Admin,
                "readonly" => caller.readonly = true,
                "instance" => caller.instance = true,
                other => panic!("unknown word `{other}` in the test's credentials"),
            }
        }
        Ok(caller)
    }

    fn check(&self, visible: bool, scope: Scope) -> Result<(), ApiError> {
        let has = |only: &Vec<String>| only.iter().any(|object| object == scope.object);
        match visible {
            false => Err(ApiError::NotFound),
            true if !self.only.as_ref().is_none_or(has) => Err(ApiError::Forbidden),
            true if scope.write && self.readonly => Err(ApiError::Forbidden),
            true => Ok(()),
        }
    }
}

#[async_trait]
impl Authorizer for FakeAuth {
    async fn team(
        &self,
        headers: &HeaderMap,
        id: TeamId,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        let caller = Caller::read(headers)?;
        caller.check(caller.teams.contains(&id), scope)?;
        Ok(TeamAccess {
            team: self.0.by_id(id).await?.ok_or(ApiError::NotFound)?,
            user_id: Some(UserId(1)),
            level: caller.level,
        })
    }

    async fn project(
        &self,
        headers: &HeaderMap,
        project_id: ProjectId,
        scope: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        let caller = Caller::read(headers)?;
        let mut teams = self.0.0.iter().filter(|team| team.project_id == project_id);
        let team = teams.find(|team| caller.teams.contains(&team.id));
        caller.check(team.is_some(), scope)?;
        Ok(ProjectAccess {
            project_id,
            organization_id: team.ok_or(ApiError::NotFound)?.organization_id,
            user_id: UserId(1),
            level: caller.level,
        })
    }

    async fn instance_admin(&self, headers: &HeaderMap, _write: bool) -> Result<UserId, ApiError> {
        let caller = Caller::read(headers)?;
        if caller.instance && !caller.readonly {
            Ok(UserId(1))
        } else {
            Err(ApiError::Forbidden)
        }
    }

    /// Without a token, the credentials stand for a secret key of the first team.
    async fn sdk(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        let Some(token) = token else {
            let first = Caller::read(headers)?.teams.first().copied();
            let mut access = self
                .team(headers, first.ok_or(ApiError::NotAuthenticated)?, scope)
                .await?;
            access.user_id = None;
            return Ok(access);
        };
        let team = self.0.by_token(token).await?;
        self.team(headers, team.ok_or(ApiError::NotAuthenticated)?.id, scope)
            .await
    }
}

/// Keeps what was enqueued.
#[derive(Clone, Default)]
pub struct RecordedJobs(pub Arc<Mutex<Vec<NewJob>>>);

#[async_trait]
impl JobQueue for RecordedJobs {
    async fn enqueue(&self, job: NewJob) -> Result<(), ApiError> {
        self.0.lock().unwrap().push(job);
        Ok(())
    }

    /// Kept even if the transaction is rolled back.
    async fn enqueue_in(
        &self,
        _transaction: &mut sqlx::PgConnection,
        job: NewJob,
    ) -> Result<(), ApiError> {
        self.enqueue(job).await
    }
}

/// Gives the same results for every query, and keeps the requests.
#[derive(Clone, Default)]
pub struct FakeQueries {
    pub results: serde_json::Value,
    pub requests: Arc<Mutex<Vec<(TeamId, QueryRequest)>>>,
}

#[async_trait]
impl QueryEngine for FakeQueries {
    async fn run(&self, team: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError> {
        self.requests.lock().unwrap().push((team, request));
        Ok(QueryResponse {
            results: self.results.clone(),
            columns: None,
            types: None,
            has_more: false,
            is_cached: false,
            calculated_at: chrono::Utc::now(),
            more: serde_json::Map::new(),
        })
    }
}

#[derive(Clone, Default)]
pub struct MemoryBlobs(pub Arc<Mutex<BTreeMap<String, Bytes>>>);

#[async_trait]
impl BlobStore for MemoryBlobs {
    async fn put(&self, key: &str, data: Bytes) -> Result<(), BlobError> {
        validate_key(key)?;
        self.0.lock().unwrap().insert(key.into(), data);
        Ok(())
    }

    async fn get(&self, key: &str, range: Range<u64>) -> Result<Bytes, BlobError> {
        validate_key(key)?;
        let blobs = self.0.lock().unwrap();
        let data = blobs.get(key).ok_or(BlobError::NotFound)?;
        let (start, end) = (range.start as usize, range.end as usize);
        if start > end || end > data.len() {
            return Err(BlobError::Storage("range is outside the file".into()));
        }
        Ok(data.slice(start..end))
    }

    async fn size(&self, key: &str) -> Result<u64, BlobError> {
        validate_key(key)?;
        let blobs = self.0.lock().unwrap();
        let data = blobs.get(key).ok_or(BlobError::NotFound)?;
        Ok(data.len() as u64)
    }

    async fn delete(&self, key: &str) -> Result<(), BlobError> {
        validate_key(key)?;
        self.0.lock().unwrap().remove(key);
        Ok(())
    }

    async fn list(
        &self,
        prefix: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, BlobError> {
        let blobs = self.0.lock().unwrap();
        let keys = blobs.keys().filter(|key| key.starts_with(prefix));
        let keys = keys.filter(|key| key.as_str() > after);
        Ok(keys.take(limit).cloned().collect())
    }
}

/// Knows one network, 203.0.113.0/24, which is in Germany.
pub struct FakeGeoIp;

impl GeoIp for FakeGeoIp {
    fn properties(&self, ip: IpAddr) -> Properties {
        let known = matches!(ip, IpAddr::V4(ip) if ip.octets()[..3] == [203, 0, 113]);
        let mut properties = Properties::new();
        if known {
            properties.insert("$geoip_country_code".into(), "DE".into());
            properties.insert("$geoip_country_name".into(), "Germany".into());
            properties.insert("$geoip_city_name".into(), "Berlin".into());
        }
        properties
    }
}

/// Teams 1, 2 and 3. Team 3 is a second environment of team 1's project.
pub fn teams() -> Vec<Team> {
    let child = Team {
        project_id: team(1).project_id,
        ..team(3)
    };
    vec![team(1), team(2), child]
}

/// A context of fakes with [`teams`]. The databases are those of the lane, from
/// the environment, and are only opened when used.
pub fn context() -> Context {
    context_with(teams())
}

pub fn context_with(teams: Vec<Team>) -> Context {
    let config = Config::read(|name| {
        let default = match name {
            "PUBLIC_URL" => "http://localhost:8000",
            "SECRET_KEY" => "dGVzdCBrZXksIDMyIGJ5dGVzLCBub3Qgc2VjcmV0ISE=",
            "DATABASE_URL" => "postgres://dev:dev@127.0.0.1:15432/none",
            "CLICKHOUSE_URL" => "http://127.0.0.1:18123",
            "CLICKHOUSE_DATABASE" => "none",
            "CLICKHOUSE_USER" | "CLICKHOUSE_PASSWORD" => "dev",
            "CLICKHOUSE_READ_USER" | "CLICKHOUSE_READ_PASSWORD" => return std::env::var(name).ok(),
            // Nothing else comes from the environment.
            _ => return None,
        };
        let lane = name.starts_with("CLICKHOUSE") || name == "DATABASE_URL";
        let value = lane.then(|| std::env::var(name).ok()).flatten();
        Some(value.unwrap_or(default.into()))
    })
    .unwrap();
    let teams = FakeTeams(teams.into_iter().map(Arc::new).collect());
    Context {
        secrets: Secrets::new(&config.secret_key.0).unwrap(),
        postgres: sqlx::PgPool::connect_lazy(&config.database_url.0).unwrap(),
        clickhouse: ClickHouse::new(config.clickhouse.clone()).unwrap(),
        clickhouse_read: ClickHouse::new(config.clickhouse_read.clone())
            .unwrap()
            .strict(),
        config: Arc::new(config),
        log: Arc::new(MemoryLog::default()),
        blobs: Arc::new(MemoryBlobs::default()),
        auth: Arc::new(FakeAuth(teams.clone())),
        teams: Arc::new(teams),
        geoip: Arc::new(FakeGeoIp),
        persons: Arc::new(MemoryPersons::default()),
        jobs: Arc::new(RecordedJobs::default()),
        query: Arc::new(FakeQueries::default()),
        live: LiveEvents::default(),
    }
}

/// Applies both schemas to the lane's databases and adds the rows for [`teams`] and
/// user 1, so that foreign keys to them work. Can run in every test.
pub async fn seed(context: &Context) {
    crate::schema::migrate_postgres(&context.postgres)
        .await
        .unwrap();
    crate::schema::migrate_clickhouse(&context.postgres, &context.clickhouse)
        .await
        .unwrap();
    let mut transaction = context.postgres.begin().await.unwrap();
    // One test at a time.
    for statement in [
        "SELECT pg_advisory_xact_lock(7001)",
        "INSERT INTO organizations (id, name, slug) \
         VALUES ('00000000-0000-0000-0000-000000000001', 'Test', 'zz-seeded-for-tests') \
         ON CONFLICT (id) DO NOTHING",
        "INSERT INTO users (id, email) VALUES (1, 'user1@example.com') ON CONFLICT DO NOTHING",
        "INSERT INTO organization_members (organization_id, user_id, level) \
         VALUES ('00000000-0000-0000-0000-000000000001', 1, 15) ON CONFLICT DO NOTHING",
        // Rows that tests add must not get these ids.
        // Only once: another test may be drawing ids now.
        "SELECT setval('users_id_seq', 100000) FROM users_id_seq WHERE last_value < 100000",
        "SELECT setval('projects_id_seq', 100000) FROM projects_id_seq WHERE last_value < 100000",
        "SELECT setval('teams_id_seq', 100000) FROM teams_id_seq WHERE last_value < 100000",
    ] {
        sqlx::query(statement)
            .execute(&mut *transaction)
            .await
            .unwrap();
    }
    for team in teams() {
        insert_team(&mut transaction, &team).await;
    }
    transaction.commit().await.unwrap();
}

/// A team that no other test uses, with its own project. Needs [`seed`] first.
pub async fn new_team(context: &Context) -> Team {
    let id: i64 = sqlx::query_scalar("SELECT nextval('teams_id_seq')")
        .fetch_one(&context.postgres)
        .await
        .unwrap();
    let project = ProjectId(1_000_000_000 + id);
    let team = Team {
        project_id: project,
        ..team(id)
    };
    let mut connection = context.postgres.acquire().await.unwrap();
    insert_team(&mut connection, &team).await;
    team
}

/// Moves the project of a team to a new organization, for tests that change its settings:
/// all other test teams share one.
pub async fn own_organization(context: &Context, team: &Team) -> Uuid {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO organizations (id, name, slug) \
         SELECT id, 'Test', id::text FROM gen_random_uuid() id RETURNING id",
    )
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    sqlx::query("UPDATE projects SET organization_id = $2 WHERE id = $1")
        .bind(team.project_id)
        .bind(id)
        .execute(&context.postgres)
        .await
        .unwrap();
    id
}

async fn insert_team(connection: &mut sqlx::PgConnection, team: &Team) {
    sqlx::query(
        "INSERT INTO projects (id, organization_id, name) VALUES ($1, $2, 'Test') \
         ON CONFLICT DO NOTHING",
    )
    .bind(team.project_id)
    .bind(team.organization_id)
    .execute(&mut *connection)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, project_id, name, api_token, replay_enabled) \
         VALUES ($1, $2, 'Test', $3, true) ON CONFLICT DO NOTHING",
    )
    .bind(team.id)
    .bind(team.project_id)
    .bind(&team.api_token)
    .execute(&mut *connection)
    .await
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_credentials() {
        let auth = context().auth;
        let headers = |value: &str| {
            let value = value.parse().unwrap();
            HeaderMap::from_iter([(header::AUTHORIZATION, value)])
        };
        let read = Scope::read("insight");
        let member = headers("Test 1 member readonly");
        let access = auth.project(&member, ProjectId(1001), read).await.unwrap();
        assert_eq!(access.level, Level::Member);
        let write = auth.team(&member, TeamId(1), Scope::write("insight")).await;
        assert!(matches!(write, Err(ApiError::Forbidden)));
        let other = auth.project(&member, ProjectId(1002), read).await;
        assert!(matches!(other, Err(ApiError::NotFound)));
        let sibling = auth
            .project(&headers("Test 3"), ProjectId(1001), read)
            .await;
        assert!(sibling.is_ok(), "a second team of the project");
        let secret = auth.sdk(&headers("Test 2"), None, read).await.unwrap();
        assert_eq!((secret.team.id, secret.user_id), (TeamId(2), None));
        for refused in ["Test 1", "Test 1 instance readonly"] {
            let result = auth.instance_admin(&headers(refused), false).await;
            assert!(matches!(result, Err(ApiError::Forbidden)), "{refused}");
        }
        let nobody = auth.instance_admin(&HeaderMap::new(), false).await;
        assert!(matches!(nobody, Err(ApiError::NotAuthenticated)));
        let admin = auth.instance_admin(&headers("Test 1 instance"), true).await;
        assert_eq!(admin.unwrap(), UserId(1));
        let nobody = auth.team(&HeaderMap::new(), TeamId(1), read).await;
        assert!(matches!(nobody, Err(ApiError::NotAuthenticated)));
    }
}
