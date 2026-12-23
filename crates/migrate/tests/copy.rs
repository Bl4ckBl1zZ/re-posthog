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
         ORDER BY insight_id NULLS LAST",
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
    assert!(guide.out.contains("1 new flags"), "{}", guide.out);
}

/// Tables that the fixtures do not have.
const MORE: &str = r#"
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
    let links = "SELECT token, enabled, (SELECT count(*) FROM shared_link_passwords p \
                 WHERE p.token = l.token) AS passwords FROM shared_links l ORDER BY token";
    assert_eq!(
        rows(&fixture, links).await,
        json!([
            {"token": "link-without-its-password", "enabled": false, "passwords": 0},
            {"token": "locked-link", "enabled": true, "passwords": 1},
            {"token": "open-link", "enabled": true, "passwords": 0},
        ])
    );
    assert!(
        found
            .iter()
            .any(|f| f.starts_with("warning shared_links") && f.contains("stop working")),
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
