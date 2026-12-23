//! `migrate copy` on the fixtures.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Fixture, Run};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;

/// The fixtures hold everything that stops a migration, so all of it is accepted.
async fn checked(fixture: &Fixture) {
    fixture.run(&["check"]).await;
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM migration_findings WHERE step = 'check'")
            .fetch_all(&fixture.target)
            .await
            .unwrap();
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(fixture.run(&args).await.code, 0);
}

async fn copied(fixture: &Fixture) -> Run {
    let run = fixture.run(&["copy", "--format", "json"]).await;
    assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
    run
}

/// The answer as JSON, one array per row.
async fn rows(fixture: &Fixture, sql: &str) -> Value {
    let sql = format!("SELECT coalesce(json_agg(t), '[]') FROM ({sql}) t");
    sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(&fixture.target)
        .await
        .unwrap()
}

async fn change(fixture: &Fixture, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .execute(&fixture.target)
        .await
        .unwrap();
}

#[tokio::test]
async fn everything_arrives() {
    let fixture = Fixture::new("copy_all").await;
    let refused = fixture.run(&["copy"]).await;
    assert_eq!(refused.code, 1, "{}", refused.said);
    assert!(refused.said.contains("migrate check"), "{}", refused.said);
    checked(&fixture).await;
    let run = copied(&fixture).await;
    let found = common::findings(&run.report());

    let accounts = rows(
        &fixture,
        "SELECT id, email, password_hash IS NULL AS sso, is_active, \
         email_verified_at IS NOT NULL AS ok FROM users ORDER BY id",
    )
    .await;
    // User 5 has the address of user 2 in other letters.
    assert_eq!(
        accounts,
        json!([
            {"id": 1, "email": "owner@example.test", "sso": false, "is_active": true, "ok": true},
            {"id": 2, "email": "member@example.test", "sso": false, "is_active": true, "ok": true},
            {"id": 3, "email": "sso@example.test", "sso": true, "is_active": true, "ok": true},
            {"id": 4, "email": "gone@example.test", "sso": false, "is_active": false, "ok": true},
        ])
    );
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("blocker users") && f.ends_with("(1)")),
        "{found:#?}"
    );
    // Environment 2 is closed, so the project that holds it is private.
    let projects = rows(&fixture, "SELECT id, is_private FROM projects ORDER BY id").await;
    assert_eq!(projects[0], json!({"id": 1, "is_private": true}));
    let members = rows(
        &fixture,
        "SELECT project_id, user_id, is_admin FROM project_members",
    )
    .await;
    assert_eq!(
        members,
        json!([{"project_id": 1, "user_id": 2, "is_admin": false}])
    );
    let teams = rows(
        &fixture,
        "SELECT id, project_id, api_token, person_properties_current AS now, timezone FROM teams \
         ORDER BY id",
    );
    // Environment 3 is being deleted.
    assert_eq!(
        teams.await,
        json!([
            {"id": 1, "project_id": 1, "api_token": "phc_FixtureProjectTokenOne", "now": true,
             "timezone": "Pacific/Auckland"},
            {"id": 2, "project_id": 1, "api_token": "OldFixtureTokenWithoutAnyPrefixAtAll000000",
             "now": false, "timezone": "UTC"},
        ])
    );
    let keys = rows(
        &fixture,
        "SELECT id, scopes, scoped_teams FROM personal_api_keys ORDER BY id",
    );
    assert_eq!(
        keys.await,
        json!([
            {"id": "key-260000", "scopes": ["*"], "scoped_teams": null},
            {"id": "key-390000", "scopes": ["*"], "scoped_teams": [1]},
            {"id": "key-sha256", "scopes": ["insight:read"], "scoped_teams": null},
        ])
    );
    let secrets = rows(&fixture, "SELECT scopes FROM team_secret_keys").await;
    assert!(!secrets.as_array().unwrap().is_empty());

    // Sealed again with the key of the target.
    let secret = "dGFyZ2V0LWtleS10aGF0LWlzLW5vdC10aGUtb2xkLTE=";
    let ours = app_core::secrets::Secrets::new(secret).unwrap();
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT encrypted_secret FROM totp_devices")
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert_eq!(
        ours.open("totp:1", &sealed).unwrap(),
        b"12345678901234567890"
    );
    let flags = rows(
        &fixture,
        "SELECT id, key, active, filters FROM feature_flags ORDER BY id",
    )
    .await;
    let flags = flags.as_array().unwrap();
    let ids: Vec<i64> = flags
        .iter()
        .map(|flag| flag["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 7]);
    let payload = flags[3]["filters"]["payloads"]["true"].as_str().unwrap();
    let payload = ours.open_text("flag_payload", payload).unwrap();
    assert!(serde_json::from_str::<Value>(&payload).is_ok(), "{payload}");

    let persons = rows(
        &fixture,
        "SELECT team_id, uuid, properties FROM persons ORDER BY team_id, uuid",
    );
    let persons = persons.await;
    assert_eq!(persons.as_array().unwrap().len(), 4, "{persons}");
    let ids = rows(
        &fixture,
        "SELECT d.distinct_id AS id, p.uuid FROM person_distinct_ids d JOIN persons p \
         ON p.id = d.person_id WHERE d.team_id = 1 ORDER BY d.distinct_id",
    );
    let ids = ids.await;
    let names: Vec<&str> = ids
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id["id"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 4, "{ids}");
    assert!(!names.contains(&"erased") && !names.contains(&"no-person"));
    let groups = rows(
        &fixture,
        "SELECT type_index, group_key FROM groups ORDER BY 1",
    )
    .await;
    assert_eq!(groups.as_array().unwrap().len(), 2);
    let kept = rows(
        &fixture,
        "SELECT flag_key, hash_key FROM flag_hash_key_overrides",
    )
    .await;
    assert_eq!(kept, json!([{"flag_key": "beta-ui", "hash_key": "anon-1"}]));
    // In one of the two databases each, and one in both.
    let members = rows(
        &fixture,
        "SELECT person_uuid FROM static_cohort_members WHERE cohort_id = 3",
    );
    assert_eq!(members.await.as_array().unwrap().len(), 3);

    let insights = rows(&fixture, "SELECT id FROM insights ORDER BY id").await;
    assert_eq!(insights.as_array().unwrap().len(), 8, "{insights}");
    let tiles = rows(
        &fixture,
        "SELECT dashboard_id, insight_id, text_body IS NOT NULL AS text FROM dashboard_tiles \
         WHERE num_nonnulls(button, widget) = 0 ORDER BY insight_id NULLS LAST",
    );
    // Insight 4 is linked in the oldest way.
    assert_eq!(
        tiles.await,
        json!([
            {"dashboard_id": 1, "insight_id": 1, "text": false},
            {"dashboard_id": 1, "insight_id": 3, "text": false},
            {"dashboard_id": 1, "insight_id": 4, "text": false},
            {"dashboard_id": 1, "insight_id": null, "text": true},
        ])
    );
    let other = "SELECT button, widget, group_key FROM dashboard_tiles \
                 WHERE num_nonnulls(button, widget) = 1 ORDER BY id";
    assert_eq!(
        rows(&fixture, other).await,
        json!([
            {"button": {"url": "/insights/new", "text": "New insight", "placement": "right",
                "style": "secondary"}, "widget": null, "group_key": "sales"},
            {"button": null, "widget": {"widget_type": "session_replay_list", "name": "Replays",
                "description": "", "config": {"limit": 5}}, "group_key": null},
        ])
    );
    let look = rows(
        &fixture,
        "SELECT customization FROM dashboards WHERE id = 1",
    )
    .await;
    let want = json!([{"customization": {"group_display": "tabs", "groups":
        {"sales": {"color": "blue", "title": "Sales"}}}}]);
    assert_eq!(look, want);
    for (table, count) in [
        ("cohorts", 4),
        ("actions", 2),
        ("annotations", 1),
        ("query_variables", 1),
        ("event_definitions", 1),
        ("property_definitions", 2),
        ("scheduled_flag_changes", 1),
        ("recording_deletions", 1),
        ("organization_invites", 0),
        ("group_types", 2),
    ] {
        let sql = format!("SELECT count(*) AS n FROM {table}");
        assert_eq!(rows(&fixture, &sql).await, json!([{"n": count}]), "{table}");
    }
    // New things get numbers far above those of the source.
    let sql = "INSERT INTO cohorts (project_id, name) VALUES (1, 'new') RETURNING id";
    let id: i64 = sqlx::query_scalar(sql)
        .fetch_one(&fixture.target)
        .await
        .unwrap();
    assert!(id > 1_000_000);
    assert!(app_core::migration::is_open(&fixture.target).await.unwrap());
}

#[tokio::test]
async fn a_second_run_brings_changes_and_keeps_edits() {
    let fixture = Fixture::new("copy_again").await;
    checked(&fixture).await;
    copied(&fixture).await;
    change(
        &fixture,
        "UPDATE dashboards SET name = 'Mine' WHERE id = 1; \
         UPDATE feature_flags SET name = 'Mine' WHERE id = 3; \
         DELETE FROM insights WHERE id = 5; \
         INSERT INTO event_definitions (project_id, name, description) VALUES (1, 'refund', 'ours')",
    )
    .await;
    fixture
        .sql(
            "UPDATE posthog_dashboard SET name = 'Theirs', filters = '{}' WHERE id = 1; \
             UPDATE posthog_featureflag SET active = false WHERE id = 3; \
             UPDATE posthog_featureflag SET deleted = true, key = 'oldest:deleted' WHERE id = 2; \
             INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, deleted, created_at) \
             VALUES (20, 1, 'oldest', 'Again', '{\"groups\": []}', true, false, '2026-12-01Z'); \
             DELETE FROM posthog_personalapikey WHERE id = 'key-390000'; \
             DELETE FROM posthog_organizationmembership WHERE user_id = 2; \
             INSERT INTO posthog_eventdefinition VALUES \
             ('00000000-0000-4000-8000-000000000602', 1, 'refund', '2025-01-01Z', '2026-03-01Z')",
        )
        .await;
    let run = copied(&fixture).await;
    let found = common::findings(&run.report());
    let board = rows(&fixture, "SELECT name, filters FROM dashboards").await;
    assert_eq!(board, json!([{"name": "Mine", "filters": {}}]));
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("warning dashboards") && f.contains("both sides")),
        "{found:#?}"
    );
    let flags = rows(
        &fixture,
        "SELECT id, key, name, active FROM feature_flags WHERE id IN (2, 3, 20) ORDER BY id",
    );
    assert_eq!(
        flags.await,
        json!([
            {"id": 3, "key": "groups", "name": "Mine", "active": false},
            {"id": 20, "key": "oldest", "name": "Again", "active": true},
        ])
    );
    assert!(
        found
            .iter()
            .all(|f| !f.starts_with("blocker feature_flags [] were not copied"))
    );
    // What was taken back at the source does not work here either.
    let sql = "SELECT (SELECT count(*) FROM personal_api_keys) AS keys, \
               (SELECT count(*) FROM organization_members WHERE user_id = 2) AS member, \
               (SELECT count(*) FROM project_members) AS project, \
               (SELECT count(*) FROM insights WHERE id = 5) AS insight, \
               (SELECT description FROM event_definitions WHERE name = 'refund') AS text";
    let counts = json!([{"keys": 2, "member": 0, "project": 0, "insight": 0, "text": "ours"}]);
    assert_eq!(rows(&fixture, sql).await, counts);
}

#[tokio::test]
async fn goes_on_after_an_interruption() {
    let fixture = Fixture::new("copy_resume").await;
    checked(&fixture).await;
    let stopped = fixture
        .run_until(&["copy"], |text| text == "feature_flags")
        .await;
    assert_eq!(stopped.code, 5, "{}", stopped.said);
    let open = "SELECT completed_at IS NULL AS open FROM migration_units WHERE entity = 'copy'";
    assert_eq!(rows(&fixture, open).await, json!([{"open": true}]));
    let run = copied(&fixture).await;
    assert!(run.said.contains("going on"), "{}", run.said);
    assert!(!run.said.contains("organizations"), "{}", run.said);
    let count = rows(&fixture, "SELECT count(*) AS n FROM insights").await;
    assert_eq!(count, json!([{"n": 8}]));
}

#[tokio::test]
async fn refuses_an_instance_in_use() {
    let fixture = Fixture::new("copy_used").await;
    checked(&fixture).await;
    change(
        &fixture,
        "INSERT INTO users (id, email) VALUES (1, 'first@example.test')",
    )
    .await;
    let run = fixture.run(&["copy"]).await;
    assert_eq!(run.code, 1);
    assert!(run.said.contains("before anybody signs up"), "{}", run.said);
    let email = rows(&fixture, "SELECT email FROM users").await;
    assert_eq!(email, json!([{"email": "first@example.test"}]));
}

#[tokio::test]
async fn verify_and_cutover() {
    let fixture = Fixture::new("copy_verify").await;
    checked(&fixture).await;
    assert_eq!(fixture.run(&["verify"]).await.code, 1);
    copied(&fixture).await;
    let verify = async || {
        let run = fixture.run(&["verify", "--format", "json"]).await;
        assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
        common::findings(&run.report())
    };
    let found = verify().await;
    assert!(
        found.iter().all(|f| !f.starts_with("blocker")),
        "{found:#?}"
    );

    // A flag that gives something else, and a person who is gone.
    change(
        &fixture,
        "UPDATE feature_flags SET filters = '{\"groups\": [{\"properties\": [], \
         \"rollout_percentage\": 0}]}' WHERE key = 'oldest' OR key = 'beta-ui'; \
         DELETE FROM person_distinct_ids WHERE distinct_id = 'copy'",
    )
    .await;
    let found = verify().await;
    let has = |start: &str, text: &str| {
        let mut list = found.iter();
        assert!(
            list.any(|f| f.starts_with(start) && f.contains(text)),
            "{start}: {found:#?}"
        );
    };
    has("blocker flags [flag 1]", "another result");
    has("blocker persons [environment 1]", "distinct id");

    let open = fixture
        .run(&["cutover", "--finish", "--without-history"])
        .await;
    assert_eq!(open.code, 4, "{} {}", open.said, open.out);
    assert!(open.out.contains("another result"), "{}", open.out);
    // Accepted, so the end can come. History is asked for unless it is left behind.
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM migration_findings")
        .fetch_all(&fixture.target)
        .await
        .unwrap();
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    fixture.run(&args).await;
    let open = fixture.run(&["cutover"]).await;
    assert!(open.out.contains("events: nothing"), "{}", open.out);
    let done = fixture
        .run(&["cutover", "--finish", "--without-history"])
        .await;
    assert_eq!(done.code, 0, "{} {}", done.said, done.out);
    assert!(!app_core::migration::is_open(&fixture.target).await.unwrap());
    change(
        &fixture,
        "INSERT INTO feature_flags (team_id, key) VALUES (1, 'later')",
    )
    .await;
    let guide = fixture.run(&["rollback"]).await;
    assert!(guide.out.contains("1 new flags: later"), "{}", guide.out);
}

async fn accept_all(fixture: &Fixture) {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM migration_findings")
        .fetch_all(&fixture.target)
        .await
        .unwrap();
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(fixture.run(&args).await.code, 0);
}

/// Accepts what the last copy has found, until the cutover is done.
async fn cut_over(fixture: &Fixture) {
    let mut said = String::new();
    for _ in 0..3 {
        accept_all(fixture).await;
        let done = Box::pin(fixture.run(&["cutover", "--finish", "--without-history"])).await;
        if done.code == 0 {
            return;
        }
        said = format!("{} {}", done.said, done.out);
    }
    panic!("no cutover: {said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_cutover_after_a_way_back() {
    let fixture = Fixture::new("copy_back").await;
    checked(&fixture).await;
    let early = fixture.run(&["rollback", "--start"]).await;
    assert!(early.out.contains("There was no cutover"), "{}", early.out);
    copied(&fixture).await;
    fixture.run(&["verify"]).await;
    cut_over(&fixture).await;

    // Work at the new instance.
    change(
        &fixture,
        "UPDATE dashboards SET name = 'Mine' WHERE id = 1; \
         UPDATE feature_flags SET name = 'Mine' WHERE id IN (1, 3); \
         INSERT INTO feature_flags (team_id, key) VALUES (1, 'only-here'); \
         INSERT INTO users (email) VALUES ('new-here@example.test'); \
         UPDATE users SET is_active = false WHERE id = 3; \
         UPDATE organization_members SET level = 1 WHERE user_id = 3; \
         DELETE FROM personal_api_keys WHERE id = 'key-390000'; \
         UPDATE persons SET properties = properties || '{\"plan\": \"here\", \"own\": 1}' \
             WHERE uuid = 'a6e21b41-7154-5e34-ae20-47017c663318'; \
         DELETE FROM person_distinct_ids d USING persons p WHERE p.id = d.person_id \
             AND p.team_id = d.team_id AND p.uuid = '00000000-0000-4000-8000-000000000402'; \
         WITH gone AS (DELETE FROM persons WHERE uuid = '00000000-0000-4000-8000-000000000402' \
             RETURNING team_id, uuid) \
         INSERT INTO person_deletions (team_id, person_uuid, distinct_ids, requested_at, delete_events) \
             SELECT team_id, uuid, '{}', now(), true FROM gone; \
         INSERT INTO activity_log (organization_id, user_id, scope, item_id, action) VALUES \
             ('00000000-0000-4000-8000-00000000000a', 2, 'PersonalAPIKey', 'key-390000', 'deleted'), \
             ('00000000-0000-4000-8000-00000000000a', 1, 'User', '3', 'deactivated'), \
             ('00000000-0000-4000-8000-00000000000a', 1, 'FeatureFlag', '1', 'updated')",
    )
    .await;
    let guide = fixture.run(&["rollback"]).await;
    for text in [
        "1 new flags: only-here",
        "1 new users: ",
        "1 new deleted persons, who come back: 00000000-0000-4000-8000-000000000402",
        "PersonalAPIKey deleted: key-390000 of user 2",
        "User deactivated: 3",
        "FeatureFlag updated: 1 (beta-ui)",
    ] {
        assert!(guide.out.contains(text), "{text}: {}", guide.out);
    }
    assert!(!guide.out.contains("@example.test"), "{}", guide.out);

    let start = fixture.run(&["rollback", "--start"]).await;
    let said = "The migration is open again";
    assert!(start.out.contains(said), "{}", start.out);
    let start = fixture.run(&["rollback", "--start"]).await;
    assert!(start.out.contains("has begun already"), "{}", start.out);
    // The results of the first time do not count.
    accept_all(&fixture).await;
    let old = fixture
        .run(&["cutover", "--finish", "--without-history"])
        .await;
    assert_eq!(old.code, 4, "{}", old.out);
    for step in ["copy", "verify"] {
        let text = format!("`migrate {step}` has not run since");
        assert!(old.out.contains(&text), "{}", old.out);
    }

    // Work at the old one, where the clients are again.
    fixture
        .sql(
            "UPDATE posthog_dashboard SET name = 'Theirs' WHERE id = 1; \
             UPDATE posthog_featureflag SET name = 'Theirs', active = false WHERE id = 1; \
             UPDATE posthog_organizationmembership SET level = 15 WHERE user_id = 3; \
             UPDATE posthog_person SET properties = '{\"plan\": \"there\"}', version = 9 WHERE id = 1",
        )
        .await;
    let run = copied(&fixture).await;
    let found = common::findings(&run.report());
    for (start, text) in [
        ("warning dashboards [Mine]", "its change counts"),
        ("warning feature_flags [beta-ui]", "its change counts"),
        ("warning organization_members", "The lower ones"),
    ] {
        let mut list = found.iter();
        let is_there = list.any(|f| f.starts_with(start) && f.contains(text));
        assert!(is_there, "{start}: {found:#?}");
    }
    let sql = "SELECT (SELECT name FROM dashboards WHERE id = 1) AS both, \
               (SELECT name FROM feature_flags WHERE id = 1) AS flag, \
               (SELECT active FROM feature_flags WHERE id = 1) AS active, \
               (SELECT name FROM feature_flags WHERE id = 3) AS ours, \
               (SELECT count(*) FROM feature_flags WHERE key = 'only-here') AS made, \
               (SELECT is_active FROM users WHERE id = 3) AS locked_out, \
               (SELECT level FROM organization_members WHERE user_id = 3) AS level, \
               (SELECT count(*) FROM personal_api_keys WHERE id = 'key-390000') AS keys, \
               (SELECT properties FROM persons WHERE \
                   uuid = 'a6e21b41-7154-5e34-ae20-47017c663318') AS person, \
               (SELECT count(*) FROM persons WHERE \
                   uuid = '00000000-0000-4000-8000-000000000402') AS deleted";
    let want = json!([{
        "both": "Theirs", "flag": "Theirs", "active": false, "ours": "Mine", "made": 1,
        "locked_out": false, "level": 1, "keys": 0, "deleted": 0,
        "person": {"plan": "there", "own": 1},
    }]);
    assert_eq!(rows(&fixture, sql).await, want);
    let kept = "SELECT entity, name, column_name, value FROM migration_replaced ORDER BY entity";
    let kept = rows(&fixture, kept).await;
    let row = |entity: &str, name: &str| json!({"entity": entity, "name": name, "column_name": "name", "value": "Mine"});
    assert_eq!(
        kept,
        json!([row("dashboards", "Mine"), row("feature_flags", "beta-ui")])
    );

    // The same again says and keeps nothing more, and the second cutover works.
    copied(&fixture).await;
    let count = "SELECT count(*) FROM migration_replaced";
    assert_eq!(rows(&fixture, count).await, json!([{"count": 2}]));
    fixture.run(&["verify"]).await;
    cut_over(&fixture).await;
    assert!(!app_core::migration::is_open(&fixture.target).await.unwrap());
    assert_eq!(rows(&fixture, sql).await, want);

    // The way back is given up, and with it what is known of deleted people.
    change(
        &fixture,
        "INSERT INTO erased_distinct_ids VALUES (1, '\\x01', now())",
    )
    .await;
    let close = fixture.run(&["close"]).await;
    assert_eq!(close.code, 0, "{}", close.said);
    assert!(close.out.starts_with("1 hashes"), "{}", close.out);
    let left = "SELECT count(*) FROM erased_distinct_ids";
    assert_eq!(rows(&fixture, left).await, json!([{"count": 0}]));
    assert_eq!(rows(&fixture, count).await, json!([{"count": 0}]));
    let late = fixture.run(&["rollback", "--start"]).await;
    assert!(
        late.out.contains("1 persons were deleted here"),
        "{}",
        late.out
    );
    let refused = fixture.run(&["copy", "--events"]).await;
    assert_eq!(refused.code, 1, "{}", refused.out);
    let text = "--deleted-people-may-return";
    assert!(refused.said.contains(text), "{}", refused.said);
    assert_eq!(fixture.run(&["close"]).await.code, 2);
}

/// Tables that the fixtures do not have.
const MORE: &str = r#"
ALTER TABLE posthog_scheduledchange ADD is_recurring boolean NOT NULL DEFAULT false, ADD recurrence_interval varchar(20), ADD cron_expression varchar(100), ADD timezone varchar(100), ADD end_date timestamptz, ADD last_executed_at timestamptz;
INSERT INTO posthog_scheduledchange VALUES
  (2, 1, 'FeatureFlag', '1', '{"operation": "update_status", "value": true}', '2027-01-01Z', NULL, true, NULL, '0 9 * * 1-5', 'Europe/Berlin', '2027-06-01Z', '2026-12-01Z'),
  (3, 1, 'FeatureFlag', '1', '{"operation": "update_status", "value": true}', '2027-01-01Z', NULL, false, 'weekly', NULL, 'UTC', NULL, NULL);
CREATE TABLE posthog_earlyaccessfeature (id uuid PRIMARY KEY, team_id int, feature_flag_id int, name varchar(200), description text, stage varchar(40), documentation_url varchar(800), image_url varchar(800), payload jsonb, created_by_id int, created_at timestamptz);
INSERT INTO posthog_earlyaccessfeature VALUES
  ('00000000-0000-4000-8000-000000000851', 1, 1, 'New menu', 'Try it', 'beta', 'https://docs.example.test', '', '{"a": 1}', 1, '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000852', 1, 1, 'Its twin', '', 'concept', '', '', NULL, NULL, '2025-01-01Z');
CREATE TABLE django_content_type (id int PRIMARY KEY, app_label text, model text);
INSERT INTO django_content_type VALUES (7, 'posthog', 'featureflag'), (8, 'posthog', 'insight');
CREATE TABLE posthog_tag (id uuid PRIMARY KEY, name varchar(255), team_id int);
INSERT INTO posthog_tag VALUES ('00000000-0000-4000-8000-000000000801', 'web', 1), ('00000000-0000-4000-8000-000000000802', 'app', 1);
CREATE TABLE posthog_taggeditem (id uuid PRIMARY KEY, tag_id uuid, feature_flag_id int, insight_id int, content_type_id int, object_id int);
INSERT INTO posthog_taggeditem VALUES
  ('00000000-0000-4000-8000-000000000811', '00000000-0000-4000-8000-000000000801', 1, NULL, NULL, NULL),
  ('00000000-0000-4000-8000-000000000812', '00000000-0000-4000-8000-000000000802', NULL, NULL, 7, 1);
CREATE TABLE posthog_evaluationcontext (id uuid PRIMARY KEY, name varchar(255), team_id int);
INSERT INTO posthog_evaluationcontext VALUES ('00000000-0000-4000-8000-000000000821', 'docs', 1);
CREATE TABLE posthog_featureflagevaluationcontext (id uuid PRIMARY KEY, evaluation_context_id uuid, feature_flag_id int);
INSERT INTO posthog_featureflagevaluationcontext VALUES ('00000000-0000-4000-8000-000000000822', '00000000-0000-4000-8000-000000000821', 1);
CREATE TABLE posthog_sharingconfiguration (id int PRIMARY KEY, team_id int, dashboard_id int, insight_id int, recording_id uuid, enabled boolean, access_token varchar(400), password_required boolean, created_at timestamptz, expires_at timestamptz, settings jsonb);
INSERT INTO posthog_sharingconfiguration VALUES
  (1, 1, 1, NULL, NULL, true, 'open-link', false, '2025-01-01Z', NULL, NULL),
  (2, 1, NULL, 1, NULL, true, 'locked-link', true, '2025-01-01Z', NULL, '{"legend": true}'),
  (3, 1, NULL, 3, NULL, true, 'link-without-its-password', true, '2025-01-01Z', NULL, NULL),
  (4, 1, NULL, NULL, NULL, true, 'link-to-a-notebook', false, '2025-01-01Z', NULL, NULL);
CREATE TABLE posthog_sharepassword (id int PRIMARY KEY, sharing_configuration_id int, password_hash varchar(128), note varchar(100), is_active boolean, created_at timestamptz);
INSERT INTO posthog_sharepassword VALUES (1, 2, 'fixture-hash', 'team', true, '2025-01-01Z'), (2, 3, 'fixture-hash-2', '', false, '2025-01-01Z');
CREATE TABLE posthog_webauthncredential (id uuid PRIMARY KEY, user_id int, credential_id bytea, label varchar(200), public_key bytea, counter int, transports jsonb, verified boolean, created_at timestamptz);
INSERT INTO posthog_webauthncredential VALUES
  ('00000000-0000-4000-8000-000000000831', 1, '\x0102', 'Laptop', '\xa501', 4, '["usb"]', true, '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000832', 1, '\x0103', 'Never done', '\xa501', 0, '[]', false, '2025-01-01Z');
CREATE TABLE otp_static_staticdevice (id int PRIMARY KEY, user_id int, name text, confirmed boolean);
INSERT INTO otp_static_staticdevice VALUES (1, 1, 'backup', true);
CREATE TABLE otp_static_statictoken (id int PRIMARY KEY, device_id int, token varchar(16));
INSERT INTO otp_static_statictoken VALUES (1, 1, 'abcd2345');
CREATE TABLE event_definitions_eventdefinitionmetadata (event_definition_id uuid PRIMARY KEY, description text, verified boolean, hidden boolean);
INSERT INTO event_definitions_eventdefinitionmetadata VALUES ('00000000-0000-4000-8000-000000000601', 'Somebody paid', true, false);
CREATE TABLE posthog_sessionrecordingplaylist (id int PRIMARY KEY, team_id int, short_id varchar(12), name varchar(400), derived_name varchar(400), deleted boolean, filters jsonb, created_at timestamptz);
INSERT INTO posthog_sessionrecordingplaylist VALUES (1, 1, 'abc', NULL, 'Rage clicks', false, '{}', '2025-01-01Z');
CREATE TABLE posthog_sessionrecordingplaylistitem (id int PRIMARY KEY, playlist_id int, session_id varchar(200), recording_id uuid, deleted boolean);
INSERT INTO posthog_sessionrecordingplaylistitem VALUES (1, 1, 'session-1', NULL, false), (2, 1, NULL, '00000000-0000-4000-8000-000000000701', NULL);
CREATE TABLE posthog_uploadedmedia (id uuid PRIMARY KEY, team_id int, media_location text, content_type text, file_name text, created_at timestamptz);
INSERT INTO posthog_uploadedmedia VALUES
  ('00000000-0000-4000-8000-000000000841', 1, 'media_uploads/a.png', 'image/png', 'a.png', '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000842', 1, 'media_uploads/lost.png', 'image/png', 'lost.png', '2025-01-01Z');
UPDATE posthog_organizationinvite SET created_at = now();
"#;

#[tokio::test]
async fn links_tags_files_and_other_ways_in() {
    let mut fixture = Fixture::new("copy_more").await;
    fixture.sql(MORE).await;
    let files = tempfile::tempdir().unwrap();
    let old = files.path().join("old/posthog/media_uploads");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("a.png"), b"a picture").unwrap();
    let endpoint = format!("file://{}", files.path().join("old").display());
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "media");
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    fixture.set("MIGRATE_SOURCE_STORE_3_BUCKETS", "posthog");
    let data = files.path().join("new");
    fixture.set("DATA_DIR", data.to_str().unwrap());
    checked(&fixture).await;
    let found = common::findings(&copied(&fixture).await.report());

    let flag = "SELECT tags, evaluation_contexts AS places FROM feature_flags WHERE id = 1";
    let expected = json!([{"tags": ["app", "web"], "places": ["docs"]}]);
    assert_eq!(rows(&fixture, flag).await, expected);
    let plans = "SELECT id, is_recurring AS on, recurrence_interval AS every, cron_expression AS cron, \
                 timezone, end_date IS NOT NULL AS ends, last_executed_at IS NOT NULL AS ran \
                 FROM scheduled_flag_changes WHERE id > 1 ORDER BY id";
    assert_eq!(
        rows(&fixture, plans).await,
        json!([
            {"id": 2, "on": true, "every": null, "cron": "0 9 * * 1-5", "timezone": "Europe/Berlin",
             "ends": true, "ran": true},
            {"id": 3, "on": false, "every": "weekly", "cron": null, "timezone": "UTC",
             "ends": false, "ran": false},
        ])
    );
    let early =
        "SELECT name, flag_id, stage, payload, created_by FROM early_access_features ORDER BY id";
    assert_eq!(
        rows(&fixture, early).await,
        json!([
            {"name": "New menu", "flag_id": 1, "stage": "beta", "payload": {"a": 1}, "created_by": 1},
            {"name": "Its twin", "flag_id": null, "stage": "concept", "payload": {}, "created_by": null},
        ])
    );
    let links = "SELECT token, enabled, needs_password, (SELECT count(*) FROM shared_link_passwords p \
                 WHERE p.token = l.token) AS passwords FROM shared_links l ORDER BY token";
    assert_eq!(
        rows(&fixture, links).await,
        json!([
            {"token": "link-without-its-password", "enabled": true, "needs_password": true, "passwords": 0},
            {"token": "locked-link", "enabled": true, "needs_password": true, "passwords": 1},
            {"token": "open-link", "enabled": true, "needs_password": false, "passwords": 0},
        ])
    );
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("warning shared_links") && f.contains("stop working")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("warning shared_links") && f.contains("Nobody can open them")),
        "{found:#?}"
    );
    let keys = "SELECT credential_id, public_key, sign_count, transports FROM passkeys";
    let expected = json!([{"credential_id": "\\x0102", "public_key": "\\xa501", "sign_count": 4,
                           "transports": ["usb"]}]);
    assert_eq!(rows(&fixture, keys).await, expected);
    let secret = fixture.get("SECRET_KEY");
    let ours = app_core::secrets::Secrets::new(secret).unwrap();
    let hash = ours.code_hash(app_core::ids::UserId(1), "ABCD-2345");
    let codes = rows(&fixture, "SELECT user_id, code_hash FROM backup_codes").await;
    assert_eq!(codes, json!([{"user_id": 1, "code_hash": hash}]));
    let event = "SELECT description, verified FROM event_definitions WHERE name = 'purchase'";
    let expected = json!([{"description": "Somebody paid", "verified": true}]);
    assert_eq!(rows(&fixture, event).await, expected);
    let lists = "SELECT name, session_id FROM recording_playlists p \
                 JOIN recording_playlist_items i ON i.playlist_id = p.id ORDER BY session_id";
    let expected = json!([{"name": "Rage clicks", "session_id": "session-1"},
                          {"name": "Rage clicks", "session_id": "session-lts"}]);
    assert_eq!(rows(&fixture, lists).await, expected);
    let invites = "SELECT count(*) AS n FROM organization_invites \
                   WHERE token_hash = sha256(convert_to(id::text, 'UTF8')) AND expires_at > now()";
    assert_eq!(rows(&fixture, invites).await, json!([{"n": 1}]));

    let media = rows(&fixture, "SELECT file_name, location FROM uploaded_media").await;
    assert_eq!(media.as_array().unwrap().len(), 1, "{media}");
    let location = media[0]["location"].as_str().unwrap();
    let stored = std::fs::read(data.join("blobs").join(location)).unwrap();
    assert_eq!(stored, b"a picture");
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("warning uploaded_media") && f.contains("in none")),
        "{found:#?}"
    );

    // A link that is turned off at the source is off here too.
    fixture
        .sql("UPDATE posthog_sharingconfiguration SET enabled = false WHERE id = 1")
        .await;
    copied(&fixture).await;
    let open = rows(
        &fixture,
        "SELECT enabled FROM shared_links WHERE token = 'open-link'",
    )
    .await;
    assert_eq!(open, json!([{"enabled": false}]));
}

/// Weeks can pass between the first copy and the last one.
/// One bad value costs one row, and not the copy. What an earlier run has brought stays.
#[tokio::test]
async fn a_value_that_does_not_fit_costs_one_row() {
    let fixture = Fixture::new("copy_bad_value").await;
    // As a fork could have it, so that the source can hold what we cannot.
    fixture
        .sql(
            "ALTER TABLE posthog_dashboard ALTER created_at TYPE text USING to_char(created_at, 'YYYY-MM-DD\"Z\"'); \
             INSERT INTO posthog_dashboard (id, team_id, name, created_at) VALUES \
             (901, 1, 'one', '2025-01-01Z'), (902, 1, 'two', '2025-01-01Z'), (903, 1, 'three', '2025-01-01Z')",
        )
        .await;
    checked(&fixture).await;
    copied(&fixture).await;
    let sql = "SELECT name FROM dashboards WHERE id > 900 ORDER BY id";
    let names = async || -> Vec<String> {
        let rows = rows(&fixture, sql).await;
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names().await, ["one", "two", "three"]);

    fixture
        .sql(
            "UPDATE posthog_dashboard SET name = name || ' new' WHERE id > 900; \
             UPDATE posthog_dashboard SET created_at = '2025-13-45Z' WHERE id = 902; \
             DELETE FROM posthog_dashboard WHERE id = 903; \
             INSERT INTO posthog_dashboard (id, team_id, name, created_at) VALUES \
             (904, 1, 'four', '2025-01-01Z'), (905, 1, 'never', 'no time')",
        )
        .await;
    let said = async || -> Vec<String> {
        let report = copied(&fixture).await.report();
        let list = report["findings"].as_array().unwrap().iter();
        let list = list.filter(|one| one["entity"] == "dashboards");
        list.map(|one| format!("{} {} {}", one["severity"], one["reason"], one["count"]))
            .collect()
    };
    let found = said().await;
    let has = |found: &[String], start: &str, part: &str| {
        let mut found = found.iter();
        found.any(|one| one.starts_with(start) && one.contains(part))
    };
    assert!(
        found.iter().any(|one| one.starts_with("\"blocker\"")
            && one.contains("cannot store")
            && one.ends_with(" 2")),
        "{found:#?}"
    );
    assert!(
        has(&found, "\"warning\"", "nothing was removed"),
        "{found:#?}"
    );
    // The second one is as it was, and nothing was removed on a list with gaps.
    assert_eq!(names().await, ["one new", "two", "three", "four"]);

    let repair = "UPDATE posthog_dashboard SET created_at = '2025-01-01Z' WHERE id IN (902, 905)";
    fixture.sql(repair).await;
    let found = said().await;
    assert!(!has(&found, "\"blocker\"", "cannot store"), "{found:#?}");
    assert_eq!(names().await, ["one new", "two new", "four", "never"]);
}

/// Everybody who has the public token can send this, so it must not stop a migration.
#[tokio::test]
async fn properties_of_any_depth_are_copied() {
    let fixture = Fixture::new("copy_deep").await;
    let deep = "[".repeat(2000) + "]".repeat(2000).as_str();
    fixture
        .sql(&format!(
            "INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) \
             VALUES (1000, '00000000-0000-4000-9000-000000000001', 2, '2025-02-01Z', \
                 '{{\"deep\": {deep}, \"plan\": {{\"n\": [1]}}}}', false, 0, false); \
             INSERT INTO posthog_persondistinctid (id, distinct_id, person_id, team_id, version) \
             VALUES (1000, 'deep-1', 1000, 2, 0); \
             INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) \
             SELECT 2000, '00000000-0000-4000-9000-000000000002'::uuid, 2, '2025-02-01Z'::timestamptz, \
                 jsonb_build_object('heavy', jsonb_agg('{{\"\": 1}}'::jsonb)), false, 0, false \
                 FROM generate_series(1, 5000); \
             INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) \
             VALUES (3000, '00000000-0000-4000-9000-000000000003', 2, '2025-02-01Z', '[1]', false, 0, false), \
                 (4000, '00000000-0000-4000-9000-000000000004', 2, '2025-02-01Z', '{{}}', false, 0, false); \
             INSERT INTO posthog_persondistinctid (id, distinct_id, person_id, team_id, version) \
             VALUES (2000, 'heavy-1', 2000, 2, 0), (3000, 'list-1', 3000, 2, 0); \
             INSERT INTO posthog_group (id, team_id, group_type_index, group_key, group_properties, created_at, version) \
             VALUES (1000, 1, 0, 'deep-group', '{{\"deep\": {deep}, \"name\": \"x\"}}', '2025-02-01Z', 0), \
                 (2000, 1, 0, 'list-group', '[1]', '2025-02-01Z', 0)"
        ))
        .await;
    checked(&fixture).await;
    let run = copied(&fixture).await;
    let of = |run: &Run| -> Vec<String> {
        let report = run.report();
        let list = report["findings"].as_array().unwrap().iter();
        let list = list.filter(|one| one["entity"] == "persons" || one["entity"] == "groups");
        let list = list.filter(|one| one["severity"] != "info");
        list.map(|one| format!("{} {} {}", one["severity"], one["entity"], one["reason"]))
            .collect()
    };
    let found = of(&run);
    let is_one = |entity: &str| {
        let start = format!("\"warning\" \"{entity}\"");
        let mut found = found.iter();
        found.any(|one| one.starts_with(&start) && one.contains("more than 128 levels"))
    };
    assert!(is_one("persons") && is_one("groups"), "{found:#?}");
    for entity in ["persons", "groups"] {
        let start = format!("\"warning\" \"{entity}\"");
        let mut found = found.iter().filter(|one| one.starts_with(&start));
        assert!(found.any(|one| one.contains("no JSON object")), "{entity}");
    }
    let person = rows(
        &fixture,
        "SELECT p.properties, d.distinct_id FROM persons p \
         JOIN person_distinct_ids d ON d.person_id = p.id WHERE d.distinct_id = 'deep-1'",
    );
    let wanted = json!({"deep": deep, "plan": {"n": [1]}});
    assert_eq!(
        person.await,
        json!([{"properties": wanted, "distinct_id": "deep-1"}])
    );
    let group = "SELECT properties FROM groups WHERE group_key = 'deep-group'";
    let wanted = json!({"deep": deep, "name": "x"});
    assert_eq!(rows(&fixture, group).await, json!([{"properties": wanted}]));
    // The same is said to be the same. Who is left out of a check is counted, and blocks nothing.
    let run = fixture.run(&["verify", "--format", "json"]).await;
    let all = common::findings(&run.report());
    let left_out = "info flags [environment 2] persons were left out of the sample for flags";
    for reason in ["more than 2 MB", "no JSON object", "no distinct id"] {
        let mut notes = all.iter().filter(|one| one.starts_with(left_out));
        let is_one = |one: &String| one.contains(reason) && one.ends_with("(1)");
        assert!(notes.any(is_one), "{reason}: {all:#?}");
    }
    for start in [
        "warning persons [environment 2]",
        "warning groups [environment 1, ",
    ] {
        let mut warnings = all.iter().filter(|one| one.starts_with(start));
        assert!(
            warnings.any(|one| one.contains("no JSON object")),
            "{start}: {all:#?}"
        );
    }
    let not_compared = "warning flags [environment 2] active flags were not compared";
    let is_told = |all: &[String]| all.iter().any(|one| one.starts_with(not_compared));
    assert!(!is_told(&all), "{all:#?}");
    let found = of(&run);
    assert!(
        !found.iter().any(|one| one.starts_with("\"blocker\"")),
        "{found:#?}"
    );

    // If nobody of the sample is left, no flag was compared.
    let heavy = "UPDATE posthog_person SET properties = jsonb_build_object('heavy', \
        (SELECT jsonb_agg('{\"\": 1}'::jsonb) FROM generate_series(1, 5000))) WHERE team_id = 2";
    fixture.sql(heavy).await;
    let flag = "INSERT INTO feature_flags (team_id, key) VALUES (2, 'only-here')";
    change(&fixture, flag).await;
    let run = fixture.run(&["verify", "--format", "json"]).await;
    let all = common::findings(&run.report());
    assert!(is_told(&all), "{all:#?}");
}

/// The step is not in the table of actions, so nothing else says that it is missing.
#[tokio::test]
async fn a_part_in_another_table_that_cannot_be_read_is_named() {
    let fixture = Fixture::new("copy_deep_part").await;
    checked(&fixture).await;
    let start = "blocker actions [posthog_actionstep] have a part in this table";
    let is_named = |run: &Run| {
        let all = common::findings(&run.report());
        all.iter()
            .any(|one| one.starts_with(start) && one.ends_with("(1)"))
    };
    assert!(!is_named(&copied(&fixture).await));
    let deep = "[".repeat(200) + "]".repeat(200).as_str();
    fixture
        .sql(&format!(
            "UPDATE posthog_actionstep SET properties = '{deep}' WHERE id = 1"
        ))
        .await;
    assert!(is_named(&copied(&fixture).await));
    let repaired = "UPDATE posthog_actionstep SET properties = '[]' WHERE id = 1";
    fixture.sql(repaired).await;
    assert!(!is_named(&copied(&fixture).await));
}

#[tokio::test]
async fn brings_what_happened_between_two_runs() {
    let fixture = Fixture::new("copy_between").await;
    fixture
        .sql(
            "INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) \
             SELECT 1000 + n, ('00000000-0000-4000-9000-' || lpad(n::text, 12, '0'))::uuid, 2, \
                 '2025-02-01Z', '{\"n\": 1}', false, 0, false FROM generate_series(1, 150) n",
        )
        .await;
    checked(&fixture).await;
    copied(&fixture).await;
    let deletions = "SELECT kind, right(key::text, 3) AS key, requested_at > '9000-01-01' AS always \
                     FROM migration_deletions ORDER BY key";
    assert_eq!(
        rows(&fixture, deletions).await,
        json!([
            {"kind": "person", "key": "403", "always": false},
            {"kind": "event", "key": "e25", "always": true},
            {"kind": "event", "key": "e26", "always": false},
            {"kind": "event", "key": "e28", "always": false},
            {"kind": "event", "key": "e29", "always": false},
        ])
    );
    let verify = async || {
        let run = fixture.run(&["verify", "--format", "json"]).await;
        assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
        let found = common::findings(&run.report()).into_iter();
        let found = found.filter(|f| f.contains(" persons ["));
        found.collect::<Vec<_>>()
    };
    // Two persons have the same uuid there.
    let found = verify().await;
    assert!(
        found.len() == 1 && found[0].starts_with("info"),
        "{found:#?}"
    );

    change(
        &fixture,
        "UPDATE persons SET properties = properties || '{\"plan\": \"ours\"}' \
             WHERE properties ? 'email'; \
         UPDATE persons SET properties = properties - 'name' WHERE properties ? 'nested'; \
         UPDATE groups SET properties = properties || '{\"name\": \"Ours\"}' WHERE type_index = 0; \
         DELETE FROM static_cohort_members \
             WHERE person_uuid = '00000000-0000-4000-8000-000000000402'",
    )
    .await;
    fixture
        .sql(
            "UPDATE posthog_person SET properties = '{\"email\": \"new@customer.test\", \"plan\": \"basic\"}' \
                 WHERE id = 1; \
             UPDATE posthog_person SET properties = properties - 'nested' WHERE id = 2; \
             UPDATE posthog_group SET group_properties = '{\"name\": \"Acme\", \"size\": 6}' WHERE id = 1; \
             DELETE FROM posthog_group WHERE id = 2; \
             DELETE FROM posthog_cohortpeople WHERE id = 1; \
             DELETE FROM posthog_person WHERE id IN (4, 5); \
             INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) VALUES \
                 (20, '00000000-0000-4000-8000-000000000420', 1, '2026-02-01Z', '{\"again\": 1}', false, 0, false), \
                 (21, '00000000-0000-4000-8000-000000000421', 1, '2026-02-01Z', '{\"split\": 1}', false, 0, false); \
             UPDATE posthog_persondistinctid SET person_id = 20 WHERE id = 7; \
             UPDATE posthog_persondistinctid SET person_id = 21 WHERE id = 2",
        )
        .await;
    common::clickhouse(
        &fixture.name,
        "SYSTEM START MERGES person_static_cohort; \
         ALTER TABLE person_static_cohort DELETE WHERE person_id = \
         'a6e21b41-7154-5e34-ae20-47017c663318' SETTINGS mutations_sync = 1",
    );
    let found = verify().await;
    for text in [
        "blocker",
        "another value",
        "are not here",
        "gone at the source",
    ] {
        assert!(found.iter().any(|f| f.contains(text)), "{text}: {found:#?}");
    }

    let run = copied(&fixture).await;
    let said = common::findings(&run.report());
    let persons = rows(
        &fixture,
        "SELECT right(p.uuid::text, 3) AS uuid, p.properties, \
             (SELECT array_agg(distinct_id ORDER BY distinct_id) FROM person_distinct_ids d \
              WHERE d.person_id = p.id) AS ids \
         FROM persons p WHERE team_id = 1 ORDER BY p.uuid",
    );
    assert_eq!(
        persons.await,
        json!([
            {"uuid": "402", "properties": {"nothing": null, "$initial_utm_source": "ad"},
             "ids": ["usér 🦔"]},
            {"uuid": "420", "properties": {"again": 1}, "ids": ["copy"]},
            {"uuid": "421", "properties": {"split": 1}, "ids": ["anon-1"]},
            {"uuid": "318", "properties": {"email": "new@customer.test", "plan": "ours"},
             "ids": ["alice"]},
        ]),
        "{said:#?}"
    );
    let group = rows(
        &fixture,
        "SELECT properties FROM groups WHERE type_index = 0",
    )
    .await;
    assert_eq!(group, json!([{"properties": {"name": "Ours", "size": 6}}]));
    // Two were removed there, and one here.
    let members = rows(&fixture, "SELECT person_uuid FROM static_cohort_members").await;
    assert_eq!(members, json!([]), "{said:#?}");
    let found = verify().await;
    // Groups that are gone there stay here, and are named.
    let report = fixture.run(&["verify", "--format", "json"]).await.report();
    let groups = report["sections"].as_array().unwrap().iter();
    let groups = groups
        .clone()
        .find(|section| section["id"] == "groups")
        .unwrap();
    let list = groups["tables"][1]["rows"].clone();
    assert_eq!(
        list,
        json!([
            [1, "company", "changed here", "acme"],
            [1, "project", "gone at the source", "acme"],
        ]),
        "{groups:#}"
    );
    // What somebody has changed here on purpose is asked about.
    let expected = [
        ("blocker", "Removed here on purpose"),
        ("warning", "change it here"),
    ];
    for (severity, text) in expected {
        let asked = |f: &&String| f.starts_with(severity) && f.contains(text);
        assert_eq!(found.iter().filter(asked).count(), 1, "{found:#?}");
    }
    let others = found.iter().filter(|f| !f.starts_with("info")).count();
    assert_eq!(others, expected.len(), "{found:#?}");

    // So many at once look like a mistake.
    fixture
        .sql("DELETE FROM posthog_person WHERE id > 1000")
        .await;
    let count = "SELECT count(*) FROM persons WHERE team_id = 2 AND properties ? 'n'";
    let found = common::findings(&copied(&fixture).await.report());
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("blocker persons") && f.contains("--allow-many")),
        "{found:#?}"
    );
    assert_eq!(rows(&fixture, count).await, json!([{"count": 150}]));
    let run = fixture.run(&["copy", "--allow-many-deletes"]).await;
    assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
    assert_eq!(rows(&fixture, count).await, json!([{"count": 0}]));
}

/// Insights and flags are also compared over HTTP, if asked for.
#[tokio::test]
async fn verify_asks_both_servers() {
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mut fixture = Fixture::new("copy_servers").await;
    checked(&fixture).await;
    copied(&fixture).await;

    let (old, new) = (MockServer::start().await, MockServer::start().await);
    let json = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    for (server, preflight) in [
        (&old, json!({"django": true})),
        (&new, json!({"initiated": true})),
    ] {
        Mock::given(path("/_preflight/"))
            .respond_with(json(preflight))
            .mount(server)
            .await;
        let trends = json!({"query": {"kind": "TrendsQuery", "dateRange":
            {"date_from": "2026-01-01", "date_to": "2026-01-31"}}});
        let count = if std::ptr::eq(server, &old) { 5 } else { 4 };
        Mock::given(method("POST"))
            .and(path("/api/environments/1/query/"))
            .and(header("authorization", "Bearer phx_fixture"))
            .and(body_partial_json(trends))
            .respond_with(json(
                json!({"results": [{"data": [1, count], "label": "x"}]}),
            ))
            .with_priority(1)
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/environments/1/query/"))
            .respond_with(json(json!({"results": []})))
            .mount(server)
            .await;
    }
    // "groups" is on for a part, and this server says it is on with another payload.
    let answer = json!({"errorsWhileComputingFlags": false, "flags": {
        "oldest": {"enabled": true, "variant": "strange", "metadata": {"payload": null}}}});
    Mock::given(path("/flags/"))
        .respond_with(json(answer))
        .mount(&old)
        .await;
    let verify = async |fixture: &Fixture| {
        let args = [
            "verify",
            "--format",
            "json",
            "--old-flags",
            "--from",
            "2026-01-01",
            "--to",
        ];
        let run = fixture.run(&[&args[..], &["2026-01-31"]].concat()).await;
        assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
        common::findings(&run.report())
    };
    let has = |found: &[String], text: &str| {
        assert!(found.iter().any(|f| f.contains(text)), "{text}: {found:#?}");
    };
    let found = verify(&fixture).await;
    has(&found, "were not compared: that needs");
    has(&found, "the old server was not asked");

    fixture.set("MIGRATE_SOURCE_API_URL", &old.uri());
    fixture.set("MIGRATE_SOURCE_API_KEY", "phx_fixture");
    fixture.set("MIGRATE_TARGET_API_URL", &new.uri());
    let found = verify(&fixture).await;
    has(&found, "blocker insight numbers [] give other numbers");
    has(&found, "than the old server");
    let asked = old.received_requests().await.unwrap();
    let flags = asked.iter().filter(|r| r.url.path() == "/flags/");
    for request in flags {
        let body: Value = request.body_json().unwrap();
        assert!(body.get("$anon_distinct_id").is_none(), "{body}");
    }

    // The public name can lead to the new instance by now. What was compared stays.
    fixture.set("MIGRATE_SOURCE_API_URL", &new.uri());
    let found = verify(&fixture).await;
    has(&found, "is not a PostHog");
    has(&found, "blocker insight numbers [] give other numbers");
    has(&found, "were not compared again");

    fixture.set("MIGRATE_SOURCE_API_URL", &old.uri());

    // One that lost a part is never equal, and a difference is no surprise.
    let lose = "UPDATE insights SET imported_filters = \
         '{\"outcome\": \"kept_only\", \"lost\": [{\"path\": \"properties[0]\", \"message\": \"missing\"}]}' \
         WHERE query->'source'->>'kind' IN ('TrendsQuery', 'PathsQuery')";
    change(&fixture, lose).await;
    let found = verify(&fixture).await;
    has(
        &found,
        "warning insight numbers [] lost a part in the move, and give other",
    );
    has(&found, "which does not count as equal");
    let blocked = "blocker insight numbers [] give other numbers";
    assert!(!found.iter().any(|f| f.contains(blocked)), "{found:#?}");

    // With another query the old result says nothing.
    let edit = "UPDATE insights SET query = query || '{\"changed\": true}'";
    change(&fixture, edit).await;
    fixture.set("MIGRATE_SOURCE_API_URL", &new.uri());
    let found = verify(&fixture).await;
    let old = ["give other numbers", "were not compared again"];
    assert!(
        !found.iter().any(|f| old.iter().any(|old| f.contains(old))),
        "{found:#?}"
    );
    has(&found, "were not compared: that needs both servers");
}

/// What a cohort says is where the evaluator looks for it. The server that is asked knows
/// the right answers from here and not from our code.
#[tokio::test]
async fn flags_on_a_copied_cohort_work() {
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, Request, ResponseTemplate};

    let mut fixture = Fixture::new("copy_cohorts").await;
    let inside: Vec<String> =
        sqlx::query_scalar("SELECT distinct_id FROM posthog_persondistinctid WHERE person_id = 1")
            .fetch_all(&fixture.postgres)
            .await
            .unwrap();
    assert!(!inside.is_empty());
    fixture
        .sql(
            r#"UPDATE posthog_person SET properties = properties || '{"tier": "gold"}' WHERE id = 1;
               INSERT INTO posthog_cohort (id, team_id, name, filters, groups, is_static, created_at, query) VALUES
                 (30, 1, 'Gold', '{"properties": {"type": "OR", "values": [{"type": "AND", "values": [
                   {"type": "person", "key": "tier", "value": ["gold"], "operator": "exact", "negation": false}]}]}}',
                   '[]', false, '2025-01-01Z', NULL),
                 (31, 1, 'From SQL', NULL, '[]', true, '2025-01-01Z',
                   '{"kind": "HogQLQuery", "query": "SELECT person_id FROM events"}');
               INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, deleted, created_at) VALUES
                 (30, 1, 'gold', '', '{"groups": [{"properties": [{"key": "id", "type": "cohort", "value": 30}],
                   "rollout_percentage": 100}]}', true, false, '2025-01-01Z');
               INSERT INTO posthog_cohort (id, team_id, name, filters, groups, is_static, created_at) VALUES
                 (32, 1, 'Huge', '{"properties": {"type": "OR", "values": [{"type": "AND", "values": [
                   {"type": "person", "key": "n", "value": 1e400, "operator": "lt"}]}]}}', '[]', false, '2025-01-01Z');
               INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, deleted, created_at) VALUES
                 (32, 1, 'huge', '', '{"groups": [{"properties": []}, {"properties": [
                   {"key": "id", "type": "cohort", "value": 32}]}]}', true, false, '2025-01-01Z'),
                 (33, 1, 'itself', '', '{"groups": [{"properties": [
                   {"key": "n", "type": "person", "value": 1e400, "operator": "lt"}]}]}', true, false, '2025-01-01Z')"#,
        )
        .await;
    checked(&fixture).await;
    copied(&fixture).await;
    let sql = "SELECT filters->'properties'->'values'->0->'values'->0->>'key' AS key, \
               filters ? 'filters' AS nested, query->>'kind' AS query FROM cohorts \
               WHERE id IN (30, 31) ORDER BY id";
    assert_eq!(
        rows(&fixture, sql).await,
        json!([{"key": "tier", "nested": false, "query": null},
               {"key": null, "nested": false, "query": "HogQLQuery"}])
    );

    // A number that nobody can calculate stays one, so that nothing starts to work here.
    let sql = "SELECT count(*) FROM (SELECT filters FROM cohorts WHERE id = 32 \
               UNION ALL SELECT filters FROM feature_flags WHERE id = 33) AS found \
               WHERE jsonb_path_exists(filters, '$.** ? (@.type() == \"number\" && @ > 1e399)')";
    assert_eq!(rows(&fixture, sql).await, json!([{"count": 2}]));

    let (old, new) = (MockServer::start().await, MockServer::start().await);
    for (server, preflight) in [
        (&old, json!({"django": true})),
        (&new, json!({"new": true})),
    ] {
        Mock::given(path("/_preflight/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(preflight))
            .mount(server)
            .await;
    }
    Mock::given(path("/flags/"))
        .respond_with(move |request: &Request| {
            let body: Value = request.body_json().unwrap();
            let is_inside = inside.iter().any(|id| body["distinct_id"] == id.as_str());
            ResponseTemplate::new(200).set_body_json(json!({
                "errorsWhileComputingFlags": false,
                "flags": {"gold": {"enabled": is_inside, "variant": null,
                    "reason": {"code": "from the test"}, "metadata": {"payload": null}}}}))
        })
        .mount(&old)
        .await;
    fixture.set("MIGRATE_SOURCE_API_URL", &old.uri());
    fixture.set("MIGRATE_SOURCE_API_KEY", "phx_fixture");
    fixture.set("MIGRATE_TARGET_API_URL", &new.uri());
    let args = ["verify", "--old-flags", "--format", "json"];
    let about = |run: &Run| -> Vec<String> {
        let found = common::findings(&run.report());
        found
            .into_iter()
            .filter(|f| f.contains("[flag 30]"))
            .collect()
    };
    let compared = |run: &Run| {
        let report = run.report().to_string();
        assert!(report.contains("results compared with it"), "{report}");
    };
    let run = fixture.run(&args).await;
    compared(&run);
    assert_eq!(about(&run), Vec::<String>::new());
    let all = common::findings(&run.report());
    let huge = |f: &&String| f.contains("1e308") || f.contains("[flag 32]");
    let huge: Vec<_> = all.iter().filter(huge).collect();
    assert_eq!(huge.len(), 2, "{huge:#?}");
    assert!(huge.iter().all(|f| f.starts_with("warning")), "{huge:#?}");
    let blocked = all.iter().filter(|f| f.starts_with("blocker"));
    let blocked: Vec<_> = blocked.filter(|f| f.contains("cohorts")).collect();
    assert!(blocked.is_empty(), "{blocked:#?}");

    // The old mistake: one level too deep.
    let deep = "UPDATE cohorts SET filters = jsonb_build_object('filters', filters) WHERE id = 30";
    change(&fixture, deep).await;
    let run = fixture.run(&args).await;
    let found = about(&run);
    for text in ["cannot be evaluated here", "than the old server"] {
        assert!(found.iter().any(|f| f.contains(text)), "{text}: {found:#?}");
    }
    let all = common::findings(&run.report());
    let cohort = |f: &String| f.starts_with("blocker cohorts [environment 1]");
    let cohort = all.iter().find(|f| cohort(f)).unwrap();
    assert!(cohort.contains("flags use them"), "{cohort}");
    // Who, and what both say.
    let report = run.report();
    let sections = report["sections"].as_array().unwrap().iter();
    let mut tables = sections.flat_map(|section| section["tables"].as_array().unwrap());
    let table = tables.find(|table| table["title"] == "Flags with another result");
    let table = table.unwrap()["rows"].to_string();
    assert!(
        table.contains("\"gold\"") && table.contains("on, from the test"),
        "{table}"
    );
}

/// What the source forbids to members is forbidden here too, and `check` says so.
#[tokio::test]
async fn settings_of_organisations_are_kept() {
    let fixture = Fixture::new("copy_org_settings").await;
    fixture
        .sql(
            "ALTER TABLE posthog_organization \
               ADD IF NOT EXISTS members_can_invite boolean DEFAULT true, \
               ADD IF NOT EXISTS members_can_create_projects boolean DEFAULT false, \
               ADD IF NOT EXISTS members_can_use_personal_api_keys boolean NOT NULL DEFAULT true, \
               ADD IF NOT EXISTS members_can_see_org_members boolean NOT NULL DEFAULT true, \
               ADD IF NOT EXISTS allow_publicly_shared_resources boolean NOT NULL DEFAULT true, \
               ADD IF NOT EXISTS enforce_verified_domains boolean, \
               ADD IF NOT EXISTS read_only_mcp_access boolean NOT NULL DEFAULT false, \
               ADD IF NOT EXISTS session_cookie_age integer, \
               ADD IF NOT EXISTS available_product_features jsonb[]; \
             CREATE TABLE IF NOT EXISTS posthog_organizationdomain (id uuid PRIMARY KEY, \
               organization_id uuid, domain varchar(128), verified_at timestamptz); \
             INSERT INTO posthog_organizationdomain (id, organization_id, domain, verified_at) \
               SELECT gen_random_uuid(), o.id, d.domain, d.verified FROM posthog_organization o, \
               (VALUES ('Example.test', now()), ('later.test', NULL)) d (domain, verified) \
               WHERE o.slug = 'example-org'; \
             UPDATE posthog_organization SET members_can_create_projects = true; \
             UPDATE posthog_organization SET members_can_invite = false, \
               members_can_create_projects = false, members_can_use_personal_api_keys = false, \
               members_can_see_org_members = false, allow_publicly_shared_resources = false, \
               enforce_verified_domains = true, read_only_mcp_access = true, \
               session_cookie_age = 3600 WHERE slug = 'example-org'",
        )
        .await;
    checked(&fixture).await;
    let report = fixture.check().await;
    let found = common::findings(&report);
    let has = |start: &str, part: &str| {
        let has = found
            .iter()
            .any(|f| f.starts_with(start) && f.contains(part));
        assert!(has, "{start} {part}: {found:#?}");
    };
    for part in [
        "may not invite others. This is kept",
        "may not make projects. This is kept",
        "may not see each other. This is kept",
        "public links are off. This is kept",
        "verified domains may enter. This is kept",
    ] {
        has("info access", part);
    }
    has("blocker access", "may only read through MCP");
    has("warning access", "end sessions sooner");
    assert!(!found.iter().any(|f| f.contains("no administrator has one")));

    copied(&fixture).await;
    let kept = "SELECT members_can_invite AS invite, members_can_create_projects AS make, \
         members_can_use_personal_api_keys AS keys, members_can_see_org_members AS see, \
         allow_publicly_shared_resources AS links, allowed_domains AS domains \
         FROM organizations";
    let strict = rows(&fixture, &format!("{kept} WHERE slug = 'example-org'")).await;
    assert_eq!(
        strict,
        json!([{"invite": false, "make": false, "keys": false, "see": false, "links": false,
            "domains": ["example.test"]}])
    );

    // Without a licence the source lets no member make projects, whatever the switch says.
    fixture
        .sql(
            "UPDATE posthog_organization SET members_can_create_projects = true, \
             members_can_invite = true, members_can_use_personal_api_keys = true, \
             members_can_see_org_members = true, enforce_verified_domains = false",
        )
        .await;
    copied(&fixture).await;
    let open = rows(&fixture, &format!("{kept} WHERE slug = 'example-org'")).await;
    let open = &open[0];
    assert_eq!(
        (&open["make"], &open["invite"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(
        (&open["keys"], &open["domains"]),
        (&json!(true), &Value::Null)
    );
    fixture
        .sql(
            "UPDATE posthog_organization SET available_product_features = \
             ARRAY['{\"key\": \"organization_invite_settings\"}'::jsonb], \
             enforce_verified_domains = true; \
             UPDATE posthog_organizationdomain SET verified_at = NULL",
        )
        .await;
    let report = fixture.check().await;
    let found = common::findings(&report);
    let closed = |f: &String| f.starts_with("blocker access") && f.contains("no administrator");
    assert!(found.iter().any(closed), "{found:#?}");
    checked(&fixture).await;
    copied(&fixture).await;
    let last = rows(&fixture, &format!("{kept} WHERE slug = 'example-org'")).await;
    assert_eq!(
        (&last[0]["make"], &last[0]["domains"]),
        (&json!(true), &json!([]))
    );
}

/// Every kind of widget that PostHog has, one of a newer version, and settings nobody knows.
#[tokio::test(flavor = "multi_thread")]
async fn widgets_keep_their_settings() {
    let fixture = Fixture::new("copy_widgets").await;
    let widgets = json!([
        ["activity_events_list", {"limit": 50, "eventName": "purchase", "properties":
            [{"key": "plan", "type": "person", "operator": "exact", "value": ["pro"]}]}],
        ["error_tracking_list", {"orderBy": "revenue", "status": "pending_release",
            "assignee": {"type": "role", "id": "00000000-0000-4000-8000-000000000001"}}],
        ["session_replay_list", {"savedFilterId": "abc", "collectionId": "def", "widgetFilters":
            {"q": {"filterId": "q", "propertyName": "env", "optionId": "o", "operator": "exact"}}}],
        ["experiments_list", {"status": "exposure_frozen", "createdBy": 1}],
        ["experiment_results", {"experimentId": 7}],
        ["survey_results", {"surveyId": "00000000-0000-4000-8000-000000000002"}],
        ["logs_list", {"severityLevels": ["error"], "wrapLines": true, "timezone": "local"}],
        ["conversations_recent_tickets", {"assignees": ["me"], "search": "refund"}],
        ["notebook_widget", {"notebookShortId": "n", "snapshotId": null}],
        ["canvas_app", {}],
        ["metrics_table", {"groupBy": ["route"], "columns": [{"label": "p95", "quantile": 0.95}]}],
        ["made_up_later", {"deep": {"list": [1, null, "ü 🦔"]}}],
    ]);
    let mut sql = String::new();
    for (n, widget) in widgets.as_array().unwrap().iter().enumerate() {
        let id = format!("00000000-0000-4000-8000-0000000007{n:02}");
        sql.push_str(&format!(
            "INSERT INTO posthog_dashboardwidget VALUES ('{id}', 1, {}, NULL, 'Why', '{}'); \
             INSERT INTO posthog_dashboardtile (id, dashboard_id, widget_id) \
             VALUES ({}, 1, '{id}'); ",
            widget[0].to_string().replace('"', "'"),
            widget[1],
            700 + n,
        ));
    }
    // The old name of one of them, and that of today.
    let by = json!({"breakdown": "$browser", "breakdown_type": "event", "breakdown_limit": 5});
    for (dashboard, name) in [(1, "breakdown_filter"), (906, "breakdownFilter")] {
        let filters = json!({"date_from": "-7d", name: by});
        sql.push_str(&format!(
            "INSERT INTO posthog_dashboard (id, team_id, name, created_at) \
             VALUES ({dashboard}, 1, 'By browser', '2025-01-01Z') ON CONFLICT DO NOTHING; \
             UPDATE posthog_dashboard SET filters = '{filters}' WHERE id = {dashboard}; ",
        ));
    }
    fixture.sql(&sql).await;
    checked(&fixture).await;
    copied(&fixture).await;
    let boards = "SELECT filters FROM dashboards WHERE id IN (1, 906)";
    let filters = json!({"filters": {"date_from": "-7d", "breakdown_filter": by}});
    assert_eq!(rows(&fixture, boards).await, json!([filters, filters]));
    let found =
        "SELECT widget FROM dashboard_tiles WHERE id >= 700 AND widget IS NOT NULL ORDER BY id";
    let wanted = widgets.as_array().unwrap().iter().map(|widget| {
        json!({"widget": {"widget_type": widget[0], "name": "", "description": "Why",
            "config": widget[1]}})
    });
    assert_eq!(
        rows(&fixture, found).await,
        json!(wanted.collect::<Vec<_>>())
    );
}

/// What each person has chosen, and a passkey that must not become no second factor at all.
#[tokio::test]
async fn personal_settings_and_a_passkey_as_second_factor() {
    let fixture = Fixture::new("copy_personal").await;
    fixture
        .sql(
            "ALTER TABLE posthog_user ADD passkeys_enabled_for_2fa boolean, ADD theme_mode varchar(20), \
               ADD partial_notification_settings jsonb; \
             UPDATE posthog_user SET passkeys_enabled_for_2fa = true; \
             UPDATE posthog_user SET theme_mode = 'dark', \
               partial_notification_settings = '{\"plugin_disabled\": false}' WHERE id = 1; \
             CREATE TABLE posthog_webauthncredential (id uuid PRIMARY KEY, user_id int, credential_id bytea, \
               label varchar(200), public_key bytea, counter int, transports jsonb, verified boolean, created_at timestamptz); \
             INSERT INTO posthog_webauthncredential SELECT gen_random_uuid(), n, decode('0' || n, 'hex'), 'Key', '\\xa501', 0, \
               '[]', n < 3, now() FROM generate_series(1, 3) n; \
             ALTER TABLE posthog_organization ADD default_anonymize_ips boolean NOT NULL DEFAULT true; \
             CREATE TABLE posthog_eventfilterconfig (id uuid, team_id int, mode varchar(20), filter_tree jsonb); \
             INSERT INTO posthog_eventfilterconfig SELECT gen_random_uuid(), n, CASE n WHEN 1 THEN 'live' ELSE 'dry_run' END, \
               '{\"type\": \"condition\", \"field\": \"event_name\", \"operator\": \"exact\", \"value\": \"noise\"}' \
               FROM generate_series(1, 2) n; \
             UPDATE posthog_team SET modifiers = '{\"bounceRateDurationSeconds\": 30}' WHERE id = 1; \
             ALTER TABLE posthog_eventdefinition ADD enforcement_mode varchar(10) DEFAULT 'reject'; \
             ALTER TABLE posthog_annotation ADD hidden_in_user_interface boolean; \
             UPDATE posthog_annotation SET hidden_in_user_interface = true WHERE id = 1; \
             ALTER TABLE posthog_dashboarditem ADD last_modified_by_id int; \
             UPDATE posthog_dashboarditem SET last_modified_by_id = 2, last_modified_at = '2025-05-05Z' WHERE id = 1",
        )
        .await;
    let report = fixture.check().await;
    let found = common::findings(&report);
    let passkey = "warning users [users 2]";
    let named = |line: &&String| line.starts_with(passkey) && line.contains("only second factor");
    assert_eq!(found.iter().filter(named).count(), 1, "{found:#?}");
    let refused = |line: &String| line.contains("refused by PostHog if a required property");
    assert!(found.iter().any(refused), "{found:#?}");
    let bounces =
        |line: &String| line.contains("own rules for web analytics") && line.contains("(1)");
    assert!(found.iter().any(bounces), "{found:#?}");
    checked(&fixture).await;
    let found = common::findings(&copied(&fixture).await.report());
    let named = |line: &&String| line.contains("only second factor") && line.contains("(1)");
    assert_eq!(found.iter().filter(named).count(), 1, "{found:#?}");

    // 1 has an app for codes too, which works here. The app of 2 was never finished.
    let users = "SELECT id, password_hash IS NOT NULL AS password, second_factor_due AS due, settings \
                 FROM users WHERE id < 4 ORDER BY id";
    let expected = json!([
        {"id": 1, "password": true, "due": false,
         "settings": {"theme": "dark", "posthog_notifications": {"plugin_disabled": false}}},
        {"id": 2, "password": false, "due": true, "settings": {}},
        {"id": 3, "password": false, "due": false, "settings": {}},
    ]);
    assert_eq!(rows(&fixture, users).await, expected);
    let by_hand = "SELECT count(*) AS n FROM migration_todo WHERE entity = 'users' AND id = '2'";
    assert_eq!(rows(&fixture, by_hand).await, json!([{"n": 1}]));
    let organisations = "SELECT DISTINCT default_anonymize_ips AS drops FROM organizations";
    assert_eq!(
        rows(&fixture, organisations).await,
        json!([{"drops": true}])
    );
    // One that PostHog only tries out drops nothing here either.
    let filters = "SELECT id, settings->'event_filter'->>'value' AS drops FROM teams \
                   WHERE id < 3 ORDER BY id";
    let expected = json!([{"id": 1, "drops": "noise"}, {"id": 2, "drops": null}]);
    assert_eq!(rows(&fixture, filters).await, expected);
    let hidden = "SELECT hidden FROM annotations WHERE id = 1";
    assert_eq!(rows(&fixture, hidden).await, json!([{"hidden": true}]));
    let author = "SELECT last_modified_by AS person, last_modified_at = '2025-05-05Z' AS same \
                  FROM insights WHERE id = 1";
    assert_eq!(
        rows(&fixture, author).await,
        json!([{"person": 2, "same": true}])
    );

    // They come in by a link, and the next copy does not take the new password away.
    change(
        &fixture,
        "UPDATE users SET password_hash = 'new', second_factor_due = false, \
           settings = '{\"theme\": \"light\"}' WHERE id < 3",
    )
    .await;
    fixture
        .sql("UPDATE posthog_user SET theme_mode = 'system' WHERE id < 3")
        .await;
    copied(&fixture).await;
    let after = "SELECT count(*) AS n FROM users WHERE id < 3 AND password_hash = 'new' \
                 AND NOT second_factor_due AND settings = '{\"theme\": \"light\"}'";
    assert_eq!(rows(&fixture, after).await, json!([{"n": 2}]));
}

/// Colours, quick filters and looks of dashboards, and colours of their own for charts.
#[tokio::test(flavor = "multi_thread")]
async fn looks_of_dashboards_are_kept() {
    let fixture = Fixture::new("copy_looks").await;
    let shipped = r##"["#1d4aff", "#621da6", "#42827e", "#ce0e74", "#f14f58", "#7c440e", "#529a0a",
        "#0476fb", "#fe729e", "#35416b", "#41cbc4", "#b64b02", "#e4a604", "#a56eff", "#30d5c8"]"##;
    let colors = json!([{"breakdownValue": "Chrome", "breakdownType": "event",
        "breakdownProperty": "event::$browser", "colorToken": "preset-5", "source": "manual"}]);
    let options = json!([{"id": "o1", "value": ["pro"], "label": "Pro", "operator": "exact"}]);
    let filter = "00000000-0000-4000-8000-000000000801";
    let auto = "00000000-0000-4000-8000-000000000802";
    fixture
        .sql(&format!(
            "ALTER TABLE posthog_dashboard ADD IF NOT EXISTS breakdown_colors jsonb, \
               ADD IF NOT EXISTS data_color_theme_id integer, \
               ADD IF NOT EXISTS quick_filter_ids jsonb, \
               ADD IF NOT EXISTS last_accessed_at timestamptz; \
             ALTER TABLE posthog_dashboardtile ADD IF NOT EXISTS transparent_background boolean, \
               ADD IF NOT EXISTS badge varchar(20); \
             CREATE TABLE IF NOT EXISTS posthog_datacolortheme (id integer PRIMARY KEY, \
               name varchar(100), colors jsonb, team_id integer, created_at timestamptz, \
               created_by_id integer, deleted boolean, project_id bigint); \
             CREATE TABLE IF NOT EXISTS posthog_quickfilter (id uuid PRIMARY KEY, \
               team_id integer, name varchar(200), property_name varchar(500), type varchar(50), \
               options jsonb, created_at timestamptz, updated_at timestamptz); \
             CREATE TABLE IF NOT EXISTS posthog_quickfiltercontext (id uuid PRIMARY KEY, \
               team_id integer, quick_filter_id uuid, context varchar(100), created_at timestamptz); \
             DELETE FROM posthog_datacolortheme; \
             INSERT INTO posthog_datacolortheme (id, name, colors, team_id, deleted) VALUES \
               (1, 'Default Theme', '{shipped}', NULL, NULL), (2, 'Ours', '[\"#ff0000\", \"#00f\"]', 1, false), \
               (3, 'Old', '[\"#ff0000\"]', 1, true), (4, 'Of all', '[\"#123456\"]', NULL, NULL); \
             INSERT INTO posthog_quickfilter VALUES \
               ('{filter}', 1, 'Plan', 'plan', 'manual-options', '{options}', '2026-01-01Z', '2026-01-02Z'), \
               ('{auto}', 1, 'Country', '$geoip_country_code', 'auto-discovery', NULL, '2026-01-01Z', '2026-01-01Z'); \
             INSERT INTO posthog_quickfiltercontext VALUES \
               ('00000000-0000-4000-8000-000000000811', 1, '{filter}', 'dashboards', '2026-01-01Z'), \
               ('00000000-0000-4000-8000-000000000812', 1, '{filter}', 'logs-filters', '2026-01-01Z'), \
               ('00000000-0000-4000-8000-000000000813', 1, '{auto}', 'dashboards', '2026-01-01Z'); \
             UPDATE posthog_dashboard SET breakdown_colors = '{colors}', data_color_theme_id = 2, \
               quick_filter_ids = '[\"{auto}\", \"{filter}\"]', last_accessed_at = '2026-02-03Z' WHERE id = 1; \
             INSERT INTO posthog_dashboard (id, team_id, name, created_at, data_color_theme_id) \
               VALUES (907, 1, 'Usual colours', '2025-01-01Z', 1); \
             UPDATE posthog_dashboardtile SET transparent_background = true, badge = 'winner' \
               WHERE id = (SELECT min(id) FROM posthog_dashboardtile WHERE dashboard_id = 1 AND deleted IS NOT TRUE)",
        ))
        .await;
    checked(&fixture).await;
    copied(&fixture).await;
    let sql = "SELECT breakdown_colors, data_color_theme_id, quick_filter_ids, \
        last_accessed_at = '2026-02-03Z' AS seen FROM dashboards WHERE id IN (1, 907) ORDER BY id";
    assert_eq!(
        rows(&fixture, sql).await,
        json!([
            {"breakdown_colors": colors, "data_color_theme_id": 2,
                "quick_filter_ids": [auto, filter], "seen": true},
            // PostHog's own colours have the ones of the new look in their place.
            {"breakdown_colors": [], "data_color_theme_id": null, "quick_filter_ids": [],
                "seen": null},
        ])
    );
    let sql = "SELECT id, project_id, name, colors FROM data_color_themes ORDER BY id";
    assert_eq!(
        rows(&fixture, sql).await,
        json!([
            {"id": 2, "project_id": 1, "name": "Ours", "colors": ["#ff0000", "#00f"]},
            {"id": 4, "project_id": null, "name": "Of all", "colors": ["#123456"]},
        ])
    );
    let sql =
        "SELECT id, name, property_name, type, options, contexts FROM quick_filters ORDER BY id";
    assert_eq!(
        rows(&fixture, sql).await,
        json!([
            {"id": filter, "name": "Plan", "property_name": "plan", "type": "manual-options",
                "options": options, "contexts": ["dashboards", "logs-filters"]},
            {"id": auto, "name": "Country", "property_name": "$geoip_country_code",
                "type": "auto-discovery", "options": [], "contexts": ["dashboards"]},
        ])
    );
    let sql =
        "SELECT count(*) FROM dashboard_tiles WHERE transparent_background AND badge = 'winner'";
    assert_eq!(rows(&fixture, sql).await, json!([{"count": 1}]));

    // Somebody looks at it here and there. That is no change that has two sides.
    change(&fixture, "UPDATE dashboards SET last_accessed_at = now()").await;
    fixture
        .sql("UPDATE posthog_dashboard SET last_accessed_at = now()")
        .await;
    let found = common::findings(&copied(&fixture).await.report());
    assert!(
        !found.iter().any(|f| f.contains("both sides")),
        "{found:#?}"
    );
}
