//! Files on cards and pages: who may, how much, what comes back out, and that a backup has them.

mod common;

use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
#[cfg(unix)]
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, TestAgent, World, text};
use feedme::page::PageRequest;
use feedme::service::attachments::cleaning::{self, Copied};
use feedme::service::attachments::{self, Attachment, Owner, Upload};
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::comments;
use feedme::service::events::{self, Filter};
use feedme::service::{Actor, Role, agents, auth, members, search, tokens, wiki, workspaces};
use feedme::store::{S3, StorageConfig, StoreError};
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
                code(attachments::content(app, actor, "casa", &file.id, None)),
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
        code(attachments::content(&w.app, root, "loja", &file.id, None)),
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
    assert_eq!(w.count("SELECT count(*) FROM attachments"), 0);
}

/// The names of what is in the store for a workspace, as ids.
fn objects(app: &App, workspace: &str) -> Vec<String> {
    let id = workspaces::get(app, &Actor::System, workspace)
        .unwrap()
        .workspace
        .id;
    let mut keys: Vec<String> = app
        .store()
        .list(&id)
        .unwrap()
        .into_iter()
        .map(|object| object.key)
        .collect();
    for key in &keys {
        assert!(key.starts_with(&format!("{id}/")), "{key}");
        assert!(
            key.bytes()
                .all(|b| b.is_ascii_hexdigit() || b"-/thumbnail".contains(&b)),
            "{key}"
        );
    }
    keys.sort();
    keys.into_iter()
        .map(|key| key[id.len() + 1..].to_owned())
        .collect()
}

fn age_removed_files(w: &World, days: i64) {
    let sql = "UPDATE unattached_files
               SET delete_after = delete_after - ?1, uploading = uploading - ?1";
    w.execute(sql, [days * 24 * 60 * 60 * 1000]).unwrap();
}

#[test]
fn the_bytes_of_a_removed_file_go_a_month_later() {
    let w = World::new();
    let app = &w.app;
    let owner = card(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Jpeg);
    let file = attach(app, &w.ana, &owner, "senha do wifi.jpg", &photo)
        .unwrap()
        .file;
    let both = [file.id.clone(), format!("{}-thumbnail", file.id)];
    assert_eq!(objects(app, "casa"), both);
    attachments::remove(app, &w.ana, "casa", &file.id).unwrap();
    // Nobody reaches it from that moment on.
    assert_eq!(
        code(attachments::content(app, &w.root, "casa", &file.id, None)),
        "not_found"
    );
    assert_eq!(cleaning::delete_due(app, false).unwrap(), 0);
    age_removed_files(&w, 29);
    assert_eq!(cleaning::delete_due(app, false).unwrap(), 0);
    assert_eq!(objects(app, "casa"), both);
    age_removed_files(&w, 1);
    assert_eq!(cleaning::delete_due(app, false).unwrap(), 1);
    assert!(objects(app, "casa").is_empty());
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 0);

    // Or at once, if whoever runs the server says so.
    let file = attach(app, &w.ana, &owner, "a.txt", b"x").unwrap().file;
    attachments::remove(app, &w.ana, "casa", &file.id).unwrap();
    assert_eq!(cleaning::delete_due(app, true).unwrap(), 1);
    assert!(objects(app, "casa").is_empty());
}

#[test]
fn what_nothing_refers_to_is_deleted_only_after_as_long() {
    let w = World::new();
    let app = &w.app;
    let owner = card(&w, "casa");
    let kept = attach(
        app,
        &w.ana,
        &owner,
        "a.png",
        &picture(900, 600, ImageFormat::Png),
    )
    .unwrap();
    // As a restored database would be: it does not know of a file, or has it again.
    let unknown = attach(app, &w.ana, &owner, "b.txt", b"b").unwrap().file.id;
    let raw = w.raw_of("casa");
    raw.execute("DELETE FROM attachments WHERE id = ?1", [&unknown])
        .unwrap();
    raw.execute(
        "INSERT INTO unattached_files SELECT id, project_id, size, 1, NULL FROM attachments WHERE id = ?1",
        [&kept.file.id],
    )
    .unwrap();
    // It could be an upload that is about to get its row.
    assert_eq!(cleaning::find_orphans(app).unwrap(), 0);
    if let StorageConfig::Directory(root) = &app.config().storage {
        let id = workspaces::get(app, &Actor::System, "casa")
            .unwrap()
            .workspace
            .id;
        let old = SystemTime::now() - Duration::from_secs(400 * 24 * 60 * 60);
        for name in [&unknown, &kept.file.id] {
            let file = std::fs::File::options()
                .write(true)
                .open(root.join(&id).join(name));
            file.unwrap().set_modified(old).unwrap();
        }
        assert_eq!(cleaning::find_orphans(app).unwrap(), 1);
        assert_eq!(cleaning::find_orphans(app).unwrap(), 0);
        // Found today, however old it is: undoing the restore must bring it back.
        cleaning::delete_due(app, false).unwrap();
        assert!(objects(app, "casa").contains(&unknown));
        age_removed_files(&w, 30);
        assert_eq!(cleaning::delete_due(app, false).unwrap(), 1);
        assert!(!objects(app, "casa").contains(&unknown));
    } else {
        // Nobody can make an object old there. What is due is deleted all the same.
        cleaning::delete_due(app, false).unwrap();
    }
    // The one that is attached is not deleted, whatever the queue says.
    assert_eq!(
        attachments::content(app, &w.ana, "casa", &kept.file.id, None)
            .unwrap()
            .len() as i64,
        kept.file.size
    );
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 0);
}

/// What was stored and then refused is deleted soon, with no cleaning, and by nobody who waits for an answer.
fn taken_back(w: &World) {
    let until = Instant::now() + Duration::from_secs(10);
    while w.count("SELECT count(*) FROM unattached_files") > 0 {
        assert!(Instant::now() < until, "it is still there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn what_is_refused_leaves_nothing_in_the_store() {
    let w = World::new();
    let app = &w.app;
    let owner = card(&w, "casa");
    let Owner::Card(key) = &owner else {
        unreachable!()
    };
    let upload = |bytes: &[u8]| Upload::new("a.png", bytes.to_vec()).unwrap();
    let (good, bad) = (upload(&png()), upload(b"text"));
    let comment = |body: &str, images: &[Upload]| {
        code(comments::create_from_form(
            app,
            &w.ana,
            "casa",
            key,
            body.into(),
            images,
        ))
    };
    let long = "x".repeat(19_990);
    assert_eq!(comment("a", &[good, bad]), "invalid");
    // Refused in the transaction, with the image already in the store.
    assert_eq!(comment(&long, &[upload(&png())]), "invalid");
    assert_eq!(comment("a", &[]), "ok");
    assert_eq!(
        code(attach(app, &w.rui, &owner, "a.png", &png())),
        "forbidden"
    );
    taken_back(&w);
    assert!(objects(app, "casa").is_empty());
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 0);
    // The same image twice in a comment is one file.
    assert_eq!(comment("a", &[upload(&png()), upload(&png())]), "ok");
    taken_back(&w);
    assert_eq!(objects(app, "casa").len(), 1);
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 0);
}

#[test]
fn an_upload_is_known_before_its_bytes_are_stored() {
    let w = World::new();
    let app = &w.app;
    // The row cannot be written, as if feedme had been killed there.
    w.raw_of("casa")
        .execute_batch(
            "CREATE TRIGGER cut BEFORE INSERT ON attachments BEGIN SELECT RAISE(ABORT, 'cut'); END",
        )
        .unwrap();
    let owner = card(&w, "casa");
    assert_eq!(
        code(attach(app, &w.ana, &owner, "a.txt", b"abc")),
        "internal"
    );
    let stored = objects(app, "casa");
    assert_eq!(stored.len(), 1);
    let sql = "SELECT id FROM unattached_files WHERE size = 3 AND delete_after > unixepoch() * 1000 + 29 * 86400000";
    let known: String = w
        .raw_of("casa")
        .query_row(sql, [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, [known]);
    age_removed_files(&w, 30);
    assert_eq!(cleaning::delete_due(app, false).unwrap(), 1);
    assert!(objects(app, "casa").is_empty());
}

/// A service that nobody listens at.
fn down() -> StorageConfig {
    service("http://127.0.0.1:9".into(), S3::SILENCE)
}

fn service(endpoint: String, silence: Duration) -> StorageConfig {
    StorageConfig::S3(S3 {
        endpoint,
        region: "auto".into(),
        bucket: "files".into(),
        prefix: String::new(),
        path_style: true,
        access_key: "id".into(),
        secret_key: "secret".into(),
        silence,
    })
}

/// A service that takes every connection, and leaves it to `answer` with the request's head already read. Its address.
fn listening(answer: impl Fn(&str, &mut BufReader<TcpStream>) + Clone + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let answer = answer.clone();
            std::thread::spawn(move || {
                let mut stream = BufReader::new(stream.unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if stream.read_line(&mut head).unwrap_or(0) == 0 {
                        return;
                    }
                }
                answer(&head, &mut stream);
            });
        }
    });
    format!("http://{address}")
}

/// As a service does that has no such bucket: 404, as for an object that is not there. A listing of a bucket names none.
#[test]
fn a_bucket_that_does_not_exist_is_named() {
    let endpoint = listening(|_, stream| {
        let answer = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        stream.get_mut().write_all(answer.as_bytes()).unwrap();
    });
    let storage = service(endpoint, S3::SILENCE);
    let store = storage.open().unwrap();
    let error = store.list("casa").unwrap_err();
    assert!(error.to_string().contains("no such bucket"), "{error}");
    let error = store.get("casa/a", None).unwrap_err();
    assert!(matches!(error, StoreError::Missing), "{error}");
}

/// As a service whose container is paused does: it is there, and never says a word. Its address, the methods that it was
/// asked with, and what makes it close its connections when set.
fn hanging() -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
    let (asked, gone) = (Arc::default(), Arc::<AtomicBool>::default());
    let (seen, end) = (Arc::<Mutex<Vec<String>>>::clone(&asked), gone.clone());
    let address = listening(move |head, _| {
        let (method, _) = head.split_once(' ').unwrap();
        seen.lock().unwrap().push(method.to_owned());
        while !end.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    (address, asked, gone)
}

/// A world, the id of a file in it, and the app once the files are at `endpoint`.
fn with_files_at(endpoint: String, silence: Duration) -> (World, String, App) {
    let w = World::new();
    let owner = card(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Png);
    let file = attach(&w.app, &w.ana, &owner, "a.png", &photo).unwrap();
    let app = App::open(Config {
        storage: service(endpoint, silence),
        ..common::config(&w.dir)
    })
    .unwrap();
    (w, file.file.id, app)
}

/// Asks at once for all that needs the store: to keep a file, for a file, and for a picture made of it. What came of each,
/// and after how long.
async fn all_that_needs_the_store(
    w: &World,
    http: &Http<'_>,
    file: &str,
) -> [(StatusCode, Duration); 3] {
    let (ana, photo) = (session(w, "ana"), picture(900, 601, ImageFormat::Png));
    let start = Instant::now();
    tokio::join!(
        async { (http.attach("b.png", &photo).await.0, start.elapsed()) },
        async {
            let path = format!("/attachments/{}/content", file);
            let answer = http.send("GET", &path, &[], Body::empty()).await;
            (answer.status(), start.elapsed())
        },
        async {
            let thumbnail = format!("/w/casa/files/{}/thumbnail", file);
            let request = Request::get(thumbnail).header("cookie", &ana);
            let request = request.body(Body::empty()).unwrap();
            let answer = tower::ServiceExt::oneshot(http.router.clone(), request);
            (answer.await.unwrap().status(), start.elapsed())
        },
    )
    .into()
}

/// That it waits for one silence and no more is in the tests of `store/tcp.rs`, which have a clock of their own: here, how
/// long it took says as much about the machine.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_hangs_fails_once() {
    const SILENCE: Duration = Duration::from_secs(2);
    let (endpoint, asked, _) = hanging();
    let (w, file, app) = with_files_at(endpoint, SILENCE);
    let http = Http::new(&w, &app);
    for (status, after) in all_that_needs_the_store(&w, &http, &file).await {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(after >= SILENCE, "{after:?}");
    }
    // Nothing is asked again, nor is the store asked to take back what it never had.
    let mut asked = asked.lock().unwrap().clone();
    asked.sort();
    assert_eq!(asked, ["GET", "GET", "PUT"]);
    // It goes with the next cleaning, once the store is back.
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 1);
    assert_eq!(cleaning::delete_due(&w.app, false).unwrap(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_else_answers_while_a_store_hangs() {
    let (endpoint, asked, gone) = hanging();
    // Longer than any test takes: they end when the service goes, and not before.
    let (w, file, app) = with_files_at(endpoint, Duration::from_secs(3600));
    let http = Http::new(&w, &app);
    let waiting = all_that_needs_the_store(&w, &http, &file);
    let meanwhile = async {
        while asked.lock().unwrap().len() < 3 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answer = http.send("GET", "/cards/CAS-1", &[], Body::empty()).await;
        assert_eq!(answer.status(), StatusCode::OK);
    };
    tokio::pin!(waiting);
    tokio::select! {
        answers = &mut waiting => panic!("they did not wait: {answers:?}"),
        () = meanwhile => gone.store(true, Ordering::Relaxed),
    }
    for (status, _) in waiting.await {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[test]
fn a_large_file_on_a_slow_line_is_given_its_time() {
    const SILENCE: Duration = Duration::from_secs(1);
    const MB: usize = 1024 * 1024;
    // More than the system keeps on its way: the rest can only leave as it is read.
    const SIZE: usize = 32 * MB;
    let pause = || std::thread::sleep(Duration::from_millis(60));
    let endpoint = listening(move |head, stream| {
        if head.starts_with("PUT") {
            let mut piece = vec![0; MB];
            for _ in 0..SIZE / MB {
                stream.read_exact(&mut piece).unwrap();
                pause();
            }
            let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
            return stream.get_mut().write_all(answer).unwrap();
        }
        let answer = "HTTP/1.1 200 OK\r\ncontent-length: 30\r\n\r\n";
        stream.get_mut().write_all(answer.as_bytes()).unwrap();
        for _ in 0..30 {
            stream.get_mut().write_all(b"x").unwrap();
            pause();
        }
    });
    let w = World::new();
    let app = App::open(Config {
        storage: service(endpoint, SILENCE),
        ..common::config(&w.dir)
    })
    .unwrap();
    let start = Instant::now();
    app.store().put("a/b", &vec![7; SIZE]).unwrap();
    assert!(start.elapsed() > SILENCE, "it was not slow");
    let start = Instant::now();
    assert_eq!(app.store().get("a/b", None).unwrap(), [b'x'; 30]);
    assert!(start.elapsed() > SILENCE, "it was not slow");
}

#[tokio::test]
async fn without_the_store_only_the_files_stop() {
    let w = World::new();
    let owner = card(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Png);
    let file = attach(&w.app, &w.ana, &owner, "a.png", &photo)
        .unwrap()
        .file;
    let app = App::open(Config {
        storage: down(),
        ..common::config(&w.dir)
    })
    .unwrap();
    let http = Http::new(&w, &app);
    let path = format!("/attachments/{}/content", file.id);
    let answer = http.send("GET", &path, &[], Body::empty()).await;
    assert_eq!(answer.status(), StatusCode::SERVICE_UNAVAILABLE);
    let error: Value = serde_json::from_str(&text(answer).await).unwrap();
    assert_eq!(error["error"]["code"], "storage_unavailable");
    assert_eq!(
        http.attach("b.png", &png()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let card = http.send("GET", "/cards/CAS-1", &[], Body::empty()).await;
    assert!(text(card).await.contains("a.png"));
    let Owner::Card(key) = &owner else {
        unreachable!()
    };
    comments::create(&app, &w.ana, "casa", key, "oi".into()).unwrap();
    let images = [Upload::new("c.png", png()).unwrap()];
    let refused = comments::create_from_form(&app, &w.ana, "casa", key, "oi".into(), &images);
    assert_eq!(code(refused), "storage_unavailable");
    assert_eq!(w.count("SELECT count(*) FROM card_comments"), 1);

    // It can be removed all the same, and its bytes go when the store is back.
    attachments::remove(&app, &w.ana, "casa", &file.id).unwrap();
    assert_eq!(
        code(cleaning::delete_due(&app, true)),
        "storage_unavailable"
    );
    // With the two that were refused, whose bytes may have arrived for all one knows.
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 3);
    assert_eq!(cleaning::delete_due(&w.app, true).unwrap(), 3);
    assert!(objects(&w.app, "casa").is_empty());
}

#[test]
fn files_move_to_another_store_and_are_checked() {
    let w = World::new();
    let app = &w.app;
    let owner = card(&w, "casa");
    let photo = picture(900, 600, ImageFormat::Png);
    let photo = attach(app, &w.ana, &owner, "a.png", &photo)
        .unwrap()
        .file
        .id;
    let removed = attach(app, &w.ana, &owner, "b.txt", b"b").unwrap().file.id;
    let damaged = attach(app, &w.ana, &owner, "c.txt", b"c").unwrap().file.id;
    attachments::remove(app, &w.ana, "casa", &removed).unwrap();
    let other = StorageConfig::Directory(w.dir.path().join("elsewhere"));
    let store = other.open().unwrap();
    let copy = || cleaning::copy(app, app.store(), &*store, |_| {}).unwrap();
    let counts = |done: Copied| (done.copied, done.there, done.bad);
    assert_eq!(counts(copy()), (4, 0, vec![]));
    assert_eq!(counts(copy()), (0, 4, vec![]));
    // One that was cut short there is copied again, and one that is damaged here is told of.
    let id = workspaces::get(app, &Actor::System, "casa")
        .unwrap()
        .workspace
        .id;
    store.put(&format!("{id}/{photo}"), b"half").unwrap();
    app.store().put(&format!("{id}/{damaged}"), b"?").unwrap();
    store.delete(&format!("{id}/{damaged}")).unwrap();
    assert_eq!(counts(copy()), (1, 2, vec![damaged.clone()]));
    app.store().put(&format!("{id}/{damaged}"), b"c").unwrap();
    assert_eq!(counts(copy()), (1, 3, vec![]));

    let moved = App::open(Config {
        storage: other,
        ..common::config(&w.dir)
    })
    .unwrap();
    for id in [&photo, &damaged] {
        let content = |app: &App| attachments::content(app, &w.ana, "casa", id, None).unwrap();
        assert_eq!(content(&moved), content(app));
    }
    assert!(attachments::thumbnail(&moved, &w.ana, "casa", &photo).is_ok());
    // And back, from a store that has more than the database knows of.
    store.put(&format!("{id}/stray"), b"s").unwrap();
    let back = cleaning::copy(app, &*store, app.store(), |_| {}).unwrap();
    assert_eq!(counts(back), (0, 4, vec![]));
}

#[test]
fn files_count_in_what_is_archived_at_once() {
    let w = World::new();
    let Owner::Page(top) = page(&w, "casa") else {
        unreachable!()
    };
    let new = wiki::NewPage {
        title: "Below".into(),
        parent: Some(top.clone()),
        ..wiki::NewPage::default()
    };
    wiki::create(&w.app, &w.root, "casa", new).unwrap();
    let mut files = 0;
    let mut add = |more: i64| {
        // Rows are what it is about, and there can be 100 on a page.
        let sql = "WITH RECURSIVE n (n) AS (SELECT ?1 UNION ALL SELECT n + 1 FROM n WHERE n < ?2)
             INSERT INTO attachments (id, project_id, page_id, name, type, size, sha256, author_kind,
                                      author_id, created_at)
             SELECT 'f' || n, project_id, pages.id, 'f', 'text/plain', 1, 'x', 'user', actors.id, 1
             FROM pages, actors, n WHERE slug = 'below'";
        w.execute(sql, (files + 1, files + more)).unwrap();
        files += more;
    };
    let archive = || code(wiki::archive(&w.app, &w.root, "casa", &top));
    add(499);
    assert_eq!(archive(), "conflict");
    w.execute("DELETE FROM attachments WHERE id = 'f1'", [])
        .unwrap();
    assert_eq!(archive(), "ok");
}

#[test]
fn a_file_on_its_way_does_not_arrive_once_its_sender_was_removed() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    let bot = agents::create(&w.app, &w.ana, "casa", "bot", Role::Member).unwrap();
    let bot = Actor::agent(bot.id);
    let owner = card(&w, "casa");
    // What an upload asks before it reads the body.
    attachments::check(&w.app, &bot, "casa", &owner, 5).unwrap();
    members::remove(&w.app, &w.root, "casa", "ana").unwrap();
    for actor in [&bot, &w.ana] {
        let late = attach(&w.app, actor, &owner, "a.txt", b"hello");
        assert_eq!(code(late), "not_found");
    }
    assert!(objects(&w.app, "casa").is_empty());
}

#[test]
fn a_comment_with_images_is_found_as_its_card() {
    let w = World::new();
    let Owner::Card(key) = card(&w, "casa") else {
        unreachable!()
    };
    comments::create(&w.app, &w.ana, "casa", &key, "an ibis".into()).unwrap();
    let images = [Upload::new("heron.png", png()).unwrap()];
    let made =
        comments::create_from_form(&w.app, &w.ana, "casa", &key, "look".into(), &images).unwrap();
    let find = |words: &str| {
        let kind = Some("card");
        let found = search::search(&w.app, &w.rui, "casa", words, kind, &PageRequest::default());
        found.unwrap().items.len()
    };
    // By its text, and by the image's name, which it shows.
    assert_eq!((find("look"), find("heron")), (1, 1));
    // Not by an id, which is no word, nor by words of two comments together.
    let id = made.body.split_once("attachment:").unwrap().1;
    let id = id.split(['-', ')']).next().unwrap();
    assert_eq!((find(id), find("ibis look")), (0, 0));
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
        code(attachments::content(app, &w.rui, "casa", &file.id, None)),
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
        ..common::config(&w.dir)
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
    taken_back(&w); // Those that were stored before the room was found taken.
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
    // But not for ever: what is removed is still there for a while.
    let again = |n: u8| -> Result<()> {
        let file = attach(&app, &w.ana, &owners[0], "y", &vec![n; 500 * 1024])?.file;
        attachments::remove(&app, &w.ana, "casa", &file.id)
    };
    let results: Vec<&str> = (20..40).map(|n| code(again(n))).collect();
    let fit = results.iter().take_while(|result| **result == "ok").count();
    // 8 MB in all, of which 3.4 are attached and 0.7 were removed before.
    assert_eq!(fit, 7, "{results:?}");
    assert_eq!(results[fit], "workspace_full");
    assert!(again(50).unwrap_err().to_string().contains("30 days"));
    cleaning::delete_due(&app, true).unwrap();
    again(50).unwrap();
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
        ("a.html", &page[..], "text/html", false),
        (
            "a.svg",
            b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>",
            "image/svg+xml",
            false,
        ),
        ("a.pdf", b"%PDF-1.7 <script>", "application/pdf", false),
        ("a.png", &polyglot, "image/png", true),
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
    let whole: Vec<u8> = (0..1_800_001u32)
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
    let piece = 1024 * 1024;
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

#[tokio::test(start_paused = true)]
async fn a_body_that_only_trickles_loses_its_place() {
    let w = World::new();
    card(&w, "casa");
    let http = Http::new(&w, &w.app);
    // Never silent for long, but it would take days.
    let trickle = async_stream::stream! {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            yield Ok::<_, std::io::Error>("x");
        }
    };
    let began = tokio::time::Instant::now();
    let size = [("content-length", "6553600")];
    let path = "/cards/CAS-1/attachments?name=a";
    let refused = http
        .send("POST", path, &size, Body::from_stream(trickle))
        .await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert!(text(refused).await.contains("too slowly"));
    // At 64 KB a second it takes 100 seconds, and there are 30 to begin with.
    let took = began.elapsed().as_secs();
    assert!((125..=135).contains(&took), "{took}");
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
    let etag = got.headers()["etag"].clone();
    assert!(bytes(got).await.len() < photo.len());
    // A browser that has it is told so without a word from the store.
    let casa = workspaces::get(&w.app, &w.ana, "casa")
        .unwrap()
        .workspace
        .id;
    let object = format!("{casa}/{}-thumbnail", large.id);
    w.app.store().delete(&object).unwrap();
    let again = Request::get(&thumbnail)
        .header(header::COOKIE, session(&w, "rui"))
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty());
    assert_eq!(
        w.send(again.unwrap()).await.status(),
        StatusCode::NOT_MODIFIED
    );
    assert_eq!(
        browse(&w, &ana, &thumbnail).await.status(),
        StatusCode::NOT_FOUND
    );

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
    // Refused, it is on its page again with the reason and its text, script or no script.
    let long = "<b>é".repeat(5_001);
    let text_file = part("images", Some("a.png"), b"<html>");
    for (parts, reason, kept) in [
        (nothing.to_vec(), "Write something, or choose an image.", ""),
        (
            vec![
                csrf.clone(),
                part("body", None, long.as_bytes()),
                part("images", Some("e.png"), &png()),
            ],
            "The images you had chosen could not be kept",
            "The comment is too long",
        ),
        (
            vec![csrf.clone(), part("body", None, long.as_bytes())],
            "The comment is too long",
            "&lt;b&gt;é&lt;b&gt;é",
        ),
        (
            vec![csrf.clone(), part("body", None, b"Keep this"), text_file],
            "Choose the images again",
            ">\nKeep this</textarea>",
        ),
    ] {
        let page = text(comment(&w, &ana, &parts).await).await;
        let (_, form) = page.split_once("class=\"comment-form\"").expect("the form");
        assert!(
            form.contains(reason) && form.contains(kept),
            "{reason}: {form}"
        );
        let (_, notice) = form.split_once("role=\"status\"").unwrap();
        let (notice, _) = notice.split_once("</p>").unwrap();
        assert!(
            notice.starts_with(" hidden") || !notice.contains("session"),
            "{notice}"
        );
        assert!(form.contains("role=\"alert\""), "{form}");
    }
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

/// Two clicks on a slow network, or a form that is sent again without a script to stop it.
#[tokio::test]
async fn a_comment_sent_twice_is_posted_once() {
    let w = World::new();
    card(&w, "casa");
    let commented = || w.count("SELECT count(*) FROM events WHERE verb = 'commented'");
    let ana = session(&w, "ana");
    let (token, author) = comment_fields(&w, &ana).await;
    let sent = written(&token, &author, "Olha");
    let to = async |parts: &[Vec<u8>]| {
        let posted = comment(&w, &ana, parts).await;
        assert_eq!(posted.status(), StatusCode::SEE_OTHER);
        posted.headers()["location"].to_str().unwrap().to_owned()
    };
    let first = to(&sent).await;
    assert_eq!(to(&sent).await, first);
    assert_eq!(commented(), 1);
    assert_eq!(w.count("SELECT count(*) FROM attachments"), 1);
    // The second one's goes with the next cleaning.
    taken_back(&w);
    assert_eq!(objects(&w.app, "casa").len(), 1);

    // Another text, or another image, is another comment.
    assert_ne!(to(&sent[..3]).await, first);
    let image = part("images", Some("b.png"), &picture(9, 9, ImageFormat::Png));
    assert_ne!(to(&[&sent[..3], &[image]].concat()).await, first);
    assert_eq!(commented(), 3);
    // So is the same one from somebody else, on another card, or later.
    members::set(&w.app, &w.root, "casa", "rui", Role::Member).unwrap();
    let rui = session(&w, "rui");
    let (theirs, them) = comment_fields(&w, &rui).await;
    comment(&w, &rui, &written(&theirs, &them, "Olha")).await;
    assert_eq!(commented(), 4);
    let new = cards::NewCard {
        title: "Another".into(),
        ..Default::default()
    };
    cards::create(&w.app, &w.ana, "casa", new).unwrap();
    let form = [("csrf", &*token), ("author", &author), ("body", "Olha")];
    urlencoded(&w, "/w/casa/cards/CAS-2", &ana, &form).await;
    assert_eq!(commented(), 5);
    w.raw_of("casa")
        .execute(
            "UPDATE card_comments SET created_at = created_at - 60000",
            [],
        )
        .unwrap();
    assert_ne!(to(&sent).await, first);
    assert_eq!(commented(), 6);

    // One that was corrected meanwhile is not what was sent.
    let was = to(&[&sent[..2], &[part("body", None, b"Before")]].concat()).await;
    let id = was.split_once("#comment-").unwrap().1;
    comments::edit(&w.app, &w.ana, "casa", "CAS-1", id, "After".into()).unwrap();
    comments::edit(&w.app, &w.ana, "casa", "CAS-1", id, "Before".into()).unwrap();
    assert_ne!(
        to(&[&sent[..2], &[part("body", None, b"Before")]].concat()).await,
        was
    );
    assert_eq!(commented(), 8);

    // An agent that says the same twice means it.
    let bot = w.agent("casa", "bot", Role::Member);
    for _ in 0..2 {
        let body = json!({ "body": "Still going" });
        let path = "/workspaces/casa/cards/CAS-1/comments";
        let (status, _) = w.api(&bot.token, "POST", path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    assert_eq!(commented(), 10);
}

#[tokio::test]
async fn an_image_that_a_comment_cannot_have_says_why() {
    let w = World::new();
    card(&w, "casa");
    let ana = session(&w, "ana");
    let (token, author) = comment_fields(&w, &ana).await;
    let start = &written(&token, &author, "Keep this")[..3];
    let mut huge = png();
    huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
    let image = part("images", Some("a.png"), &png());
    let large = vec![1; 10 * MB as usize + 1];
    for (images, status, reason) in [
        (
            vec![part("images", Some("a.png"), &huge)],
            422,
            "50\u{a0}megapixels",
        ),
        (vec![part("images", Some("a.png"), b"")], 422, "is empty"),
        // Whatever comes with it.
        (
            vec![image.clone(), part("images", Some("b.png"), b"")],
            422,
            "is empty",
        ),
        (vec![image; 11], 422, "up to 10 images"),
        (
            vec![part("images", Some("a.png"), &large)],
            413,
            "can have up to 10\u{a0}MB",
        ),
        (
            vec![part("images", Some("a.txt"), b"text")],
            422,
            "Only PNG, JPEG, WebP and GIF",
        ),
    ] {
        let refused = comment(&w, &ana, &[start, &images].concat()).await;
        assert_eq!(refused.status(), status, "{reason}");
        let page = text(refused).await;
        let (_, form) = page.split_once("class=\"comment-form\"").expect(reason);
        assert!(form.contains(">\nKeep this</textarea>"), "{form}");
        let (_, alert) = form.split_once("role=\"alert\"").expect(reason);
        let (alert, _) = alert.split_once("</form>").unwrap();
        assert!(alert.contains(reason), "{reason}: {alert}");
        assert!(
            form.contains("hoose the images again") || form.contains(LOST),
            "{form}"
        );
    }
    assert_eq!(w.count("SELECT count(*) FROM card_comments"), 0);
    nothing_was_kept(&w);
    // None chosen is no image.
    let none = [start, &[part("images", Some(""), b"")]].concat();
    assert_eq!(
        comment(&w, &ana, &none).await.status(),
        StatusCode::SEE_OTHER
    );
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
    // The window that it opens in comes when it is asked for.
    assert!(!html.contains("<dialog class=\"viewer\""));
    let window = "/assets/viewer.html?lang=pt-BR";
    let window = text(browse(&w, "", window).await).await;
    assert!(window.contains("<dialog class=\"viewer\"") && window.contains("Fechar"));
}

// ---- Backups ----

// The server's tooling is for Linux only.
#[cfg(unix)]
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

// The server's tooling is for Linux only.
#[cfg(unix)]
#[test]
fn a_restored_database_finds_the_files_of_its_time() {
    use feedme::{backup, db::Home};

    let w = World::new();
    let owner = card(&w, "casa");
    // In a folder like the volume, with feedme running on it.
    let data = w.dir.path().join("data");
    let made = backup::make(&w.app, &w.dir.path().join("made")).unwrap();
    assert!(made.failed.is_empty());
    std::fs::create_dir(&data).unwrap();
    let live = Home::new(&data.join("feedme.db"));
    backup::restore(&live, &w.dir.path().join("made")).unwrap();
    let app = App::open(Config::new(&live.first)).unwrap();
    let photo = picture(900, 600, ImageFormat::Jpeg);
    let kept = attach(&app, &w.ana, &owner, "a.jpg", &photo).unwrap();
    let removed = attach(&app, &w.ana, &owner, "b.bin", &[7; 1_600_000]).unwrap();
    let ids = [&kept.file.id, &removed.file.id];
    let backup = w.dir.path().join("backup");
    let made = backup::make(&app, &backup).unwrap();
    // The databases, and not the files.
    assert_eq!(made.files.len(), 3);
    let bytes: u64 = made.files.iter().map(|file| file.bytes).sum();
    assert!(bytes < 1_500_000, "{bytes}");
    let listed = String::from_utf8(sqlite_tool(&data, &["files"], b"")).unwrap();
    assert_eq!(listed.lines().count(), 3, "{listed}");
    let copy = sqlite_tool(&data, &["send"], listed.as_bytes());

    for id in ids {
        attachments::remove(&app, &w.ana, "casa", id).unwrap();
    }
    let later = attach(&app, &w.ana, &owner, "later.bin", b"later")
        .unwrap()
        .file
        .id;
    drop(app);
    let content = |app: &App, id: &str| attachments::content(app, &w.ana, "casa", id, None);
    let check = |app: &App| {
        assert_eq!(
            content(app, &kept.file.id).unwrap().len() as i64,
            kept.file.size
        );
        assert_eq!(content(app, &removed.file.id).unwrap(), [7; 1_600_000]);
        assert!(attachments::thumbnail(app, &w.ana, "casa", &kept.file.id).is_ok());
        assert_eq!(code(content(app, &later)), "not_found");
    };
    let replaced = backup::restore(&live, &backup).unwrap().replaced.unwrap();
    let app = App::open(Config::new(&live.first)).unwrap();
    check(&app);
    cleaning::find_orphans(&app).unwrap();
    cleaning::delete_due(&app, false).unwrap();
    drop(app);
    // And if the restore is undone, so is the file that came after the backup.
    for name in ["platform.db", "workspaces"] {
        std::fs::rename(
            data.join(name),
            w.dir.path().join(name.to_owned() + ".away"),
        )
        .unwrap();
        std::fs::rename(replaced.join(name), data.join(name)).unwrap();
    }
    let app = App::open(Config::new(&live.first)).unwrap();
    assert_eq!(content(&app, &later).unwrap(), b"later");
    drop(app);

    // The volume is lost: the files come from their own copy.
    std::fs::remove_dir_all(&data).unwrap();
    std::fs::create_dir(&data).unwrap();
    backup::restore(&live, &backup).unwrap();
    assert_eq!(sqlite_tool(&data, &["files"], b""), b"");
    sqlite_tool(&data, &["receive-files"], &copy);
    check(&App::open(Config::new(&live.first)).unwrap());
}

// ---- A comment whose session ended ----

const LOST: &str = "The images you had chosen could not be kept: choose them again.";

/// What a browser sends from one of our own pages, or `from` elsewhere.
async fn multipart(w: &World, from: &str, cookie: &str, parts: &[Vec<u8>]) -> Response<Body> {
    let body = [parts.concat(), b"--limit--\r\n".to_vec()].concat();
    let request = Request::post("/w/casa/cards/CAS-1")
        .header("cookie", cookie)
        .header("sec-fetch-site", from)
        .header("content-type", "multipart/form-data; boundary=limit")
        .body(Body::from(body));
    w.send(request.unwrap()).await
}

async fn urlencoded(w: &World, path: &str, cookie: &str, form: &[(&str, &str)]) -> Response<Body> {
    let request = Request::post(path)
        .header("cookie", cookie)
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(form).unwrap()));
    w.send(request.unwrap()).await
}

/// The value of the first field of `page` that is called `name`.
fn value(page: &str, name: &str) -> Option<String> {
    let (_, rest) = page.split_once(&format!("name=\"{name}\" value=\""))?;
    Some(rest.split('"').next().unwrap().to_owned())
}

/// The token and the author of the comment form that `cookie` is given.
async fn comment_fields(w: &World, cookie: &str) -> (String, String) {
    let html = text(browse(w, cookie, "/w/casa/cards/CAS-1").await).await;
    let (_, form) = html.split_once("class=\"comment-form\"").unwrap();
    (value(form, "csrf").unwrap(), value(form, "author").unwrap())
}

/// The parts of a comment, in the order of the form, with an image of a telling name.
fn written(token: &str, author: &str, body: &str) -> Vec<Vec<u8>> {
    vec![
        part("csrf", None, token.as_bytes()),
        part("author", None, author.as_bytes()),
        part("body", None, body.as_bytes()),
        part("images", Some("segredo.png"), &png()),
    ]
}

fn nothing_was_kept(w: &World) {
    assert_eq!(w.count("SELECT count(*) FROM attachments"), 0);
    assert_eq!(w.count("SELECT count(*) FROM unattached_files"), 0);
    assert!(objects(&w.app, "casa").is_empty());
}

/// The comment form of a page that gives a comment back, checked to say that its images are gone.
fn given_back(page: &str, body: &str) {
    let (_, form) = page.split_once("class=\"comment-form\"").expect("the form");
    let (form, _) = form.split_once("</form>").unwrap();
    assert!(form.contains(&format!(">\n{body}</textarea>")), "{form}");
    assert!(form.contains(LOST), "{form}");
    let said = form.contains("Here is what you had written");
    assert_eq!(said, !body.is_empty(), "{form}");
    assert!(!form.contains("class=\"notice\" role=\"status\" hidden"));
}

async fn comes_back_through_the_login(body: &str) {
    let w = World::new();
    card(&w, "casa");
    let (token, author) = comment_fields(&w, &session(&w, "ana")).await;
    w.execute("DELETE FROM sessions", []).unwrap();

    let sent = written(&token, &author, body);
    let answer = multipart(&w, "same-origin", "", &sent).await;
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    let cookie = answer.headers()["set-cookie"].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let login = text(answer).await;
    assert!(login.contains("class=\"login\""), "{login}");
    assert_eq!(value(&login, "author").as_deref(), Some(&*author));
    assert_eq!(value(&login, "body").as_deref(), Some(body));
    assert_eq!(value(&login, "lost_images").as_deref(), Some("1"));
    assert!(!login.contains("segredo") && !login.contains("PNG"));

    let token = value(&login, "csrf").unwrap();
    let mut form = vec![
        ("csrf", &*token),
        ("author", &author),
        ("body", body),
        ("lost_images", "1"),
        ("next", "/w/casa/cards/CAS-1"),
        ("username", "ana"),
        ("password", "wrong"),
    ];
    // Refused, it still says so the next time.
    let refused = text(urlencoded(&w, "/login", &cookie, &form).await).await;
    assert_eq!(value(&refused, "lost_images").as_deref(), Some("1"));
    form[6].1 = PASSWORD;
    let page = urlencoded(&w, "/login", &cookie, &form).await;
    assert_eq!(page.status(), StatusCode::OK);
    given_back(&text(page).await, body);
    nothing_was_kept(&w);
}

#[tokio::test]
async fn a_comment_with_images_comes_back_without_them_after_logging_in() {
    comes_back_through_the_login("Look at this").await;
}

#[tokio::test]
async fn an_image_alone_comes_back_as_an_empty_box_that_says_so() {
    comes_back_through_the_login("").await;
}

#[tokio::test]
async fn images_are_not_held_for_an_old_token_or_without_a_session() {
    let w = World::new();
    card(&w, "casa");
    let ana = session(&w, "ana");
    let (token, author) = comment_fields(&w, &ana).await;

    let old = written("from-an-earlier-session", &author, "Look at this");
    let answer = multipart(&w, "same-origin", &ana, &old).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let page = text(answer).await;
    given_back(&page, "Look at this");
    assert!(!page.contains("segredo"));
    // Nobody else's, and nothing that another site sends.
    let another = written("old", "somebody-else", "Look at this");
    let answer = multipart(&w, "same-origin", &ana, &another).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    let answer = multipart(&w, "none", &ana, &old).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
    let answer = multipart(&w, "none", "", &old).await;
    assert_eq!(answer.status(), StatusCode::SEE_OTHER);

    // Without a session, what is thrown away is still counted, and so is what is kept.
    let mut large = written(&token, &author, "x");
    large.push(part("images", Some("b"), &vec![1; 40 * MB as usize]));
    let answer = multipart(&w, "same-origin", "", &large).await;
    assert_eq!(answer.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let long = written(&token, &author, &"a".repeat(300 * 1024));
    let answer = multipart(&w, "same-origin", "", &long).await;
    assert_eq!(answer.status(), StatusCode::PAYLOAD_TOO_LARGE);
    // Headers that never end are not gathered up.
    let endless = [b"--limit\r\nX: ".to_vec(), vec![b'a'; MB as usize]].concat();
    let answer = multipart(&w, "same-origin", "", &[endless]).await;
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
    // Nor is a text that is not in parts taken without end, though the route has no limit of axum's.
    let body = "a".repeat(3 * MB as usize);
    let form = [("csrf", &*token), ("body", &*body)];
    let answer = urlencoded(&w, "/w/casa/cards/CAS-1", "", &form).await;
    assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
    nothing_was_kept(&w);
    assert_eq!(w.count("SELECT count(*) FROM card_comments"), 0);
}

#[tokio::test]
async fn correcting_a_comment_keeps_its_images() {
    let w = World::new();
    card(&w, "casa");
    let ana = session(&w, "ana");
    let (token, author) = comment_fields(&w, &ana).await;
    let sent = written(&token, &author, "Before");
    let posted = multipart(&w, "same-origin", &ana, &sent).await;
    assert_eq!(posted.status(), StatusCode::SEE_OTHER);
    let to = posted.headers()["location"].to_str().unwrap();
    let id = to.split_once("#comment-").unwrap().1.to_owned();
    let edit = format!("/w/casa/cards/CAS-1/comments/{id}/edit");

    let page = text(browse(&w, &ana, &edit).await).await;
    let (_, form) = page.split_once("class=\"comment-form\"").unwrap();
    let (form, _) = form.split_once("</form>").unwrap();
    assert!(!form.contains("type=\"file\"") && !form.contains("multipart"));
    assert!(form.contains(" required"), "{form}");
    let (_, rest) = form.split_once(">\n").unwrap();
    let was = rest.split_once("</textarea>").unwrap().0.to_owned();
    assert!(was.contains("](attachment:"), "{was}");

    let empty = [("csrf", &*token), ("author", &author), ("body", " ")];
    let refused = urlencoded(&w, &edit, &ana, &empty).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = text(refused).await;
    assert!(refused.contains("role=\"alert\""), "{refused}");
    assert!(refused.contains("Write something."), "{refused}");

    let after = was.replace("Before", "After");
    let fixed = [("csrf", &*token), ("author", &author), ("body", &after)];
    let saved = urlencoded(&w, &edit, &ana, &fixed).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let html = text(browse(&w, &ana, "/w/casa/cards/CAS-1/content").await).await;
    let comment = html.split_once("id=\"comment-").unwrap().1;
    assert!(comment.contains("After") && comment.contains("<img src=\"/w/casa/files/"));
    assert_eq!(w.count("SELECT count(*) FROM attachments"), 1);
    assert_eq!(objects(&w.app, "casa").len(), 1);
}

#[test]
fn files_attached_in_a_row_are_one_line_of_the_activity() {
    let w = World::new();
    let app = &w.app;
    let (card, page) = (card(&w, "casa"), page(&w, "casa"));
    let give = |actor: &Actor, owner: &Owner, n: usize| {
        attach(
            app,
            actor,
            owner,
            &format!("{n}.txt"),
            format!("{n}").as_bytes(),
        )
        .unwrap();
    };
    let lines = |limit: usize, cursor: Option<String>| {
        let request = PageRequest {
            limit: Some(limit),
            cursor,
        };
        events::list_joined(app, &w.rui, "casa", &Filter::default(), &request).unwrap()
    };
    let counts = |page: &feedme::page::Page<events::Event>| {
        let count = |event: &events::Event| event.payload["count"].as_u64();
        page.items.iter().map(count).collect::<Vec<_>>()
    };
    let before = lines(100, None).items.len();
    (0..98).for_each(|n| give(&w.ana, &card, n));
    let oldest = lines(1, None).items[0].id;
    give(&w.ana, &card, 98);
    // One line however many, more than a page of events has by default. It is the same one as it grows.
    let first = lines(1, None);
    assert_eq!(
        (counts(&first), first.items[0].id),
        (vec![Some(99)], oldest)
    );
    assert_eq!(
        first.items[0].payload["files"],
        json!(["98.txt", "97.txt", "96.txt"])
    );
    assert!(first.items[0].payload["file"].is_null());
    // The next page begins after all of them.
    let rest = lines(100, first.next_cursor);
    assert_eq!((rest.items.len(), rest.next_cursor), (before, None));

    // Someone else's, those of another thing and those of another time are lines of their own.
    give(&w.root, &card, 200);
    give(&w.root, &page, 201);
    give(&w.root, &page, 202);
    assert_eq!(counts(&lines(3, None)), [Some(2), None, Some(99)]);
    let raw = w.raw_of("casa");
    raw.execute_batch(
        "DROP TRIGGER events_no_update;
         UPDATE events SET created_at = created_at - 7200000 WHERE id < (SELECT max(id) FROM events)",
    )
    .unwrap();
    assert_eq!(counts(&lines(4, None)), [None, None, None, Some(99)]);
}
