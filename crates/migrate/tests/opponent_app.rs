//! Faults that somebody has planted: `migrate verify` has to find each, and `cutover` to
//! refuse. History has its own in `opponent.rs`.
#![allow(clippy::unwrap_used)]

mod common;

use common::Fixture;
use sqlx::AssertSqlSafe;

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

/// Copied, with everything accepted that the fixtures bring.
async fn copied(name: &str) -> Fixture {
    let fixture = Fixture::new(name).await;
    fixture.run(&["check"]).await;
    accept_all(&fixture).await;
    copy(&fixture).await;
    accept_all(&fixture).await;
    fixture
}

async fn copy(fixture: &Fixture) {
    let run = fixture.run(&["copy"]).await;
    assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
}

async fn blockers(fixture: &Fixture) -> Vec<String> {
    let run = fixture.run(&["verify", "--format", "json"]).await;
    assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
    let found = common::findings(&run.report()).into_iter();
    found.filter(|f| f.starts_with("blocker")).collect()
}

async fn plant(fixture: &Fixture, sql: &str) {
    let sql = sqlx::raw_sql(AssertSqlSafe(sql.to_owned()));
    sql.execute(&fixture.target).await.unwrap();
}

#[tokio::test]
async fn planted_faults_in_app_data_are_found() {
    let fixture = copied("opponent_app").await;
    assert_eq!(blockers(&fixture).await, [""; 0]);
    // Change, what must be found, and how it was before.
    let faults = [
        (
            "one distinct id with another person",
            "UPDATE person_distinct_ids SET person_id = (SELECT id FROM persons \
                 WHERE team_id = 1 AND uuid::text LIKE '%402') WHERE distinct_id = 'anon-1'",
            "blocker persons [environment 1]",
            "UPDATE person_distinct_ids SET person_id = (SELECT person_id FROM person_distinct_ids \
                 WHERE team_id = 1 AND distinct_id = 'alice') WHERE distinct_id = 'anon-1'",
        ),
        (
            "a person who lost a property",
            "UPDATE persons SET properties = '{}' WHERE team_id = 1 AND properties ? 'plan'",
            "blocker persons [environment 1]",
            "UPDATE persons SET properties = '{\"email\": \"alice@customer.test\", \"plan\": \"pro\"}' \
                 WHERE uuid::text LIKE 'a6e2%'",
        ),
        (
            "a flag for one percent more",
            "UPDATE feature_flags SET filters = jsonb_set(filters, '{groups,0,rollout_percentage}', '51') \
                 WHERE id = 1",
            "blocker feature_flags [1 filters]",
            "UPDATE feature_flags SET filters = jsonb_set(filters, '{groups,0,rollout_percentage}', '50') \
                 WHERE id = 1",
        ),
        (
            "a flag with another salt: its key",
            "UPDATE feature_flags SET key = 'beta-uj' WHERE id = 1",
            "blocker feature_flags [1 key]",
            "UPDATE feature_flags SET key = 'beta-ui' WHERE id = 1",
        ),
        (
            "a flag that shares by device",
            "UPDATE feature_flags SET bucketing_identifier = 'device_id' WHERE id = 3",
            "blocker feature_flags [3 bucketing_identifier]",
            "UPDATE feature_flags SET bucketing_identifier = 'distinct_id' WHERE id = 3",
        ),
        (
            "another API key",
            "UPDATE personal_api_keys SET secure_value = 'sha256$00' WHERE id = 'key-sha256'",
            "blocker personal_api_keys [key-sha256 secure_value]",
            "",
        ),
        (
            "an API key that may do more",
            "UPDATE personal_api_keys SET scopes = '{*}' WHERE id = 'key-sha256'",
            "blocker personal_api_keys [key-sha256 scopes]",
            "",
        ),
        (
            "another project token",
            "UPDATE teams SET api_token = 'phc_other' WHERE id = 1",
            "blocker teams [1 api_token]",
            "UPDATE teams SET api_token = 'phc_FixtureProjectTokenOne' WHERE id = 1",
        ),
        (
            "a cohort of others",
            "UPDATE cohorts SET filters = '{}' WHERE id = 1",
            "blocker cohorts [1 filters]",
            "",
        ),
    ];
    for (name, change, expected, back) in faults {
        plant(&fixture, change).await;
        let found = blockers(&fixture).await;
        assert!(
            found.iter().any(|f| f.starts_with(expected)),
            "not found: {name}: {found:#?}"
        );
        let cutover = fixture.run(&["cutover", "--without-history"]).await;
        assert_eq!(cutover.code, 4, "{name}: {}", cutover.out);
        if !back.is_empty() {
            plant(&fixture, back).await;
        }
    }
}

/// So that a person can decide quickly whether it was on purpose.
#[tokio::test]
async fn a_change_on_purpose_has_a_name() {
    let fixture = copied("opponent_name").await;
    plant(
        &fixture,
        "UPDATE users SET name = 'Ann' WHERE id = 1; \
         UPDATE feature_flags SET active = false WHERE id = 1; \
         INSERT INTO activity_log (organization_id, team_id, user_id, scope, item_id, action, created_at) \
         SELECT p.organization_id, 1, 1, 'feature_flag', '1', 'updated', '2026-12-20 10:00Z' \
         FROM projects p WHERE p.id = 1",
    )
    .await;
    let run = fixture.run(&["verify"]).await;
    let who = "feature_flags [1 active (Ann, 2026-12-20 10:00 UTC)]";
    assert!(run.out.contains(who), "{}", run.out);
    let run = fixture.run(&["cutover", "--without-history"]).await;
    assert!(run.out.contains(who), "{}", run.out);
}

#[tokio::test]
async fn another_secret_key_is_found() {
    let mut fixture = copied("opponent_secret").await;
    let other = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    fixture.set("SECRET_KEY", other);
    let found = blockers(&fixture).await;
    let has = |start: &str| found.iter().any(|f| f.starts_with(start));
    assert!(has("blocker totp_devices [secret]"), "{found:#?}");
    assert!(has("blocker feature_flags [secret]"), "{found:#?}");
}

/// Somebody restores the progress of an hour ago, but not the rows.
#[tokio::test]
async fn older_progress_loses_and_doubles_nothing() {
    let fixture = copied("opponent_older").await;
    let rows = async || -> Vec<i64> {
        let sql = "SELECT count(*) FROM persons UNION ALL SELECT count(*) FROM person_distinct_ids \
                   UNION ALL SELECT count(*) FROM insights UNION ALL SELECT count(*) FROM feature_flags \
                   UNION ALL SELECT count(*) FROM static_cohort_members";
        sqlx::query_scalar(sql)
            .fetch_all(&fixture.target)
            .await
            .unwrap()
    };
    let before = rows().await;
    plant(
        &fixture,
        "UPDATE migration_units SET completed_at = NULL WHERE entity = 'copy' AND unit = 'run'; \
         DELETE FROM migration_units WHERE entity IN \
             ('copy persons', 'copy insights', 'copy feature_flags', 'copy static_cohort_members')",
    )
    .await;
    let refused = fixture.run(&["verify"]).await;
    assert_eq!(refused.code, 1, "{}", refused.said);
    copy(&fixture).await;
    assert_eq!(rows().await, before);
    assert_eq!(blockers(&fixture).await, [""; 0]);
}

#[tokio::test]
async fn two_at_once_are_refused() {
    let fixture = copied("opponent_two").await;
    // The lock of a command that goes on and on. A real one can end within the moment that
    // the second one waits.
    let mut other = fixture.target.acquire().await.unwrap();
    let lock = "SELECT count(pg_advisory_lock(hashtextextended('migrate ' || source, \
                'migration_units'::regclass::oid::bigint))) \
                FROM (SELECT DISTINCT source FROM migration_units) s";
    let locks: i64 = sqlx::query_scalar(lock)
        .fetch_one(&mut *other)
        .await
        .unwrap();
    assert_eq!(locks, 1);
    let refused = fixture.run(&["copy"]).await;
    assert_eq!(refused.code, 1, "{}", refused.said);
    sqlx::query("SELECT pg_advisory_unlock_all()")
        .execute(&mut *other)
        .await
        .unwrap();
    drop(other);

    // Two real ones: one is refused, or comes after the other. Neither does harm.
    let (one, two) = tokio::join!(fixture.run(&["copy"]), fixture.run(&["copy"]));
    let refused = [&one, &two].into_iter().filter(|run| run.code == 1).count();
    assert!(refused < 2, "{} {}", one.said, two.said);
    assert_eq!(blockers(&fixture).await, [""; 0]);
}
