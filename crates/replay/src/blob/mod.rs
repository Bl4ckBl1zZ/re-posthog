//! Both implementations of [`BlobStore`].

mod disk;
mod s3;

#[cfg(test)]
mod contract;

use std::sync::Arc;

use app_core::blob::BlobStore;
use app_core::config::Config;

pub use disk::DiskBlobs;
pub use s3::S3Blobs;

/// The store that the configuration asks for. Two installations must never share a
/// bucket or a directory. The second one notices, and then deletes no files.
pub fn open(config: &Config) -> anyhow::Result<Arc<dyn BlobStore>> {
    Ok(match &config.s3 {
        Some(s3) => Arc::new(S3Blobs::new(s3)?),
        None => Arc::new(DiskBlobs::open(config.data_dir.join("blobs"))?),
    })
}
