//! Persons for static cohorts: from a CSV file, a list of ids or a query.

use app_core::error::ApiError;
use app_core::ids::TeamId;
use sqlx::PgPool;
use uuid::Uuid;

/// As in PostHog.
pub const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_ROWS: usize = 1_000_000;
/// Persons are locked while they are added, so a few at a time.
const PART: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Person,
    DistinctId,
    Email,
}

#[derive(Debug, PartialEq)]
pub struct Ids {
    pub column: Column,
    pub ids: Vec<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Added {
    /// Ids that were given, each counted once.
    pub given: i64,
    /// Those of them that belong to no person.
    pub unmatched: i64,
}

fn column(header: &str) -> Option<Column> {
    let header: String = header.split_whitespace().collect();
    match header.to_lowercase().as_str() {
        "person_id" | "person-id" | "person.id" => Some(Column::Person),
        "distinct_id" | "distinct-id" => Some(Column::DistinctId),
        "email" | "e-mail" => Some(Column::Email),
        _ => None,
    }
}

/// A file with one column has distinct ids, unless its first line says something else.
/// One with several columns needs a header that names one of them.
pub fn read_csv(file: &[u8]) -> Result<Ids, ApiError> {
    let wrong = |detail: String| ApiError::invalid("csv", detail);
    if file.len() > MAX_BYTES {
        return Err(wrong("The file is larger than 20 MB. Split it.".into()));
    }
    let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    let file = std::str::from_utf8(file).map_err(|_| wrong("Save the file as UTF-8.".into()))?;
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(file.as_bytes());
    let mut rows = reader
        .records()
        .map(|row| row.map_err(|_| wrong("The file is not valid CSV.".into())));
    let first = rows
        .next()
        .ok_or_else(|| wrong("The file is empty.".into()))??;
    let named = first.iter().filter(|cell| !cell.trim().is_empty()).count();
    let mut ids = vec![];
    let (place, column) = if named <= 1 {
        let known = first.get(0).and_then(column);
        if known.is_none() {
            ids.extend(first.get(0).map(|id| id.trim().to_owned()));
        }
        (0, known.unwrap_or(Column::DistinctId))
    } else {
        let columns: Vec<_> = first.iter().map(column).collect();
        let wanted = [Column::Person, Column::DistinctId, Column::Email];
        let found = wanted.into_iter().find_map(|wanted| {
            let place = columns.iter().position(|column| *column == Some(wanted))?;
            Some((place, wanted))
        });
        found.ok_or_else(|| {
            wrong("One column must be called person_id, distinct_id or email.".into())
        })?
    };
    for row in rows {
        let row = row?;
        ids.extend(row.get(place).map(|id| id.trim().to_owned()));
        if ids.len() > MAX_ROWS {
            return Err(wrong(
                "The file has more than 1,000,000 rows. Split it.".into(),
            ));
        }
    }
    // Postgres has no text with the character 0, so no person has it.
    ids.retain(|id| !id.is_empty() && !id.contains('\0'));
    if ids.is_empty() {
        return Err(wrong("The file has no ids.".into()));
    }
    Ok(Ids { column, ids })
}

/// Adds the persons that the ids belong to. Can be repeated.
pub async fn add(
    postgres: &PgPool,
    team: TeamId,
    cohort: i64,
    mut ids: Ids,
) -> Result<Added, ApiError> {
    ids.ids.sort();
    ids.ids.dedup();
    let mut added = Added::default();
    for part in ids.ids.chunks(PART) {
        added.given += part.len() as i64;
        added.unmatched += part.len() as i64;
        // A merge at the same moment can take a person away. Then the ids already belong
        // to the other one.
        for _ in 0..3 {
            let (matched, wanted, locked) =
                add_part(postgres, team, cohort, ids.column, part).await?;
            if wanted == locked {
                added.unmatched -= matched;
                break;
            }
        }
    }
    Ok(added)
}

/// Ids that belong to a person, their persons, and how many of these were still there.
async fn add_part(
    postgres: &PgPool,
    team: TeamId,
    cohort: i64,
    column: Column,
    part: &[String],
) -> Result<(i64, i64, i64), ApiError> {
    macro_rules! statement {
        ($found:literal) => {
            concat!(
                "WITH found AS MATERIALIZED (",
                $found,
                "), wanted AS MATERIALIZED (SELECT DISTINCT person_id FROM found),
                locked AS MATERIALIZED (
                    SELECT uuid FROM persons
                    WHERE team_id = $1 AND id IN (SELECT person_id FROM wanted)
                    ORDER BY id FOR KEY SHARE
                ), added AS (
                    INSERT INTO static_cohort_members (cohort_id, team_id, person_uuid)
                    SELECT $2, $1, uuid FROM locked ON CONFLICT DO NOTHING
                )
                SELECT (SELECT count(DISTINCT given) FROM found),
                    (SELECT count(*) FROM wanted), (SELECT count(*) FROM locked)"
            )
        };
    }
    let statement = match column {
        Column::Person => {
            let uuids: Vec<Uuid> = part.iter().filter_map(|id| id.parse().ok()).collect();
            let statement = sqlx::query_as(statement!(
                "SELECT uuid::text AS given, id AS person_id FROM persons
                 WHERE team_id = $1 AND uuid = ANY($3)
                 UNION SELECT uuid::text, person_id FROM merged_persons
                 WHERE team_id = $1 AND uuid = ANY($3)"
            ));
            statement.bind(team).bind(cohort).bind(uuids)
        }
        Column::DistinctId => sqlx::query_as(statement!(
            "SELECT distinct_id AS given, person_id FROM person_distinct_ids
             WHERE team_id = $1 AND distinct_id = ANY($3)"
        ))
        .bind(team)
        .bind(cohort)
        .bind(part),
        Column::Email => sqlx::query_as(statement!(
            "SELECT properties->>'email' AS given, id AS person_id FROM persons
             WHERE team_id = $1 AND properties->>'email' = ANY($3)"
        ))
        .bind(team)
        .bind(cohort)
        .bind(part),
    };
    Ok(statement.fetch_one(postgres).await?)
}

/// Puts what was given and not found next to the cohort, for the people who look at it.
pub async fn remember(
    postgres: &PgPool,
    team: TeamId,
    cohort: i64,
    added: Added,
) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO cohort_calculations (cohort_id, team_id, imported, unmatched)
         VALUES ($1, $2, $3, $4) ON CONFLICT (cohort_id, team_id)
         DO UPDATE SET imported = excluded.imported, unmatched = excluded.unmatched",
    )
    .bind(cohort)
    .bind(team)
    .bind(added.given)
    .bind(added.unmatched)
    .execute(postgres)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files() {
        for (file, column, ids) in [
            ("a\nb\n\n a \n", Column::DistinctId, vec!["a", "b", "a"]),
            ("distinct_id\na", Column::DistinctId, vec!["a"]),
            ("\u{feff}E-Mail\r\nx@y.z\r\n", Column::Email, vec!["x@y.z"]),
            ("name,email\nA,x@y.z\nB\nC,\n", Column::Email, vec!["x@y.z"]),
            (
                "email,Person .id\nx,1\n\"q,r\",2",
                Column::Person,
                vec!["1", "2"],
            ),
        ] {
            let ids = ids.into_iter().map(str::to_owned).collect();
            assert_eq!(
                read_csv(file.as_bytes()).ok(),
                Some(Ids { column, ids }),
                "{file}"
            );
        }
        for wrong in [&b""[..], b"distinct_id\n", b"a,b\n1,2", b"\xff\xfe"] {
            assert!(read_csv(wrong).is_err());
        }
    }
}
