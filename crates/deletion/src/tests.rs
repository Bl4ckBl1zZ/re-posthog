#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use app_core::blob::BlobStore;
use app_core::clickhouse::ClickHouse;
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
const WITHOUT_TEAM: [&str; 22] = [
    "_sqlx_migrations",
    "cookieless_salts",
    "data_deletions",
    "disk_log",
    // By what is inside their rows.
    "jobs",
    "person_outbox",
    // Hashes of uploads, for some hours.
    "logs_uploads",
    // Numbers of answered questions, for some minutes.
    "mcp_confirmations",
    "migration_acceptances",
    "migration_copied",
    "migration_finding_parts",
    "migration_findings",
    "migration_paused",
    // Goes with the row that it is about.
    "migration_replaced",
    "migration_sent_back",
    "migration_state",
    "migration_units",
    // Apps, which users of several organisations can connect.
    "oauth_clients",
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
        // Recordings without a time are over. A server that another test runs at the same
        // moment would remove them.
        let insert = match table.starts_with("replay_") {
            true => format!(
                "INSERT INTO `{table}` (team_id, expires_at) SELECT {}, now() + INTERVAL 9 DAY",
                team.id
            ),
            false => format!("INSERT INTO `{table}` (team_id) VALUES ({})", team.id),
        };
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
    let (mut context, team, other) = start().await;
    // The jobs of a server in another test take away what they are done with.
    let shared = use_own_clickhouse(&mut context).await;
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
    drop_own_clickhouse(&context, &shared).await;
}

#[tokio::test]
async fn old_values_of_settings_go_with_their_project() {
    let (context, team, other) = start().await;
    for team in [&team, &other] {
        sql(
            &context,
            "INSERT INTO cohorts (project_id, name) VALUES ($P, 'c');
             INSERT INTO migration_replaced (entity, key, name, column_name, value)
                 SELECT 'cohorts', json_build_object('id', id)::text, 'of $T', 'name', '\"Mine\"'::jsonb
                 FROM cohorts WHERE project_id = $P
                 UNION ALL SELECT 'teams', '{\"id\":$T}', 'of $T', 'name', '\"Mine\"'
                 UNION ALL SELECT 'projects', '{\"id\":$P}', 'of $T', 'name', '\"Mine\"'
                 -- Its row was deleted long ago, or its table is not known.
                 UNION ALL SELECT 'cohorts', '{\"id\":-$T}', 'of $T', 'name', '\"Mine\"'
                 UNION ALL SELECT 'no such table', '{\"id\":$T}', 'of $T', 'name', '\"Mine\"'",
            team,
        )
        .await;
    }
    let left = async |team: &Team| -> Vec<String> {
        sqlx::query_scalar("SELECT entity FROM migration_replaced WHERE name = $1 ORDER BY id")
            .bind(format!("of {}", team.id))
            .fetch_all(&context.postgres)
            .await
            .unwrap()
    };
    let all = left(&other).await;
    assert_eq!(all.len(), 5);
    let asked = ask(&context, What::Project(team.project_id.0));
    let asked = asked.await.unwrap();
    assert_eq!(left(&team).await, all);
    run(&context, asked.id).await.unwrap();
    assert_eq!(left(&team).await, ["cohorts", "no such table"]);
    assert_eq!(left(&other).await, all);
    let clean = "DELETE FROM migration_replaced WHERE name = 'of $T'";
    sql(&context, clean, &team).await;
    sql(&context, clean, &other).await;
}

/// A file of events that are set aside, as the ingestion writes it.
fn set_aside(directory: &std::path::Path, name: &str, token: &str) {
    use std::hash::Hasher as _;

    let header = serde_json::json!({
        "token": token, "batch": name, "log_batch": name, "records": [[1, 5]],
    });
    let content = format!("{header}\nevent");
    let mut sum = siphasher::sip::SipHasher24::new();
    sum.write(content.as_bytes());
    let mut file = sum.finish().to_le_bytes().to_vec();
    file.extend(content.as_bytes());
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(directory.join(name), file).unwrap();
}

#[tokio::test]
async fn it_is_done_only_without_events_that_are_set_aside() {
    let (mut context, team, _) = start().await;
    let directory = tempfile::tempdir().unwrap();
    let mut config = app_core::config::Config::clone(&context.config);
    config.data_dir = directory.path().to_owned();
    context.config = std::sync::Arc::new(config);
    let parked = directory.path().join("ingest/parked");
    // Nobody waits for those of a project that is there.
    let known = &app_core::testing::teams()[0].api_token;
    set_aside(&parked, "known", known);
    set_aside(&parked, "gone", &team.api_token);
    let found = app_ingest::set_aside(directory.path()).unwrap().unwrap();
    assert_eq!(found.len(), 2);

    fill(&context, &team).await;
    let asked = ask(&context, What::Project(team.project_id.0));
    let asked = asked.await.unwrap();
    // The second time like after a stop: the rows with the token are gone.
    for _ in 0..2 {
        assert!(run(&context, asked.id).await.is_err());
        assert_eq!(state(&context, asked.id).await.state, State::Running);
    }
    std::fs::remove_file(parked.join("gone")).unwrap();
    run(&context, asked.id).await.unwrap();
    assert_eq!(state(&context, asked.id).await.state, State::Done);
    assert!(parked.join("known").exists());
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

/// A project and its environments.
struct Tenant {
    project: i64,
    teams: Vec<i64>,
}

/// A row in every table of Postgres that has a team or project, with nothing else than what
/// the table insists on. Without foreign keys, so the ids of other things are made up.
async fn fill_postgres(context: &Context, tenant: &Tenant) {
    let Tenant { project, teams } = tenant;
    for team in teams {
        let rows = format!(
            r#"SET LOCAL session_replication_role = replica;
            DO $$ DECLARE t text; names text; vals text; BEGIN
            FOR t IN SELECT DISTINCT table_name FROM information_schema.columns
                JOIN information_schema.tables USING (table_schema, table_name)
                WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
                    AND column_name IN ('team_id', 'project_id') AND table_name <> 'teams'
            LOOP
                SELECT string_agg(quote_ident(column_name), ', '), string_agg(CASE
                    WHEN column_name = 'project_id' THEN '{project}'
                    WHEN column_name = 'format' THEN '''jsonl'''
                    WHEN column_name = 'interval' THEN '''day'''
                    WHEN column_name = 'frequency' THEN '''daily'''
                    WHEN column_name = 'target_type' THEN '''email'''
                    WHEN column_name = 'channel' THEN '''email'''
                    WHEN column_name = 'stage' THEN '''draft'''
                    WHEN column_name = 'product' THEN '''logs'''
                    WHEN column_name = 'kind' AND t = 'error_rules' THEN '''grouping'''
                    WHEN column_name = 'kind' AND t = 'migration_deletions' THEN '''event'''
                    WHEN data_type IN ('bigint', 'integer', 'numeric') THEN '{team}'
                    WHEN data_type IN ('smallint', 'double precision', 'real') THEN '1'
                    WHEN data_type LIKE 'json%' THEN '''{{}}'''
                    WHEN data_type LIKE 'timestamp%' OR data_type = 'date' THEN 'now()'
                    WHEN data_type = 'uuid' THEN 'gen_random_uuid()'
                    WHEN data_type = 'boolean' THEN 'false'
                    WHEN data_type = 'bytea' THEN 'sha256(''{team}'')'
                    WHEN data_type = 'ARRAY' THEN '''{{}}'''
                    -- The first of a list of allowed texts, if it has one.
                    ELSE coalesce((SELECT quote_literal(min(substring(pg_get_constraintdef(oid)
                            FROM column_name || ' = ANY \(ARRAY\[''([^'']+)''')))
                        FROM pg_constraint WHERE conrelid = quote_ident(t)::regclass
                            AND contype = 'c'), '''text of {team}''') END, ', ')
                INTO names, vals FROM information_schema.columns
                WHERE table_schema = current_schema() AND table_name = t
                    AND is_generated = 'NEVER' AND is_identity = 'NO'
                    AND (column_name IN ('team_id', 'project_id')
                        OR is_nullable = 'NO' AND column_default IS NULL
                        OR column_name = 'dashboard_id' AND t IN ('shared_links', 'subscriptions')
                        OR column_name = 'text_body' AND t = 'dashboard_tiles'
                        OR column_name = 'alert_id' AND t = 'outgoing_messages');
                BEGIN
                    EXECUTE format('INSERT INTO %I (%s) VALUES (%s) ON CONFLICT DO NOTHING',
                        t, names, vals);
                EXCEPTION WHEN others THEN
                    RAISE EXCEPTION '% needs something else in this test: %', t, SQLERRM;
                END;
            END LOOP; END $$;
            INSERT INTO jobs (kind, payload, run_at) VALUES
                ('test.deletion', '{{"team_id": {team}}}', now() + interval '1 day'),
                ('test.deletion', '{{"team": {team}}}', now() + interval '1 day');"#
        );
        let mut transaction = context.postgres.begin().await.unwrap();
        let rows = sqlx::raw_sql(sqlx::AssertSqlSafe(rows));
        rows.execute(&mut *transaction).await.unwrap();
        transaction.commit().await.unwrap();
    }
}

/// Three rows for each team in every table of ClickHouse, all in the same parts, and
/// recordings that are in the same file.
async fn fill_clickhouse(context: &Context, teams: &[i64], file: &str) {
    #[derive(serde::Deserialize)]
    struct Column {
        name: String,
        r#type: String,
    }
    let list = teams.iter().map(i64::to_string).collect::<Vec<_>>();
    let list = list.join(", ");
    for table in clickhouse_tables(context).await.unwrap() {
        let columns = context.clickhouse.statement(
            "SELECT name, type FROM system.columns WHERE database = currentDatabase()
                 AND table = {table:String} AND default_kind = '' AND name <> 'team_id'",
        );
        let columns: Vec<Column> = columns.param("table", &table).rows().await.unwrap();
        let mut names = vec!["team_id".to_owned()];
        let mut values = vec!["team".to_owned()];
        for Column { name, r#type } in columns {
            let value = match (name.as_str(), r#type.as_str()) {
                ("location", _) => format!("'{file}'"),
                ("offset", _) => format!("(indexOf([{list}], team) * 3 + number) * 100"),
                ("length", _) => "100".into(),
                ("expires_at", _) => "now() + INTERVAL 9 DAY".into(),
                ("timestamp", _) => "now()".into(),
                (_, "String" | "LowCardinality(String)") => {
                    "concat('text of ', toString(team), ', row ', toString(number))".into()
                }
                (_, "UUID") => "generateUUIDv4()".into(),
                _ => continue,
            };
            names.push(format!("`{name}`"));
            values.push(value);
        }
        let insert = format!(
            "INSERT INTO `{table}` ({}) SELECT {} FROM
                 (SELECT arrayJoin([{list}]) AS team, number FROM numbers(3))",
            names.join(", "),
            values.join(", ")
        );
        for sql in [insert, format!("OPTIMIZE TABLE `{table}` FINAL")] {
            context.clickhouse.statement(sql).execute().await.unwrap();
        }
    }
}

/// How many rows a project has in each table, and a hash of all that is in them. Also its
/// files with their content.
async fn content(context: &Context, tenant: &Tenant) -> BTreeMap<String, (i64, String)> {
    let Tenant { project, teams } = tenant;
    let mut found = BTreeMap::new();
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns
         JOIN information_schema.tables USING (table_schema, table_name)
         WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'
             AND column_name IN ('team_id', 'project_id')",
    )
    .fetch_all(&context.postgres)
    .await
    .unwrap();
    let mut wanted: Vec<_> = columns
        .into_iter()
        .map(|(table, column)| {
            let ids = match column.as_str() {
                "project_id" => vec![*project],
                _ => teams.clone(),
            };
            (
                format!("{table} by {column}"),
                table,
                format!("{column} = ANY($1)"),
                ids,
            )
        })
        .collect();
    wanted.push((
        "projects".into(),
        "projects".into(),
        "id = ANY($1)".into(),
        vec![*project],
    ));
    for key in ["team", "team_id"] {
        let condition = format!("(payload->>'{key}')::bigint = ANY($1) AND kind = 'test.deletion'");
        wanted.push((
            format!("jobs by {key}"),
            "jobs".into(),
            condition,
            teams.clone(),
        ));
    }
    for (name, table, condition, ids) in wanted {
        let sql = format!(
            "SELECT count(*), coalesce(md5(string_agg(row::text, '|' ORDER BY row::text)), '')
             FROM \"{table}\" AS row WHERE {condition}"
        );
        let content: (i64, String) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(ids)
            .fetch_one(&context.postgres)
            .await
            .unwrap();
        found.insert(name, content);
    }
    for table in clickhouse_tables(context).await.unwrap() {
        let rows = context.clickhouse.statement(format!(
            "SELECT toString(count()) AS count, toString(sum(cityHash64(toString(tuple(*))))) AS hash
             FROM `{table}` WHERE toString(team_id) IN {{teams:Array(String)}}"
        ));
        let rows = rows.param_array("teams", teams.iter().map(i64::to_string));
        let rows = rows.setting("use_query_condition_cache", 0);
        let rows: Vec<Value> = rows.rows().await.unwrap();
        let count = rows[0]["count"].as_str().unwrap().parse().unwrap();
        let hash = rows[0]["hash"].as_str().unwrap().to_owned();
        found.insert(format!("ClickHouse {table}"), (count, hash));
    }
    for team in teams {
        let prefix = format!("media/{team}/");
        let size = format!("file of {team}").len() as u64;
        for key in context.blobs.list(&prefix, "", 100).await.unwrap() {
            let content = context.blobs.get(&key, 0..size).await.unwrap();
            found.insert(key, (1, String::from_utf8(content.to_vec()).unwrap()));
        }
    }
    found
}

/// Ids that begin with those of the deleted project, as 1, 10, 11 and 100, and projects
/// whose id is the one of its environment. In every table, in the same parts and files.
#[tokio::test]
async fn neighbours_with_similar_ids_keep_everything() {
    let directory = tempfile::tempdir().unwrap();
    let blobs = app_replay::blob::DiskBlobs::open(directory.path()).unwrap();
    delete_one_after_the_other(std::sync::Arc::new(blobs)).await;
}

#[tokio::test]
#[ignore = "needs crates/replay/tools/s3.sh"]
async fn neighbours_with_similar_ids_keep_everything_in_s3() {
    let hidden = || app_core::config::Hidden("any".to_owned());
    let blobs = app_replay::blob::S3Blobs::new(&app_core::config::S3 {
        bucket: "replay-test".into(),
        region: "us-east-1".into(),
        endpoint: Some("http://127.0.0.1:22710".into()),
        access_key_id: hidden(),
        secret_access_key: hidden(),
    });
    let blobs = blobs.unwrap();
    // What an earlier run left.
    for key in blobs.list("", "", 1000).await.unwrap() {
        blobs.delete(&key).await.unwrap();
    }
    delete_one_after_the_other(std::sync::Arc::new(blobs)).await;
}

/// Returns the one that all tests share.
async fn use_own_clickhouse(context: &mut Context) -> ClickHouse {
    let database = format!("deletion_{}", uuid::Uuid::new_v4().simple());
    let create = context
        .clickhouse
        .statement(format!("CREATE DATABASE {database}"));
    create.execute().await.unwrap();
    let config = context.config.clickhouse.clone();
    let own = ClickHouse::new(app_core::clickhouse::Config { database, ..config }).unwrap();
    app_core::schema::migrate_clickhouse(&context.postgres, &own)
        .await
        .unwrap();
    context.clickhouse_read = own.clone();
    std::mem::replace(&mut context.clickhouse, own)
}

async fn drop_own_clickhouse(context: &Context, shared: &ClickHouse) {
    let drop = format!("DROP DATABASE {} SYNC", context.clickhouse.database());
    shared.statement(drop).execute().await.unwrap();
}

async fn delete_one_after_the_other(blobs: std::sync::Arc<dyn BlobStore>) {
    // Its own tables: a server that another test runs works on all that it finds. Sessions
    // that no event has, such as those here, it takes away.
    let mut context = context();
    let shared = use_own_clickhouse(&mut context).await;
    let schema = format!("t_{}", uuid::Uuid::new_v4().simple());
    let create = format!("CREATE SCHEMA {schema}");
    let create = sqlx::query(sqlx::AssertSqlSafe(create)).execute(&context.postgres);
    create.await.unwrap();
    let options: sqlx::postgres::PgConnectOptions = context.config.database_url.0.parse().unwrap();
    context.postgres = sqlx::PgPool::connect_lazy_with(options.options([("search_path", &schema)]));
    seed(&context).await;
    context.blobs = blobs;
    // A hundred times this still fits into an integer.
    let one = 2_000_000 + i64::from(uuid::Uuid::new_v4().as_fields().0 % 9_000_000) * 2;
    let (ten, eleven, hundred) = (one * 10, one * 10 + 1, one * 100);
    let tenants = [
        // Its second environment has the id of another project.
        Tenant {
            project: one,
            teams: vec![one, one + 1],
        },
        Tenant {
            project: one + 1,
            teams: vec![ten],
        },
        Tenant {
            project: ten,
            teams: vec![eleven, hundred],
        },
        Tenant {
            project: hundred,
            teams: vec![hundred + 1],
        },
    ];
    for Tenant { project, teams } in &tenants {
        sqlx::query(
            "INSERT INTO projects (id, organization_id, name)
             VALUES ($1, '00000000-0000-0000-0000-000000000001', 'Test')",
        )
        .bind(project)
        .execute(&context.postgres)
        .await
        .unwrap();
        for team in teams {
            sqlx::query(
                "INSERT INTO teams (id, project_id, name, api_token) VALUES ($1, $2, 'Test', $3)",
            )
            .bind(team)
            .bind(project)
            .bind(format!("phc_{team}"))
            .execute(&context.postgres)
            .await
            .unwrap();
            for name in ["x", "y/z"] {
                let key = format!("media/{team}/{name}");
                let content = format!("file of {team}");
                context.blobs.put(&key, content.into()).await.unwrap();
            }
        }
    }
    for tenant in &tenants {
        fill_postgres(&context, tenant).await;
    }
    let all: Vec<i64> = tenants.iter().flat_map(|one| one.teams.clone()).collect();
    let file = format!("replay/shared-{one}");
    fill_clickhouse(&context, &all, &file).await;
    // Three blocks of 100 bytes for each team, in the order of `all`, from 300 on.
    let place = |team: i64| {
        let index = all.iter().position(|other| *other == team).unwrap();
        (index + 1) * 300..(index + 2) * 300
    };
    let mut recorded = vec![0_u8; 300];
    for index in 1..=all.len() {
        recorded.extend([index as u8; 300]);
    }
    let whole = recorded.clone();
    context.blobs.put(&file, recorded.into()).await.unwrap();

    // One after the other goes, and each time the others stay as they are.
    for (index, gone) in tenants.iter().enumerate() {
        let mut before = vec![];
        for other in &tenants[index..] {
            let content = content(&context, other).await;
            for (table, (rows, _)) in &content {
                assert!(*rows > 0, "nothing in {table} of {}", other.project);
            }
            before.push(content);
        }
        let asked = ask(&context, What::Project(gone.project)).await.unwrap();
        run(&context, asked.id).await.unwrap();
        assert_eq!(state(&context, asked.id).await.state, State::Done);
        let mut left = content(&context, gone).await;
        left.retain(|_, (rows, _)| *rows > 0);
        assert_eq!(left, BTreeMap::new());
        for (other, before) in tenants[index + 1..].iter().zip(&before[1..]) {
            let after = content(&context, other).await;
            println!(
                "{} deleted, {} has {} rows in {} places, as before: {}",
                gone.project,
                other.project,
                after.values().map(|(rows, _)| rows).sum::<i64>(),
                after.len(),
                &after == before
            );
            assert_eq!(
                &after, before,
                "of {} after {}",
                other.project, gone.project
            );
        }
        // The file of recordings that they share is erased a day later, by another job.
        sqlx::query(
            "UPDATE recording_files SET removed_at = removed_at - interval '8 days',
                 changed_at = changed_at - interval '8 days'",
        )
        .execute(&context.postgres)
        .await
        .unwrap();
        let jobs = app_replay::jobs();
        let erase = jobs.iter().find(|job| job.kind() == "replay.erase");
        let stop = CancellationToken::new();
        erase
            .unwrap()
            .run(&context, Value::Null, stop)
            .await
            .unwrap();
        let others: Vec<i64> = tenants[index + 1..]
            .iter()
            .flat_map(|other| other.teams.clone())
            .collect();
        if others.is_empty() {
            assert!(context.blobs.size(&file).await.is_err(), "nobody needs it");
            continue;
        }
        let size = context.blobs.size(&file).await.unwrap();
        let now = context.blobs.get(&file, 0..size).await.unwrap();
        for team in &others {
            assert_eq!(
                now[place(*team)],
                whole[place(*team)],
                "recordings of {team}"
            );
        }
        for team in &gone.teams {
            assert!(now[place(*team)].iter().all(|byte| *byte == 0), "{team}");
        }
    }
    let drop = format!("DROP SCHEMA {schema} CASCADE");
    let drop = sqlx::query(sqlx::AssertSqlSafe(drop)).execute(&context.postgres);
    drop.await.unwrap();
    drop_own_clickhouse(&context, &shared).await;
}
