use std::ops::Range;

use app_core::blob::{BlobError, BlobStore, validate_key};
use app_core::config::S3;
use async_trait::async_trait;
use bytes::Bytes;
use futures::TryStreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path;
use object_store::{Error, ObjectStore, ObjectStoreExt};

/// S3, or a store that speaks its protocol.
pub struct S3Blobs {
    store: AmazonS3,
}

impl S3Blobs {
    pub fn new(config: &S3) -> anyhow::Result<Self> {
        let mut builder = AmazonS3Builder::new()
            .with_bucket_name(&config.bucket)
            .with_region(&config.region)
            .with_access_key_id(&config.access_key_id.0)
            .with_secret_access_key(&config.secret_access_key.0)
            // Not every store has the call that deletes many at once.
            .with_disable_bulk_delete(true);
        if let Some(endpoint) = &config.endpoint {
            builder = builder
                .with_endpoint(endpoint)
                .with_allow_http(endpoint.starts_with("http://"))
                .with_virtual_hosted_style_request(false);
        }
        let store = builder.build()?;
        Ok(Self { store })
    }
}

fn path(key: &str) -> Result<Path, BlobError> {
    validate_key(key)?;
    Path::parse(key).map_err(|_| BlobError::InvalidKey)
}

fn failed(error: Error) -> BlobError {
    match error {
        Error::NotFound { .. } => BlobError::NotFound,
        other => BlobError::Storage(other.to_string()),
    }
}

#[async_trait]
impl BlobStore for S3Blobs {
    async fn put(&self, key: &str, data: Bytes) -> Result<(), BlobError> {
        let result = self.store.put(&path(key)?, data.into()).await;
        result.map(|_| ()).map_err(failed)
    }

    async fn get(&self, key: &str, range: Range<u64>) -> Result<Bytes, BlobError> {
        let path = path(key)?;
        let outside = || BlobError::Storage("range is outside the file".into());
        // S3 has no empty ranges.
        if range.start >= range.end {
            let size = self.store.head(&path).await.map_err(failed)?.size;
            let valid = range.start == range.end && range.end <= size;
            return valid.then(Bytes::new).ok_or_else(outside);
        }
        let length = range.end - range.start;
        let data = self.store.get_range(&path, range).await.map_err(failed)?;
        // It cuts a range that ends after the file.
        if data.len() as u64 == length {
            Ok(data)
        } else {
            Err(outside())
        }
    }

    async fn delete(&self, key: &str) -> Result<(), BlobError> {
        match self.store.delete(&path(key)?).await {
            Ok(()) | Err(Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(failed(error)),
        }
    }

    async fn list(
        &self,
        prefix: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, BlobError> {
        // The client only knows prefixes that are whole directories.
        let directory = prefix.rsplit_once('/').map(|(directory, _)| directory);
        let directory = directory.map(path).transpose()?;
        let mut stream = if after.is_empty() {
            self.store.list(directory.as_ref())
        } else {
            let after = Path::parse(after).map_err(|_| BlobError::InvalidKey)?;
            self.store.list_with_offset(directory.as_ref(), &after)
        };
        let mut keys = vec![];
        while keys.len() < limit {
            let Some(object) = stream.try_next().await.map_err(failed)? else {
                break;
            };
            let key = String::from(object.location);
            if key.starts_with(prefix) && key.as_str() > after {
                keys.push(key);
            } else if key.as_str() > prefix && !key.starts_with(prefix) {
                break;
            }
        }
        Ok(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::config::Hidden;

    /// Needs `tools/s3.sh`, which starts a store. It has only this bucket.
    #[tokio::test]
    async fn meets_the_contract() {
        let store = S3Blobs::new(&S3 {
            bucket: "replay-test".into(),
            region: "us-east-1".into(),
            endpoint: Some("http://127.0.0.1:22710".into()),
            access_key_id: Hidden("any".into()),
            secret_access_key: Hidden("any".into()),
        })
        .unwrap();
        // What an earlier run left.
        for key in store.list("", "", 1000).await.unwrap() {
            store.delete(&key).await.unwrap();
        }
        crate::blob::contract::check(&store).await;
    }
}
