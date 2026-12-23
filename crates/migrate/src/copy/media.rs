//! Files that were uploaded into text cards, with their rows.

use bytes::{Bytes, BytesMut};
use serde_json::json;

use super::row::Old;
use super::tables::MEDIA;
use super::write::{Made, Notes, Writer};
use super::{Copy, CopyError, STEP};
use crate::progress::Severity::{Blocker, Warning};
use crate::source::SourceError;

pub const TABLE: &str = "posthog_uploadedmedia";
/// The source allows less.
const LARGEST: u64 = 64 << 20;

/// The first store that has the file wins, in the order of the configuration.
pub async fn read(copy: &Copy<'_>, key: &str, largest: u64) -> Result<Option<Bytes>, SourceError> {
    /// Read at once.
    const PART: u64 = 8 << 20;
    for store in &copy.ctx.source.stores {
        for bucket in store.buckets() {
            let Some(size) = store.size(bucket, key).await? else {
                continue;
            };
            if size > largest {
                return Err(SourceError::TooLarge {
                    server: store.name().to_owned(),
                });
            }
            let mut data = BytesMut::new();
            while (data.len() as u64) < size {
                let start = data.len() as u64;
                let range = start..size.min(start + PART);
                data.extend_from_slice(&store.read(bucket, key, range).await?);
            }
            return Ok(Some(data.freeze()));
        }
    }
    Ok(None)
}

pub async fn copy(copy: &Copy<'_>) -> Result<(), CopyError> {
    let Some(pages) = copy.keyset(TABLE, 50) else {
        return copy.end(MEDIA.entity).await;
    };
    let Some(mut at) = copy.start(MEDIA.entity).await? else {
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
        for (id, text) in Copy::texts(&page)? {
            let mut one = Made {
                id: id.clone(),
                rows: Vec::new(),
            };
            let row = Old::read(&text).map(|row| row.0);
            let row = row.filter(|row| !row.is("pending") && row.get("archived_at").is_null());
            if let Some((row, place)) = row.as_ref().and_then(|row| {
                let place = row.text("media_location")?;
                Some((row, place.trim_start_matches('/').to_owned()))
            }) {
                let location = format!("media/{}/{id}", row.id("team_id"));
                match read(copy, &place, LARGEST).await {
                    Ok(Some(data)) => {
                        let stored = blobs.put(&location, data).await;
                        stored.map_err(|_| {
                            CopyError::Stop("the target cannot store a file".into())
                        })?;
                        let made = json!({
                            "id": id,
                            "team_id": row.get("team_id"),
                            "file_name": row.any_text(&["file_name"]),
                            "content_type": row.text("content_type")
                                .unwrap_or("application/octet-stream"),
                            "location": location,
                            "created_by": row.get("created_by_id"),
                            "created_at": row.time(&["created_at"]),
                        });
                        one.rows.extend(made.as_object().cloned());
                    }
                    Ok(None) => {
                        let reason = "files of text cards are in none of the stores";
                        notes.add(Warning, "", reason, &id);
                    }
                    Err(error) if error.is_fatal() => return Err(error.into()),
                    Err(_) => {
                        let reason = "files of text cards could not be read. Look at the stores \
                                      and copy again";
                        notes.add(Blocker, "", reason, &id);
                    }
                }
            }
            made.push(one);
        }
        let mut transaction = copy.pool().begin().await?;
        let sums = writer
            .write(&mut transaction, &MEDIA, made, &mut notes)
            .await?;
        let (id, unit) = Copy::unit(&mut at, page.next, sums, 0);
        let findings = notes.findings(MEDIA.entity);
        let saved = copy
            .target
            .save_in(&mut transaction, &id, &unit, STEP, &findings);
        saved.await?;
        transaction.commit().await?;
    }
    copy.end(MEDIA.entity).await
}
