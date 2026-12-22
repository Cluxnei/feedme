//! A refusal reaches a client that is still sending, and nobody can hold the server with what is left.
//! Over real sockets: what goes wrong without this is a connection closed under the client.

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::World;
use feedme::service::audit::Via;
use feedme::service::suspensions::{self, Kind, NewSuspension};
use feedme::service::{Role, tokens};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

const SOON: Duration = Duration::from_secs(3);

async fn serve(w: &World) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = w.router();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

struct Client(TcpStream);

impl Client {
    /// Sends the head only: `request` is its first line and headers, one per line.
    async fn start(address: SocketAddr, request: &str) -> Self {
        let mut client = Self(TcpStream::connect(address).await.unwrap());
        client.0.set_nodelay(true).unwrap();
        client.head(request).await;
        client
    }

    async fn head(&mut self, request: &str) {
        let (line, headers) = request.split_once('\n').unwrap_or((request, ""));
        let mut head = format!("{line} HTTP/1.1\r\nhost: feedme\r\n");
        for header in headers.lines() {
            head += &format!("{}\r\n", header.trim());
        }
        head += "\r\n";
        self.0.write_all(head.as_bytes()).await.unwrap();
    }

    /// One answer, by its length.
    async fn answer(&mut self) -> String {
        let mut answer = Vec::new();
        let read = async {
            loop {
                let mut piece = [0; 4096];
                let size = self.0.read(&mut piece).await.expect("the answer");
                assert!(size > 0, "closed without an answer");
                answer.extend_from_slice(&piece[..size]);
                let text = String::from_utf8_lossy(&answer);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "));
                    if body.len() >= length.map_or(0, |length| length.parse().unwrap()) {
                        break text.into_owned();
                    }
                }
            }
        };
        timeout(SOON, read).await.expect("an answer soon")
    }

    /// How long until the server closes the connection.
    async fn closed(&mut self) -> Duration {
        let began = Instant::now();
        let mut rest = [0; 64];
        let end = timeout(Duration::from_secs(20), self.0.read(&mut rest)).await;
        // An end, or a reset.
        assert!(matches!(end.expect("closed"), Ok(0) | Err(_)));
        began.elapsed()
    }
}

/// `request` is refused while its body is still to come, for bodies of every size.
async fn refused(address: SocketAddr, request: &str, status: u16, says: &str) {
    for size in [60, 5_000, 700_000] {
        for chunked in [false, true] {
            let length = if chunked {
                "transfer-encoding: chunked".to_owned()
            } else {
                format!("content-length: {size}")
            };
            let context = format!("{request} with {size} bytes, chunked: {chunked}");
            let mut client = Client::start(address, &format!("{request}\n{length}")).await;
            // By now the server has refused it, and without care has closed the connection.
            sleep(Duration::from_millis(150)).await;
            for piece in vec![b' '; size].chunks(size.div_ceil(5)) {
                let mut bytes = piece.to_vec();
                if chunked {
                    bytes = [
                        format!("{size:x}\r\n", size = piece.len()).as_bytes(),
                        piece,
                        b"\r\n",
                    ]
                    .concat();
                }
                let sent = client.0.write_all(&bytes).await;
                sent.unwrap_or_else(|error| panic!("{context}: {error}"));
                sleep(Duration::from_millis(5)).await;
            }
            if chunked {
                client.0.write_all(b"0\r\n\r\n").await.unwrap();
            }
            let answer = client.answer().await;
            assert!(
                answer.starts_with(&format!("HTTP/1.1 {status} ")) && answer.contains(says),
                "{context}: {answer}"
            );
            // Nothing of the body is taken for the next request.
            client.head("GET /healthz").await;
            assert!(client.answer().await.ends_with("ok"), "{context}");
        }
    }
}

#[tokio::test]
async fn a_401_is_read_by_who_is_still_sending() {
    let w = World::new();
    let address = serve(&w).await;
    let bot = w.agent("casa", "bot", Role::Member);
    tokens::revoke(&w.app, &w.root, "casa", "bot", &bot.token_id).unwrap();
    let token = format!("authorization: Bearer {}", bot.token);
    for path in ["/mcp", "/api/v1/workspaces/casa/cards"] {
        let request = format!("POST {path}\ncontent-type: application/json");
        refused(address, &request, 401, "unauthenticated").await;
        refused(address, &format!("{request}\n{token}"), 401, "revoked").await;
    }
}

#[tokio::test]
async fn a_403_is_read_by_who_is_still_sending() {
    let w = World::new();
    let address = serve(&w).await;
    let request = "POST /mcp\norigin: https://example.com";
    refused(address, request, 403, "browsers cannot").await;
    let request = "POST /login\nsec-fetch-site: cross-site";
    refused(address, request, 403, "</html>").await;

    let bot = w.agent("casa", "bot", Role::Member);
    let new = NewSuspension {
        reason: "too many cards".into(),
        note: None,
        until: None,
        ban: false,
    };
    suspensions::suspend(&w.app, &w.root, Via::Web, Kind::Agent, "casa/bot", new).unwrap();
    let request = format!(
        "POST /api/v1/workspaces/casa/cards\nauthorization: Bearer {}",
        bot.token
    );
    refused(address, &request, 403, "too many cards").await;
}

#[tokio::test]
async fn a_429_is_read_by_who_is_still_sending() {
    let w = World::new();
    let address = serve(&w).await;
    let bot = w.agent("casa", "bot", Role::Member);
    let request = format!(
        "GET /api/v1/workspaces/casa/events/stream\nauthorization: Bearer {}",
        bot.token
    );
    let mut streams = Vec::new();
    for _ in 0..20 {
        let mut stream = Client::start(address, &request).await;
        assert!(stream.answer().await.starts_with("HTTP/1.1 200 "));
        streams.push(stream);
    }
    refused(address, &request, 429, "rate_limited").await;
}

#[tokio::test]
async fn a_large_body_is_not_read() {
    let w = World::new();
    let address = serve(&w).await;
    // Said beforehand.
    let mut client = Client::start(address, "POST /mcp\ncontent-length: 1048577").await;
    assert!(client.answer().await.starts_with("HTTP/1.1 401 "));
    assert!(client.closed().await < SOON);

    // Or found out: the writing fails once the server has had enough.
    let mut client = Client::start(address, "POST /mcp\ntransfer-encoding: chunked").await;
    assert!(client.answer().await.starts_with("HTTP/1.1 401 "));
    let piece = [&b"10000\r\n"[..], &[b' '; 0x10000], b"\r\n"].concat();
    let endless = async { while client.0.write_all(&piece).await.is_ok() {} };
    timeout(SOON, endless).await.expect("closed by its size");
}

#[tokio::test]
async fn a_body_that_never_comes_holds_nothing_for_long() {
    let w = World::new();
    let address = serve(&w).await;
    let mut client = Client::start(address, "POST /mcp\ncontent-length: 10").await;
    // The answer does not wait for it.
    assert!(client.answer().await.starts_with("HTTP/1.1 401 "));
    let took = client.closed().await;
    assert!(took < Duration::from_secs(10), "{took:?}");
}

#[tokio::test]
async fn who_asks_before_sending_is_not_told_to_send() {
    let w = World::new();
    let address = serve(&w).await;
    let request = "POST /mcp\ncontent-length: 10\nexpect: 100-continue";
    let mut client = Client::start(address, request).await;
    assert!(client.answer().await.starts_with("HTTP/1.1 401 "));
    assert!(client.closed().await < SOON);
}
