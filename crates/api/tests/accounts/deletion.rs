//! What is deleted is gone at once, for everybody and everything, and can come back.

use std::collections::BTreeMap;

use app_core::ids::TeamId;
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use tokio_util::sync::CancellationToken;

use crate::support::{As, PASSWORD, Person, Server, link_token, random};

/// Which of the `ways` is the shared link.
const LINK: usize = 7;

struct World {
    server: Server,
    organization: uuid::Uuid,
    owner: Person,
    admin: As,
    project: i64,
    teams: Vec<i64>,
}

async fn world() -> World {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (project, teams) = server.project(organization, false, 2).await;
    let staff = server.person().await;
    sqlx::query("UPDATE users SET is_instance_admin = true WHERE id = $1")
        .bind(staff.id)
        .execute(&server.pool)
        .await
        .unwrap();
    World {
        server,
        organization,
        owner,
        admin: staff.cookie,
        project,
        teams,
    }
}

impl World {
    /// Everything that leads to an environment, and whether it does.
    async fn ways(&self, team: i64, token: &str, secret: &As, key: &As, link: &str) -> Vec<bool> {
        let teams = &self.server.context.teams;
        let mut ways = vec![
            teams.by_token(token).await.unwrap().is_some(),
            teams.by_id(TeamId(team)).await.unwrap().is_some(),
        ];
        let environment = format!("/api/environments/{team}/");
        let actions = format!("/api/projects/{team}/actions");
        let shared = format!("/api/shared/{link}/");
        for (who, path) in [
            (&self.owner.cookie, &environment),
            (&self.owner.cookie, &actions),
            (key, &environment),
            (key, &actions),
            (secret, &format!("/flags/definitions?token={token}")),
            (&As::Nobody, &shared),
        ] {
            let reply = self.server.get(who, path).await;
            ways.push(match reply.status.as_u16() {
                200 => true,
                401 | 404 => false,
                status => panic!("{path}: {status} {}", reply.body),
            });
        }
        let list = self.server.get(&self.owner.cookie, "/api/projects/").await;
        let list = list.expect(200).body["results"].clone();
        let mut listed = list
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|project| project["environments"].as_array().unwrap());
        ways.push(listed.any(|environment| environment["id"] == team));
        ways
    }

    async fn delete(&self, path: &str) {
        let reply = self
            .server
            .call(&self.owner.cookie, "DELETE", path, Value::Null);
        reply.await.expect(204);
        let again = self
            .server
            .call(&self.owner.cookie, "DELETE", path, Value::Null);
        again.await.expect(404);
    }

    async fn cancel(&self, kind: &str, target: &str) {
        let list = self
            .server
            .get(&self.admin, "/api/instance/deletions/")
            .await;
        let list = list.expect(200).body["results"].clone();
        let found = list.as_array().unwrap().iter().find(|deletion| {
            deletion["kind"] == kind
                && deletion["target"] == target
                && deletion["state"] == "waiting"
        });
        let id = &found.unwrap()["id"];
        let path = format!("/api/instance/deletions/{id}/cancel/");
        let refused = self.server.post(&self.owner.cookie, &path, Value::Null);
        refused.await.expect(403);
        let done = self.server.post(&self.admin, &path, Value::Null).await;
        assert_eq!(done.expect(200).body["state"], "cancelled");
    }
}

#[tokio::test]
async fn what_is_deleted_is_gone_at_once_and_can_come_back() {
    let world = world().await;
    let (server, owner) = (&world.server, &world.owner);
    let (project, team) = (world.project, world.teams[1]);
    let organization = world.organization.to_string();
    let token = server.token(team).await;
    let secret = server.team_key(team, &["feature_flag:read"]).await;
    let key = server.personal_key(owner.id, &["*"], None, None).await;
    let board = format!("/api/projects/{team}/dashboards/");
    let made = server.post(&owner.cookie, &board, json!({ "name": "A" }));
    let sharing = format!("{board}{}/sharing/", made.await.expect(201).body["id"]);
    let on = json!({ "enabled": true });
    let link = server.call(&owner.cookie, "PATCH", &sharing, on).await;
    let link = link.expect(200).body["access_token"].clone();
    let link = link.as_str().unwrap();
    let ways = || world.ways(team, &token, &secret, &key, link);
    let (all, none) = (vec![true; 9], vec![false; 8]);
    assert_eq!(ways().await, all);
    for (kind, target, path) in [
        (
            "team",
            team.to_string(),
            format!("/api/environments/{team}/"),
        ),
        (
            "project",
            project.to_string(),
            format!("/api/projects/{project}/"),
        ),
        (
            "organization",
            organization.clone(),
            format!("/api/organizations/{organization}/"),
        ),
    ] {
        world.delete(&path).await;
        let mut now = ways().await;
        // Dashboards belong to the whole project, so their links stay with it.
        assert_eq!(now.remove(LINK), kind == "team", "{kind}");
        assert_eq!(now, none, "{kind}");
        // An environment goes alone.
        let other = server.get(
            &owner.cookie,
            &format!("/api/environments/{}/", world.teams[0]),
        );
        assert_eq!(other.await.status == 200, kind == "team", "{kind}");
        world.cancel(kind, &target).await;
        assert_eq!(ways().await, all, "{kind}");
    }
}

#[tokio::test]
async fn an_organisation_comes_back_without_what_was_deleted_before() {
    let world = world().await;
    let (server, cookie) = (&world.server, &world.owner.cookie);
    let (kept, _) = server.project(world.organization, false, 1).await;
    let organization = world.organization.to_string();
    world
        .delete(&format!("/api/projects/{}/", world.project))
        .await;
    let path = format!("/api/organizations/{organization}/");
    world.delete(&path).await;
    let mine = server.get(cookie, "/api/organizations/").await.expect(200);
    assert!(!mine.body.to_string().contains(&organization));
    world.cancel("organization", &organization).await;
    server.get(cookie, &path).await.expect(200);
    server
        .get(cookie, &format!("/api/projects/{kept}/"))
        .await
        .expect(200);
    let gone = format!("/api/projects/{}/", world.project);
    server.get(cookie, &gone).await.expect(404);
}

#[tokio::test]
async fn invites_wait_for_an_organisation_that_was_deleted() {
    let world = world().await;
    let (server, cookie) = (&world.server, &world.owner.cookie);
    let path = format!("/api/organizations/{}/", world.organization);
    let invite = json!({ "target_email": format!("{}@example.com", random()), "level": 1 });
    let made = server
        .post(cookie, &format!("{path}invites/"), invite)
        .await;
    let token = link_token(made.expect(201).body["invite_link"].as_str().unwrap());
    let invited = format!("/api/signup/{token}/");
    server.get(&As::Nobody, &invited).await.expect(200);
    world.delete(&path).await;
    server.get(&As::Nobody, &invited).await.expect(404);
    let accept = json!({ "name": "New", "password": PASSWORD });
    server
        .post(&As::Nobody, &invited, accept.clone())
        .await
        .expect(404);
    world
        .cancel("organization", &world.organization.to_string())
        .await;
    let accepted = server.post(&As::Nobody, &invited, accept).await;
    assert!(accepted.status.is_success(), "{}", accepted.body);
}

/// A row in every table of ClickHouse, and in those of Postgres that the job empties
/// itself.
async fn fill(server: &Server, project: i64, team: i64) {
    let clickhouse = &server.context.clickhouse;
    let expiring = "SELECT table FROM system.columns WHERE database = currentDatabase()
        AND name = 'expires_at'";
    let expiring: Vec<Value> = clickhouse.statement(expiring).rows().await.unwrap();
    for table in tables(server).await {
        // Else the rows are long expired, and a server that another test runs at the same
        // time removes them.
        let insert = match table.as_str() {
            // ClickHouse makes the session of this event itself. One without an event is removed
            // when a server of another test makes the marked ones again.
            "events" => format!("(team_id, session_id) VALUES ({team}, 's')"),
            "sessions" => continue,
            // Not the day of that event, so that its session stays.
            "sessions_changed" => format!("(team_id, day) VALUES ({team}, '2000-01-01')"),
            _ if expiring.iter().any(|row| row["table"] == table) => {
                format!("(team_id, expires_at) SELECT {team}, now() + INTERVAL 9 DAY")
            }
            _ => format!("(team_id) VALUES ({team})"),
        };
        let insert = clickhouse.statement(format!("INSERT INTO `{table}` {insert}"));
        insert.execute().await.unwrap();
    }
    let rows = "INSERT INTO persons (team_id, uuid, properties, version, created_at)
            VALUES ($T, gen_random_uuid(), '{}', 1, now());
        INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
            SELECT team_id, 'a', id, 1 FROM persons WHERE team_id = $T;
        INSERT INTO groups (team_id, type_index, group_key, properties, version, created_at)
            VALUES ($T, 0, 'g', '{}', 1, now());
        INSERT INTO dashboards (team_id, name) VALUES ($T, 'd');
        INSERT INTO insights (team_id, short_id, query) VALUES ($T, 'i$T', '{}');
        INSERT INTO feature_flags (team_id, key, filters) VALUES ($T, 'f', '{}');
        INSERT INTO cohorts (project_id, name) VALUES ($P, 'c');";
    let rows = rows.replace("$T", &team.to_string());
    let rows = sqlx::raw_sql(AssertSqlSafe(rows.replace("$P", &project.to_string())));
    rows.execute(&server.pool).await.unwrap();
}

/// Those of ClickHouse that have rows of environments.
async fn tables(server: &Server) -> Vec<String> {
    let tables = server.context.clickhouse.statement(
        "SELECT DISTINCT t.name AS name FROM system.tables t
         JOIN system.columns c ON c.database = t.database AND c.table = t.name
         WHERE t.database = currentDatabase() AND c.name = 'team_id'
             AND t.engine LIKE '%MergeTree' ORDER BY name",
    );
    let tables: Vec<Value> = tables.rows().await.unwrap();
    let names = tables.iter().map(|table| table["name"].as_str().unwrap());
    names.map(str::to_owned).collect()
}

/// How many rows each table has of this project, in Postgres, and if it has any, in
/// ClickHouse, where merges change the number.
async fn rows(server: &Server, project: i64, team: i64) -> BTreeMap<String, i64> {
    let mut rows = BTreeMap::new();
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.table_name::text, c.column_name::text FROM information_schema.columns c
         JOIN information_schema.tables t USING (table_schema, table_name)
         WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE'
             AND c.column_name IN ('team_id', 'project_id')",
    )
    .fetch_all(&server.pool)
    .await
    .unwrap();
    for (table, column) in columns {
        let id = if column == "team_id" { team } else { project };
        let count = format!("SELECT count(*) FROM \"{table}\" WHERE {column} = {id}");
        let count: i64 = sqlx::query_scalar(AssertSqlSafe(count))
            .fetch_one(&server.pool)
            .await
            .unwrap();
        rows.insert(format!("{table}.{column}"), count);
    }
    for table in tables(server).await {
        let any = format!("SELECT 1 FROM `{table}` WHERE team_id = {team} LIMIT 1");
        let any = server.context.clickhouse.statement(any);
        let any = any.setting("use_query_condition_cache", 0).execute().await;
        rows.insert(
            format!("ClickHouse {table}"),
            i64::from(!any.unwrap().is_empty()),
        );
    }
    rows
}

/// The whole way: someone deletes a project, a day goes by, and the job runs.
#[tokio::test]
async fn a_day_later_nothing_is_left_of_a_project_and_all_of_the_one_beside_it() {
    let world = world().await;
    let (server, cookie) = (&world.server, &world.owner.cookie);
    app_core::schema::migrate_clickhouse(&server.pool, &server.context.clickhouse)
        .await
        .unwrap();
    let (beside, neighbours) = server.project(world.organization, false, 1).await;
    for team in &world.teams {
        fill(server, world.project, *team).await;
    }
    fill(server, beside, neighbours[0]).await;
    let job = async || {
        let jobs = app_deletion::jobs();
        let job = jobs.iter().find(|job| job.kind() == "data.delete_due");
        let stop = CancellationToken::new();
        let done = job.unwrap().run(&server.context, Value::Null, stop).await;
        done.unwrap();
    };
    // Without the marks of sessions: a server of another test takes away those of all projects
    // when it has made the sessions again.
    let lasting = async |project, team| {
        let mut rows = rows(server, project, team).await;
        assert!(rows.remove("ClickHouse sessions_changed").is_some());
        rows
    };
    let theirs = lasting(beside, neighbours[0]).await;
    let filled = theirs
        .iter()
        .filter(|(table, _)| table.contains("ClickHouse"));
    assert!(filled.clone().count() > 5 && filled.clone().all(|(_, any)| *any == 1));

    let mine = lasting(world.project, world.teams[0]).await;
    world
        .delete(&format!("/api/projects/{}/", world.project))
        .await;
    job().await;
    let kept = lasting(world.project, world.teams[0]).await;
    for (table, count) in &mine {
        assert!(kept[table] >= *count, "{table} was emptied before its time");
    }

    let a_day = "UPDATE data_deletions SET due_at = due_at - interval '24 hours'
        WHERE kind = 'project' AND target = $1 RETURNING id";
    let id: i64 = sqlx::query_scalar(a_day)
        .bind(world.project.to_string())
        .fetch_one(&server.pool)
        .await
        .unwrap();
    job().await;
    let state: String = sqlx::query_scalar("SELECT state FROM data_deletions WHERE id = $1")
        .bind(id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(state, "done");
    for team in &world.teams {
        let mut left = rows(server, world.project, *team).await;
        left.retain(|_, count| *count > 0);
        assert_eq!(left, BTreeMap::new());
    }
    assert_eq!(lasting(beside, neighbours[0]).await, theirs);
    server
        .get(cookie, &format!("/api/environments/{}/", neighbours[0]))
        .await
        .expect(200);
}

#[tokio::test]
async fn the_first_environment_only_goes_with_its_project() {
    let world = world().await;
    let (server, cookie) = (&world.server, &world.owner.cookie);
    let path = |team: i64| format!("/api/environments/{team}/");
    let first = path(world.teams[0]);
    let refused = server.call(cookie, "DELETE", &first, Value::Null).await;
    let detail = refused.expect(400).body["detail"].clone();
    assert!(
        detail
            .as_str()
            .unwrap()
            .contains("Delete the whole project")
    );
    server.get(cookie, &first).await.expect(200);
    // The others can go. Then it is the only one, which is refused as well.
    world.delete(&path(world.teams[1])).await;
    let last = server.call(cookie, "DELETE", &first, Value::Null).await;
    last.expect(409);
    world
        .delete(&format!("/api/projects/{}/", world.project))
        .await;
    server.get(cookie, &first).await.expect(404);
}
