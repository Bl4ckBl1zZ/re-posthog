//! Finds uploads that were sent before. A client that got no answer sends the same again, and
//! so does the gate in front when this program dies between storing and answering.
//!
//! An upload is known by a hash of its content. That is safe only if something in it is there
//! once, see [`crate::rows::Estimate::is_unique`]. Others are stored as often as they come:
//! two are better than none.

use std::collections::HashSet;

use app_core::log::Offset;
use chrono::{DateTime, TimeDelta, Utc};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::record::{Head, Signal};

/// For how long. Exporters give up after some minutes.
const HOURS: i64 = 6;

#[derive(Debug, Clone, Copy)]
pub enum Reader {
    Store,
    Mirror,
}

/// The same for the same content for the same project.
pub fn id_of(token: &str, signal: Signal, max_age_days: u32, body: &[u8]) -> Uuid {
    let kind = match signal {
        Signal::Logs => "logs",
        Signal::Traces => "traces",
    };
    let mut hash = Sha256::new();
    hash.update(format!(
        "{kind}\0{max_age_days}\0{}\0{token}\0",
        token.len()
    ));
    hash.update(body);
    let hash = hash.finalize();
    let mut id = [0; 16];
    id.iter_mut()
        .zip(hash.iter())
        .for_each(|(to, from)| *to = *from);
    uuid::Builder::from_custom_bytes(id).into_uuid()
}

/// Notes these uploads, and returns the places of those that came before within some hours.
/// The same call again gives the same answer, also after a crash.
pub async fn find(
    postgres: &PgPool,
    reader: Reader,
    uploads: &[(Offset, &Head)],
) -> anyhow::Result<HashSet<Offset>> {
    let reader = match reader {
        Reader::Store => "store",
        Reader::Mirror => "mirror",
    };
    let mut repeats = HashSet::new();
    let (mut ids, mut offsets, mut times) = (vec![], vec![], vec![]);
    let mut known: HashSet<Uuid> = HashSet::new();
    for (offset, head) in uploads.iter().filter(|(_, head)| head.is_by_content) {
        if known.insert(head.id) {
            ids.push(head.id);
            offsets.push(i64::try_from(*offset)?);
            times.push(head.received_at);
        } else {
            repeats.insert(*offset);
        }
    }
    let Some(newest) = times.iter().max().copied() else {
        return Ok(repeats);
    };
    let first: Vec<(Uuid, i64)> = sqlx::query_as(
        "WITH new AS (SELECT * FROM unnest($2::uuid[], $3::bigint[], $4::timestamptz[]) \
             new (id, log_offset, received_at)), \
         noted AS (INSERT INTO logs_uploads AS old (reader, id, log_offset, received_at) \
             SELECT $1, id, log_offset, received_at FROM new ORDER BY id \
             ON CONFLICT (reader, id) DO UPDATE SET log_offset = excluded.log_offset, \
             received_at = excluded.received_at \
             WHERE old.received_at < excluded.received_at - make_interval(hours => $5) \
             RETURNING id) \
         SELECT old.id, old.log_offset FROM logs_uploads old JOIN new USING (id) \
         WHERE old.reader = $1 AND old.id NOT IN (SELECT id FROM noted)",
    )
    .bind(reader)
    .bind(&ids)
    .bind(&offsets)
    .bind(&times)
    .bind(i32::try_from(HOURS)?)
    .fetch_all(postgres)
    .await?;
    for (id, noted) in first {
        let own = ids.iter().zip(&offsets).find(|(own, _)| **own == id);
        // Its own place: this is the same upload, read again after a crash.
        if let Some((_, own)) = own.filter(|(_, own)| **own != noted) {
            repeats.insert(u64::try_from(*own)?);
        }
    }
    forget(postgres, reader, newest).await?;
    Ok(repeats)
}

async fn forget(postgres: &PgPool, reader: &str, newest: DateTime<Utc>) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM logs_uploads WHERE reader = $1 AND received_at < $2")
        .bind(reader)
        .bind(newest - TimeDelta::hours(HOURS))
        .execute(postgres)
        .await?;
    Ok(())
}
