use std::collections::HashMap;
use std::sync::Arc;

use app_core::auth::{Level, TeamAccess};
use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::persons::{
    Merge, MergeKind, PersonChange, PersonResult, PersonStore, Properties, Unread,
};
use app_core::teams::Team;
use app_core::testing::{FakeAuth, FakeTeams, RecordedJobs, context_with, new_team, seed, teams};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{AssertSqlSafe, Connection};
use uuid::Uuid;

use crate::PgPersons;
use crate::edit::Also;

/// A deletion with the events.
pub const EVENTS: Also = Also {
    events: true,
    recordings: false,
};

/// A Postgres schema for one test, with teams whose ids no other test has: they share
/// ClickHouse.
pub struct Setup {
    pub context: Context,
    pub store: PgPersons,
    pub teams: Vec<Team>,
    pub jobs: RecordedJobs,
}

impl Setup {
    pub async fn new() -> Self {
        Self::with_connections(5).await
    }

    pub async fn with_connections(connections: u32) -> Self {
        let mut context = context_with(teams());
        let schema = format!("t_{}", Uuid::new_v4().simple());
        let create = AssertSqlSafe(format!("CREATE SCHEMA {schema}"));
        sqlx::query(create)
            .execute(&context.postgres)
            .await
            .unwrap();
        let options: PgConnectOptions = context.config.database_url.0.parse().unwrap();
        let options = options.options([("search_path", &schema)]);
        let pool = PgPoolOptions::new().max_connections(connections);
        context.postgres = pool.connect_lazy_with(options);
        seed(&context).await;
        let first = i64::from(Uuid::new_v4().as_fields().0) + 1_000_000;
        sqlx::query("SELECT setval('teams_id_seq', $1 * 10)")
            .bind(first)
            .execute(&context.postgres)
            .await
            .unwrap();
        let teams = vec![new_team(&context).await, new_team(&context).await];
        let store = PgPersons::new(context.postgres.clone());
        let jobs = RecordedJobs::default();
        let known = FakeTeams(teams.iter().cloned().map(Arc::new).collect());
        context.persons = Arc::new(store.clone());
        context.jobs = Arc::new(jobs.clone());
        context.auth = Arc::new(FakeAuth(known.clone()));
        context.teams = Arc::new(known);
        Self {
            context,
            store,
            teams,
            jobs,
        }
    }

    pub fn team(&self) -> TeamId {
        self.teams[0].id
    }

    pub fn access(&self, team: TeamId) -> TeamAccess {
        TeamAccess {
            team: Arc::new(Team {
                id: team,
                ..self.teams[0].clone()
            }),
            user_id: None,
            level: Level::Owner,
        }
    }

    pub async fn apply(&self, changes: Vec<PersonChange>) -> Vec<PersonResult> {
        let batch = Uuid::new_v4().to_string();
        self.store
            .apply(self.team(), &batch, changes)
            .await
            .unwrap()
    }

    /// Uuid and properties of the person now.
    /// How many round trips this takes.
    pub async fn steps_of(&self, changes: &[PersonChange]) -> usize {
        let store = self.store.cut_at(usize::MAX);
        let batch = Uuid::new_v4().to_string();
        let done = store.apply(self.team(), &batch, changes.to_vec()).await;
        done.unwrap();
        store.steps_taken()
    }

    pub async fn now(&self, distinct_id: &str) -> Option<(Uuid, Value)> {
        let person = self.store.person(self.team(), distinct_id).await.unwrap()?;
        Some((person.uuid, plain(&person.properties)))
    }

    pub async fn execute(&self, sql: &'static str) {
        let query = sqlx::query(sql).bind(self.team());
        query.execute(&self.context.postgres).await.unwrap();
    }

    /// The versions so far are from a clock that was ahead.
    pub async fn clock_goes_back(&self) {
        self.execute("UPDATE persons SET version = 9000000000000000 + id WHERE team_id = $1")
            .await;
        self.execute(
            "UPDATE person_distinct_ids SET version = 9000000000000000 WHERE team_id = $1",
        )
        .await;
        self.execute(
            "UPDATE person_versions SET last_version = 9000000000100000 WHERE team_id = $1",
        )
        .await;
    }

    pub async fn number(&self, sql: &'static str) -> i64 {
        let query = sqlx::query_scalar(sql).bind(self.team());
        query.fetch_one(&self.context.postgres).await.unwrap()
    }

    /// All rows for ClickHouse so far, in order.
    pub async fn outbox(&self) -> Vec<(String, Value)> {
        sqlx::query_as("SELECT kind, payload FROM person_outbox ORDER BY id")
            .fetch_all(&self.context.postgres)
            .await
            .unwrap()
    }

    /// The rows that ClickHouse would show after all of these.
    pub async fn latest(&self, kind: &str, key: &str) -> HashMap<String, Value> {
        let mut latest: HashMap<String, Value> = HashMap::new();
        for (_, row) in self.outbox().await.into_iter().filter(|(of, _)| of == kind) {
            let key = row[key].as_str().unwrap().to_owned();
            let version = |row: &Value| row["version"].as_i64().unwrap();
            if latest
                .get(&key)
                .is_none_or(|last| version(last) <= version(&row))
            {
                latest.insert(key, row);
            }
        }
        latest
    }

    /// Tests that look at all of a table in ClickHouse run one after the other.
    pub async fn clickhouse_alone(&self) -> sqlx::PgConnection {
        let url = &self.context.config.database_url.0;
        let mut connection = sqlx::PgConnection::connect(url).await.unwrap();
        sqlx::query("SELECT pg_advisory_lock(7002)")
            .execute(&mut connection)
            .await
            .unwrap();
        connection
    }

    pub async fn finish(self) {
        let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
            .fetch_one(&self.context.postgres)
            .await
            .unwrap();
        assert!(schema.starts_with("t_"));
        let drop = AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE"));
        sqlx::query(drop)
            .execute(&self.context.postgres)
            .await
            .unwrap();
    }
}

pub fn at(second: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_750_000_000 + second, 0).unwrap()
}

pub fn object(value: Value) -> Properties {
    value.as_object().unwrap().clone()
}

pub fn plain(properties: &Properties) -> Value {
    let mut properties = properties.clone();
    properties.remove("$creator_event_uuid");
    properties.into()
}

pub fn change(distinct_id: &str, second: i64, set: Value) -> PersonChange {
    PersonChange {
        distinct_id: distinct_id.into(),
        event_uuid: Uuid::new_v4(),
        timestamp: at(second),
        process: true,
        merge: None,
        identify: false,
        force: false,
        set: object(set),
        set_once: object(json!({})),
        unset: vec![],
        unread: None,
    }
}

pub fn personless(distinct_id: &str, second: i64) -> PersonChange {
    PersonChange {
        process: false,
        ..change(distinct_id, second, json!({}))
    }
}

pub fn merge(distinct_id: &str, second: i64, source: &str, kind: MergeKind) -> PersonChange {
    PersonChange {
        merge: Some(Merge {
            source: source.into(),
            kind,
        }),
        identify: true,
        ..change(distinct_id, second, json!({}))
    }
}

/// The same change as a large one comes: not read yet.
pub fn unread(change: PersonChange) -> PersonChange {
    let text = |properties: &Properties| serde_json::to_string(properties).unwrap();
    PersonChange {
        unread: Some(Unread::Text {
            set: text(&change.set),
            set_once: text(&change.set_once),
            unset: serde_json::to_string(&change.unset).unwrap(),
        }),
        set: Properties::new(),
        set_once: Properties::new(),
        unset: vec![],
        ..change
    }
}
