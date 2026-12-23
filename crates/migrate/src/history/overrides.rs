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
}

/// Copies all overrides of the source. Called before the first event and after the last
/// one: persons merge while we copy, and the source can also drop an override once it
/// has changed the events. Returns how many there are.
pub async fn copy(history: &History<'_>) -> Result<i64> {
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
            store(history, here.0, &rows).await?;
            if is_last {
                break;
            }
        }
    }
    Ok(i64::try_from(count).unwrap_or(i64::MAX))
}

async fn store(history: &History<'_>, team: i64, rows: &[Override]) -> Result<()> {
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
    let mut data = Vec::new();
    for row in rows {
        let known = ours.get(&row.distinct_id).filter(|_| row.deleted == 0);
        let (person_id, version) = match known {
            Some((person, version)) => (*person, row.version.max(*version)),
            None => (row.person, row.version),
        };
        let row = Row {
            team_id: team,
            distinct_id: &row.distinct_id,
            person_id,
            version: version.max(0),
            is_deleted: row.deleted,
        };
        serde_json::to_writer(&mut data, &row)
            .map_err(|_| super::HistoryError::Other("cannot write an override".into()))?;
        data.push(b'\n');
    }
    let insert = "INSERT INTO person_overrides (team_id, distinct_id, person_id, version, \
                  is_deleted) FORMAT JSONEachRow";
    let insert = history.clickhouse.statement(insert);
    insert.insert(data.into(), None).await?;
    Ok(())
}
