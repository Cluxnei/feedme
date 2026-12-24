//! Where the bytes of attached files are: beside the database, never in it. A directory by default, or
//! any service that speaks S3's protocol. Both keep the same objects under the same keys, so moving
//! from one to the other is a copy (`feedme admin copy-files`) and a setting.
//!
//! - A key is `workspace/attachment`, of ids alone: nothing that people write is in one, and what a
//!   workspace has is what is under its prefix.
//! - An object is put once, whole or not at all, and never changes.
//! - Everything here blocks, and may take long: never call it inside a transaction.
//! - Nobody reaches an object but through `service::attachments`, which checks who asks.

mod directory;
mod s3;
mod tcp;

use std::path::PathBuf;

use crate::time::Timestamp;

pub use s3::S3;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("there is no such object")]
    Missing,
    /// It did not do what was asked: it is down, full or refuses us. Without keys or addresses, since
    /// it goes to the log.
    #[error("{0:#}")]
    Failed(anyhow::Error),
}

impl StoreError {
    fn failed(error: impl Into<anyhow::Error>) -> Self {
        Self::Failed(error.into())
    }
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// What a listing says of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub key: String,
    pub size: u64,
    pub modified: Timestamp,
}

pub trait Store: Send + Sync {
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()>;
    /// The object, or its bytes from the first to the last of `range`, which are all there.
    fn get(&self, key: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>>;
    /// It is no error if there is none.
    fn delete(&self, key: &str) -> Result<()>;
    fn exists(&self, key: &str) -> Result<bool>;
    /// Everything under `prefix/`, in no order. Only for finding what nothing refers to.
    fn list(&self, prefix: &str) -> Result<Vec<Object>>;
}

#[derive(Debug, Clone)]
pub enum StorageConfig {
    Directory(PathBuf),
    S3(S3),
}

impl StorageConfig {
    /// Touches nothing yet: a store that is down must not keep feedme from starting.
    pub fn open(&self) -> anyhow::Result<Box<dyn Store>> {
        Ok(match self {
            Self::Directory(root) => Box::new(directory::Directory::new(root.clone())),
            Self::S3(settings) => Box::new(s3::Client::new(settings)?),
        })
    }
}

/// Keys come from our own ids. This is so that a mistake elsewhere stays harmless.
fn check_key(key: &str) -> Result<()> {
    let plain = |part: &str| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if key.split('/').all(plain) {
        return Ok(());
    }
    Err(StoreError::Failed(anyhow::anyhow!("not a key")))
}
