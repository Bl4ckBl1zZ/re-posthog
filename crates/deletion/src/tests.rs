#![allow(clippy::unwrap_used)]

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::jobs::JobError;
use app_core::teams::Team;
use app_core::testing::{context, new_team, seed};
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use crate::erase::{check, clickhouse_tables, erase, postgres_tables};
use crate::request::{Deletion, State, What, request};

/// Tables of the whole installation, or that the job empties in another way.
const WITHOUT_TEAM: [&str; 17] = [
    "_sqlx_migrations",
    "cookieless_salts",
    "data_deletions",
    "disk_log",
    // By what is inside their rows.
    "jobs",
    "person_outbox",
    "migration_acceptances",
    "migration_copied",
    "migration_finding_parts",
    "migration_findings",
    "migration_paused",
    "migration_state",
    "migration_units",
    "schedules",
    // Files of several teams. A job of recordings erases what has no rows.
    "recording_files",
    "recording_removed_ranges",
    "recording_storage",
];

async fn start() -> (Context, Team, Team) {
    let context = context();
    seed(&context).await;
    let teams = (new_team(&context).await, new_team(&context).await);
    (context, teams.0, teams.1)
}

async fn ask(context: &Context, what: What) -> Result<Deletion, ApiError> {
    let mut transaction = context.postgres.begin().await.unwrap();
    let deletion = request(&mut transaction, what, Some(1)).await?;
    transaction.commit().await.unwrap();
    Ok(deletion)
}

async fn run(context: &Context, id: i64) -> Result<(), JobError> {
    erase(context, id, &CancellationToken::new()).await
}

async fn sql(context: &Context, sql: &str, team: &Team) {
    let sql = sql.replace("$T", &team.id.to_string());
    let sql = sql.replace("$P", &team.project_id.to_string());
    let run = sqlx::raw_sql(sqlx::AssertSqlSafe(sql));
    run.execute(&context.postgres).await.unwrap();
}

async fn state(context: &Context, id: i64) -> Deletion {
    sqlx::query_as("SELECT * FROM data_deletions WHERE id = $1")
        .bind(id)
        .fetch_one(&context.postgres)
        .await
        .unwrap()
}

async fn is_live(context: &Context, team: &Team) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT FROM live_teams WHERE id = $1)")
        .bind(team.id)
        .fetch_one(&context.postgres)
        .await
        .unwrap()
}

/// Something in every table of ClickHouse, and in those of Postgres that do not go with
/// the rows of accounts.
async fn fill(context: &Context, team: &Team) {
    for table in clickhouse_tables(context).await.unwrap() {
        let insert = format!("INSERT INTO `{table}` (team_id) VALUES ({})", team.id);
        context
            .clickhouse
            .statement(insert)
            .execute()
            .await
            .unwrap();
    }
    sql(
        context,
        "INSERT INTO persons (team_id, uuid, properties, version, created_at)
             VALUES ($T, gen_random_uuid(), '{}', 1, now());
         INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
             SELECT team_id, 'a', id, 1 FROM persons WHERE team_id = $T;
         INSERT INTO person_deletions (team_id, person_uuid, delete_events)
             VALUES ($T, gen_random_uuid(), true);
         INSERT INTO groups (team_id, type_index, group_key, properties, version, created_at)
             VALUES ($T, 0, 'g', '{}', 1, now());
         INSERT INTO cohorts (project_id, name) VALUES ($P, 'c');
         INSERT INTO jobs (kind, payload) VALUES ('test.deletion', '{\"team_id\": $T}')",
        team,
    )
    .await;
    let key = format!("media/{}/x", team.id);
    context.blobs.put(&key, "x".into()).await.unwrap();
}

#[tokio::test]
async fn everything_of_a_project_goes_and_nothing_else() {
    let (context, team, other) = start().await;
    fill(&context, &team).await;
    fill(&context, &other).await;
    let project = What::Project(team.project_id.0);
    let asked = ask(&context, project).await.unwrap();
    assert_eq!((asked.state, asked.requested_by), (State::Waiting, Some(1)));
    assert_eq!(asked.team_ids, [team.id.0]);
    assert!(asked.due_at > chrono::Utc::now() + chrono::Duration::hours(23));
    assert_eq!(ask(&context, project).await.unwrap().id, asked.id);
    assert!(!is_live(&context, &team).await && is_live(&context, &other).await);
    let nothing = ask(&context, What::Project(-1)).await;
    assert!(matches!(nothing, Err(ApiError::NotFound)));

    let ids = [team.id.to_string()];
    assert!(check(&context, &asked, &ids).await.is_err());
    // Again is harmless, as after a stop.
    for _ in 0..2 {
        run(&context, asked.id).await.unwrap();
    }
    let done = state(&context, asked.id).await;
    assert_eq!(done.state, State::Done);
    check(&context, &done, &ids).await.unwrap();
    let files = |team: &Team| {
        let prefix = format!("media/{}/", team.id);
        let blobs = context.blobs.clone();
        async move { blobs.list(&prefix, &prefix, 10).await.unwrap().len() }
    };
    assert_eq!((files(&team).await, files(&other).await), (0, 1));

    // Every table still has what the other project put in.
    let theirs = Deletion {
        project_ids: vec![other.project_id.0],
        team_ids: vec![other.id.0],
        ..done
    };
    let theirs_ids = [other.id.to_string()];
    for table in clickhouse_tables(&context).await.unwrap() {
        let rows = context.clickhouse.statement(format!(
            "SELECT 1 FROM `{table}` WHERE team_id = {}",
            other.id
        ));
        assert!(!rows.execute().await.unwrap().is_empty(), "{table}");
    }
    let persons: i64 = sqlx::query_scalar("SELECT count(*) FROM persons WHERE team_id = $1")
        .bind(other.id)
        .fetch_one(&context.postgres)
        .await
        .unwrap();
    assert_eq!(persons, 1);
    assert!(check(&context, &theirs, &theirs_ids).await.is_err());
    assert!(!postgres_tables(&context, &theirs).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_cancelled_deletion_deletes_nothing() {
    let (context, team, _) = start().await;
    let project = ask(&context, What::Project(team.project_id.0))
        .await
        .unwrap();
    let environment = ask(&context, What::Team(team.id.0)).await.unwrap();
    assert_eq!(environment.project_ids, [0_i64; 0]);
    let send = async |id: i64, auth: Option<&str>| {
        let app = crate::routes().split_for_parts().0;
        let mut request = Request::post(format!("/api/instance/deletions/{id}/cancel/"));
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let app = app.with_state(context.clone());
        let request = request.body(Body::empty()).unwrap();
        app.oneshot(request).await.unwrap().status().as_u16()
    };
    let admin = Some("Test 1 instance");
    assert_eq!(send(project.id, None).await, 401);
    assert_eq!(send(project.id, Some("Test 1")).await, 403);
    assert_eq!(send(-1, admin).await, 404);
    assert_eq!(send(project.id, admin).await, 200);
    assert_eq!(send(project.id, admin).await, 200);
    // The environment was deleted for itself.
    assert!(!is_live(&context, &team).await);
    assert_eq!(send(environment.id, admin).await, 200);
    assert!(is_live(&context, &team).await);
    run(&context, project.id).await.unwrap();
    assert_eq!(state(&context, project.id).await.state, State::Cancelled);
    assert!(is_live(&context, &team).await);

    // The mark is what counts, also if the row says something else.
    let again = ask(&context, What::Project(team.project_id.0))
        .await
        .unwrap();
    assert_ne!(again.id, project.id);
    let unmark = "UPDATE projects SET deletion_requested_at = NULL WHERE id = $P";
    sql(&context, unmark, &team).await;
    run(&context, again.id).await.unwrap();
    assert_eq!(state(&context, again.id).await.state, State::Cancelled);
    assert!(is_live(&context, &team).await);

    let last = ask(&context, What::Team(team.id.0)).await.unwrap();
    run(&context, last.id).await.unwrap();
    assert_eq!(send(last.id, admin).await, 409);

    let app = crate::routes()
        .split_for_parts()
        .0
        .with_state(context.clone());
    let list = Request::get("/api/instance/deletions").header("authorization", "Test 1 instance");
    let list = app
        .oneshot(list.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let list = list.into_body().collect().await.unwrap().to_bytes();
    let list: Value = serde_json::from_slice(&list).unwrap();
    let mut listed = list["results"].as_array().unwrap().iter();
    assert!(listed.any(|row| row["id"] == last.id && row["state"] == "done"));
}

/// Dashboards and insights of the whole project have the id of its first environment.
#[tokio::test]
async fn the_first_environment_goes_only_with_the_others() {
    let (context, team, _) = start().await;
    let second: i64 = sqlx::query_scalar(
        "INSERT INTO teams (project_id, name, api_token)
         VALUES ($1, 'second', 'phc_' || gen_random_uuid()) RETURNING id",
    )
    .bind(team.project_id)
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    let dashboard = "INSERT INTO dashboards (team_id, name) VALUES ($T, 'of all')";
    sql(&context, dashboard, &team).await;
    let dashboards = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM dashboards WHERE team_id = $1")
            .bind(team.id)
            .fetch_one(&context.postgres)
            .await
            .unwrap()
    };
    let first = What::Team(team.id.0);
    let refused = ask(&context, first).await.unwrap_err();
    assert!(matches!(refused, ApiError::Conflict(_)), "{refused}");
    assert!(is_live(&context, &team).await);

    // By hand, or by an older version.
    let by_hand: i64 = sqlx::query_scalar(
        "WITH marked AS (UPDATE teams SET deletion_requested_at = now() WHERE id = $1)
         INSERT INTO data_deletions (kind, target, name, project_ids, team_ids, due_at)
         VALUES ('team', $1::text, 'first', '{}', ARRAY[$1], now() + interval '1 day') RETURNING id",
    )
    .bind(team.id.0)
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    run(&context, by_hand).await.unwrap();
    assert_eq!(state(&context, by_hand).await.state, State::Waiting);
    assert_eq!(dashboards().await, 1);

    // The other one can go, and then this one is the last.
    let other = ask(&context, What::Team(second)).await.unwrap();
    run(&context, other.id).await.unwrap();
    assert_eq!(state(&context, other.id).await.state, State::Done);
    assert_eq!(dashboards().await, 1);
    run(&context, by_hand).await.unwrap();
    assert_eq!(state(&context, by_hand).await.state, State::Done);
    assert_eq!(dashboards().await, 0);
}

/// A new table must say whose rows it has, or be named above.
#[tokio::test]
async fn every_table_is_deleted_from_or_belongs_to_all() {
    let (context, ..) = start().await;
    let forgotten: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE owned AS (
             SELECT unnest(ARRAY['organizations', 'projects', 'teams', 'users']) AS name
             UNION
             SELECT table_name::text FROM information_schema.columns
             WHERE table_schema = current_schema()
                 AND column_name IN ('team_id', 'project_id', 'organization_id')
             UNION
             -- Rows that go with those of another table.
             SELECT child.relname::text FROM owned
             JOIN pg_class parent ON parent.relname = owned.name
                 AND parent.relnamespace = current_schema()::regnamespace
             JOIN pg_constraint c ON c.confrelid = parent.oid AND c.contype = 'f'
                 AND c.confdeltype = 'c'
             JOIN pg_class child ON child.oid = c.conrelid
         )
         SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
             AND table_name NOT IN (SELECT name FROM owned) AND table_name <> ALL($1) ORDER BY 1",
    )
    .bind(WITHOUT_TEAM)
    .fetch_all(&context.postgres)
    .await
    .unwrap();
    assert_eq!(forgotten, [""; 0], "whose rows are these? See the module");
    let known = clickhouse_tables(&context).await.unwrap();
    let all = context.clickhouse.statement(
        "SELECT name FROM system.tables WHERE database = currentDatabase()
             AND engine LIKE '%MergeTree' AND name NOT IN ('exchange_rates', 'schema_migrations', 'sessions_ready')
         ORDER BY name",
    );
    let all: Vec<Value> = all.rows().await.unwrap();
    let all: Vec<&str> = all.iter().filter_map(|row| row["name"].as_str()).collect();
    assert_eq!(all, known);
}
