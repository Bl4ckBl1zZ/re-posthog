//! Source maps and other symbols with their files, whose format is the same here. Page by
//! page, and one file at a time, since each can have 100 MB.

use std::collections::BTreeMap;

use serde_json::json;
use uuid::Uuid;

use super::media::read;
use super::row::Old;
use super::tables::{TEAM, given};
use super::write::{Made, Need, Notes, PLAIN, Ref, Target, Writer};
use super::{Copy, CopyError, STEP};
use crate::progress::Severity::{Blocker, Info, Warning};

pub const TABLE: &str = "posthog_errortrackingsymbolset";
const LARGEST: u64 = 128 << 20;

pub const SYMBOLS: Target = Target {
    entity: "error_symbol_sets",
    table: "error_symbol_sets",
    refs: &[
        TEAM,
        Ref {
            column: "release_id",
            table: "error_releases",
            to: ("id", "uuid"),
            need: Need::Never,
        },
    ],
    quiet: &["last_used"],
    ..PLAIN
};

/// Files that are here already, by the id of the row: hash, key and size.
async fn stored(
    copy: &Copy<'_>,
    ids: &[Uuid],
) -> Result<BTreeMap<String, (String, String, i64)>, CopyError> {
    let rows: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
        "SELECT id, content_hash, file_key, size FROM error_symbol_sets \
         WHERE id = ANY($1) AND content_hash IS NOT NULL AND file_key IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(copy.pool())
    .await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|(id, hash, key, size)| (id.to_string(), (hash, key, size)))
        .collect())
}

pub async fn copy(copy: &Copy<'_>) -> Result<(), CopyError> {
    let entity = SYMBOLS.entity;
    let Some(pages) = copy.keyset(TABLE, 50) else {
        return copy.end(entity).await;
    };
    let Some(mut at) = copy.start(entity).await? else {
        return Ok(());
    };
    let ours = copy.ctx.config.target.as_ref();
    let ours = ours.ok_or_else(|| CopyError::Stop("there is no target".into()))?;
    let blobs = app_replay::blob::open(ours).map_err(|_| {
        CopyError::Stop("the store for files of the target cannot be opened".into())
    })?;
    let writer = Writer {
        source: copy.target.source(),
        run: &copy.run,
        returned: copy.returned,
    };
    while !copy.all_pages(&at) {
        let page = pages.page(&copy.ctx.source.postgres, at.after()).await?;
        let mut notes = Notes::default();
        let mut made = Vec::new();
        let texts = Copy::texts(&page)?;
        let ids: Vec<Uuid> = texts.iter().filter_map(|(id, _)| id.parse().ok()).collect();
        let stored = stored(copy, &ids).await?;
        for (id, text) in texts {
            let mut one = Made {
                id: id.clone(),
                rows: Vec::new(),
            };
            let row = Old::read(&text).map(|row| row.0);
            // Without a file it is a search that failed, which is done again here. Without a
            // hash the upload has not ended.
            let row = row.and_then(|row| {
                let place = row.text("storage_ptr")?.trim_start_matches('/').to_owned();
                let Some(hash) = row.text("content_hash").map(str::to_owned) else {
                    let reason = "were left out: their upload has not ended, so PostHog does not \
                                  use them either";
                    notes.add(Info, "", reason, &id);
                    return None;
                };
                Some((row, place, hash))
            });
            let Some((row, place, hash)) = row else {
                made.push(one);
                continue;
            };
            // The row can be there without its file.
            let mut kept = None;
            if let Some((_, key, size)) = stored.get(&id).filter(|(old, ..)| *old == hash) {
                let there = blobs.size(key).await.ok();
                let is_whole = there.is_some_and(|there| i64::try_from(there) == Ok(*size));
                kept = is_whole.then(|| (key.clone(), *size));
            }
            let file = match kept {
                Some(kept) => Some(kept),
                None => match read(copy, &place, LARGEST).await {
                    Ok(Some(data)) => {
                        // The time in the name keeps the job that cleans up away from it.
                        let key = format!("symbolsets/{}", Uuid::now_v7());
                        let size = i64::try_from(data.len()).unwrap_or(i64::MAX);
                        let done = blobs.put(&key, data).await;
                        done.map_err(|_| CopyError::Stop("the target cannot store a file".into()))?;
                        Some((key, size))
                    }
                    Ok(None) => {
                        let reason = "have no file in any of the stores. Upload the source maps \
                                      again if the release is still in use";
                        notes.add(Warning, "", reason, &id);
                        None
                    }
                    Err(error) if error.is_fatal() => return Err(error.into()),
                    Err(_) => {
                        let reason = "have files that could not be read. Look at the stores and \
                                      copy again";
                        notes.add(Blocker, "", reason, &id);
                        None
                    }
                },
            };
            if let Some((key, size)) = file {
                let made = json!({
                    "id": id,
                    "team_id": row.get("team_id"),
                    "ref": row.get("ref"),
                    "release_id": given(row.get("release_id")),
                    "file_key": key,
                    "size": size,
                    "content_hash": hash,
                    "failure_reason": row.text("failure_reason"),
                    "created_at": row.time(&["created_at"]),
                    "last_used": row.time(&["last_used", "created_at"]),
                });
                one.rows.extend(made.as_object().cloned());
            }
            made.push(one);
        }
        let mut transaction = copy.pool().begin().await?;
        let sums = writer
            .write(&mut transaction, &SYMBOLS, made, &mut notes)
            .await?;
        let (id, unit) = Copy::unit(&mut at, page.next, sums);
        let findings = notes.findings(entity);
        let saved = copy
            .target
            .save_in(&mut transaction, &id, &unit, STEP, &findings);
        saved.await?;
        transaction.commit().await?;
    }
    copy.end(entity).await
}
