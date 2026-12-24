//! Objects in a bucket, over the part of S3's protocol that every such service has: put, get, head,
//! delete and list. rusty-s3 signs the requests and the command line's HTTP client sends them.
//!
//! The bucket is private, and stays so: the signed addresses are used here within the minute, and never
//! leave, not even for the log.

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use rusty_s3::actions::ListObjectsV2;
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use ureq::config::Config;
use ureq::http::{Response, StatusCode};
use ureq::{Agent, Body};

use super::{Object, Result, Store, StoreError, check_key, tcp};
use crate::time::Timestamp;

/// How long a signed request is good for.
const SIGNED: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(5);
/// How many calls may be under way at once. Each keeps one of the 512 threads that tokio has for what blocks, and
/// everything else needs those too: a service that hangs must not get them all.
const CALLS: usize = 256;
const MAX_LISTING: u64 = 16 * 1024 * 1024;

/// How to reach a bucket.
#[derive(Clone)]
pub struct S3 {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// Before every key, for a bucket that has other things too. Empty for none.
    pub prefix: String,
    /// `endpoint/bucket/key`, and not `bucket.endpoint/key`.
    pub path_style: bool,
    pub access_key: String,
    pub secret_key: String,
    /// How long the service may say nothing, or take none of what it is sent: `SILENCE`, but in tests.
    pub silence: Duration,
}

impl S3 {
    /// A person is waiting for the answer. It is no limit for a whole call: a large file on a slow line takes what it
    /// takes, as long as it moves.
    pub const SILENCE: Duration = Duration::from_secs(15);
}

impl fmt::Debug for S3 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("S3")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

pub struct Client {
    bucket: Bucket,
    credentials: Credentials,
    prefix: String,
    agent: Agent,
    calls: AtomicUsize,
}

/// A call under way, until it is dropped.
struct Call<'a>(&'a AtomicUsize);

impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Client {
    pub fn new(settings: &S3) -> anyhow::Result<Self> {
        Self::with_agent(settings, tcp::agent)
    }

    /// With the agent that `agent` makes of its settings.
    pub(super) fn with_agent(
        settings: &S3,
        agent: impl FnOnce(Config) -> Agent,
    ) -> anyhow::Result<Self> {
        let endpoint = settings
            .endpoint
            .parse()
            .map_err(|_| anyhow!("the S3 endpoint is not a URL"))?;
        let prefix = settings.prefix.trim_matches('/');
        if !prefix.is_empty() && check_key(prefix).is_err() {
            bail!("the S3 prefix can have letters, digits, '-' and '/'");
        }
        let style = if settings.path_style {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let (bucket, region) = (settings.bucket.clone(), settings.region.clone());
        Ok(Self {
            bucket: Bucket::new(endpoint, style, bucket, region)
                .context("the S3 endpoint and bucket do not make an address")?,
            credentials: Credentials::new(&*settings.access_key, &*settings.secret_key),
            prefix: if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}/")
            },
            agent: agent(
                crate::cli::http_agent()
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .timeout_resolve(Some(CONNECT))
                    .timeout_connect(Some(CONNECT))
                    .timeout_per_read(Some(settings.silence))
                    .timeout_per_write(Some(settings.silence))
                    .build(),
            ),
            calls: AtomicUsize::new(0),
        })
    }

    /// Before every request, and kept until its answer was read.
    fn begin(&self) -> Result<Call<'_>> {
        let call = Call(&self.calls);
        if self.calls.fetch_add(1, Ordering::Relaxed) >= CALLS {
            return Err(StoreError::Failed(anyhow!(
                "too many calls wait for the S3 service"
            )));
        }
        Ok(call)
    }

    fn name(&self, key: &str) -> Result<String> {
        check_key(key)?;
        Ok(format!("{}{key}", self.prefix))
    }
}

/// The answer, if it is one of success.
fn answered(answer: Result<Response<Body>, ureq::Error>) -> Result<Response<Body>> {
    let answer = answer.map_err(|error| {
        StoreError::Failed(anyhow!("the S3 service cannot be reached: {error}"))
    })?;
    match answer.status() {
        status if status.is_success() => Ok(answer),
        StatusCode::NOT_FOUND => Err(StoreError::Missing),
        status => Err(StoreError::Failed(anyhow!(
            "the S3 service answered {status}"
        ))),
    }
}

/// Of what names no object that has to be there, a put or a listing: only the bucket can be missing.
fn of_bucket(answer: Result<Response<Body>>) -> Result<Response<Body>> {
    answer.map_err(|error| match error {
        StoreError::Missing => StoreError::Failed(anyhow!("there is no such bucket")),
        error => error,
    })
}

fn read(answer: Response<Body>, limit: u64) -> Result<Vec<u8>> {
    let body = answer.into_body().into_with_config().limit(limit);
    body.read_to_vec()
        .map_err(|_| StoreError::Failed(anyhow!("the S3 service's answer was cut short")))
}

impl Store for Client {
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let _call = self.begin()?;
        let name = self.name(key)?;
        let url = self
            .bucket
            .put_object(Some(&self.credentials), &name)
            .sign(SIGNED);
        of_bucket(answered(self.agent.put(url.as_str()).send(bytes))).map(drop)
    }

    fn get(&self, key: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>> {
        let _call = self.begin()?;
        let name = self.name(key)?;
        let url = self
            .bucket
            .get_object(Some(&self.credentials), &name)
            .sign(SIGNED);
        let request = self.agent.get(url.as_str());
        let Some((first, last)) = range else {
            return read(answered(request.call())?, u64::MAX);
        };
        let request = request.header("range", format!("bytes={first}-{last}"));
        let size = last - first + 1;
        let answer = answered(request.call())?;
        if answer.status() != StatusCode::PARTIAL_CONTENT {
            return Err(StoreError::Failed(anyhow!("the S3 service has no ranges")));
        }
        let bytes = read(answer, size + 1)?;
        if bytes.len() as u64 != size {
            return Err(StoreError::Failed(anyhow!(
                "the S3 service sent another range"
            )));
        }
        Ok(bytes)
    }

    fn delete(&self, key: &str) -> Result<()> {
        let _call = self.begin()?;
        let name = self.name(key)?;
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), &name)
            .sign(SIGNED);
        match answered(self.agent.delete(url.as_str()).call()) {
            Ok(_) | Err(StoreError::Missing) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn exists(&self, key: &str) -> Result<bool> {
        let _call = self.begin()?;
        let name = self.name(key)?;
        let url = self
            .bucket
            .head_object(Some(&self.credentials), &name)
            .sign(SIGNED);
        match answered(self.agent.head(url.as_str()).call()) {
            Ok(_) => Ok(true),
            Err(StoreError::Missing) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn list(&self, prefix: &str) -> Result<Vec<Object>> {
        let name = self.name(prefix)? + "/";
        let unreadable = || StoreError::Failed(anyhow!("the S3 service's listing is not readable"));
        let (mut objects, mut token) = (Vec::new(), None::<String>);
        loop {
            let mut list = self.bucket.list_objects_v2(Some(&self.credentials));
            list.with_prefix(&*name);
            if let Some(token) = &token {
                list.with_continuation_token(&**token);
            }
            let url = list.sign(SIGNED);
            let _call = self.begin()?;
            let answer = answered(self.agent.get(url.as_str()).call());
            let answer = read(of_bucket(answer)?, MAX_LISTING)?;
            let text = String::from_utf8(answer).map_err(|_| unreadable())?;
            let page = ListObjectsV2::parse_response(&text).map_err(|_| unreadable())?;
            for found in page.contents {
                let key = found
                    .key
                    .strip_prefix(&self.prefix)
                    .ok_or_else(unreadable)?;
                let modified = found.last_modified.ok_or_else(unreadable)?;
                let modified: jiff::Timestamp = modified.parse().map_err(|_| unreadable())?;
                objects.push(Object {
                    key: key.to_owned(),
                    size: found.size.unwrap_or(0),
                    modified: Timestamp(modified.as_millisecond()),
                });
            }
            token = page.next_continuation_token;
            if token.is_none() {
                return Ok(objects);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_names_no_key_and_no_address() {
        let settings = S3 {
            // Nothing listens there.
            endpoint: "http://127.0.0.1:9".into(),
            region: "auto".into(),
            bucket: "files".into(),
            prefix: "feedme".into(),
            path_style: true,
            access_key: "AN-ID".into(),
            secret_key: "A-SECRET".into(),
            silence: S3::SILENCE,
        };
        let debug = format!("{settings:?}");
        assert!(
            !debug.contains("A-SECRET") && !debug.contains("AN-ID"),
            "{debug}"
        );
        let client = Client::new(&settings).unwrap();
        let error = client.get("a/b", None).unwrap_err();
        assert!(matches!(error, StoreError::Failed(_)));
        let error = format!("{error} {error:?}");
        for part in ["A-SECRET", "AN-ID", "Signature", "a/b"] {
            assert!(!error.contains(part), "{part} in {error}");
        }
        for key in ["", "a//b", "../a", "a/..", "a/.b", "a b"] {
            assert!(client.name(key).is_err(), "{key}");
        }
    }

    #[test]
    fn only_so_many_calls_wait_at_once() {
        let client = Client::new(&S3 {
            endpoint: "http://127.0.0.1:9".into(),
            region: "auto".into(),
            bucket: "files".into(),
            prefix: String::new(),
            path_style: true,
            access_key: "id".into(),
            secret_key: "secret".into(),
            silence: S3::SILENCE,
        })
        .unwrap();
        let mut calls: Vec<_> = (0..CALLS).map(|_| client.begin().unwrap()).collect();
        for _ in 0..2 {
            let error = client.get("a/b", None).unwrap_err();
            assert!(format!("{error:?}").contains("too many"), "{error:?}");
        }
        calls.pop();
        let error = client.get("a/b", None).unwrap_err();
        assert!(format!("{error:?}").contains("cannot be reached"));
    }
}
