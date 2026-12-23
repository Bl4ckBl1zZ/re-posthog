//! Files on local disk, or in S3.

use std::ops::Range;

use async_trait::async_trait;
use bytes::Bytes;

#[derive(Debug, thiserror::Error)]
pub enum BlobError {
    #[error("not found")]
    NotFound,
    /// See [`validate_key`].
    #[error("invalid key")]
    InvalidKey,
    #[error("storage failed: {0}")]
    Storage(String),
}

/// Every store checks its keys with this.
pub fn validate_key(key: &str) -> Result<(), BlobError> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let valid = |part: &str| !["", ".", ".."].contains(&part) && part.chars().all(allowed);
    if key.len() <= 512 && key.split('/').all(valid) {
        Ok(())
    } else {
        Err(BlobError::InvalidKey)
    }
}

/// Keys look like `replay/2026-12-22/abc`.
#[async_trait]
pub trait BlobStore: Send + Sync {
    /// Returns once the data is durable. Readers see all of it or nothing.
    async fn put(&self, key: &str, data: Bytes) -> Result<(), BlobError>;

    async fn get(&self, key: &str, range: Range<u64>) -> Result<Bytes, BlobError>;

    /// In bytes.
    async fn size(&self, key: &str) -> Result<u64, BlobError>;

    /// Deleting something that does not exist is fine.
    async fn delete(&self, key: &str) -> Result<(), BlobError>;

    /// Up to `limit` keys that start with `prefix` and come after `after`, in
    /// order. For finding files that nothing refers to.
    async fn list(&self, prefix: &str, after: &str, limit: usize)
    -> Result<Vec<String>, BlobError>;

    /// Why nothing can be stored until [`BlobStore::reopen`]. Reading may still work.
    fn failure(&self) -> Option<String> {
        None
    }

    /// Checks the store, and accepts files again if it works. Directories can be away for
    /// a moment meanwhile, so nothing may use the files, least of all what takes "not
    /// found" for "nothing left to delete".
    async fn reopen(&self) -> Result<(), BlobError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::validate_key;

    #[test]
    fn keys_cannot_leave_the_store() {
        assert!(validate_key("replay/2026-12-22/a_b.zst").is_ok());
        for key in [
            "", "/a", "a/", "a//b", "../a", "a/../b", "a/.", "a\\b", "a:b", "é",
        ] {
            assert!(validate_key(key).is_err(), "{key}");
        }
    }
}
