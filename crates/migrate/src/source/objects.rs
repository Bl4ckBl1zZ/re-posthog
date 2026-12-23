//! Reads from the object stores of the source.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::StreamExt as _;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::path::Path;
use object_store::{ClientOptions, ObjectStore, ObjectStoreExt as _, RetryConfig};

use super::{Gate, SourceError, without_values};
use crate::config::StoreConfig;
use crate::secret::Redactor;

/// One S3 server. It has `list`, `size` and `read`, and no way to write: the
/// client with its other methods is private.
#[derive(Clone)]
pub struct ReadOnlyStore(Arc<Inner>);

struct Inner {
    config: StoreConfig,
    gate: Gate,
    redactor: Redactor,
    /// One client per bucket.
    clients: Mutex<HashMap<String, Arc<dyn ObjectStore>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub key: String,
    pub size: u64,
    pub etag: Option<String>,
}

/// The objects under one prefix.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub objects: Vec<Object>,
    /// The limit for number or time was reached, so there are more.
    pub cut: bool,
}

impl ReadOnlyStore {
    pub(super) fn new(config: &StoreConfig, gate: Gate, redactor: Redactor) -> Self {
        Self(Arc::new(Inner {
            config: config.clone(),
            gate,
            redactor,
            clients: Mutex::default(),
        }))
    }

    pub fn name(&self) -> &str {
        &self.0.config.name
    }

    /// Buckets named in the configuration.
    pub fn buckets(&self) -> &[String] {
        &self.0.config.buckets
    }

    fn client(&self, bucket: &str) -> Result<Arc<dyn ObjectStore>, SourceError> {
        let mut clients = self
            .0
            .clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = clients.get(bucket) {
            return Ok(client.clone());
        }
        let config = &self.0.config;
        let client: Arc<dyn ObjectStore> =
            if let Some(directory) = config.endpoint.strip_prefix("file://") {
                // A bucket name comes from the source and must stay one directory.
                if bucket.contains(['/', '\\']) || bucket.starts_with('.') {
                    return Err(self.unreachable("invalid bucket name"));
                }
                let root = std::path::Path::new(directory);
                let directory = root.join(bucket);
                if root.is_dir() && !directory.exists() {
                    return Err(self.missing());
                }
                let client = LocalFileSystem::new_with_prefix(directory);
                Arc::new(client.map_err(|_| self.unreachable("the directory does not exist"))?)
            } else {
                let options = ClientOptions::new()
                    .with_connect_timeout(Duration::from_secs(5))
                    .with_timeout(Duration::from_secs(60));
                let retry = RetryConfig {
                    max_retries: 2,
                    retry_timeout: Duration::from_secs(60),
                    ..RetryConfig::default()
                };
                let client = AmazonS3Builder::new()
                    .with_endpoint(&config.endpoint)
                    .with_bucket_name(bucket)
                    .with_region(&config.region)
                    .with_access_key_id(config.access_key.expose())
                    .with_secret_access_key(config.secret_key.expose())
                    .with_virtual_hosted_style_request(false)
                    .with_client_options(options.with_allow_http(true))
                    .with_retry(retry)
                    .build();
                Arc::new(client.map_err(|error| self.error(&error))?)
            };
        clients.insert(bucket.to_owned(), client.clone());
        Ok(client)
    }

    fn unreachable(&self, detail: &str) -> SourceError {
        // One store that is missing does not end the run, so this is not
        // `Unreachable`.
        SourceError::Refused {
            server: format!("object store {}", self.name()),
            code: "unavailable".into(),
            detail: detail.into(),
        }
    }

    fn missing(&self) -> SourceError {
        SourceError::Refused {
            server: format!("object store {}", self.name()),
            code: "missing".into(),
            detail: "not found".into(),
        }
    }

    fn error(&self, error: &object_store::Error) -> SourceError {
        self.unreachable(&match error {
            object_store::Error::NotFound { .. } => return self.missing(),
            object_store::Error::PermissionDenied { .. } => "permission denied".into(),
            object_store::Error::Unauthenticated { .. } => "the login was refused".into(),
            other => without_values(&self.0.redactor, &other.to_string(), false),
        })
    }

    /// Shows every object under a prefix to `see`, up to `max` and for at most `time`.
    /// Returns true if there are more.
    pub async fn each(
        &self,
        bucket: &str,
        prefix: &str,
        max: usize,
        time: Duration,
        mut see: impl FnMut(Object) + Send,
    ) -> Result<bool, SourceError> {
        /// Between two looks at the load of the source: one answer of the server.
        const AT_ONCE: usize = 1000;
        self.0.gate.wait().await?;
        let client = self.client(bucket)?;
        let prefix = Path::parse(prefix).map_err(|_| self.unreachable("invalid prefix"))?;
        let end = Instant::now() + time;
        let mut objects = client.list(Some(&prefix));
        let mut seen = 0;
        loop {
            let next = async { Ok(objects.next().await) };
            let Some(object) = self.0.gate.run(next).await? else {
                return Ok(false);
            };
            let object = object.map_err(|error| self.error(&error))?;
            if seen >= max || Instant::now() > end {
                return Ok(true);
            }
            seen += 1;
            if seen.is_multiple_of(AT_ONCE) {
                self.0.gate.wait().await?;
            }
            see(Object {
                key: object.location.to_string(),
                size: object.size,
                etag: object.e_tag,
            });
        }
    }

    /// The objects under a prefix, for short lists.
    pub async fn list(
        &self,
        bucket: &str,
        prefix: &str,
        max: usize,
        time: Duration,
    ) -> Result<Listing, SourceError> {
        let mut objects = Vec::new();
        let see = |object| objects.push(object);
        let cut = self.each(bucket, prefix, max, time, see).await?;
        Ok(Listing { objects, cut })
    }

    /// The size of an object, or `None` if this store does not have it.
    pub async fn size(&self, bucket: &str, key: &str) -> Result<Option<u64>, SourceError> {
        self.0.gate.wait().await?;
        // Like an S3 server that does not have the bucket.
        if let Some(root) = self.0.config.endpoint.strip_prefix("file://") {
            let root = std::path::Path::new(root);
            if root.is_dir() && !root.join(bucket).exists() {
                return Ok(None);
            }
        }
        let client = self.client(bucket)?;
        let path = Path::parse(key).map_err(|_| self.unreachable("invalid key"))?;
        let request = async {
            match client.head(&path).await {
                Ok(object) => Ok(Some(object.size)),
                Err(object_store::Error::NotFound { .. }) => Ok(None),
                Err(error) => Err(self.error(&error)),
            }
        };
        self.0.gate.run(request).await
    }

    /// Reads a part of an object, and keeps to the speed limit.
    pub async fn read(
        &self,
        bucket: &str,
        key: &str,
        range: Range<u64>,
    ) -> Result<Bytes, SourceError> {
        self.0.gate.wait().await?;
        let client = self.client(bucket)?;
        let path = Path::parse(key).map_err(|_| self.unreachable("invalid key"))?;
        let request = async {
            let data = client.get_range(&path, range).await;
            data.map_err(|error| self.error(&error))
        };
        let data = self.0.gate.run(request).await?;
        self.0.gate.pay(data.len() as u64).await?;
        Ok(data)
    }
}
