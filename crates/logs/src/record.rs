//! One upload in the disk log: the body as it was sent, unpacked and compressed again.

use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Logs,
    Traces,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Head {
    pub id: Uuid,
    /// Whether `id` is made from the content, so that a repeat has the same.
    #[serde(default)]
    pub is_by_content: bool,
    pub token: String,
    pub signal: Signal,
    pub received_at: DateTime<Utc>,
    /// Older timestamps are replaced by the time of arrival.
    pub max_age_days: u32,
    /// About the size of the rows, to choose how much is done at once.
    pub row_bytes: usize,
    /// Of the unpacked body.
    pub body_bytes: usize,
}

impl Head {
    pub fn encode(&self, body: &[u8]) -> anyhow::Result<Bytes> {
        let head = serde_json::to_vec(self)?;
        let body = zstd::bulk::compress(body, 1)?;
        let mut record = Vec::with_capacity(5 + head.len() + body.len());
        record.push(VERSION);
        record.extend(u32::try_from(head.len())?.to_be_bytes());
        record.extend(head);
        record.extend(body);
        Ok(record.into())
    }

    /// The head, and the body that is still compressed.
    pub fn decode(record: &Bytes) -> anyhow::Result<(Self, Bytes)> {
        anyhow::ensure!(record.first() == Some(&VERSION), "unknown version");
        let length = record.get(1..5).and_then(|bytes| bytes.try_into().ok());
        let length = length.map(u32::from_be_bytes).unwrap_or(u32::MAX) as usize;
        let head = record.get(5..length.saturating_add(5));
        let head = head.ok_or_else(|| anyhow::anyhow!("the record is too short"))?;
        // The text of the error can hold data of customers.
        let head = serde_json::from_slice(head).map_err(|_| anyhow::anyhow!("wrong head"))?;
        Ok((head, record.slice(5 + length..)))
    }

    pub fn body(&self, compressed: &[u8]) -> anyhow::Result<Vec<u8>> {
        Ok(zstd::bulk::decompress(compressed, self.body_bytes)?)
    }
}
