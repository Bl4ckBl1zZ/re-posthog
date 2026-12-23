//! Which person an event belongs to, when persons were merged after it was stored. 3.5
//! of `docs/compat/migration`.
//!
//! Events keep the person that they were stored with. Its replacement is in
//! `person_overrides`, where the highest version counts. Changes at our side have the
//! time in microseconds as version, so they always win over the small numbers of the
//! source.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{History, Result};

const PAGE: usize = 50_000;

#[derive(Deserialize)]
struct Override {
    distinct_id: String,
    person: Uuid,
    version: i64,
    deleted: u8,
}

#[derive(Serialize)]
struct Row<'a> {
    team_id: i64,
    distinct_id: &'a str,
    person_id: Uuid,
    version: i64,
    is_deleted: u8,
    /// The person comes from our own persons.
    #[serde(skip)]
    is_ours: bool,
}

/// Copies all overrides of the source. Called before the first event and after the last
/// one: persons merge while we copy, and the source can also drop an override once it
/// has changed the events. Returns how many there are.
pub async fn copy(history: &History<'_>) -> Result<i64> {
    go(history, None).await
}

/// Distinct ids by environment whose events belong to another person here than they should.
pub async fn compare(history: &History<'_>) -> Result<Vec<(i64, Vec<String>)>> {
    let mut wrong = Vec::new();
    go(history, Some(&mut wrong)).await?;
    Ok(wrong)
}

async fn go(history: &History<'_>, mut wrong: Option<&mut Vec<(i64, Vec<String>)>>) -> Result<i64> {
    let Some(table) = history
        .schema
        .clickhouse
        .data("person_distinct_id_overrides")
    else {
        return Ok(0);
    };
    let sql = format!(
        "SELECT distinct_id, argMax(person_id, version) AS person, \
         toInt64(max(version)) AS version, toUInt8(argMax(is_deleted, version)) AS deleted \
         FROM {} WHERE team_id = {{team:Int64}} AND distinct_id > {{after:String}} \
         AND isValidUTF8(distinct_id) GROUP BY distinct_id ORDER BY distinct_id LIMIT {PAGE}",
        table.path()
    );
    let mut count = 0;
    for (team, here) in &history.teams.copied {
        let mut after = String::new();
        loop {
            let query = history.source.clickhouse.query(sql.clone());
            let query = query
                .setting("prefer_column_name_to_alias", 1)
                .param("team", team)
                .param("after", &after);
            let rows: Vec<Override> = query.all().await?;
            let Some(last) = rows.last() else { break };
            after.clone_from(&last.distinct_id);
            count += rows.iter().filter(|row| row.deleted == 0).count();
            let is_last = rows.len() < PAGE;
            let expected = expected(history, here.0, &rows).await?;
            if let Some(wrong) = &mut wrong {
                let found = differences(history, here.0, &expected).await?;
                if !found.is_empty() {
                    wrong.push((*team, found));
                }
            } else {
                store(history, &expected).await?;
            }
            if is_last {
                break;
            }
        }
    }
    Ok(i64::try_from(count).unwrap_or(i64::MAX))
}

async fn expected<'a>(
    history: &History<'_>,
    team: i64,
    rows: &'a [Override],
) -> Result<Vec<Row<'a>>> {
    // Where we know the id, our person counts: it can have merged again here.
    let mut ours: HashMap<String, (Uuid, i64)> = HashMap::new();
    for part in rows.chunks(5000) {
        let ids: Vec<&str> = part.iter().map(|row| row.distinct_id.as_str()).collect();
        let known: Vec<(String, Uuid, i64)> = sqlx::query_as(
            "SELECT d.distinct_id, p.uuid, d.version FROM person_distinct_ids d \
             JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
             WHERE d.team_id = $1 AND d.distinct_id = ANY($2)",
        )
        .bind(team)
        .bind(ids)
        .fetch_all(&history.postgres)
        .await?;
        ours.extend(
            known
                .into_iter()
                .map(|(id, uuid, version)| (id, (uuid, version))),
        );
    }
    let rows = rows.iter().map(|row| {
        let known = ours.get(&row.distinct_id).filter(|_| row.deleted == 0);
        let (person_id, version) = match known {
            Some((person, version)) => (*person, row.version.max(*version)),
            None => (row.person, row.version),
        };
        Row {
            team_id: team,
            distinct_id: &row.distinct_id,
            person_id,
            is_ours: known.is_some(),
            version: version.max(0),
            is_deleted: row.deleted,
        }
    });
    Ok(rows.collect())
}

/// A higher version here is a later change, and right if our persons say the same.
async fn differences(
    history: &History<'_>,
    team: i64,
    expected: &[Row<'_>],
) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Here {
        id: String,
        person: Uuid,
        newest: i64,
        gone: u8,
    }
    let mut wrong = Vec::new();
    for part in super::fitting(expected, 200, |row| row.distinct_id) {
        let rows = history.clickhouse.statement(
            "SELECT distinct_id AS id, person_id AS person, toInt64(version) AS newest, \
             toUInt8(is_deleted) AS gone FROM person_overrides FINAL \
             WHERE team_id = {team:Int64} \
             AND distinct_id IN (SELECT arrayJoin({ids:Array(String)}))",
        );
        let rows = rows
            .param("team", team)
            .param_array("ids", part.iter().map(|row| row.distinct_id));
        let rows: Vec<Here> = rows.rows().await?;
        let here: HashMap<&str, &Here> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
        for row in part {
            let is_right = here.get(row.distinct_id).is_some_and(|here| {
                let is_same = here.gone == row.is_deleted
                    && (row.is_deleted != 0 || here.person == row.person_id);
                is_same || (here.newest > row.version && !row.is_ours)
            });
            if !is_right {
                wrong.push(row.distinct_id.to_owned());
            }
        }
    }
    Ok(wrong)
}

async fn store(history: &History<'_>, rows: &[Row<'_>]) -> Result<()> {
    let mut data = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut data, row)
            .map_err(|_| super::HistoryError::Other("cannot write an override".into()))?;
        data.push(b'\n');
    }
    let insert = "INSERT INTO person_overrides (team_id, distinct_id, person_id, version, \
                  is_deleted) FORMAT JSONEachRow";
    let insert = history.clickhouse.statement(insert);
    insert.insert(data.into(), None).await?;
    Ok(())
}
