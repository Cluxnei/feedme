//! The web UI in English and in Brazilian Portuguese.

mod common;

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::{Request, Response, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::operation::{Operation, Surface};
use feedme::service::attachments::rules::Concern;
use feedme::service::attachments::{self, Owner, Upload, records};
use feedme::service::audit::Via;
use feedme::service::board::boards::{self, NewBoard};
use feedme::service::board::cards::{self, CardPatch, NewCard};
use feedme::service::board::claims::{self, ClaimRequest};
use feedme::service::board::{Priority, comments, pages};
use feedme::service::canvas::comments::{self as frame_comments, CommentPatch, NewComment};
use feedme::service::canvas::frames::{self, FramePatch, NewFrame};
use feedme::service::canvas::versions::{self, Publish};
use feedme::service::canvas::{self, Canvas, CanvasPatch, NewCanvas};
use feedme::service::projects::{self, NewProject, ProjectPatch};
use feedme::service::reports::{self, NewReport, What};
use feedme::service::suspensions::{self, Kind, NewSuspension};
use feedme::service::{Actor, Role, auth, wiki, workspaces};
use feedme::{App, Language};
use serde_json::{Value, json};

const LANGUAGES: [&str; 2] = ["en", "pt-BR"];

fn session(w: &World, username: &str) -> String {
    let secret = auth::log_in(&w.app, username, PASSWORD, "test").unwrap();
    format!("feedme_session={secret}")
}

async fn send(
    w: &World,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: String,
) -> Response<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    w.send(request.body(Body::from(body)).unwrap()).await
}

async fn get(w: &World, path: &str, headers: &[(&str, &str)]) -> (StatusCode, String) {
    let response = send(w, "GET", path, headers, String::new()).await;
    (response.status(), text(response).await)
}

fn csrf(page: &str) -> &str {
    let (_, rest) = page.split_once("name=\"csrf\" value=\"").unwrap();
    rest.split_once('"').unwrap().0
}

fn in_language(page: &str, code: &str) -> bool {
    page.contains(&format!("<html lang=\"{code}\""))
}

// ---- The choice ----

#[tokio::test]
async fn a_choice_wins_over_the_browser_which_wins_over_english() {
    let w = World::new();
    for (cookie, accepted, expected) in [
        (None, None, "en"),
        (None, Some("xx"), "en"),
        (None, Some("xx, PT-pt;q=0.2"), "pt-BR"),
        (None, Some("pt-BR,en;q=0.5"), "pt-BR"),
        (Some("en"), Some("pt-BR"), "en"),
        (Some("pt-BR"), Some("en"), "pt-BR"),
        (Some("pt-BR"), None, "pt-BR"),
        // Not a language: as if there were none.
        (Some("xx"), Some("pt-BR"), "pt-BR"),
    ] {
        let cookie = cookie.map(|code| format!("feedme_language={code}"));
        let mut headers = Vec::new();
        headers.extend(cookie.as_deref().map(|value| ("cookie", value)));
        headers.extend(accepted.map(|value| ("accept-language", value)));
        // Before login, on an error page, and on /design.
        for path in ["/login", "/nothing", "/design"] {
            let (_, page) = get(&w, path, &headers).await;
            assert!(in_language(&page, expected), "{path} {headers:?}");
        }
    }
}

#[tokio::test]
async fn the_switcher_works_before_and_after_login() {
    let w = World::new();
    let form = |csrf: &str, language: &str, next: &str| {
        let fields = [("csrf", csrf), ("language", language), ("next", next)];
        serde_urlencoded::to_string(fields).unwrap()
    };
    let choose = |cookie: String, form: String| {
        let w = &w;
        async move { send(w, "POST", "/login/language", &[("cookie", &cookie)], form).await }
    };

    let login = send(
        &w,
        "GET",
        "/login?next=%2Fw%2Fcasa%2Fwiki",
        &[],
        String::new(),
    )
    .await;
    let cookie = login.headers()[header::SET_COOKIE].to_str().unwrap();
    let before = cookie.split(';').next().unwrap().to_owned();
    let page = text(login).await;
    // It leads back to where the login was going.
    assert!(page.contains("name=\"next\" value=\"/login?next=%2Fw%2Fcasa%2Fwiki\""));
    assert!(page.contains("value=\"pt-BR\" lang=\"pt-BR\" dir=\"ltr\">Português</button>"));
    let before_token = csrf(&page).to_owned();

    let after = session(&w, "ana");
    let (_, page) = get(&w, "/w/casa/search?q=a", &[("cookie", &after)]).await;
    assert!(page.contains("name=\"next\" value=\"/w/casa/search?q=a\""));
    let after_token = csrf(&page).to_owned();

    // Someone who logged in may still have the login form's cookie, and the other way round.
    let both = format!("{before}; {after}");
    for (cookie, token) in [
        (&before, &before_token),
        (&after, &after_token),
        (&both, &before_token),
        (&both, &after_token),
    ] {
        let chosen = choose(cookie.clone(), form(token, "pt-BR", "/w/casa/search?q=a")).await;
        assert_eq!(chosen.status(), StatusCode::SEE_OTHER);
        assert_eq!(chosen.headers()[header::LOCATION], "/w/casa/search?q=a");
        let set = chosen.headers()[header::SET_COOKIE].to_str().unwrap();
        for part in [
            "feedme_language=pt-BR",
            "HttpOnly",
            "Path=/",
            "Max-Age=31536000",
        ] {
            assert!(set.contains(part), "{part} in {set}");
        }
    }

    let elsewhere = choose(after.clone(), form(&after_token, "en", "//evil.example")).await;
    assert_eq!(elsewhere.headers()[header::LOCATION], "/");
    let unknown = choose(after.clone(), form(&after_token, "xx", "/")).await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    // The token of no cookie at all is one that anybody can work out.
    let guessed = feedme_token_of("");
    for (cookie, token) in [
        (after, "x"),
        (String::new(), "x"),
        (String::new(), &guessed),
    ] {
        let refused = choose(cookie, form(token, "pt-BR", "/")).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(!refused.headers().contains_key(header::SET_COOKIE));
    }
}

#[tokio::test]
async fn every_language_offered_is_in_the_chooser_by_its_own_name() {
    let w = World::new();
    let (_, page) = get(&w, "/login", &[]).await;
    let (_, list) = page.split_once("id=\"languages\" popover").unwrap();
    let mut offered = 0;
    for language in Language::offered() {
        let button = format!("value=\"{0}\" lang=\"{0}\"", language.code());
        let (_, rest) = list.split_once(&button).unwrap();
        assert!(rest.split_once('>').unwrap().1.starts_with(language.name()));
        // And it is answered in it, whatever the browser prefers.
        let cookie = format!("feedme_language={}", language.code());
        let (_, page) = get(
            &w,
            "/login",
            &[("cookie", &cookie), ("accept-language", "en")],
        )
        .await;
        assert!(in_language(&page, language.code()), "{language:?}");
        offered += 1;
    }
    assert_eq!(list.matches("name=\"language\"").count(), offered);
    // One without its texts is not there, and choosing it by hand changes nothing.
    for language in Language::known().filter(|language| !language.is_offered()) {
        assert!(!page.contains(language.name()), "{language:?}");
        let cookie = format!("feedme_language={}", language.code());
        let (_, page) = get(&w, "/login", &[("cookie", &cookie)]).await;
        assert!(in_language(&page, "en"), "{language:?}");
    }
}

fn feedme_token_of(cookie: &str) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    URL_SAFE_NO_PAD.encode(Sha256::digest(format!("csrf:{cookie}")))
}

#[tokio::test]
async fn a_fragment_keeps_the_language_of_its_page() {
    let w = World::new();
    let session = session(&w, "ana");
    // Portuguese was chosen in another tab, after this page was opened in English.
    let cookie = format!("{session}; feedme_language=pt-BR");
    let headers = [("cookie", cookie.as_str()), ("accept-language", "pt-BR")];
    let (_, fragment) = get(&w, "/w/casa/board/columns", &headers).await;
    assert!(fragment.contains("Quem cria os cards"));
    let page = [headers[0], headers[1], ("x-page-language", "en")];
    let (_, fragment) = get(&w, "/w/casa/board/columns", &page).await;
    assert!(fragment.contains("Your agents create") && !fragment.contains("Quem cria"));

    // The script says so, and has no words of its own.
    let (_, script) = get(&w, "/assets/live.js", &[]).await;
    assert!(script.contains("'X-Page-Language': root.lang"));
    assert!(!script.contains("agora") && !script.contains("min ago"));
    for (code, words) in [
        (
            "en",
            [
                "now",
                "{count}\u{a0}min ago",
                "{count}\u{a0}h ago",
                "{count}\u{a0}d ago",
            ],
        ),
        (
            "pt-BR",
            [
                "agora",
                "há {count}\u{a0}min",
                "há {count}\u{a0}h",
                "há {count}\u{a0}d",
            ],
        ),
    ] {
        // Which plural each number takes, and then the forms of each unit.
        let [now, minutes, hours, days] = words;
        let plurals = format!("10{}", "1".repeat(58));
        let words = [now, &plurals, minutes, minutes, hours, hours, days, days].join("|");
        let headers = [("cookie", session.as_str()), ("accept-language", code)];
        let (_, page) = get(&w, "/w/casa/board", &headers).await;
        assert!(page.contains(&format!("data-ago=\"{words}\"")));
    }
}

#[tokio::test]
async fn refusals_speak_the_language_too() {
    let w = World::new();
    let session = session(&w, "ana");
    for (code, missing, invalid) in [
        ("en", "Page not found", "Invalid request"),
        ("pt-BR", "Página não encontrada", "Pedido inválido"),
    ] {
        let headers = [("cookie", session.as_str()), ("accept-language", code)];
        for (path, status, title) in [
            ("/nothing", StatusCode::NOT_FOUND, missing),
            ("/w/loja/board", StatusCode::NOT_FOUND, missing),
            // Refused by axum, before any handler.
            ("/w/casa/activity?limit=x", StatusCode::BAD_REQUEST, invalid),
            ("/login/language", StatusCode::METHOD_NOT_ALLOWED, invalid),
        ] {
            let response = send(&w, "GET", path, &headers, String::new()).await;
            assert_eq!(response.status(), status, "{path}");
            let kind = &response.headers()[header::CONTENT_TYPE];
            assert_eq!(kind, "text/html; charset=utf-8", "{path}");
            let page = text(response).await;
            assert!(in_language(&page, code) && page.contains(title), "{page}");
        }
    }
    // An empty comment comes back to its form, in the language of the page it was on.
    let new = NewCard {
        title: "zz".into(),
        ..NewCard::default()
    };
    let key = cards::create(&w.app, &w.ana, "casa", new).unwrap().key;
    let path = format!("/w/casa/cards/{key}");
    let (_, page) = get(&w, &path, &[("cookie", &session)]).await;
    let form = format!(
        "--limit\r\nContent-Disposition: form-data; name=\"csrf\"\r\n\r\n{}\r\n--limit--\r\n",
        csrf(&page)
    );
    for (code, message) in [
        ("en", "Write something, or choose an image."),
        ("pt-BR", "Escreva algo ou escolha uma imagem."),
    ] {
        let request = Request::post(&path)
            .header("cookie", &session)
            .header("accept-language", code)
            .header("content-type", "multipart/form-data; boundary=limit")
            .body(Body::from(form.clone()));
        let refused = w.send(request.unwrap()).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let page = text(refused).await;
        assert!(in_language(&page, code) && page.contains(message), "{page}");
    }
    // Only the script reads the stream: its errors stay JSON.
    let (_, error) = get(&w, "/w/loja/events", &[("cookie", &session)]).await;
    assert!(error.starts_with('{'), "{error}");
}

#[tokio::test]
async fn the_login_says_what_went_wrong_in_the_language() {
    for (code, expired, wrong, throttled) in [
        (
            "en",
            "The form expired. Try again.",
            "Wrong username or password.",
            "Too many attempts. Try again in 15\u{a0}min.",
        ),
        (
            "pt-BR",
            "O formulário expirou. Tente de novo.",
            "Usuário ou senha incorretos.",
            "Muitas tentativas. Tente de novo em 15\u{a0}min.",
        ),
    ] {
        let w = World::new();
        let form = |token: &str| {
            serde_urlencoded::to_string([("csrf", token), ("username", "ana"), ("password", "x")])
                .unwrap()
        };
        let refused = send(
            &w,
            "POST",
            "/login",
            &[("accept-language", code)],
            form("x"),
        )
        .await;
        let page = text(refused).await;
        assert!(in_language(&page, code) && page.contains(expired), "{page}");

        let headers = [("accept-language", code), ("cookie", "feedme_login=secret")];
        let form = form(&feedme_token_of("secret"));
        for attempt in 0..6 {
            let answer = text(send(&w, "POST", "/login", &headers, form.clone()).await).await;
            let words = if attempt < 5 { wrong } else { throttled };
            assert!(answer.contains(words), "{words} in {answer}");
        }
    }
}

// ---- Every text ----

/// What was searched for is marked inside of titles and texts, which are whole without it.
fn without_marks(html: &str) -> String {
    html.replace("<mark>", "").replace("</mark>", "")
}

/// What a page says: its texts, and the attributes that are read out or shown on hover. Without
/// what is marked as being in a language of its own, as the switcher is.
fn texts(html: &str) -> BTreeSet<String> {
    let html = &without_marks(html);
    let mut found = BTreeSet::new();
    let mut own_language = false;
    for piece in html.split('<').skip(1) {
        let (tag, text) = piece.split_once('>').unwrap_or((piece, ""));
        for name in ["title", "aria-label", "placeholder"] {
            if let Some((_, rest)) = tag.split_once(&format!(" {name}=\"")) {
                found.insert(rest.split('"').next().unwrap().trim().to_owned());
            }
        }
        if !tag.starts_with('/') {
            own_language = !tag.starts_with("html") && tag.contains(" lang=\"");
        }
        if !own_language {
            let text = text.trim();
            found.insert(text.strip_suffix(" · feedme").unwrap_or(text).to_owned());
        }
    }
    found.retain(|text| text.chars().any(char::is_alphabetic));
    found
}

/// What a page in `en-XA` says outside of the texts' files, which come between `⟦` and `⟧` there.
fn outside_the_files(html: &str) -> BTreeSet<String> {
    let html = &without_marks(html);
    let mut found = BTreeSet::new();
    let mut inside = 0;
    let mut own_language = false;
    let mut look = |text: &str, inside: &mut usize| {
        let mut outside = String::new();
        for letter in text.chars() {
            match letter {
                '⟦' => *inside += 1,
                '⟧' => *inside -= 1,
                letter if *inside == 0 => outside.push(letter),
                _ => {}
            }
        }
        if outside.chars().any(char::is_alphabetic) {
            found.insert(outside.trim().to_owned());
        }
    };
    for piece in html.split('<').skip(1) {
        let (tag, text) = piece.split_once('>').unwrap_or((piece, ""));
        for name in [
            "title",
            "aria-label",
            "placeholder",
            "data-done",
            "data-failed",
            "data-too-large",
        ] {
            if let Some((_, rest)) = tag.split_once(&format!(" {name}=\"")) {
                look(rest.split('"').next().unwrap(), &mut 0);
            }
        }
        if !tag.starts_with('/') {
            own_language = !tag.starts_with("html") && tag.contains(" lang=\"");
        }
        if !own_language {
            look(text, &mut inside);
        }
    }
    found
}

/// The names in what is counted at /admin/overview: tools, commands, clients and codes of errors.
fn is_counted(text: &str) -> bool {
    let others = ["MCP", "CLI", "API", "internal", "feedme-cli 0.1.0", "0.1.0"];
    let all = [Surface::Mcp, Surface::Cli]
        .into_iter()
        .flat_map(Operation::all);
    let mut names = all.map(|operation| operation.name);
    // They can break between their parts.
    let is = |name: &str| {
        name.split_inclusive(['_', ':', '/'])
            .any(|part| part == text)
    };
    others.contains(&text) || names.any(|name| name == text || is(name))
}

/// What is not a text of the UI: data of the test's world, and what is the same in every language.
fn is_data(text: &str) -> bool {
    const DATA: &[&str] = &[
        // Names, slugs and columns of the test's world.
        "Casa",
        "casa",
        "loja",
        "Loja",
        "outsider",
        "ana",
        "root",
        "rui",
        "test",
        "To do",
        "In progress",
        "Done",
        "Board",
        "-label",
        "-missing",
        "-top",
        "TXT",
        "HTML",
        "SHA-256",
        "text/plain",
        "text/html",
        "image/png",
        "feedme",
        "· feedme",
        "Design system",
        // The cards of its projects.
        "ZS-1",
        "ZO-1",
    ];
    // Why files are refused, as the settings call it, beside the words.
    if text == "type_not_allowed" || Concern::of_code(text).is_some() {
        return true;
    }
    let text = text.strip_suffix(" · feedme").unwrap_or(text);
    // A name before what it is, `root (⟦human⟧)`, and a date after its label.
    let text = text.strip_suffix(" ()").unwrap_or(text);
    let text = text.strip_prefix(": ").unwrap_or(text);
    // On an avatar.
    let initials = text.len() == 2;
    let reference = text.len() == 12 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let hash = text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    // `23 Dec 2026, 14:03 UTC`, as the English writes it.
    let words: Vec<&str> = text
        .split([' ', ','])
        .filter(|word| !word.is_empty())
        .collect();
    let date = matches!(words[..], [day, month, year, ..]
        if day.parse::<u8>().is_ok() && month.len() == 3 && year.parse::<u16>().is_ok());
    let known = || {
        text.split([',', '›'])
            .all(|part| DATA.contains(&part.trim()))
    };
    initials
        || text.contains("zz")
        || text.contains("ZZ-")
        || text.starts_with("fdm_")
        || reference
        || hash
        || date
        || known()
        || is_counted(text)
}

/// A canvas with frames, one linked to a card, one that is archived, and one with nothing on it.
fn furnish_canvases(w: &World, card: &str) -> Vec<String> {
    let (app, root) = (&w.app, &w.root);
    let canvas = |name: &str| {
        let new = NewCanvas {
            name: name.into(),
            ..NewCanvas::default()
        };
        canvas::create(app, root, "zz", new).unwrap()
    };
    let (full, old, bare) = (canvas("zz screens"), canvas("zz old"), canvas("zz bare"));
    let frame = |canvas: &Canvas, title: &str| {
        let new = NewFrame {
            title: title.into(),
            body: "zz".into(),
            card: Some(card.into()),
            summary: Some("zz first".into()),
            ..NewFrame::default()
        };
        frames::create(app, root, "zz", &canvas.id, new).unwrap()
    };
    let shown = frame(&full, "zz shown");
    let gone = frame(&full, "zz gone");
    frame(&old, "zz of old");
    for base_version in 1..3 {
        let new = Publish {
            base_version,
            body: Some(format!("zz {base_version}")),
            ..Publish::default()
        };
        versions::publish(app, root, "zz", &shown.id, new).unwrap();
    }
    let said = NewComment {
        body: "zz said".into(),
        ..NewComment::default()
    };
    let said = frame_comments::create(app, root, "zz", &shown.id, said).unwrap();
    // One at a point of the version before, with an answer, and more of them than there is room for, half of them resolved.
    let point = NewComment {
        body: "zz point".into(),
        version: Some(2),
        x: Some(0.5),
        y: Some(0.5),
        ..NewComment::default()
    };
    let point = frame_comments::create(app, root, "zz", &shown.id, point).unwrap();
    for n in 0..50 {
        let more = NewComment {
            body: format!("zz {n}"),
            reply_to: (n == 0).then(|| point.comment.id.clone()),
            ..NewComment::default()
        };
        let made = frame_comments::create(app, root, "zz", &shown.id, more).unwrap();
        if n % 2 == 1 {
            let patch = CommentPatch {
                resolved: Some(true),
                body: None,
            };
            let id = &made.comment.id;
            frame_comments::update(app, root, "zz", &shown.id, id, patch).unwrap();
        }
    }
    let away = FramePatch {
        archived: Some(true),
        ..FramePatch::default()
    };
    frames::update(app, root, "zz", &gone.id, away).unwrap();
    let away = CanvasPatch {
        archived: Some(true),
        ..CanvasPatch::default()
    };
    canvas::update(app, root, "zz", &old.id, away).unwrap();
    let mut paths = vec!["canvas".to_owned(), "canvas/list".to_owned()];
    for canvas in [&full, &old, &bare] {
        paths.push(format!("canvases/{}", canvas.slug));
        paths.push(format!("canvases/{}/frames", canvas.id));
    }
    for part in [
        "",
        "/content",
        "/around",
        "/versions",
        "/versions?limit=1",
        "/versions/1",
        "/versions/3",
        "/versions/2/pins",
        "/comments",
        "/comments/list",
        "/comments?state=resolved",
        "/comments/at?version=2&x=0.5&y=0.5",
    ] {
        paths.push(format!("frames/{}{part}", shown.id));
    }
    for (id, part) in [
        (&said, ""),
        (&said, "/edit"),
        (&said, "/thread"),
        (&point, ""),
        (&point, "/thread"),
    ] {
        paths.push(format!(
            "frames/{}/comments/{}{part}",
            shown.id, id.comment.id
        ));
    }
    paths.push(format!("frames/{}", gone.id));
    paths
        .into_iter()
        .map(|path| format!("/w/zz/{path}"))
        .collect()
}

/// Texts that are the same in both languages. What people wrote in the test's world has `zz`.
fn may_be_shared(text: &str) -> bool {
    const SHARED: &[&str] = &[
        "Board",
        "Boards",
        "Wiki",
        "Canvas",
        "Frames",
        "Cards",
        "card",
        "frame",
        "item",
        "Workspace",
        "Workspaces",
        "workspace",
        "admin",
        "rui",
        "feedme",
        "Design system",
        // On the tiles of files.
        "TXT",
        "HTML",
        // What is known of a reported one.
        "SHA-256",
        "text/plain",
        "text/html",
        "image/png",
        // A workspace's columns are its own data.
        "To do",
        "In progress",
        "Done",
        // What follows a `zz` that the search marks.
        "-label",
        "-missing",
        "-top",
        // From World.
        "Casa",
        "casa",
        "loja",
        "outsider",
        "Loja",
        "ana",
        "root",
        "system",
        "test",
    ];
    // Why files are refused, as the settings call it, beside the words.
    if text == "type_not_allowed" || Concern::of_code(text).is_some() {
        return true;
    }
    // How many frames there are.
    if text.ends_with(" frame") || text.ends_with(" frames") {
        return true;
    }
    // A size in a report, which is the same unless it has a point.
    if text.ends_with("\u{a0}bytes)") {
        return true;
    }
    // The end of a sentence with a version, and the durations.
    let short = text.chars().filter(|c| c.is_alphabetic()).count() <= 2;
    let duration = text
        .trim_end_matches("min")
        .trim_end()
        .parse::<u32>()
        .is_ok();
    // Of a suspension.
    let reference = text.len() == 12 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    // Of a file that was reported.
    let hash = text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let known = || text.split(" › ").all(|part| SHARED.contains(&part));
    // The start of a token, by which to recognise it.
    let prefix = text.starts_with("fdm_");
    text.contains("zz")
        || prefix
        || short
        || duration
        || reference
        || hash
        || known()
        || is_counted(text)
}

/// A workspace with several projects: one in use, one with nothing in it, and one that is archived.
fn furnish_projects(w: &World) -> Vec<String> {
    let (app, root): (&App, &Actor) = (&w.app, &w.root);
    workspaces::create(app, root, "zz-many", "zz many", Language::English).unwrap();
    let bot = w.agent("zz-many", "zz-worker", Role::Member).actor;
    let project = |name: &str, slug: &str, prefix: &str| {
        let new = NewProject {
            name: name.into(),
            slug: Some(slug.into()),
            card_prefix: Some(prefix.into()),
        };
        projects::create(app, root, "zz-many", new).unwrap().id
    };
    let site = project("zz site", "zz-site", "ZS");
    project("zz empty", "zz-empty", "ZE");
    project("zz old", "zz-old", "ZO");
    for slug in ["zz-site", "zz-old"] {
        let new = NewCard {
            title: format!("zz card of {slug}"),
            project: Some(slug.into()),
            ..NewCard::default()
        };
        cards::create(app, &bot, "zz-many", new).unwrap();
        for (title, place) in [("page", wiki::Place::Wiki), ("loose", wiki::Place::Loose)] {
            let new = wiki::NewPage {
                title: format!("{slug} {title}"),
                body: "zz".into(),
                place,
                project: Some(slug.into()),
                ..wiki::NewPage::default()
            };
            wiki::create(app, &bot, "zz-many", new).unwrap();
        }
    }
    let new = NewBoard {
        name: "zz second".into(),
        project: Some("zz-site".into()),
    };
    let second = boards::create(app, root, "zz-many", new).unwrap().id;
    let away = ProjectPatch {
        archived: Some(true),
        ..ProjectPatch::default()
    };
    let old = projects::update(app, root, "zz-many", "zz-old", away).unwrap();
    let old_board = boards::Which {
        project: Some(old.id.clone()),
        archived: true,
    };
    let old_board = boards::list(app, root, "zz-many", old_board, &Default::default()).unwrap();
    let old_board = &old_board.items[0].id;
    let mut paths: Vec<String> = [
        "activity",
        "activity?project=zz-site",
        "activity?project=zz-old",
        "search?q=zz",
        "search?q=zz&project=zz-site&kind=page",
        "search?q=nope&project=zz-empty",
        "analytics",
        "agents",
        "connect",
        "projects",
        "pages/zz-site-page",
        "pages/zz-old-page",
        "pages/zz-old-loose",
        "wiki/tree",
        "pages?list=true",
    ]
    .map(String::from)
    .into();
    for slug in ["zz-many", "zz-site", "zz-empty", "zz-old"] {
        for place in [
            "board",
            "wiki",
            "wiki/recent",
            "wiki/changes",
            "wiki/tree",
            "pages",
        ] {
            paths.push(format!("p/{slug}/{place}"));
        }
    }
    for done in ["created", "renamed", "slug", "prefix", "restored"] {
        paths.push(format!("projects?done={done}&project={site}"));
    }
    paths.push(format!("projects?done=archived&project={}", old.id));
    paths.push(format!("boards/{second}"));
    paths.push(format!("boards/{second}?sent=true"));
    paths.push(format!("boards/{old_board}"));
    paths.push(format!("p/zz-old/board/columns?board={old_board}"));
    let paths = paths.iter().map(|path| format!("/w/zz-many/{path}"));
    paths.collect()
}

/// A workspace with something for every part of every page to say.
fn furnish(w: &World) -> Vec<String> {
    let (app, root): (&App, &Actor) = (&w.app, &w.root);
    workspaces::create(app, root, "zz", "zz home", Language::English).unwrap();
    workspaces::create(app, root, "zz-bare", "zz bare", Language::English).unwrap();
    feedme::service::members::set(app, root, "zz", "ana", Role::Viewer).unwrap();
    let bot = w.agent("zz", "zz-bot", Role::Member).actor;
    let late = w.agent("zz", "zz-late", Role::Member).actor;
    boards::create(app, root, "zz", "zz second").unwrap();
    let away = boards::create(app, root, "zz", "zz away").unwrap().id;
    let card = |title: &str, priority: Priority, description: &str| {
        let new = NewCard {
            title: title.into(),
            description: description.into(),
            priority,
            labels: vec!["zz-label".into()],
            ..NewCard::default()
        };
        cards::create(app, root, "zz", new).unwrap().key
    };
    let kept = NewCard {
        title: "zz kept".into(),
        board: Some(away.clone()),
        ..NewCard::default()
    };
    let kept = cards::create(app, root, "zz", kept).unwrap().key;
    boards::set_archived(app, root, "zz", &away, true).unwrap();
    let main = card("zz main", Priority::High, "zz [[zz-missing]]");
    let base = card("zz base", Priority::Low, "");
    let lost = card("zz lost", Priority::Urgent, "");
    let done = card("zz done", Priority::Medium, "");
    let update = |key: &str, patch: CardPatch| {
        cards::update(app, root, "zz", key, patch).unwrap();
    };
    cards::add_blocker(app, root, "zz", &main, &base).unwrap();
    for _ in 0..51 {
        comments::create(app, root, "zz", &main, "zz".into()).unwrap();
    }
    let edited = comments::create(app, root, "zz", &main, "zz".into()).unwrap();
    comments::edit(app, root, "zz", &main, &edited.id, "zz 2".into()).unwrap();
    comments::create(app, root, "zz", &base, "zz".into()).unwrap();
    let assigned = CardPatch {
        assignee: Some(Some("root".into())),
        ..CardPatch::default()
    };
    update(&main, assigned);
    let claim = |actor: &Actor, key: &str| {
        let request = ClaimRequest {
            card: Some(key.into()),
            ..ClaimRequest::default()
        };
        claims::claim(app, actor, "zz", request).unwrap();
    };
    claim(&late, &lost);
    w.execute("UPDATE card_claims SET expires_at = 1", [])
        .unwrap();
    claim(&bot, &base);
    claim(&bot, &done);
    claims::complete(app, &bot, "zz", &done).unwrap();

    let page = |title: &str, body: &str, parent: Option<&str>, place| {
        let new = wiki::NewPage {
            title: title.into(),
            body: body.into(),
            parent: parent.map(Into::into),
            place,
            ..wiki::NewPage::default()
        };
        wiki::create(app, root, "zz", new).unwrap().slug
    };
    let top = page("zz top", "zz", None, wiki::Place::Wiki);
    let child = page("zz child", "zz [[zz-top]]", Some(&top), wiki::Place::Wiki);
    page("zz loose", "", None, wiki::Place::Loose);
    let old = page("zz old", "zz", None, wiki::Place::Wiki);
    for (base_version, title) in [(1, "zz top"), (2, "zz summit"), (3, "zz top")] {
        let edit = wiki::Edit {
            base_version,
            title: Some(title.into()),
            append: Some("zz more".into()),
            ..wiki::Edit::default()
        };
        wiki::edit(app, root, "zz", &top, edit).unwrap();
    }
    let how = wiki::Restore {
        base_version: 4,
        summary: None,
    };
    wiki::restore(app, root, "zz", &top, 1, how).unwrap();
    pages::link(app, root, "zz", &base, &top).unwrap();
    let photo = image::DynamicImage::new_rgb8(400, 300);
    let mut png = std::io::Cursor::new(Vec::new());
    photo.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let attach = |name: &str, bytes: &[u8]| {
        let upload = Upload::new(name, bytes.to_vec()).unwrap();
        let owner = Owner::Card(main.clone());
        attachments::attach(app, root, "zz", &owner, &upload)
            .unwrap()
            .file
            .id
    };
    for owner in [Owner::Card(base.clone()), Owner::Page(top.clone())] {
        for (name, bytes) in [
            ("zz photo.png", &png[..]),
            ("zz log.txt", &[b'z'; 1_500_000]),
            ("zz page.html", b"<html>zz"),
        ] {
            let upload = Upload::new(name, bytes.to_vec()).unwrap();
            let file = attachments::attach(app, root, "zz", &owner, &upload)
                .unwrap()
                .file;
            if let Owner::Card(card) = &owner {
                let text = format!("![zz](attachment:{}) [zz](attachment:zz)", file.id);
                comments::create(app, root, "zz", card, text).unwrap();
            }
        }
    }
    wiki::archive(app, root, "zz", &old).unwrap();
    pages::link(app, root, "zz", &main, &child).unwrap();

    let mut paths: Vec<String> = [
        "board",
        "board/columns",
        "wiki",
        "wiki/recent",
        "wiki/changes",
        "wiki/tree",
        "pages",
        "pages?list=true",
        "activity",
        "activity?limit=3",
        "activity/feed",
        "analytics",
        "analytics?days=all&sort=comments",
        "search",
        "search?q=zz",
        "search?q=nope",
        "search?q=zz&limit=1",
    ]
    .iter()
    .map(|path| format!("/w/zz/{path}"))
    .collect();
    let board = boards::get(app, root, "zz", None).unwrap().id;
    for path in ["boards/", "board?board="] {
        paths.extend([&board, &away].map(|id| format!("/w/zz/{path}{id}")));
    }
    paths.extend([&board, &away].map(|id| format!("/w/zz/boards/{id}?moved=true")));
    paths.push("/w/zz/agents/now".into());
    for key in [&main, &base, &lost, &done, &kept] {
        for part in ["", "/content", "/history"] {
            paths.push(format!("/w/zz/cards/{key}{part}"));
        }
    }
    paths.push(format!("/w/zz/cards/{main}/comments/{}/edit", edited.id));
    for slug in [&top, &child, &old, &"zz-loose".to_owned()] {
        for part in [
            "",
            "/content",
            "/cards",
            "/versions",
            "/versions/list",
            "/versions/1",
            "/diff",
        ] {
            paths.push(format!("/w/zz/pages/{slug}{part}"));
        }
    }
    for part in [
        "diff?to=2",
        "diff?to=3",
        "diff?from=1&to=3",
        "versions/2",
        "versions?limit=2",
    ] {
        paths.push(format!("/w/zz/pages/{top}/{part}"));
    }
    // Its admin's pages, with something to say about each kind.
    for (kind, name, ban) in [
        (Kind::User, "rui", true),
        (Kind::User, "outsider", false),
        (Kind::Agent, "zz/zz-late", false),
        (Kind::Workspace, "loja", false),
    ] {
        let new = NewSuspension {
            shown: None,
            reason: "zz why".into(),
            note: Some("zz note".into()),
            until: (!ban).then_some(feedme::time::Timestamp(4_000_000_000_000)),
            ban,
        };
        suspensions::suspend(app, root, Via::Cli, kind, name, new).unwrap();
    }
    suspensions::reinstate(app, root, Via::Web, Kind::User, "outsider", "zz fine", None).unwrap();
    let reported = {
        let send = |actor: &Actor, what, id: Option<&str>| {
            let new = NewReport {
                what,
                id: id.map(Into::into),
                reason: "zz bad".into(),
            };
            reports::create(app, actor, "zz", new).unwrap().reference
        };
        let closed = send(root, What::Workspace, None);
        reports::read(app, root, Via::Web, &closed).unwrap();
        reports::close(app, root, Via::Cli, &closed, "zz done").unwrap();
        let comment = comments::list(app, root, "zz", &main, &Default::default()).unwrap();
        send(root, What::Page, Some(&top));
        send(&bot, What::Comment, Some(&comment.items[0].id));
        let files = attachments::list(app, root, "zz", None, &Default::default()).unwrap();
        let file = &files.items[0].file;
        [
            closed,
            send(root, What::Card, Some(&main)),
            send(root, What::File, Some(&file.id)),
        ]
    };
    // A file with every mark there is, one of each that is withheld, and what the admins are told of files.
    let files = attachments::list(app, root, "zz", None, &Default::default())
        .unwrap()
        .items;
    let id = |n: usize| files[n].file.id.clone();
    let codes: Vec<&str> = Concern::ALL.into_iter().map(Concern::code).collect();
    let set = |id: &str, column: &str, value: &str| {
        let sql = format!("UPDATE attachments SET {column} = ?2 WHERE id = ?1");
        assert_eq!(w.execute(&sql, [id, value]).unwrap(), 1);
    };
    set(&id(0), "marks", &json!(codes).to_string());
    set(&id(1), "scan", "infected");
    for code in codes.iter().chain(&["type_not_allowed"]) {
        let sql = "INSERT INTO file_refusals VALUES (unixepoch() / 86400, ?1, 3)";
        w.raw().execute(sql, [code]).unwrap();
    }
    let gone = attach("zz gone.html", b"<html>");
    records::remove(app, root, Via::Cli, &gone, "zz gone").unwrap();
    for file in &files {
        paths.push(format!("/w/zz/files/{}/about", file.file.id));
    }
    for query in [
        String::new(),
        "?missing=zz".into(),
        "?removed=1".into(),
        "?removed=2".into(),
        format!("/{}", id(0)),
    ] {
        paths.push(format!("/admin/files{query}"));
    }
    for reference in &reported {
        paths.push(format!("/admin/reports/{reference}"));
    }
    for query in [
        String::new(),
        format!("?card={main}"),
        format!("?page={top}"),
    ] {
        paths.push(format!("/w/zz/report{query}"));
    }
    for path in [
        "/reports",
        "/reports?limit=1",
        "/reports?closed=true",
        "",
        "/log",
        "/log?limit=2",
        "/overview",
        "/overview?days=90",
        "/database",
        "/usage",
        "/usage?window=week",
        "/usage?window=hour&kind=address",
        "/usage?kind=agent",
        "?limit=1",
        "/find?kind=agent&name=zz",
        "/users/ana",
        "/users/rui",
        "/users/root",
        "/agents/zz/zz-late",
        "/agents/zz/zz-bot",
        "/workspaces/loja",
        "/workspaces/zz",
    ] {
        paths.push(format!("/admin{path}"));
    }
    paths.extend(furnish_canvases(w, &main));
    paths.push("/w/loja/board".into());
    paths.push("/w/zz/projects".into());
    paths.extend(furnish_projects(w));
    // Every flag there is.
    w.execute(
        "INSERT INTO usage SELECT unixepoch() / 3600, 'address', 'zz', 100000, 100000, 100, 100",
        [],
    )
    .unwrap();
    w.raw()
        .execute_batch(
            "INSERT INTO usage_storage (workspace_id, hour, bytes) SELECT id, 1, 0 FROM workspaces;
             INSERT INTO usage_storage (workspace_id, hour, bytes) SELECT id, unixepoch() / 3600, 99999999 FROM workspaces;",
        )
        .unwrap();
    // Whatever can need attention, and a row of each kind.
    w.raw()
        .execute_batch(
            "UPDATE usage_storage SET files = 900 * 1024 * 1024;
             INSERT INTO usage SELECT unixepoch() / 3600, 'workspace', id, 9, 9, 0, 99 FROM workspaces
                 WHERE true ON CONFLICT DO UPDATE SET limited = 99;
             INSERT INTO overview_calls
                 SELECT unixepoch() / 3600, 'mcp', o.value, c.value, '1.0', 'refused', 'zz', 40, 4000, 100
                 FROM json_each('[\"zz-1\",\"zz-2\",\"zz-3\",\"zz-4\",\"zz-5\",\"zz-6\",\"zz-7\"]') o,
                      json_each('[\"\",\"other\",\"zz\"]') c;
             INSERT INTO overview_calls VALUES
                 (unixepoch() / 3600, 'cli', 'zz', 'feedme-cli', '0.1.0', 'failed', 'internal', 40, 0, 0);
             INSERT INTO overview_calls
                 SELECT unixepoch() / 3600, 'api', 'zz-' || value, '', '', 'done', '', 9, 0, 0
                 FROM json_each('[1,2,3,4,5,6]');
             INSERT INTO overview_times VALUES
                 (unixepoch() / 3600, 'cli', 'zz', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9);
             INSERT INTO overview_agent_refusals
                 SELECT unixepoch() / 3600, id, workspace_id, 'mcp', 'zz-1', 'zz', 40 FROM agents;
             INSERT INTO overview_agent_clients
                 SELECT id, 'cli', 'feedme-cli', '0.1.0', workspace_id, 1, unixepoch() / 3600 FROM agents;
             INSERT INTO overview_work SELECT workspaces.id, unixepoch() / 86400, w.value, 3 FROM workspaces,
                 json_each('[\"created\",\"completed\",\"took_longer\"]') w WHERE slug = 'zz';
             INSERT INTO overview_work SELECT workspaces.id, unixepoch() / 86400, w.value, 3 FROM workspaces,
                 json_each('[\"claimed\",\"took_under_1440\"]') w WHERE slug = 'loja';
             INSERT INTO overview_work SELECT workspaces.id, unixepoch() / 86400, w.value, 3 FROM workspaces,
                 json_each('[\"claimed\",\"took_under_4320\"]') w WHERE slug = 'casa';",
        )
        .unwrap();
    // Pages with nothing to show, and those outside a workspace.
    for path in [
        "board",
        "wiki",
        "pages",
        "activity?actor=nobody",
        "analytics",
        "agents",
        "agents/now",
        "connect",
    ] {
        paths.push(format!("/w/zz-bare/{path}"));
    }
    for path in [
        "/workspaces",
        "/design",
        "/login",
        "/nothing",
        "/login/language",
    ] {
        paths.push(path.into());
    }
    paths
}

/// A `{name}` that nothing was put in the place of.
fn left_over(html: &str) -> Option<String> {
    // The script fills these in itself.
    let html = match html.split_once(" data-ago=\"") {
        Some((before, rest)) => format!("{before}{}", rest.split_once('"').unwrap().1),
        None => html.to_owned(),
    };
    // The names of our own routes have them, in no language.
    let html: String = html
        .split("lang=\"zxx\">")
        .enumerate()
        .map(|(at, part)| match part.split_once('<') {
            Some((_, rest)) if at > 0 => rest,
            _ => part,
        })
        .collect();
    let inside = html
        .split('{')
        .skip(1)
        .filter_map(|rest| Some(rest.split_once('}')?.0));
    inside
        .filter(|name| !name.is_empty())
        .find(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .map(str::to_owned)
}

/// What an update makes again (`ui::live_region`). An announced region has to be there from the start: one that comes with
/// an update is read out once more, though it says what it did.
fn live(html: &str) -> impl Iterator<Item = &str> {
    html.match_indices(" data-live=\"").map(|(start, _)| {
        let rest = &html[start..];
        let (mut depth, mut at) = (1, 0);
        while depth > 0 {
            let open = rest[at..]
                .find("<div")
                .map_or(usize::MAX, |found| at + found);
            let close = at + rest[at..].find("</div>").expect("a region that ends");
            depth = if open < close { depth + 1 } else { depth - 1 };
            at = open.min(close) + 4;
        }
        &rest[..at]
    })
}

/// Follows a list to its second page, whose links differ.
fn next_page(html: &str) -> Option<String> {
    let at = html.find("cursor=").or_else(|| html.find("?comments="))?;
    let start = html[..at].rfind("href=\"")? + 6;
    let href = html[start..].split('"').next()?;
    Some(href.replace("&amp;", "&"))
}

#[tokio::test]
async fn every_page_is_whole_in_both_languages() {
    let w = World::new();
    let mut paths = furnish(&w);
    let users = [
        session(&w, "root"),
        session(&w, "ana"),
        session(&w, "outsider"),
    ];
    // The viewer sees a card without the form. Who is in no workspace gets an empty picker.
    let mut visits: Vec<(usize, String)> = paths.drain(..).map(|path| (0, path)).collect();
    visits.extend([(1, "/w/zz/cards/ZZ-1".into()), (2, "/workspaces".into())]);
    visits.extend([(1, "/w/zz/connect".into()), (1, "/w/zz/agents".into())]);
    visits.push((1, "/w/zz/projects".into()));
    // Its newest agent was given a token, and never came. This one did.
    let old = "UPDATE agent_tokens SET last_used_at = unixepoch() * 1000
        WHERE agent_id = (SELECT id FROM agents WHERE name = 'zz-bot')";
    w.execute(old, []).unwrap();
    for path in [
        "connect",
        "connect?agent=zz-bot",
        "connect?agent=zz-late",
        "agents",
    ] {
        visits.push((0, format!("/w/zz/{path}")));
    }
    let of = |name: &str| {
        let agent = feedme::service::agents::get(&w.app, &w.root, "zz", name)
            .unwrap()
            .id;
        let all = feedme::service::tokens::list_working(&w.app, &w.root, "zz").unwrap();
        let token = all.into_iter().find(|token| token.agent_id == agent);
        (agent, token.unwrap().id)
    };
    for name in ["zz-bot", "zz-late"] {
        let (agent, token) = of(name);
        for ask in ["revoke", "replace"] {
            visits.push((
                0,
                format!("/w/zz/agents/token?ask={ask}&agent={agent}&token={token}"),
            ));
        }
        visits.push((0, format!("/w/zz/agents?revoked={agent}")));
    }
    visits.push((0, "/admin/reports?done=0123456789ab".into()));
    visits.push((3, "/login".into()));
    let mut problems = BTreeSet::new();
    let mut seen = 0;
    while let Some((user, path)) = visits.pop() {
        let cookie = users.get(user).map_or("", String::as_str);
        let mut said = Vec::new();
        for code in LANGUAGES {
            let headers = [("cookie", cookie), ("accept-language", code)];
            let (status, html) = get(&w, &path, &headers).await;
            assert!(!status.is_server_error(), "{path}");
            if let Some(name) = left_over(&html) {
                problems.insert(format!("{path}: {{{name}}} is still there"));
            }
            for name in ["aria-live", "role=\"status\"", "role=\"alert\""] {
                if live(&html).any(|region| region.contains(name)) {
                    problems.insert(format!("{path}: {name} in what an update replaces"));
                }
            }
            assert!(
                !html.starts_with("<!") || in_language(&html, code),
                "{path}"
            );
            if code == "en"
                && !path.contains("cursor=")
                && !path.contains("comments=")
                && let Some(next) = next_page(&html)
            {
                visits.push((user, next));
            }
            said.push(texts(&html));
        }
        // And in the language that is made up of the English, where what no file has stands out.
        for code in ["en-XA", "ar-XB"] {
            let headers = [("cookie", cookie), ("accept-language", code)];
            let (_, html) = get(&w, &path, &headers).await;
            if let Some(name) = left_over(&html) {
                problems.insert(format!("{path}: {{{name}}} is still there in {code}"));
            }
            let direction = if code == "ar-XB" { "rtl" } else { "ltr" };
            assert!(
                !html.starts_with("<!")
                    || html.contains(&format!("<html lang=\"{code}\" dir=\"{direction}\"")),
                "{path}"
            );
            for text in outside_the_files(&html) {
                // /design has names and code for samples: `design_shows_either_language` lists them.
                if path != "/design" && !is_data(&text) {
                    problems.insert(format!("{path}: {text:?} is in no file of texts"));
                }
            }
        }
        seen += 1;
        for shared in said[0].intersection(&said[1]) {
            // /design has sample names and code: only its Portuguese is looked for, below.
            if path != "/design" && !may_be_shared(shared) {
                problems.insert(format!("{path}: {shared:?} is the same in both"));
            }
        }
        let accented = |c: char| "ãõçáéíóúâêôàÃÕÇÁÉÍÓÚÂÊÔÀ".contains(c);
        for text in &said[0] {
            if text.contains(accented) {
                problems.insert(format!("{path}: {text:?} in English"));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(seen > 70, "{seen}");
}

#[tokio::test]
async fn design_shows_either_language() {
    let w = World::new();
    let reader = [("accept-language", "pt-BR")];
    let (_, portuguese) = get(&w, "/design?theme=dark", &reader).await;
    let (_, english) = get(&w, "/design?theme=dark&language=en", &reader).await;
    assert!(in_language(&portuguese, "pt-BR") && in_language(&english, "en"));
    assert!(english.contains("data-theme=\"dark\""));
    assert!(english.contains("href=\"/design?language=pt-BR&amp;theme=dark\""));
    // The sample contents that do not depend on the language.
    let shared: BTreeSet<_> = texts(&english)
        .intersection(&texts(&portuguese))
        // Nor what connects an agent: addresses, commands and settings.
        .filter(|text| !may_be_shared(text) && !text.contains("feedme.example.com"))
        .cloned()
        .collect();
    let expected = [
        "--scope user",
        "-p 3000:3000 feedme",
        "\"feedme:/data\"",
        "abuse@example.org",
        "accent",
        "Ana Lima",
        "api",
        "Authorization: Bearer fdm_…",
        "Avatar",
        "blue",
        "bookshop",
        "brand",
        "bug",
        "claude",
        "Claude Code",
        "Codex",
        "codex",
        "codex exec",
        "codex-api",
        "danger",
        "Cursor",
        "default_tools_approval_mode = &quot;approve&quot;",
        "docker",
        "FEE-12",
        "feedme serve",
        "green",
        "ground",
        "infra",
        "line",
        "list",
        "LOG",
        "Login",
        "Markdown",
        "muted",
        "PDF",
        "promo/blaster",
        "Rui Costa",
        "run -v",
        "server.log",
        "site",
        "surface",
        "text",
        "throttle.rs",
        "violet",
        "volume",
        "yellow",
        "~/.codex/config.toml",
        "~/.cursor/mcp.json",
    ];
    assert_eq!(shared, expected.map(String::from).into());
}

/// What the projects' page, and moving a board, say when they refuse a change. All the words there are for it have a test
/// beside them, in web/projects.rs.
#[tokio::test]
async fn projects_refuse_in_the_language_beside_the_field() {
    let w = World::new();
    furnish_projects(&w);
    let (app, root) = (&w.app, &w.root);
    let session = session(&w, "root");
    let id = |slug: &str| projects::get(app, root, "zz-many", slug).unwrap().id;
    let (first, site, old) = (id("zz-many"), id("zz-site"), id("zz-old"));
    let only = projects::get(app, root, "casa", "casa").unwrap().id;
    let board = boards::get_in(app, root, "zz-many", Some("zz-many"), None).unwrap();
    let second = boards::get_in(app, root, "zz-many", Some("zz-site"), Some("zz second")).unwrap();
    let worker = w.agent("zz-many", "zz-second", Role::Member).actor;
    let claim = ClaimRequest {
        project: Some("zz-site".into()),
        ..ClaimRequest::default()
    };
    claims::claim(app, &worker, "zz-many", claim).unwrap();
    let (_, page) = get(&w, "/w/zz-many/projects", &[("cookie", &session)]).await;
    let token = csrf(&page);
    let here = "/w/zz-many/projects".to_owned();
    let of_board = format!("/w/zz-many/boards/{}", board.id);
    let of_second = format!("/w/zz-many/boards/{}", second.id);
    let about = |action: &'static str, project: &str, field: &'static str, value: &str| {
        vec![
            ("action", action.to_owned()),
            ("project", project.to_owned()),
            (field, value.to_owned()),
        ]
    };
    let new = |name: &str, prefix: &str| {
        vec![
            ("action", "create_project".to_owned()),
            ("name", name.to_owned()),
            ("prefix", prefix.to_owned()),
        ]
    };
    for (path, form, field, status) in [
        (&here, new("", ""), "name", 422),
        (&here, new("zz", "1-"), "prefix", 422),
        (&here, new("zz", "ZS"), "prefix", 409),
        (
            &here,
            about("rename_project", &site, "name", ""),
            "name",
            422,
        ),
        (&here, about("rename_project", &old, "name", "zz"), "", 409),
        (
            &here,
            about("set_slug", &site, "slug", "zz-old"),
            "slug",
            409,
        ),
        (&here, about("set_slug", &site, "slug", "É"), "slug", 422),
        (
            &here,
            about("set_prefix", &site, "prefix", "ZZM"),
            "prefix",
            409,
        ),
        (
            &here,
            about("set_prefix", &site, "prefix", "toolong"),
            "prefix",
            422,
        ),
        (&here, about("archive_project", &site, "name", ""), "", 409),
        (
            &"/w/casa/projects".to_owned(),
            about("archive_project", &only, "name", ""),
            "",
            409,
        ),
        // The only one that its project has.
        (
            &of_board,
            about("move_board", &site, "name", "zz new"),
            "",
            409,
        ),
        // The other project has one of this name.
        (
            &of_second,
            about("move_board", &first, "name", &board.name),
            "name",
            409,
        ),
        (
            &of_second,
            about("move_board", &first, "name", ""),
            "name",
            422,
        ),
        // It was archived while the page was open.
        (&of_second, about("move_board", &old, "name", "zz"), "", 409),
    ] {
        let mut form = form.clone();
        form.push(("csrf", token.to_owned()));
        let form = serde_urlencoded::to_string(form).unwrap();
        let mut said = Vec::new();
        for code in LANGUAGES {
            let headers = [("cookie", session.as_str()), ("accept-language", code)];
            let refused = send(&w, "POST", path, &headers, form.clone()).await;
            assert_eq!(refused.status(), status, "{path} {form}");
            let page = text(refused).await;
            assert!(in_language(&page, code), "{page}");
            assert_eq!(page.matches("id=\"refusal\"").count(), 1, "{form}");
            assert_eq!(page.matches(" autofocus").count(), 1, "{form}");
            let (before, why) = page.split_once("role=\"alert\"").expect(&form);
            let wrong = page.split("aria-invalid").nth(1).is_some();
            assert_eq!(wrong, !field.is_empty(), "{form}");
            if !field.is_empty() {
                // The nearest input before the refusal is the one that it is about, with what was typed.
                let input = before.rsplit("<input ").next().unwrap();
                assert!(
                    input.starts_with(&format!("name=\"{field}\"")),
                    "{form}: {input}"
                );
                assert!(input.contains("aria-invalid=\"true\""), "{form}: {input}");
            }
            let why = why.split_once('>').unwrap().1.split('<').next().unwrap();
            assert!(why.contains(' '), "{why}");
            said.push(why.to_owned());
        }
        assert_ne!(said[0], said[1]);
    }
}

/// What the board's settings say when they refuse a change, in one language and in the other.
#[tokio::test]
async fn the_settings_of_a_board_refuse_in_the_language() {
    let w = World::new();
    furnish(&w);
    let (app, root) = (&w.app, &w.root);
    let session = session(&w, "root");
    let board = boards::get(app, root, "zz", None).unwrap();
    let away = boards::list(app, root, "zz", true, &Default::default()).unwrap();
    let away = &away.items[0].id;
    let only = boards::get(app, root, "zz-bare", None).unwrap().id;
    let (_, page) = get(&w, "/w/zz/board", &[("cookie", &session)]).await;
    let token = csrf(&page);
    let [todo, doing] = [0, 1].map(|at| board.columns[at].id.as_str());
    let here = format!("/w/zz/boards/{}", board.id);
    for (path, form) in [
        (&here, vec![("action", "create_board"), ("name", "zz away")]),
        (&here, vec![("action", "rename_board"), ("name", "")]),
        (
            &here,
            vec![
                ("action", "rename_column"),
                ("column", todo),
                ("name", "done"),
            ],
        ),
        (&here, vec![("action", "delete_column"), ("column", todo)]),
        (&here, vec![("action", "delete_column"), ("column", doing)]),
        (&here, vec![("action", "delete_column"), ("column", "gone")]),
        (&here, vec![("action", "archive")]),
        (
            &format!("/w/zz/boards/{away}"),
            vec![("action", "rename_board"), ("name", "x")],
        ),
        (
            &format!("/w/zz-bare/boards/{only}"),
            vec![("action", "archive")],
        ),
    ] {
        let mut form = form.clone();
        form.push(("csrf", token));
        let form = serde_urlencoded::to_string(form).unwrap();
        let mut said = Vec::new();
        for code in LANGUAGES {
            let headers = [("cookie", session.as_str()), ("accept-language", code)];
            let refused = send(&w, "POST", path, &headers, form.clone()).await;
            assert!(refused.status().is_client_error(), "{form}");
            let page = text(refused).await;
            assert!(in_language(&page, code), "{page}");
            let (_, why) = page.split_once("role=\"alert\"").expect(&form);
            let why = why.split_once('>').unwrap().1.split('<').next().unwrap();
            assert!(why.contains(' '), "{why}");
            said.push(why.to_owned());
        }
        assert_ne!(said[0], said[1]);
    }
}

// ---- Sentences ----

/// The text of an activity, without its tags, its avatar and its time.
fn sentence(html: &str, id: i64) -> String {
    let (_, item) = html.split_once(&format!("id=\"event-{id}\"")).unwrap();
    let (_, item) = item.split_once("<p>").unwrap();
    let (item, _) = item.split_once("</p>").unwrap();
    let words: String = item
        .split('<')
        .map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text))
        .collect();
    words
}

#[tokio::test]
async fn activity_sentences_are_whole_in_each_language() {
    let w = World::new();
    let card = |more: Value| {
        let mut payload = json!({ "key": "X-1", "title": "Pix" });
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        payload
    };
    let change = |changes: Value| card(json!({ "changes": changes }));
    let moved = json!({ "from": "A", "to": "B" });
    let other = json!({ "blocker": { "key": "X-2", "title": "QR" } });
    let linked = json!({ "page": { "id": "p", "title": "Guia" } });
    let framed = json!({ "frame": { "id": "f", "title": "F" } });
    let frame = |more: Value| {
        let mut payload =
            json!({ "title": "F", "canvas": { "id": "c", "slug": "c", "name": "C" } });
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        payload
    };
    let page = |from: Value, to: Value| json!({ "title": "P", "from": from, "to": to });
    let under = |id: &str| json!({ "place": "wiki", "parent": { "id": id, "title": id } });
    let top = json!({ "place": "wiki", "parent": null });
    #[rustfmt::skip]
    let cases = [
        ("workspace", "created", json!({"name": "W"}), "created the workspace W", "criou o workspace W"),
        ("workspace", "renamed", json!({"from": "V", "name": "W"}), "renamed the workspace from V to W", "renomeou o workspace de V para W"),
        ("workspace", "card_prefix_changed", json!({"from": "A", "prefix": "B"}), "changed the prefix of the cards from A to B", "mudou o prefixo dos cards de A para B"),
        ("board", "moved", json!({"name": "Q", "from": "S", "to": "T"}), "moved the board Q from the project S to T", "moveu o board Q do projeto S para T"),
        ("project", "created", json!({"name": "S", "slug": "s", "card_prefix": "SIT"}), "created the project S", "criou o projeto S"),
        ("project", "renamed", json!({"from": "R", "name": "S"}), "renamed the project from R to S", "renomeou o projeto de R para S"),
        ("project", "slug_changed", json!({"name": "S", "from": "r", "to": "s"}), "changed the address of the project S from r to s", "mudou o endereço do projeto S de r para s"),
        ("project", "card_prefix_changed", json!({"name": "S", "from": "A", "prefix": "B"}), "changed the prefix of the cards of S from A to B", "mudou o prefixo dos cards de S de A para B"),
        ("project", "archived", json!({"name": "S"}), "archived the project S", "arquivou o projeto S"),
        ("project", "restored", json!({"name": "S"}), "restored the project S from the archive", "tirou o projeto S do arquivo"),
        ("card", "moved", card(json!({"from": "A", "to": "B", "project": {"from": "S", "to": "T"}})), "moved X-1 Pix from A in the project S to B in T", "moveu X-1 Pix de A, no projeto S, para B, em T"),
        ("card", "completed", card(json!({"from": "A", "to": "B", "project": {"from": "S", "to": "T"}})), "completed X-1 Pix and moved it from A in the project S to B in T", "concluiu X-1 Pix, movido de A, no projeto S, para B, em T"),
        ("page", "moved", page(json!({"place": "wiki", "parent": null, "project": "S"}), json!({"place": "wiki", "parent": null, "project": "T"})), "moved P from the project S to T", "moveu P do projeto S para T"),
        ("page", "moved", page(json!({"place": "loose", "parent": null, "project": "S"}), json!({"place": "loose", "parent": null, "project": "T"})), "moved P from the project S to T", "moveu P do projeto S para T"),
        ("page", "moved", page(json!({"place": "wiki", "parent": null, "project": "S"}), json!({"place": "wiki", "parent": {"id": "O", "title": "O"}, "project": "T"})), "moved P from the project S to T, in O", "moveu P do projeto S para T, dentro de O"),
        ("page", "moved", page(json!({"place": "wiki", "parent": null, "project": "S"}), json!({"place": "loose", "parent": null, "project": "S"})), "took P out of the tree", "tirou P da árvore"),
        ("member", "added", json!({"name": "Rui", "role": "viewer"}), "added Rui as viewer", "adicionou Rui como leitor"),
        ("member", "removed", json!({"name": "Rui"}), "removed Rui from the workspace", "removeu Rui do workspace"),
        ("member", "removed", json!({"name": "Rui", "agents": ["bot", "ci"]}), "removed Rui from the workspace, which revoked the tokens of bot, ci", "removeu Rui do workspace, o que revogou os tokens de bot, ci"),
        ("member", "role_changed", json!({"name": "Rui", "from": "viewer", "role": "member"}), "changed the role of Rui from viewer to member", "mudou o papel de Rui de leitor para membro"),
        ("agent", "created", json!({"name": "bot", "role": "member"}), "created the agent bot as member", "criou o agente bot como membro"),
        ("agent", "connected", json!({"name": "bot", "label": "cli"}), "connected, with the token cli", "se conectou, com o token cli"),
        ("agent", "deactivated", json!({"name": "bot"}), "deactivated the agent bot", "desativou o agente bot"),
        ("token", "created", json!({"label": "cli", "agent": "bot"}), "created the token cli for bot", "criou o token cli para bot"),
        ("token", "revoked", json!({"label": "cli", "agent": "bot"}), "revoked the token cli of bot", "revogou o token cli de bot"),
        ("token", "revoked", json!({"label": "mcp", "agent": "bot", "ended_by": "code"}), "connected with a code, which ended its token mcp, never used", "se conectou com um código, o que encerrou o token mcp, que nunca foi usado"),
        ("token", "revoked", json!({"label": "mcp", "agent": "bot", "ended_by": "new"}), "made a new way to connect bot, which ended the token mcp, never used", "gerou um novo jeito de conectar bot, o que encerrou o token mcp, que nunca foi usado"),
        ("board", "created", json!({"name": "B"}), "created the board B", "criou o board B"),
        ("board", "renamed", json!({"from": "A", "name": "B"}), "renamed the board from A to B", "renomeou o board de A para B"),
        ("board", "archived", json!({"name": "B"}), "archived the board B", "arquivou o board B"),
        ("board", "restored", json!({"name": "B"}), "restored the board B from the archive", "tirou o board B do arquivo"),
        ("column", "created", json!({"name": "C", "board": "B"}), "created the column C on the board B", "criou a coluna C do board B"),
        ("column", "renamed", json!({"from": "D", "name": "C", "board": "B"}), "renamed the column from D to C on the board B", "renomeou a coluna de D para C do board B"),
        ("column", "reordered", json!({"name": "C", "board": "B"}), "reordered the column C on the board B", "mudou a ordem da coluna C do board B"),
        ("column", "deleted", json!({"name": "C", "board": "B"}), "deleted the column C from the board B", "excluiu a coluna C do board B"),
        ("card", "created", card(json!({"column": "A"})), "created X-1 Pix in A", "criou X-1 Pix em A"),
        ("card", "updated", change(json!({"title": {}})), "changed the title of X-1 Pix", "mudou o título de X-1 Pix"),
        ("card", "updated", change(json!({"title": {}, "description": {}, "labels": {}})), "changed the title, the description and the labels of X-1 Pix", "mudou o título, a descrição e as etiquetas de X-1 Pix"),
        ("card", "updated", change(json!({"priority": {"from": "none", "to": "urgent"}, "assignee": {"from": null, "to": "bot"}})), "changed the priority (none → urgent) and the assignee (no one → bot) of X-1 Pix", "mudou a prioridade (nenhuma → urgente) e o responsável (ninguém → bot) de X-1 Pix"),
        ("card", "moved", card(moved.clone()), "moved X-1 Pix from A to B", "moveu X-1 Pix de A para B"),
        ("card", "reordered", card(json!({"column": "A"})), "reordered X-1 Pix in A", "mudou a ordem de X-1 Pix em A"),
        ("card", "archived", card(json!({})), "archived X-1 Pix", "arquivou X-1 Pix"),
        ("card", "restored", card(json!({})), "restored X-1 Pix from the archive", "tirou X-1 Pix do arquivo"),
        ("card", "claimed", card(json!({})), "claimed X-1 Pix", "começou a trabalhar em X-1 Pix"),
        ("card", "claimed", card(moved.clone()), "claimed X-1 Pix and moved it from A to B", "começou a trabalhar em X-1 Pix, movido de A para B"),
        ("card", "released", card(json!({})), "released X-1 Pix", "liberou X-1 Pix"),
        ("card", "released", card(json!({"agent_id": "a", "agent": "bot"})), "released X-1 Pix, which was claimed by bot", "liberou X-1 Pix, que estava com bot"),
        ("card", "completed", card(moved), "completed X-1 Pix and moved it from A to B", "concluiu X-1 Pix, movido de A para B"),
        ("card", "claim_expired", card(json!({})), "went silent and lost X-1 Pix: the claim expired", "ficou sem sinal e perdeu X-1 Pix: o claim expirou"),
        ("card", "claim_expired", card(json!({"expired_at": "2026-12-01T00:00:00Z"})), "went silent and lost X-1 Pix: the claim expired 1 Dec 2026", "ficou sem sinal e perdeu X-1 Pix: o claim expirou 01/12/2026"),
        ("card", "released", card(json!({"agent_id": "a", "agent": "bot", "from": "A", "to": "B"})), "released X-1 Pix, which was claimed by bot, and moved it back from A to B", "liberou X-1 Pix, que estava com bot, de volta de A para B"),
        ("card", "file_attached", card(json!({"file": "a.png"})), "attached a.png to X-1 Pix", "anexou a.png a X-1 Pix"),
        ("card", "file_removed", card(json!({"file": "a.png"})), "removed the file a.png from X-1 Pix", "removeu o arquivo a.png de X-1 Pix"),
        ("card", "file_attached", card(json!({"count": 3})), "attached 3 files to X-1 Pix", "anexou 3 arquivos a X-1 Pix"),
        ("page", "file_attached", json!({"title": "P", "file": "a.png"}), "attached a.png to the page P", "anexou a.png à página P"),
        ("page", "file_removed", json!({"title": "P", "file": "a.png"}), "removed the file a.png from the page P", "removeu o arquivo a.png da página P"),
        ("page", "file_attached", json!({"title": "P", "count": 3}), "attached 3 files to the page P", "anexou 3 arquivos à página P"),
        ("card", "commented", card(json!({})), "commented on X-1 Pix", "comentou em X-1 Pix"),
        ("card", "comment_edited", card(json!({})), "edited a comment on X-1 Pix", "editou um comentário em X-1 Pix"),
        ("card", "blocked", card(other.clone()), "marked X-1 Pix as blocked by X-2 QR", "marcou X-1 Pix como bloqueado por X-2 QR"),
        ("card", "unblocked", card(other), "marked X-1 Pix as no longer blocked by X-2 QR", "removeu o bloqueio de X-1 Pix por X-2 QR"),
        ("card", "page_linked", card(linked.clone()), "linked the page Guia to X-1 Pix", "vinculou a página Guia a X-1 Pix"),
        ("card", "page_unlinked", card(linked), "unlinked the page Guia from X-1 Pix", "desvinculou a página Guia de X-1 Pix"),
        ("card", "mentioned", card(json!({"in": {"kind": "card", "key": "X-2", "title": "QR"}})), "mentioned X-1 Pix in X-2 QR", "mencionou X-1 Pix em X-2 QR"),
        ("card", "mentioned", card(json!({"in": {"kind": "page", "id": "p", "title": "Guia"}})), "mentioned X-1 Pix in Guia", "mencionou X-1 Pix em Guia"),
        ("page", "created", json!({"title": "P"}), "created the page P", "criou a página P"),
        ("page", "created", json!({"title": "P", "place": "loose"}), "created the loose page P", "criou a página P, solta"),
        ("page", "created", json!({"title": "P", "parent": {"title": "Q"}}), "created the page P in Q", "criou a página P em Q"),
        ("page", "edited", json!({"title": "P", "version": 2, "summary": "S"}), "edited the page P (version 2): S", "mudou a página P (versão 2): S"),
        ("page", "edited", json!({"title": "P", "version": 2, "previous_title": "O"}), "edited the page O, now P (version 2)", "mudou a página O, agora P (versão 2)"),
        ("page", "restored", json!({"title": "P", "version": 3, "restored_from": 1}), "restored version 1 of P (version 3)", "restaurou a versão 1 de P (versão 3)"),
        ("page", "renamed", json!({"title": "P", "from": "a", "to": "b"}), "changed the address of P from a to b", "mudou o endereço de P de a para b"),
        ("page", "labeled", json!({"title": "P", "to": ["x", "y"]}), "labelled P with x, y", "etiquetou P com x, y"),
        ("page", "labeled", json!({"title": "P", "to": []}), "removed the labels of P", "tirou as etiquetas de P"),
        ("page", "moved", page(top.clone(), json!({"place": "loose"})), "took P out of the tree", "tirou P da árvore"),
        ("page", "moved", page(under("Q"), under("Q")), "reordered P in the tree", "mudou a ordem de P na árvore"),
        ("page", "moved", page(top.clone(), under("Q")), "moved P to Q", "moveu P para Q"),
        ("page", "moved", page(under("Q"), top), "moved P to the top of the tree", "moveu P para o topo da árvore"),
        ("page", "archived", json!({"title": "P", "descendants": 0}), "archived P", "arquivou P"),
        ("canvas", "created", json!({"name": "C"}), "created the canvas C", "criou o canvas C"),
        ("canvas", "renamed", json!({"from": "B", "name": "C"}), "renamed the canvas B to C", "renomeou o canvas B para C"),
        ("canvas", "slug_changed", json!({"name": "C", "from": "b", "to": "c"}), "changed the address of the canvas C from b to c", "mudou o endereço do canvas C de b para c"),
        ("canvas", "archived", json!({"name": "C"}), "archived the canvas C", "arquivou o canvas C"),
        ("canvas", "unarchived", json!({"name": "C"}), "unarchived the canvas C", "desarquivou o canvas C"),
        ("frame", "created", frame(json!({"summary": null})), "published F on C", "publicou F em C"),
        ("frame", "published", frame(json!({"version": 3, "summary": "larger"})), "published version 3 of F: larger", "publicou a versão 3 de F: larger"),
        ("frame", "restored", frame(json!({"version": 3, "restored_from": 1})), "published version 1 of F again, as version 3", "publicou de novo a versão 1 de F, como versão 3"),
        ("frame", "renamed", frame(json!({"from": "E"})), "renamed the frame E to F", "renomeou o frame E para F"),
        ("frame", "archived", frame(json!({})), "archived the frame F", "arquivou o frame F"),
        ("frame", "unarchived", frame(json!({})), "unarchived the frame F", "desarquivou o frame F"),
        ("frame", "commented", frame(json!({"comment_id": "c"})), "commented on the frame F", "comentou no frame F"),
        ("frame", "commented", frame(json!({"comment_id": "c", "reply_to_id": "b"})), "replied to a comment on the frame F", "respondeu a um comentário no frame F"),
        ("frame", "comment_edited", frame(json!({"comment_id": "c"})), "edited a comment on the frame F", "editou um comentário no frame F"),
        ("frame", "comment_resolved", frame(json!({"comment_id": "c"})), "resolved a comment on the frame F", "resolveu um comentário no frame F"),
        ("frame", "comment_reopened", frame(json!({"comment_id": "c"})), "reopened a comment on the frame F", "reabriu um comentário no frame F"),
        ("card", "frame_linked", card(framed.clone()), "linked the frame F to X-1 Pix", "vinculou o frame F a X-1 Pix"),
        ("card", "frame_unlinked", card(framed.clone()), "unlinked the frame F from X-1 Pix", "desvinculou o frame F de X-1 Pix"),
        ("card", "mentioned", card(json!({"in": {"kind": "frame", "id": "f", "title": "F"}})), "mentioned X-1 Pix in F", "mencionou X-1 Pix em F"),
        ("page", "archived", json!({"title": "P", "descendants": 1}), "archived P and one page below it", "arquivou P e uma página abaixo dela"),
        ("page", "unarchived", json!({"title": "P", "descendants": 2}), "unarchived P and 2 pages below it", "desarquivou P e 2 páginas abaixo dela"),
    ];
    let raw = w.raw_of("casa");
    let mut expected = Vec::new();
    for (kind, verb, payload, english, portuguese) in &cases {
        raw.execute(
            "INSERT INTO events (project_id, actor_kind, verb, subject_type, subject_id, payload, created_at)
             SELECT workspace_id, 'system', ?1, ?2, 'subject', ?3, unixepoch() * 1000 FROM meta",
            (verb, kind, payload.to_string()),
        )
        .unwrap();
        expected.push((raw.last_insert_rowid(), [english, portuguese]));
    }
    let session = session(&w, "ana");
    for (n, code) in LANGUAGES.into_iter().enumerate() {
        let headers = [("cookie", session.as_str()), ("accept-language", code)];
        let (_, feed) = get(
            &w,
            "/w/casa/activity?subject_id=subject&limit=100",
            &headers,
        )
        .await;
        for (id, sentences) in &expected {
            assert_eq!(sentence(&feed, *id), format!("feedme {}", sentences[n]));
        }
    }
}

#[tokio::test]
async fn a_card_does_not_name_itself_in_its_history() {
    let w = World::new();
    let new = NewCard {
        title: "Pix".into(),
        ..NewCard::default()
    };
    let key = cards::create(&w.app, &w.ana, "casa", new).unwrap().key;
    comments::create(&w.app, &w.ana, "casa", &key, "oi".into()).unwrap();
    let session = session(&w, "rui");
    for (code, sentences) in [
        ("en", ["created the card in ", "commented on the card"]),
        ("pt-BR", ["criou o card em ", "comentou no card"]),
    ] {
        let headers = [("cookie", session.as_str()), ("accept-language", code)];
        let (_, history) = get(&w, &format!("/w/casa/cards/{key}/history"), &headers).await;
        for sentence in sentences {
            assert!(history.contains(sentence), "{sentence} in {history}");
        }
    }
}
