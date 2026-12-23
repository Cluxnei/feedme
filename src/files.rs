//! Files over HTTP, for the surfaces that receive and serve them: `api`, `web`, and the upload
//! addresses of `mcp`.

use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;

use crate::app::{UPLOADS_KB, UPLOADS_KB_EACH};
use crate::service::Actor;
use crate::service::attachments::rules::offered_name;
use crate::service::attachments::{self, Attachment, Owner};
use crate::{App, Error, Result};

/// A sender that is silent for this long has gone, and must not keep its place.
const SILENCE: Duration = Duration::from_secs(30);
/// Nor one that sends, but slower than this for the whole of a body, in bytes a second: half a megabit.
const SLOWEST: u64 = 64 * 1024;

/// A place in memory for a body or a file.
pub struct Room {
    _share: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

/// Waits until there is memory for `size` bytes. Hold on to it until they are saved.
pub async fn reserve(app: &App, actor: &Actor, size: u64) -> Result<Room> {
    let kb = size.div_ceil(1024).max(1);
    // One that is larger than all there is waits to be alone.
    let permits = |most: u32| kb.min(most.into()) as u32;
    let identity = format!("{} {}", actor.kind(), actor.id().unwrap_or_default());
    // First its own share, so that who has used it up waits without holding any of the rest.
    let share = app.upload_share(&identity);
    let share = share.acquire_many_owned(permits(UPLOADS_KB_EACH)).await;
    let all = app.uploads().clone();
    let all = all.acquire_many_owned(permits(UPLOADS_KB)).await;
    Ok(Room {
        _share: share.map_err(Error::internal)?,
        _all: all.map_err(Error::internal)?,
    })
}

/// A download holds this much in memory at a time.
const PIECE: u64 = 1024 * 1024;

/// What a request says its body has.
pub fn declared_size(headers: &HeaderMap) -> Option<u64> {
    let length = headers.get(header::CONTENT_LENGTH)?;
    length.to_str().ok()?.parse().ok()
}

/// Reads a body for as long as its sender keeps sending, and fast enough.
pub struct Reading {
    until: Instant,
}

impl Reading {
    /// Of a body of up to `size` bytes.
    pub fn start(size: u64) -> Self {
        let time = SILENCE + Duration::from_secs(size / SLOWEST);
        Self {
            until: Instant::now() + time,
        }
    }

    /// The next piece of it.
    pub async fn next<T, E>(&self, piece: impl Future<Output = Result<T, E>>) -> Result<T> {
        let silence = Instant::now() + SILENCE;
        match tokio::time::timeout_at(silence.min(self.until), piece).await {
            Ok(Ok(piece)) => Ok(piece),
            Ok(Err(_)) => Err(Error::BadRequest("the body was cut short".into())),
            Err(_) => Err(Error::BadRequest(
                "the body stopped coming, or came too slowly".into(),
            )),
        }
    }
}

/// Attaches the file that is the body of a request, as it is. Whatever can be refused is refused
/// before the body is read.
pub async fn receive(
    app: &App,
    actor: Actor,
    ws: String,
    owner: Owner,
    name: String,
    headers: &HeaderMap,
    body: Body,
) -> Result<Attachment> {
    let declared = declared_size(headers);
    {
        let (actor, ws, owner) = (actor.clone(), ws.clone(), owner.clone());
        app.call(move |app| attachments::check(app, &actor, &ws, &owner, declared.unwrap_or(0)))
            .await?;
    }
    let limit = app.config().max_file;
    let _room = reserve(app, &actor, declared.unwrap_or(limit)).await?;
    let reading = Reading::start(declared.unwrap_or(limit));
    let mut bytes = Vec::with_capacity(declared.unwrap_or(0) as usize);
    let mut body = body.into_data_stream();
    while let Some(piece) = reading
        .next(async { body.next().await.transpose() })
        .await?
    {
        if bytes.len() as u64 + piece.len() as u64 > limit {
            return Err(attachments::too_large(app));
        }
        bytes.extend_from_slice(&piece);
    }
    app.call(move |app| {
        let upload = attachments::receive(app, &actor, &ws, &name, bytes)?;
        attachments::attach(app, &actor, &ws, &owner, &upload)
    })
    .await
}

/// What every answer with a file's bytes says. Agents write these files and people open them, so
/// nothing in one may run, whatever a browser makes of it; and no other site may show them.
fn guarded(kind: &str, etag: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'; sandbox",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        // The browser may keep it, but asks each time: access is checked, and may be gone.
        (header::CACHE_CONTROL, "private, no-cache"),
        (header::ACCEPT_RANGES, "bytes"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    for (name, value) in [(header::CONTENT_TYPE, kind), (header::ETAG, etag)] {
        headers.insert(name, HeaderValue::from_str(value).expect("plain ASCII"));
    }
    headers
}

/// Whether the client has this version already.
fn is_known(headers: &HeaderMap, etag: &str) -> bool {
    let known = headers.get(header::IF_NONE_MATCH);
    known
        .and_then(|known| known.to_str().ok())
        .is_some_and(|known| {
            // A proxy that compresses marks it as weak.
            let mut tags = known
                .split(',')
                .map(|tag| tag.trim().trim_start_matches("W/"));
            tags.any(|tag| tag == etag || tag == "*")
        })
}

/// The bytes asked for, from the first to the last, of `size`. None for all of them, which is also
/// the answer to what is not understood; Err if there are none there.
fn range(headers: &HeaderMap, etag: &str, size: u64) -> Result<Option<(u64, u64)>, ()> {
    if headers
        .get(header::IF_RANGE)
        .is_some_and(|known| known != etag)
    {
        return Ok(None);
    }
    let asked = headers
        .get(header::RANGE)
        .and_then(|range| range.to_str().ok());
    let Some((first, last)) = asked
        .and_then(|asked| asked.strip_prefix("bytes="))
        .and_then(|asked| asked.trim().split_once('-'))
    else {
        return Ok(None);
    };
    let (first, last) = match (first.parse::<u64>(), last.parse::<u64>()) {
        (Ok(first), Ok(last)) if first <= last => (first, last.min(size - 1)),
        (Ok(first), Err(_)) if last.is_empty() => (first, size - 1),
        (Err(_), Ok(0)) if first.is_empty() => return Err(()),
        (Err(_), Ok(count)) if first.is_empty() => (size.saturating_sub(count), size - 1),
        _ => return Ok(None),
    };
    if first < size {
        Ok(Some((first, last)))
    } else {
        Err(())
    }
}

/// `inline; filename="a.png"`, with the whole name for whoever reads the newer form.
fn disposition(how: &str, name: &str) -> HeaderValue {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '"' | '\\' | '%' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect();
    let mut whole = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            whole.push(byte.into());
        } else {
            whole += &format!("%{byte:02X}");
        }
    }
    HeaderValue::from_str(&format!(
        "{how}; filename=\"{plain}\"; filename*=UTF-8''{whole}"
    ))
    .expect("plain ASCII")
}

/// A file, or the part of it that the request asks for.
pub async fn serve(
    app: App,
    actor: Actor,
    ws: String,
    id: String,
    method: &Method,
    request: &HeaderMap,
) -> Result<Response> {
    let head = method == Method::HEAD;
    let found = {
        let (actor, ws, id) = (actor.clone(), ws.clone(), id.clone());
        app.call(move |app| attachments::readable(app, &actor, &ws, &id))
            .await?
    };
    let etag = format!("\"{}\"", found.sha256);
    // An image is what it is. Anything else has no type that a browser could act on.
    let (kind, how) = if found.file.is_image() {
        (found.file.kind.as_str(), "inline")
    } else {
        ("application/octet-stream", "attachment")
    };
    let mut headers = guarded(kind, &etag);
    if is_known(request, &etag) {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    headers.insert(
        header::CONTENT_DISPOSITION,
        disposition(how, &offered_name(&found.file.name)),
    );
    let size = found.file.size as u64;
    let (status, first, last) = match range(request, &etag, size) {
        Ok(None) => (StatusCode::OK, 0, size - 1),
        Ok(Some((first, last))) => {
            let part = format!("bytes {first}-{last}/{size}");
            headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::try_from(part).expect("ASCII"),
            );
            (StatusCode::PARTIAL_CONTENT, first, last)
        }
        Err(()) => {
            let whole = format!("bytes */{size}");
            headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::try_from(whole).expect("ASCII"),
            );
            headers.remove(header::CONTENT_DISPOSITION);
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response());
        }
    };
    headers.insert(header::CONTENT_LENGTH, (last - first + 1).into());
    let read = move |first: u64| {
        let (app, actor, ws, id) = (app.clone(), actor.clone(), ws.clone(), id.clone());
        let range = Some((first, last.min(first + PIECE - 1)));
        async move {
            app.call(move |app| attachments::content(app, &actor, &ws, &id, range))
                .await
                .map(Bytes::from)
        }
    };
    // Before the answer starts, while it can still be one that says what is wrong.
    let mut piece = if head {
        Ok(Bytes::new())
    } else {
        Ok(read(first).await?)
    };
    let body = async_stream::stream! {
        let mut next = first;
        loop {
            let size = piece.as_ref().map_or(0, |piece| piece.len() as u64);
            // Cut short, if it was removed or the access to it was, which the length gives away.
            yield piece;
            next += size;
            if size == 0 || next > last {
                return;
            }
            piece = read(next).await;
        }
    };
    Ok((status, headers, Body::from_stream(body)).into_response())
}

/// The small copy of an image.
pub async fn serve_thumbnail(
    app: &App,
    actor: Actor,
    ws: String,
    id: String,
    request: &HeaderMap,
) -> Result<Response> {
    // An attachment never changes, nor does what is made of it.
    let etag = format!("\"{id}\"");
    // A page that is live asks for its images again and again: the store, only for what is not known.
    let known = is_known(request, &etag);
    let (kind, bytes) = app
        .call(move |app| {
            if known {
                let kind = attachments::thumbnail_type(app, &actor, &ws, &id)?;
                return Ok((kind, None));
            }
            let (kind, bytes) = attachments::thumbnail(app, &actor, &ws, &id)?;
            Ok((kind, Some(bytes)))
        })
        .await?;
    let mut headers = guarded(&kind, &etag);
    headers.remove(header::ACCEPT_RANGES);
    Ok(match bytes {
        Some(bytes) => (headers, bytes).into_response(),
        None => (StatusCode::NOT_MODIFIED, headers).into_response(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let of = |asked: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::RANGE, asked.parse().unwrap());
            range(&headers, "\"a\"", 10)
        };
        for (asked, expected) in [
            ("bytes=0-3", Ok(Some((0, 3)))),
            ("bytes=8-99", Ok(Some((8, 9)))),
            ("bytes=4-", Ok(Some((4, 9)))),
            ("bytes=-3", Ok(Some((7, 9)))),
            ("bytes=-99", Ok(Some((0, 9)))),
            ("bytes=10-", Err(())),
            ("bytes=-0", Err(())),
            ("bytes=3-1", Ok(None)),
            ("bytes=0-1,4-5", Ok(None)),
            ("lines=0-1", Ok(None)),
            ("bytes=x-", Ok(None)),
        ] {
            assert_eq!(of(asked), expected, "{asked}");
        }
    }

    #[test]
    fn a_name_cannot_break_out_of_its_header() {
        let header = disposition("attachment", "a\"; x=\r\né%.html");
        assert_eq!(
            header,
            "attachment; filename=\"a_; x=____.html\"; filename*=UTF-8''a%22%3B%20x%3D%0D%0A%C3%A9%25.html"
        );
    }
}
