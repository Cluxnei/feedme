//! Refusing a request without losing the answer.
//!
//! A refusal often comes before the body has been read, or has even arrived: a client sends the head
//! first. hyper then closes the connection, what the client still sends meets a closed socket, and the
//! reset that comes back can destroy the answer before the client has read it (Windows always drops it).
//! An agent would read "cannot reach" where the server had said "refused the token".
//!
//! So a body that its handler lets go of is read to its end and thrown away, while the answer is on its
//! way. Only within limits: past them the connection is closed.

use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::http::header;
use http_body::{Frame, SizeHint};
use tokio::runtime::Handle;

/// Room for the largest page of the wiki as JSON. A body that says it has more left is not read at all.
const MAX_BYTES: u64 = 1024 * 1024;
/// For all of the rest, however steadily it comes.
const MAX_TIME: Duration = Duration::from_secs(5);

pub async fn drain_unread(request: Request) -> Request {
    let waits = request.headers().contains_key(header::EXPECT);
    request.map(|inner| Body::new(Drained { inner, waits }))
}

struct Drained {
    inner: Body,
    /// The client sends nothing until it is told to go on, which reading does. Refused, it never will.
    waits: bool,
}

impl HttpBody for Drained {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        self.waits = false;
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(cx));
        if !matches!(frame, Some(Ok(_))) {
            // Nothing is left to read.
            self.inner = Body::empty();
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Drained {
    fn drop(&mut self) {
        if self.waits || self.inner.is_end_stream() || self.inner.size_hint().lower() > MAX_BYTES {
            return;
        }
        let rest = std::mem::take(&mut self.inner);
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(tokio::time::timeout(MAX_TIME, discard(rest)));
        }
    }
}

/// Holds one piece at a time. hyper keeps the connection open for as long as this holds the body.
async fn discard(mut body: Body) {
    let mut left = MAX_BYTES;
    while let Some(Ok(frame)) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await
    {
        let size = frame.data_ref().map_or(0, |data| data.len() as u64);
        match left.checked_sub(size) {
            Some(rest) => left = rest,
            None => return,
        }
    }
}
