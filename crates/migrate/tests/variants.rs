//! Sources of other versions and forks, made by changing the fixtures.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Fixture, clickhouse, findings};
use serde_json::{Value, json};

#[track_caller]
fn all_answered(report: &Value) {
    for section in report["sections"].as_array().unwrap() {
        assert_eq!(section["unanswered"], json!([]), "{}", section["id"]);
    }
}

#[track_caller]
fn expect(report: &Value, wanted: &[&[&str]]) {
    let list = findings(report);
    for parts in wanted {
        let found = list
            .iter()
            .any(|line| parts.iter().all(|part| line.contains(part)));
        assert!(found, "no finding with {parts:?} in\n{}", list.join("\n"));
    }
}

/// Everything that is newer than the oldest supported source is missing.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_source() {
    let fixture = Fixture::new("old").await;
    fixture
        .sql(
            "DROP TABLE posthog_project, posthog_projectsecretapikey, ee_role, ee_rolemembership, ee_accesscontrol, \
             posthog_personlessdistinctid, posthog_group, posthog_grouptypemapping, posthog_featureflaghashkeyoverride, \
             posthog_scheduledchange, posthog_asyncdeletion, posthog_insightvariable, otp_totp_totpdevice, posthog_organizationinvite; \
             ALTER TABLE posthog_organization DROP is_pending_deletion, DROP uses_most_specific_access_resolution, DROP enforce_2fa; \
             ALTER TABLE posthog_team DROP project_id, DROP parent_team_id, DROP secret_api_token, DROP secret_api_token_backup, \
               DROP modifiers, DROP anonymize_ips, DROP session_recording_retention_period, DROP drop_events_older_than, DROP fork_only_setting; \
             UPDATE posthog_personalapikey SET value = 'FixturePlainKeyFromBefore0260'; \
             ALTER TABLE posthog_personalapikey DROP secure_value, DROP mask_value, DROP scopes, DROP scoped_teams, DROP scoped_organizations; \
             ALTER TABLE posthog_person DROP is_deleted, DROP last_seen_at; \
             ALTER TABLE posthog_persondistinctid DROP is_deleted; \
             ALTER TABLE posthog_cohort DROP query, DROP groups; \
             ALTER TABLE posthog_featureflag DROP ensure_experience_continuity, DROP is_remote_configuration, \
               DROP has_encrypted_payloads, DROP evaluation_runtime, DROP bucketing_identifier, DROP version; \
             ALTER TABLE posthog_action DROP steps_json; \
             ALTER TABLE posthog_dashboarditem DROP dashboard_id; \
             ALTER TABLE posthog_sessionrecording DROP storage_version, DROP full_recording_v2_path",
        )
        .await;
    clickhouse(
        &fixture.name,
        "SYSTEM START MERGES sharded_events; SYSTEM START MERGES sharded_session_replay_events; \
         RENAME TABLE sharded_events TO events; \
         ALTER TABLE events DROP COLUMN inserted_at, DROP COLUMN person_mode, DROP COLUMN is_deleted, DROP COLUMN historical_migration, \
           DROP COLUMN fork_only_column, DROP COLUMN mat_plan, DROP COLUMN `$session_id`; \
         DROP TABLE adhoc_events_deletion; DROP TABLE sharded_ai_events; DROP TABLE person_distinct_id_overrides; \
         DROP TABLE person_static_cohort; DROP TABLE infi_clickhouse_orm_migrations; \
         RENAME TABLE sharded_session_replay_events TO session_replay_events; \
         ALTER TABLE session_replay_events DROP COLUMN block_urls, DROP COLUMN block_first_timestamps, \
           DROP COLUMN block_last_timestamps, DROP COLUMN is_deleted, DROP COLUMN retention_period_days;",
    );
    let report = fixture.check().await;
    all_answered(&report);
    expect(
        &report,
        &[
            &["info schema [posthog_project.id]", "its own project"],
            &[
                "info schema [posthog_personalapikey.secure_value]",
                "plain text",
            ],
            &["info api keys", "full access", "(3)"],
        ],
    );
    assert!(!report.to_string().contains("FixturePlainKey"));
}

/// Too old: a needed column or table is missing. Each one stops, and none is skipped.
#[tokio::test(flavor = "multi_thread")]
async fn missing_needed_parts_stop() {
    let fixture = Fixture::new("needed").await;
    fixture
        .sql("ALTER TABLE posthog_dashboarditem DROP query; DROP TABLE posthog_dashboardtile")
        .await;
    clickhouse(
        &fixture.name,
        "SYSTEM START MERGES sharded_events; ALTER TABLE sharded_events DROP COLUMN person_properties_map_ephemeral, DROP COLUMN person_properties",
    );
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1, "some questions have no answer");
    expect(
        &run.report(),
        &[
            &[
                "blocker schema [posthog_dashboarditem.query]",
                "is needed and missing",
            ],
            &[
                "blocker schema [posthog_dashboardtile]",
                "is needed and missing",
            ],
            &[
                "blocker schema [sharded_events.person_properties]",
                "is needed and missing",
            ],
            &["blocker insights", "could not be checked"],
        ],
    );
}

/// A fork that added, renamed and changed things.
#[tokio::test(flavor = "multi_thread")]
async fn a_fork() {
    let fixture = Fixture::new("fork").await;
    fixture
        .sql(
            "ALTER TABLE posthog_featureflag ADD fork_note text DEFAULT 'none', ADD fork_empty jsonb DEFAULT '{}'; \
             UPDATE posthog_featureflag SET fork_note = 'x' WHERE id < 3; \
             ALTER TABLE posthog_cohort ALTER is_static DROP DEFAULT, ALTER name TYPE varchar(100); \
             ALTER TABLE posthog_dashboard ALTER description DROP DEFAULT, ALTER description TYPE bytea USING ''::bytea; \
             ALTER TABLE posthog_annotation ALTER id TYPE text; \
             ALTER TABLE posthog_organization ADD members_can_use_personal_api_keys boolean DEFAULT false; \
             CREATE SCHEMA fork; CREATE TABLE fork.hidden (id int); \
             CREATE TABLE \"Fork \"\"Quoted\" (\"odd name\" text); \
             INSERT INTO \"Fork \"\"Quoted\" VALUES ('gAAAAABlU_EAk2UEbAjIu9mhzvMQv2WzuyQzAJGHLHLCTL-C0KAkans-YpUkRCriYg3F4ESb9pGFmVUPvhrS1FGCYghHiiwcFA=='); \
             UPDATE posthog_organizationmembership SET level = 5 WHERE user_id = 2; \
             INSERT INTO posthog_user (id, uuid, email, password, first_name, is_active, date_joined) \
               VALUES (7, gen_random_uuid(), 'new@example.test', '!', '', true, now()); \
             INSERT INTO posthog_organizationmembership VALUES \
               (gen_random_uuid(), '00000000-0000-4000-8000-00000000000a', 7, 1, now()); \
             UPDATE posthog_user SET password = '!' WHERE id = 1; \
             CREATE TABLE social_auth_usersocialauth (id bigint, provider varchar(32), uid varchar(255), user_id int); \
             INSERT INTO social_auth_usersocialauth VALUES (1, 'github', '77', 1), (2, 'saml', '78', 3), (3, 'github', '79', 2); \
             CREATE TABLE posthog_webauthncredential (id uuid, user_id int, verified boolean); \
             INSERT INTO posthog_webauthncredential VALUES (gen_random_uuid(), 3, true); \
             UPDATE otp_totp_totpdevice SET drift = -3; \
             UPDATE posthog_personalapikey SET scoped_teams = '{}'; \
             UPDATE ee_accesscontrol SET access_level = 'owner' WHERE resource = 'dashboard'; \
             UPDATE posthog_featureflag SET evaluation_runtime = 'edge', \
               filters = '{\"groups\": [{\"properties\": [{\"key\": \"a\", \"type\": \"person\", \"operator\": \"sounds_like\", \"value\": 1}]}]}' WHERE id = 1; \
             UPDATE posthog_team SET modifiers = '{\"personsOnEventsMode\": \"new_mode\"}' WHERE id = 2; \
             CREATE TABLE access_control_propertyaccesscontrol (id uuid); \
             INSERT INTO access_control_propertyaccesscontrol VALUES (gen_random_uuid())",
        )
        .await;
    clickhouse(
        &fixture.name,
        "ALTER TABLE sharded_events ADD COLUMN fork_price Float64 DEFAULT 0; \
         INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp, fork_price) \
         VALUES (generateUUIDv4(), 'x', '{}', '2026-03-01 00:00:00', 1, 'alice', now(), 5);",
    );
    let report = fixture.check().await;
    all_answered(&report);
    expect(
        &report,
        &[
            &["warning schema [posthog_featureflag.fork_note]", "(2)"],
            &["warning schema [sharded_events.fork_price]", "(1)"],
            &[
                "warning schema [posthog_dashboard.description]",
                "another type",
            ],
            &["blocker schema [posthog_annotation.id]", "another type"],
            &["blocker access []", "unknown level", "(1)"],
            // 2 has a password too, 7 was made without any way in.
            &[
                "warning users [users 1, 3, 7]",
                "needs a link to set a password",
                "(3)",
            ],
            &["warning users [users 1]", "clock is off", "(1)"],
            &["info api keys [scoped_teams]", "no limit", "(3)"],
            &["blocker access [environment 2]", "would see it", "(1)"],
            &[
                "blocker access [environment 1, single dashboard, owner]",
                "unknown access level",
            ],
            &[
                "blocker access [posthog_organization]",
                "may not use personal API keys",
                "(2)",
            ],
            &[
                "blocker access [access_control_propertyaccesscontrol]",
                "(1)",
            ],
            &["blocker flags [operator sounds_like: 1]"],
            &["blocker flags [runtime edge: 1]"],
            &["warning projects [environment 2]", "unknown mode"],
            &[
                "warning secrets [Fork \"Quoted.odd name]",
                "no given key opens",
            ],
        ],
    );
    let sections = report["sections"].as_array().unwrap();
    let section = sections.iter().find(|s| s["id"] == "sign-in").unwrap();
    let tables = section["tables"].as_array().unwrap();
    let ways = tables
        .iter()
        .find(|table| table["title"] == "Active users without a password")
        .unwrap();
    let expected = json!([
        ["github", 1, "1"],
        ["none found", 1, "7"],
        ["saml + passkey", 1, "3"]
    ]);
    assert_eq!(ways["rows"], expected);
    let list = findings(&report).join("\n");
    assert!(
        !list.contains("fork_empty") && !list.contains("posthog_cohort.name"),
        "{list}"
    );
}

/// Persons in a database of their own, with an old copy in the main one.
#[tokio::test(flavor = "multi_thread")]
async fn two_databases() {
    let mut fixture = Fixture::new("two_main").await;
    let persons = Fixture::new("two_persons").await;
    // The persons database has only these.
    persons
        .sql(
            "DROP TABLE posthog_team, posthog_user, posthog_featureflag, posthog_cohort; \
             INSERT INTO posthog_person SELECT 100 + n, gen_random_uuid(), 1, now(), '{}', NULL, false, 0, NULL, false \
             FROM generate_series(1, 10) n",
        )
        .await;
    let url = persons
        .environment
        .iter()
        .find(|(name, _)| name == "MIGRATE_SOURCE_POSTGRES_URL");
    fixture.set("MIGRATE_SOURCE_PERSONS_URL", &url.unwrap().1);
    let report = fixture.check().await;
    all_answered(&report);
    expect(&report, &[&["info persons [posthog_person]", "old copy"]]);
    let sections = report["sections"].as_array().unwrap();
    let section = sections
        .iter()
        .find(|section| section["id"] == "persons")
        .unwrap();
    let rows = section["tables"][0]["rows"].as_array().unwrap();
    assert_eq!(rows[0][1], 14, "4 of the fixtures and 10 new ones");

    // If the main one is newer, nobody can tell which one is live.
    fixture
        .sql("INSERT INTO posthog_person VALUES (900, gen_random_uuid(), 1, now(), '{}', NULL, false, 0, NULL, false)")
        .await;
    let report = fixture.check().await;
    expect(
        &report,
        &[&[
            "blocker persons [posthog_person]",
            "Find out which is in use",
        ]],
    );
}

/// Replicated clusters put a Distributed table in front, and can have several shards.
#[tokio::test(flavor = "multi_thread")]
async fn distributed_tables() {
    let fixture = Fixture::new("shards").await;
    let name = &fixture.name;
    clickhouse(
        name,
        &format!(
            "CREATE TABLE events AS sharded_events ENGINE = Distributed('default', '{name}', 'sharded_events', rand()); \
             CREATE TABLE events_json (inserted_at DateTime64(6), _timestamp DateTime) ENGINE = MergeTree ORDER BY tuple(); \
             INSERT INTO events_json VALUES (now64(), now());"
        ),
    );
    let report = fixture.check().await;
    all_answered(&report);
    expect(
        &report,
        &[&[
            "blocker events [events_json]",
            "only written to events_json",
        ]],
    );
}
