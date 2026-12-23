//! Where files are kept, for `serve` and the admin commands about files.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use clap::ValueEnum;
use clap::builder::BoolishValueParser;

use crate::store::{S3, StorageConfig};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Backend {
    /// A directory on this machine
    Dir,
    /// A bucket of a service with S3's protocol
    S3,
}

/// The keys of the bucket are not options, since other users of the machine can see those: they are in
/// FEEDME_S3_ACCESS_KEY_ID and FEEDME_S3_SECRET_ACCESS_KEY, or in the files that the same names with _FILE
/// say.
#[derive(clap::Args)]
pub struct Storage {
    /// Where the bytes of attached files are kept
    #[arg(long, env = "FEEDME_STORAGE", value_enum, default_value = "dir")]
    pub storage: Backend,
    /// The directory for them [default: `files`, beside the database]
    #[arg(long, env = "FEEDME_FILES_DIR", value_name = "DIR")]
    files_dir: Option<PathBuf>,
    /// The address of the S3 service, without the bucket
    #[arg(long, env = "FEEDME_S3_ENDPOINT", value_name = "URL")]
    s3_endpoint: Option<String>,
    #[arg(long, env = "FEEDME_S3_REGION", default_value = "us-east-1")]
    s3_region: String,
    #[arg(long, env = "FEEDME_S3_BUCKET")]
    s3_bucket: Option<String>,
    /// Put before every key, for a bucket that has other things too
    #[arg(long, env = "FEEDME_S3_PREFIX", default_value = "")]
    s3_prefix: String,
    /// Whether the bucket goes in the path of the address, and not in its host
    #[arg(long, env = "FEEDME_S3_PATH_STYLE", value_name = "BOOL", default_value = "true",
          action = clap::ArgAction::Set, value_parser = BoolishValueParser::new())]
    s3_path_style: bool,
}

impl Storage {
    /// The settings of the backend that is chosen, or of the one given.
    pub fn config(&self, backend: Backend, database: &Path) -> anyhow::Result<StorageConfig> {
        if backend == Backend::Dir {
            let beside = || database.with_file_name("files");
            let directory = self.files_dir.clone().unwrap_or_else(beside);
            return Ok(StorageConfig::Directory(directory));
        }
        let (Some(endpoint), Some(bucket)) = (&self.s3_endpoint, &self.s3_bucket) else {
            bail!("files in S3 need FEEDME_S3_ENDPOINT and FEEDME_S3_BUCKET");
        };
        Ok(StorageConfig::S3(S3 {
            endpoint: endpoint.clone(),
            region: self.s3_region.clone(),
            bucket: bucket.clone(),
            prefix: self.s3_prefix.clone(),
            path_style: self.s3_path_style,
            access_key: secret("FEEDME_S3_ACCESS_KEY_ID")?,
            secret_key: secret("FEEDME_S3_SECRET_ACCESS_KEY")?,
            silence: S3::SILENCE,
        }))
    }
}

/// From the variable, or from the file that the one with _FILE names.
fn secret(name: &str) -> anyhow::Result<String> {
    if let Ok(value) = std::env::var(name) {
        return Ok(value.trim().to_owned());
    }
    let file = format!("{name}_FILE");
    let path = std::env::var_os(&file)
        .with_context(|| format!("files in S3 need {name}, or {file} with the name of its file"))?;
    let value = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read {}, from {file}", path.display()))?;
    Ok(value.trim().to_owned())
}
