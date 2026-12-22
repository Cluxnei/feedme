//! Files on cards and pages: who may, how much, what comes back out, and that a backup has them.

mod common;

use std::io::Cursor;
use std::process::Command;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, TestAgent, World, text};
use feedme::page::PageRequest;
use feedme::service::attachments::{self, Attachment, Owner, Upload};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::events::{self, Filter};
use feedme::service::{Actor, Role, agents, auth, search, tokens, wiki};
use feedme::{App, Config, Result};
use http_body_util::BodyExt;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};

/// An image that does not compress to nothing.
fn picture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let image = RgbImage::from_fn(width, height, |x, y| {
        Rgb([(x * 7) as u8, (y * 13) as u8, (x * y) as u8])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::from(image)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

fn png() -> Vec<u8> {
    picture(40, 30, ImageFormat::Png)
}

fn card(w: &World, slug: &str) -> Owner {
    let new = NewCard {
        title: "Login".into(),
        ..NewCard::default()
    };
    Owner::Card(cards::create(&w.app, &w.root, slug, new).unwrap().key)
}

fn page(w: &World, slug: &str) -> Owner {
    let new = wiki::NewPage {
        title: "Guia".into(),
        ..wiki::NewPage::default()
    };
    Owner::Page(wiki::create(&w.app, &w.root, slug, new).unwrap().slug)
}

fn attach(app: &App, actor: &Actor, owner: &Owner, name: &str, bytes: &[u8]) -> Result<Attachment> {
    let upload = Upload::new(name, bytes.to_vec())?;
    attachments::attach(app, actor, "casa", owner, &upload)
}

fn code<T>(result: Result<T>) -> &'static str {
    result.map_or_else(|error| error.code(), |_| "ok")
}

fn verbs(w: &World) -> Vec<String> {
    let all = PageRequest::default();
    let list = events::list(&w.app, &w.root, "casa", &Filter::default(), &all).unwrap();
    list.items.into_iter().map(|event| event.verb).collect()
}

#[test]
fn members_attach_and_remove_whoever_holds_the_card_and_viewers_read() {
    let w = World::new();
    let holder = w.agent("casa", "holder", Role::Member).actor;
    let other = w.agent("casa", "other", Role::Member).actor;
    for owner in [card(&w, "casa"), page(&w, "casa")] {
        if let Owner::Card(key) = &owner {
            let request = ClaimRequest {
                card: Some(key.clone()),
                ..ClaimRequest::default()
            };
            claims::claim(&w.app, &holder, "casa", request).unwrap();
        }
        let file = attach(&w.app, &other, &owner, "a.png", &png())
            .unwrap()
            .file;
        for (actor, reads, writes) in [
            (&w.root, "ok", "ok"),
            (&w.ana, "ok", "ok"),
            (&w.rui, "ok", "forbidden"),
            (&w.outsider, "not_found", "not_found"),
        ] {
            let app = &w.app;
            let all = PageRequest::default();
            assert_eq!(code(attachments::get(app, actor, "casa", &file.id)), reads);
            assert_eq!(
                code(attachments::content(app, actor, "casa", &file.id)),
                reads
            );
            assert_eq!(
                code(attachments::chunk(app, actor, "casa", &file.id, 0)),
                reads
            );
            assert_eq!(
                code(attachments::list(app, actor, "casa", Some(&owner), &all)),
                reads
            );
            assert_eq!(
                code(attachments::list(app, actor, "casa", None, &all)),
                reads
            );
            assert_eq!(
                code(attachments::check(app, actor, "casa", &owner, 1)),
                writes
            );
            let mine = attach(app, actor, &owner, &format!("{actor:?}.png"), &png());
            match mine {
                Ok(mine) => {
                    assert_eq!(writes, "ok");
                    attachments::remove(app, actor, "casa", &mine.file.id).unwrap();
                }
                Err(error) => {
                    assert_eq!(error.code(), writes);
                    assert_eq!(
                        code(attachments::remove(app, actor, "casa", &file.id)),
                        writes
                    );
                }
            }
        }
    }
}

#[test]
fn another_workspace_cannot_reach_or_mention_a_file() {
    let w = World::new();
    let (here, there) = (card(&w, "casa"), card(&w, "loja"));
    let file = attach(&w.app, &w.ana, &here, "a.png", &png()).unwrap().file;
    // Root is in both, so only the workspace that is asked keeps them apart.
    let root = &w.root;
    assert_eq!(
        code(attachments::get(&w.app, root, "loja", &file.id)),
        "not_found"
    );
    assert_eq!(
        code(attachments::content(&w.app, root, "loja", &file.id)),
        "not_found"
    );
    assert_eq!(
        code(attachments::chunk(&w.app, root, "loja", &file.id, 0)),
        "not_found"
    );
    assert_eq!(
        code(attachments::thumbnail(&w.app, root, "loja", &file.id)),
        "not_found"
    );
    assert_eq!(
        code(attachments::remove(&w.app, root, "loja", &file.id)),
        "not_found"
    );
    let all = PageRequest::default();
    let listed = attachments::list(&w.app, root, "loja", Some(&there), &all).unwrap();
    assert!(listed.items.is_empty());
    let text = format!("![a](attachment:{0}) [b](attachment:{0})", file.id);
    let mentioned = |slug| attachments::mentioned(&w.app, root, slug, &text).unwrap();
    assert_eq!((mentioned("casa").len(), mentioned("loja").len()), (1, 0));
    let found = search::search(&w.app, root, "loja", "a", Some("attachment"), &all).unwrap();
    assert!(found.items.is_empty());
}

#[test]
fn changes_are_events_and_names_are_found() {
    let w = World::new();
    let owner = card(&w, "casa");
    let app = &w.app;
    let find = |words: &str| {
        let all = PageRequest::default();
        let found = search::search(app, &w.rui, "casa", words, Some("attachment"), &all).unwrap();
        found.items.len()
    };
    let first = attach(app, &w.ana, &owner, "erro no login.png", &png()).unwrap();
    assert_eq!(first.author.name, "ana");
    let before = verbs(&w);
    assert_eq!(before[0], "file_attached");
    // Sent again, as after a lost connection: the same one, and nothing happened.
    let again = attach(app, &w.ana, &owner, "erro no login.png", &png()).unwrap();
    assert_eq!((again.file.id, verbs(&w)), (first.file.id.clone(), before));
    let second = attach(app, &w.ana, &owner, "other.png", &png()).unwrap();
    assert_ne!(second.file.id, first.file.id);
    assert_eq!((find("login"), find("login.png")), (1, 1));

    let Owner::Card(key) = &owner else {
        unreachable!()
    };
    let card = cards::get(app, &w.rui, "casa", key).unwrap();
    let names: Vec<&str> = card.attachments.iter().map(|file| &*file.name).collect();
    assert_eq!(names, ["erro no login.png", "other.png"]);
    assert_eq!(card.version, 1);

    attachments::remove(app, &w.ana, "casa", &first.file.id).unwrap();
    assert_eq!(verbs(&w)[0], "file_removed");
    assert_eq!(find("login"), 0);
    assert_eq!(
        code(attachments::remove(app, &w.ana, "casa", &first.file.id)),
        "not_found"
    );
    attachments::remove(app, &w.ana, "casa", &second.file.id).unwrap();
    for table in ["attachments", "attachment_chunks", "attachment_thumbnails"] {
        assert_eq!(
            w.count(&format!("SELECT count(*) FROM {table}")),
            0,
            "{table}"
        );
    }
}

#[test]
fn a_removed_file_leaves_no_trace_in_the_database() {
    let w = World::new();
    let owner = card(&w, "casa");
    let secret = b"a password that was pasted by mistake ".repeat(3000);
    let file = attach(&w.app, &w.ana, &owner, "a.txt", &secret)
        .unwrap()
        .file;
    let traces = || {
        w.raw()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        let bytes = std::fs::read(w.dir.path().join("test.db")).unwrap();
        bytes
            .windows(20)
            .filter(|part| part == &&secret[..20])
            .count()
    };
    assert!(traces() > 100);
    attachments::remove(&w.app, &w.ana, "casa", &file.id).unwrap();
    assert_eq!(traces(), 0);
}

#[test]
fn an_archived_page_takes_no_change_and_is_not_found() {
    let w = World::new();
    let owner = page(&w, "casa");
    let Owner::Page(slug) = &owner else {
        unreachable!()
    };
    let app = &w.app;
    let file = attach(app, &w.ana, &owner, "planta.png", &png())
        .unwrap()
        .file;
    let find = || {
        let all = PageRequest::default();
        search::search(app, &w.ana, "casa", "planta", None, &all)
            .unwrap()
            .items
            .len()
    };
    assert_eq!(find(), 1);
    wiki::archive(app, &w.ana, "casa", slug).unwrap();
    assert_eq!(find(), 0);
    assert_eq!(
        code(attach(app, &w.ana, &owner, "b.png", &png())),
        "conflict"
    );
    assert_eq!(
        code(attachments::remove(app, &w.ana, "casa", &file.id)),
        "conflict"
    );
    assert_eq!(
        code(attachments::content(app, &w.rui, "casa", &file.id)),
        "ok"
    );
    wiki::unarchive(app, &w.ana, "casa", slug).unwrap();
    assert_eq!(find(), 1);
    attachments::remove(app, &w.ana, "casa", &file.id).unwrap();
}

const MB: u64 = 1024 * 1024;

/// The same database, with other limits.
fn limited(w: &World, max_file: u64, max_files_total: u64) -> App {
    App::open(Config {
        max_file,
        max_files_total,
        ..Config::new(w.dir.path().join("test.db"))
    })
    .unwrap()
}

#[test]
fn uploads_at_once_never_pass_the_limit_of_the_workspace() {
    let w = World::new();
    let app = limited(&w, MB, 4 * MB);
    let owners = [card(&w, "casa"), page(&w, "casa")];
    let results: Vec<&str> = std::thread::scope(|scope| {
        let upload = |n: usize| {
            let (app, w, owner) = (&app, &w, &owners[n % 2]);
            scope.spawn(move || {
                let bytes = vec![n as u8 + 1; 700 * 1024];
                code(attach(app, &w.ana, owner, &format!("{n}.bin"), &bytes))
            })
        };
        let threads: Vec<_> = (0..12).map(upload).collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect()
    });
    let count = |code: &str| results.iter().filter(|result| **result == code).count();
    // Five of 700 KB fit in 4 MB.
    assert_eq!(
        (count("ok"), count("workspace_full")),
        (5, 7),
        "{results:?}"
    );
    let error = attach(&app, &w.ana, &owners[0], "x", &vec![9; 700 * 1024])
        .err()
        .unwrap();
    assert!(error.to_string().contains("3.4 of the 4 MB"), "{error}");
    // The other workspace has room of its own, and room comes back.
    let upload = Upload::new("x", vec![9; 700 * 1024]).unwrap();
    attachments::attach(&app, &w.root, "loja", &card(&w, "loja"), &upload).unwrap();
    let all = PageRequest::default();
    let list = attachments::list(&app, &w.ana, "casa", None, &all).unwrap();
    attachments::remove(&app, &w.ana, "casa", &list.items[0].file.id).unwrap();
    attachments::attach(&app, &w.ana, "casa", &owners[0], &upload).unwrap();
}

#[test]
fn a_card_holds_a_hundred_files() {
    let w = World::new();
    let owner = card(&w, "casa");
    for n in 0..100 {
        attach(&w.app, &w.ana, &owner, &format!("{n}.txt"), b"x").unwrap();
    }
    assert_eq!(
        code(attach(&w.app, &w.ana, &owner, "more.txt", b"x")),
        "conflict"
    );
}

// ---- Over HTTP ----

struct Http<'w> {
    w: &'w World,
    router: axum::Router,
    bot: TestAgent,
}

impl<'w> Http<'w> {
    fn new(w: &'w World, app: &App) -> Self {
        Self {
            w,
            router: feedme::http::router(app.clone()),
            bot: w.agent("casa", "bot", Role::Member),
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        extra: &[(&str, &str)],
        body: Body,
    ) -> Response<Body> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1/workspaces/casa{path}"))
            .header(header::AUTHORIZATION, format!("Bearer {}", self.bot.token));
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let request = request.body(body).unwrap();
        tower::ServiceExt::oneshot(self.router.clone(), request)
            .await
            .unwrap()
    }

    async fn attach(&self, name: &str, bytes: &[u8]) -> (StatusCode, Value) {
        let path = format!("/cards/CAS-1/attachments?name={name}");
        // What the client says it is, which nobody should believe.
        let lie = [("content-type", "image/png")];
        let answer = self
            .send("POST", &path, &lie, Body::from(bytes.to_vec()))
            .await;
        let status = answer.status();
        (status, serde_json::from_str(&text(answer).await).unwrap())
    }
}

async fn bytes(response: Response<Body>) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

#[tokio::test]
async fn hostile_files_come_back_harmless() {
    let w = World::new();
    card(&w, "casa");
    let http = Http::new(&w, &w.app);
    let page = b"<!doctype html><script>alert(document.cookie)</script>";
    let mut polyglot = png();
    polyglot.extend(page);
    for (name, sent, kind, shown) in [
        ("a.png", &page[..], "text/plain", false),
        (
            "a.svg",
            b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>",
            "text/plain",
            false,
        ),
        ("a.html", b"%PDF-1.7 <script>", "application/pdf", false),
        ("a.html", &polyglot, "image/png", true),
    ] {
        let (status, file) = http.attach(name, sent).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(file["type"], kind);
        assert_eq!(file["width"].is_number(), shown);
        let path = format!("/attachments/{}/content", file["id"].as_str().unwrap());
        let got = http.send("GET", &path, &[], Body::empty()).await;
        let header = |name: &str| got.headers()[name].to_str().unwrap().to_owned();
        assert_eq!(header("x-content-type-options"), "nosniff");
        let policy = header("content-security-policy");
        assert!(
            policy.contains("default-src 'none'") && policy.contains("sandbox"),
            "{policy}"
        );
        assert!(
            !policy.contains("script-src") && !policy.contains("allow-"),
            "{policy}"
        );
        assert_eq!(header("cache-control"), "private, no-cache");
        assert_eq!(header("cross-origin-resource-policy"), "same-origin");
        if shown {
            assert_eq!(header("content-type"), "image/png");
            assert!(header("content-disposition").starts_with("inline"));
            // What was hidden behind the image is gone.
            assert_eq!(bytes(got).await, png());
        } else {
            assert_eq!(header("content-type"), "application/octet-stream");
            assert!(header("content-disposition").starts_with("attachment"));
            assert_eq!(bytes(got).await, sent);
        }
    }

    let mut huge = png();
    huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    let (status, error) = http.attach("huge.png", &huge).await;
    assert_eq!(
        (status, &error["error"]["code"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("invalid"))
    );
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("65536x65536"),
        "{error}"
    );

    for (name, kept) in [
        ("..%2F..%2Fetc%2Fpasswd", "passwd"),
        ("C:%5Ca%5Cb.txt", "b.txt"),
        ("a%0D%0ASet-Cookie:x%00%1B.txt", "aSet-Cookie:x.txt"),
        ("%2E%2E", "file"),
        ("a%22;x=%C3%A9.txt", "a\";x=é.txt"),
    ] {
        let (_, file) = http.attach(name, name.as_bytes()).await;
        assert_eq!(file["name"], kept);
        let path = format!("/attachments/{}/content", file["id"].as_str().unwrap());
        let got = http.send("GET", &path, &[], Body::empty()).await;
        assert_eq!(got.status(), StatusCode::OK);
        assert!(!got.headers().contains_key("set-cookie"));
    }
    let nameless = http
        .send("POST", "/cards/CAS-1/attachments", &[], Body::from("x"))
        .await;
    assert_eq!(nameless.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        http.attach("a", b"").await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn a_download_can_be_resumed_and_kept() {
    let w = World::new();
    card(&w, "casa");
    let http = Http::new(&w, &w.app);
    // Over several pieces, none like another.
    let whole: Vec<u8> = (0..700_001u32)
        .flat_map(|n| [(n % 251) as u8, (n / 251) as u8])
        .collect();
    let (_, file) = http.attach("a.bin", &whole).await;
    assert_eq!(file["size"], whole.len());
    let path = format!("/attachments/{}/content", file["id"].as_str().unwrap());
    let got = http.send("GET", &path, &[], Body::empty()).await;
    assert_eq!(got.headers()["content-length"], whole.len().to_string());
    let etag = got.headers()["etag"].to_str().unwrap().to_owned();
    assert_eq!(etag, format!("\"{}\"", file["sha256"].as_str().unwrap()));
    assert_eq!(bytes(got).await, whole);

    let size = whole.len();
    let piece = attachments::CHUNK;
    for (first, last) in [
        (0, 0),
        (5, 99),
        (piece - 1, piece),
        (piece, 3 * piece + 7),
        (size - 1, size - 1),
    ] {
        let range = format!("bytes={first}-{last}");
        let got = http
            .send(
                "GET",
                &path,
                &[("range", &range), ("if-range", &etag)],
                Body::empty(),
            )
            .await;
        assert_eq!(got.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            got.headers()["content-range"],
            format!("bytes {first}-{last}/{size}")
        );
        assert_eq!(bytes(got).await, whole[first..=last]);
    }
    let beyond = format!("bytes={size}-");
    let got = http
        .send("GET", &path, &[("range", &beyond)], Body::empty())
        .await;
    assert_eq!(got.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(got.headers()["content-range"], format!("bytes */{size}"));
    let changed = [("range", "bytes=0-3"), ("if-range", "\"other\"")];
    let got = http.send("GET", &path, &changed, Body::empty()).await;
    assert_eq!(got.status(), StatusCode::OK);
    let got = http
        .send("GET", &path, &[("if-none-match", &etag)], Body::empty())
        .await;
    assert_eq!(got.status(), StatusCode::NOT_MODIFIED);
    assert!(bytes(got).await.is_empty());
    let got = http.send("HEAD", &path, &[], Body::empty()).await;
    assert_eq!(got.headers()["content-length"], size.to_string());

    // Kept or not, it takes access to be told so.
    agents::deactivate(&w.app, &w.root, "casa", "bot").unwrap();
    let got = http
        .send("GET", &path, &[("if-none-match", &etag)], Body::empty())
        .await;
    assert_eq!(got.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_api_lists_and_removes_and_says_what_is_too_much() {
    let w = World::new();
    let app = limited(&w, MB, 2 * MB);
    card(&w, "casa");
    page(&w, "casa");
    let http = Http::new(&w, &app);
    let get = async |path: &str| -> Value {
        let answer = http.send("GET", path, &[], Body::empty()).await;
        serde_json::from_str(&text(answer).await).unwrap()
    };
    let (_, file) = http.attach("a.png", &png()).await;
    let id = file["id"].as_str().unwrap();
    assert_eq!((&file["card"], file.get("page")), (&json!("CAS-1"), None));
    let on_page = http
        .send(
            "POST",
            "/pages/guia/attachments?name=b.txt",
            &[],
            Body::from("b"),
        )
        .await;
    assert_eq!(on_page.status(), StatusCode::CREATED);
    assert_eq!(
        get("/attachments").await["items"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        get("/cards/CAS-1/attachments").await["items"],
        json!([file])
    );
    assert_eq!(
        get("/pages/guia/attachments").await["items"][0]["page"],
        "guia"
    );
    assert_eq!(get(&format!("/attachments/{id}")).await, file);
    let on_card = &get("/cards/CAS-1").await["attachments"][0];
    let expected = json!({
        "id": id, "name": "a.png", "type": "image/png", "size": file["size"], "width": 40, "height": 30,
    });
    assert_eq!(on_card, &expected);
    assert_eq!(get("/pages/guia").await["attachments"][0]["name"], "b.txt");

    // By what it says it has, before it is read; and by what it has, if it does not say.
    let large = vec![b'x'; MB as usize + 1];
    let path = "/cards/CAS-1/attachments?name=large";
    let said = [("content-length", "1048577")];
    let unread = Body::from_stream(futures_util::stream::pending::<
        Result<Vec<u8>, std::io::Error>,
    >());
    let pieces: Vec<Result<Vec<u8>, std::io::Error>> = large
        .chunks(65536)
        .map(|piece| Ok(piece.to_vec()))
        .collect();
    let silent = Body::from_stream(futures_util::stream::iter(pieces));
    for (headers, body) in [(&said[..], unread), (&[], silent)] {
        let refused = http.send("POST", path, headers, body).await;
        assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let error: Value = serde_json::from_str(&text(refused).await).unwrap();
        assert_eq!(error["error"]["code"], "too_large");
        assert_eq!(error["error"]["message"], "a file can have at most 1 MB");
    }
    assert_eq!(
        http.attach("1", &large[..1_000_000]).await.0,
        StatusCode::CREATED
    );
    assert_eq!(
        http.attach("2", &large[..1_000_000]).await.0,
        StatusCode::CREATED
    );
    let (status, error) = http.attach("3", &large[..1_000_000]).await;
    assert_eq!(
        (status, &error["error"]["code"]),
        (StatusCode::CONFLICT, &json!("workspace_full"))
    );

    let path = format!("/attachments/{id}");
    let removed = http.send("DELETE", &path, &[], Body::empty()).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let gone = http
        .send("GET", &format!("{path}/content"), &[], Body::empty())
        .await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    let elsewhere = tokens::create(
        &w.app,
        &w.root,
        "loja",
        {
            agents::create(&w.app, &w.root, "loja", "vizinho", Role::Admin).unwrap();
            "vizinho"
        },
        "t",
    )
    .unwrap()
    .secret;
    let id = get("/attachments").await["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for ws in ["casa", "loja"] {
        for end in ["", "/content"] {
            let path = format!("/workspaces/{ws}/attachments/{id}{end}");
            assert_eq!(
                http.w.api(&elsewhere, "GET", &path, None).await.0,
                StatusCode::NOT_FOUND
            );
        }
    }
}

// ---- In the browser ----

fn session(w: &World, name: &str) -> String {
    format!(
        "feedme_session={}",
        auth::log_in(&w.app, name, PASSWORD, "test").unwrap()
    )
}

async fn browse(w: &World, cookie: &str, path: &str) -> Response<Body> {
    let request = Request::get(path)
        .header("cookie", cookie)
        .body(Body::empty());
    w.send(request.unwrap()).await
}

fn part(name: &str, file: Option<&str>, content: &[u8]) -> Vec<u8> {
    let file = file.map_or(String::new(), |file| {
        format!("; filename=\"{file}\"\r\nContent-Type: image/png")
    });
    let head = format!("--limit\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\r\n");
    [head.as_bytes(), content, b"\r\n"].concat()
}

async fn comment(w: &World, cookie: &str, parts: &[Vec<u8>]) -> Response<Body> {
    let body = [parts.concat(), b"--limit--\r\n".to_vec()].concat();
    let request = Request::post("/w/casa/cards/CAS-1")
        .header("cookie", cookie)
        .header("content-type", "multipart/form-data; boundary=limit")
        .body(Body::from(body));
    w.send(request.unwrap()).await
}

#[tokio::test]
async fn people_comment_with_images() {
    let w = World::new();
    card(&w, "casa");
    let ana = session(&w, "ana");
    let html = text(browse(&w, &ana, "/w/casa/cards/CAS-1").await).await;
    assert!(html.contains("enctype=\"multipart/form-data\""));
    let (_, rest) = html.split_once("name=\"csrf\" value=\"").unwrap();
    let csrf = part("csrf", None, rest.split('"').next().unwrap().as_bytes());

    let photo = picture(900, 600, ImageFormat::Jpeg);
    let sent = [
        csrf.clone(),
        part("body", None, b"Olha:\r\nassim"),
        part("images", Some("Tela [1]_.jpg"), &photo),
        part("images", Some("b.png"), &png()),
    ];
    let posted = comment(&w, &ana, &sent).await;
    assert_eq!(posted.status(), StatusCode::SEE_OTHER);
    let files = attachments::list(&w.app, &w.rui, "casa", None, &PageRequest::default()).unwrap();
    let [small, large] = &files.items[..] else {
        panic!("{files:?}")
    };
    let (small, large) = (&small.file, &large.file);
    let html = text(browse(&w, &ana, "/w/casa/cards/CAS-1/content").await).await;
    let comment_html = html.split_once("id=\"comment-").unwrap().1;
    for file in [small, large] {
        let shown = format!("src=\"/w/casa/files/{}\"", file.id);
        assert!(comment_html.contains(&shown), "{comment_html}");
    }
    assert!(
        comment_html.contains("alt=\"Tela [1]_.jpg\""),
        "{comment_html}"
    );
    // In the row, the large one by its small copy, and the small one as it is.
    let row = html.split_once("id=\"comment-").unwrap().0;
    assert!(
        row.contains(&format!("src=\"/w/casa/files/{}/thumbnail\"", large.id)),
        "{row}"
    );
    assert!(
        row.contains(&format!("src=\"/w/casa/files/{}\"", small.id)),
        "{row}"
    );
    let thumbnail = format!("/w/casa/files/{}/thumbnail", large.id);
    let got = browse(&w, &session(&w, "rui"), &thumbnail).await;
    assert_eq!(got.headers()["content-type"], "image/jpeg");
    assert!(
        got.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("sandbox")
    );
    assert!(bytes(got).await.len() < photo.len());

    // An image alone is a comment. All of it is refused, or none.
    let alone = [
        csrf.clone(),
        part("body", None, b""),
        part("images", Some("c.png"), &picture(9, 9, ImageFormat::Png)),
    ];
    assert_eq!(
        comment(&w, &ana, &alone).await.status(),
        StatusCode::SEE_OTHER
    );
    let nothing = [
        csrf.clone(),
        part("body", None, b" "),
        part("images", Some(""), b""),
    ];
    assert_eq!(
        comment(&w, &ana, &nothing).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let before = w.count("SELECT count(*) FROM attachments");
    let image = part("images", Some("d.png"), &picture(8, 8, ImageFormat::Png));
    for (parts, status) in [
        (
            vec![part("csrf", None, b"x"), image.clone()],
            StatusCode::FORBIDDEN,
        ),
        (vec![image.clone(), csrf.clone()], StatusCode::FORBIDDEN),
        (
            vec![
                csrf.clone(),
                image.clone(),
                part("images", Some("d.png"), b"<html>"),
            ],
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            vec![
                csrf.clone(),
                part("images", Some("d"), &vec![1; 10 * MB as usize + 1]),
            ],
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        assert_eq!(comment(&w, &ana, &parts).await.status(), status);
    }
    let viewer = session(&w, "rui");
    let html = text(browse(&w, &viewer, "/w/casa/board").await).await;
    let (_, rest) = html.split_once("name=\"csrf\" value=\"").unwrap();
    let theirs = part("csrf", None, rest.split('"').next().unwrap().as_bytes());
    let refused = comment(&w, &viewer, &[theirs, image]).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.count("SELECT count(*) FROM attachments"), before);
    assert_eq!(w.count("SELECT count(*) FROM card_comments"), 2);
}

#[tokio::test]
async fn a_file_is_only_for_who_is_in_the_workspace() {
    let w = World::new();
    let owner = page(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Png);
    let file = attach(&w.app, &w.ana, &owner, "a.png", &photo)
        .unwrap()
        .file;
    let path = format!("/w/casa/files/{}", file.id);
    let place = browse(&w, &session(&w, "rui"), &format!("{path}/place")).await;
    assert_eq!(
        place.headers()["location"],
        format!("/w/casa/pages/guia#file-{}", file.id)
    );
    for end in ["", "/thumbnail", "/place"] {
        let path = format!("{path}{end}");
        assert!(
            !browse(&w, &session(&w, "rui"), &path)
                .await
                .status()
                .is_client_error()
        );
        assert_eq!(
            browse(&w, &session(&w, "outsider"), &path).await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(browse(&w, "", &path).await.status(), StatusCode::SEE_OTHER);
        let elsewhere = path.replace("casa", "loja");
        assert_eq!(
            browse(&w, &session(&w, "root"), &elsewhere).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let html = text(browse(&w, &session(&w, "rui"), "/w/casa/pages/guia").await).await;
    assert!(html.contains(&format!("id=\"file-{}\"", file.id)));
    assert!(html.contains("<dialog class=\"viewer\""));
}

// ---- Backups ----

/// deploy/bin/sqlite-tool.py as feedme-ctl runs it, but on this folder instead of the volume.
fn sqlite_tool(data: &std::path::Path, arguments: &[&str], input: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let tool = concat!(env!("CARGO_MANIFEST_DIR"), "/deploy/bin/sqlite-tool.py");
    let tool = std::fs::read_to_string(tool).unwrap();
    let here = tool.replace(
        "DATA = \"/data\"",
        &format!("DATA = {:?}", data.to_str().unwrap()),
    );
    assert_ne!(here, tool);
    let mut child = Command::new("python3")
        .args(["-c", &here])
        .args(arguments)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{arguments:?}");
    output.stdout
}

#[test]
fn todays_backup_and_restore_bring_the_files_back() {
    let w = World::new();
    let owner = card(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Jpeg);
    let kept = attach(&w.app, &w.ana, &owner, "a.jpg", &photo).unwrap();
    let removed = attach(&w.app, &w.ana, &owner, "b.bin", &[7; 600_000]).unwrap();
    // Under the name that the tool knows, in a folder like the volume, with feedme running on it.
    let data = w.dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let live = data.join("feedme.db");
    w.raw()
        .execute("VACUUM INTO ?1", [live.to_str().unwrap()])
        .unwrap();
    let app = App::open(Config::new(&live)).unwrap();
    let backup = sqlite_tool(&data, &["backup", "feedme.db"], b"");

    for id in [&kept.file.id, &removed.file.id] {
        attachments::remove(&app, &w.ana, "casa", id).unwrap();
    }
    let later = attach(&app, &w.ana, &owner, "later.bin", b"later").unwrap();
    // What the removed files leave behind compresses to nothing.
    let empty = sqlite_tool(&data, &["backup", "feedme.db"], b"");
    assert!(
        empty.len() + photo.len() < backup.len(),
        "{} {}",
        empty.len(),
        backup.len()
    );

    drop(app);
    sqlite_tool(&data, &["receive"], &backup);
    sqlite_tool(&data, &["swap", "incoming.db"], b"");
    let app = App::open(Config::new(&live)).unwrap();
    let content = |id: &str| attachments::content(&app, &w.ana, "casa", id);
    let before = attachments::content(&w.app, &w.ana, "casa", &kept.file.id).unwrap();
    assert_eq!(content(&kept.file.id).unwrap(), before);
    assert_eq!(content(&removed.file.id).unwrap(), [7; 600_000]);
    assert_eq!(code(content(&later.file.id)), "not_found");
    assert!(attachments::thumbnail(&app, &w.ana, "casa", &kept.file.id).is_ok());
}
