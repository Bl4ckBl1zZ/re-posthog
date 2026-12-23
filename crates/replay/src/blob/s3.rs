use std::ops::Range;
use std::time::Duration;

use app_core::blob::{BlobError, BlobStore, validate_key};
use app_core::config::S3;
use async_trait::async_trait;
use bytes::Bytes;
use futures::TryStreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path;
use object_store::{ClientOptions, Error, ObjectStore, ObjectStoreExt, RetryConfig};

/// For a whole request with its data. The largest file has over 60 MB, which takes 9
/// minutes at 1 Mbit/s.
const TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// S3, or a store that speaks its protocol.
pub struct S3Blobs {
    store: AmazonS3,
}

impl S3Blobs {
    pub fn new(config: &S3) -> anyhow::Result<Self> {
        let endpoint = config.endpoint.as_deref();
        let is_plain = endpoint.is_some_and(|endpoint| endpoint.starts_with("http://"));
        let options = ClientOptions::new()
            .with_timeout(TIMEOUT)
            .with_allow_http(is_plain);
        let mut builder = AmazonS3Builder::new()
            .with_bucket_name(&config.bucket)
            .with_region(&config.region)
            .with_access_key_id(&config.access_key_id.0)
            .with_secret_access_key(&config.secret_access_key.0)
            .with_client_options(options)
            .with_retry(RetryConfig {
                retry_timeout: TIMEOUT,
                ..RetryConfig::default()
            })
            // Not every store has the call that deletes many at once.
            .with_disable_bulk_delete(true);
        if let Some(endpoint) = endpoint {
            builder = builder
                .with_endpoint(endpoint)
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

    async fn size(&self, key: &str) -> Result<u64, BlobError> {
        let head = self.store.head(&path(key)?).await;
        Ok(head.map_err(failed)?.size)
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn store(endpoint: String) -> S3Blobs {
        S3Blobs::new(&S3 {
            bucket: "replay-test".into(),
            region: "us-east-1".into(),
            endpoint: Some(endpoint),
            access_key_id: Hidden("any".into()),
            secret_access_key: Hidden("any".into()),
        })
        .unwrap()
    }

    /// As over a slow line. The clock of the test jumps ahead when everyone waits.
    #[tokio::test(start_paused = true)]
    async fn a_request_can_take_minutes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let store = store(format!("http://{}", listener.local_addr().unwrap()));
        let server = async {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = vec![];
                while !request.ends_with(b"\r\n\r\nbody") {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                }
                tokio::time::sleep(Duration::from_secs(8 * 60)).await;
                let answer = b"HTTP/1.1 200 OK\r\netag: \"x\"\r\ncontent-length: 0\r\n\r\n";
                let _ = stream.write_all(answer).await;
            }
        };
        tokio::select! {
            result = store.put("replay/x", Bytes::from("body")) => result.unwrap(),
            () = server => {}
        }
    }

    /// Needs `tools/s3.sh`, which nextest runs before it. The store has only this bucket.
    #[tokio::test]
    async fn meets_the_contract() {
        let store = store("http://127.0.0.1:22710".into());
        // What an earlier run left.
        for key in store.list("", "", 1000).await.unwrap() {
            store.delete(&key).await.unwrap();
        }
        crate::blob::contract::check(&store).await;
    }
}
