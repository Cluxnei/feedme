//! Reports of abuse: who can send one, about what, and that an instance admin sees that and no more.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::attachments::{self, Attachment, Owner, Upload};
use feedme::service::audit::{self, Via};
use feedme::service::board::cards::{self, CardPatch, NewCard};
use feedme::service::board::comments;
use feedme::service::reports::{self, NewReport, Receipt, What};
use feedme::service::{Actor, Role, auth, wiki};
use feedme::{Error, Result};
use serde_json::json;

fn report(w: &World, by: &Actor, slug: &str, what: What, id: Option<&str>) -> Result<Receipt> {
    let new = NewReport {
        what,
        id: id.map(Into::into),
        reason: "It is spam".into(),
    };
    reports::create(&w.app, by, slug, new)
}

fn card(w: &World, slug: &str, title: &str) -> String {
    let new = NewCard {
        title: title.into(),
        description: format!("about {title}"),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.root, slug, new).unwrap().key
}

#[test]
fn everybody_in_a_workspace_can_and_nobody_else() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let key = card(&w, "casa", "bad");
    let comment = comments::create(&w.app, &w.ana, "casa", &key, "buy".into()).unwrap();
    let new = wiki::NewPage {
        title: "Offer".into(),
        body: "cheap".into(),
        ..Default::default()
    };
    let page = wiki::create(&w.app, &w.ana, "casa", new).unwrap().slug;
    let elsewhere = card(&w, "loja", "other");
    for actor in [&w.root, &w.ana, &w.rui, &agent.actor] {
        report(&w, actor, "casa", What::Card, Some(&key)).unwrap();
        report(&w, actor, "casa", What::Comment, Some(&comment.id)).unwrap();
        report(&w, actor, "casa", What::Page, Some(&page)).unwrap();
        report(&w, actor, "casa", What::Workspace, None).unwrap();
        // Of another workspace, whether they are in it or not.
        let other = report(&w, actor, "casa", What::Card, Some(&elsewhere));
        assert!(matches!(other, Err(Error::NotFound("card"))));
    }
    let refused = report(&w, &w.outsider, "casa", What::Card, Some(&key));
    assert!(matches!(refused, Err(Error::NotFound("workspace"))));
    let refused = report(&w, &agent.actor, "loja", What::Comment, Some(&comment.id));
    assert!(matches!(refused, Err(Error::NotFound("workspace"))));
    let refused = report(&w, &w.root, "loja", What::Comment, Some(&comment.id));
    assert!(matches!(refused, Err(Error::NotFound("comment"))));
    let vague = report(&w, &w.ana, "casa", What::Card, None);
    assert!(matches!(vague, Err(Error::Invalid { field: "id", .. })));
    assert_eq!(w.count("SELECT count(*) FROM reports"), 16);
    // The workspace's own log does not tell.
    assert_eq!(
        w.count("SELECT count(*) FROM events WHERE verb LIKE '%report%'"),
        0
    );
}

#[test]
fn an_admin_reads_a_copy_of_what_was_reported_and_that_is_recorded() {
    let w = World::new();
    let key = card(&w, "casa", "bad");
    comments::create(&w.app, &w.ana, "casa", &key, "nobody reported this".into()).unwrap();
    let sent = report(&w, &w.rui, "casa", What::Card, Some(&key)).unwrap();
    let patch = CardPatch {
        title: Some("innocent".into()),
        description: Some("innocent".into()),
        ..CardPatch::default()
    };
    cards::update(&w.app, &w.root, "casa", &key, patch).unwrap();

    let list = |closed| {
        reports::list(&w.app, &w.root, closed, &Default::default())
            .unwrap()
            .items
    };
    let waiting = list(false);
    assert_eq!(
        (waiting.len(), waiting[0].reference.as_str()),
        (1, sent.reference.as_str())
    );
    assert_eq!(reports::waiting(&w.app, &w.root).unwrap(), 1);
    // The list has no copy, and is not recorded.
    assert!(
        !serde_json::to_string(&waiting)
            .unwrap()
            .contains("about bad")
    );
    let log = || {
        audit::list(&w.app, &w.root, None, &Default::default())
            .unwrap()
            .items
    };
    assert!(log().is_empty());

    let read = reports::read(&w.app, &w.root, Via::Web, &sent.reference).unwrap();
    assert_eq!(
        (read.title.as_str(), read.body.as_str()),
        (&*format!("{key} bad"), "about bad")
    );
    assert_eq!(read.summary.reporter.name, "rui");
    assert_eq!(read.summary.author.as_ref().unwrap().name, "root");
    assert!(
        !serde_json::to_string(&read)
            .unwrap()
            .contains("nobody reported this")
    );
    assert_eq!(log()[0].action, "read_report");
    assert_eq!(log()[0].subject.name, "casa");
    assert_eq!(log()[0].details["report"], sent.reference.as_str());

    reports::close(&w.app, &w.root, Via::Web, &sent.reference, "warned them").unwrap();
    let again = reports::close(&w.app, &w.root, Via::Web, &sent.reference, "again");
    assert!(matches!(again, Err(Error::Conflict(_))));
    assert_eq!((list(false).len(), list(true).len()), (0, 1));
    assert_eq!(
        (log()[0].action.as_str(), log()[0].reason.as_str()),
        ("closed_report", "warned them")
    );

    // The copy goes in the end, and only then.
    reports::forget(&w.app).unwrap();
    let copy = || w.count("SELECT count(*) FROM reports WHERE body <> ''");
    assert_eq!(copy(), 1);
    w.raw()
        .execute("UPDATE reports SET closed_at = 1", [])
        .unwrap();
    reports::forget(&w.app).unwrap();
    assert_eq!(copy(), 0);
}

#[test]
fn only_an_instance_admin_reads_and_closes() {
    let w = World::new();
    let agent = w.agent("casa", "boss", Role::Admin);
    let sent = report(&w, &w.rui, "casa", What::Workspace, None)
        .unwrap()
        .reference;
    for actor in [&agent.actor, &w.ana, &w.rui, &w.outsider] {
        assert!(reports::list(&w.app, actor, false, &Default::default()).is_err());
        assert!(reports::waiting(&w.app, actor).is_err());
        let read = reports::read(&w.app, actor, Via::Web, &sent);
        assert!(matches!(read, Err(Error::Forbidden(_))));
        let closed = reports::close(&w.app, actor, Via::Web, &sent, "x");
        assert!(matches!(closed, Err(Error::Forbidden(_))));
    }
    assert_eq!(w.count("SELECT count(*) FROM audit"), 0);
    assert_eq!(
        w.count("SELECT count(*) FROM reports WHERE closed_at IS NULL"),
        1
    );
}

#[test]
fn a_flood_of_reports_is_held_up() {
    let w = World::new();
    let keys: Vec<String> = (0..12)
        .map(|n| card(&w, "casa", &format!("n{n}")))
        .collect();
    let first = report(&w, &w.rui, "casa", What::Card, Some(&keys[0])).unwrap();
    // The same thing again is the same report.
    let again = report(&w, &w.rui, "casa", What::Card, Some(&keys[0])).unwrap();
    assert_eq!(first.reference, again.reference);
    for key in &keys[1..10] {
        report(&w, &w.rui, "casa", What::Card, Some(key)).unwrap();
    }
    let refused = report(&w, &w.rui, "casa", What::Card, Some(&keys[10]));
    assert!(matches!(refused, Err(Error::RateLimited { retry_after }) if retry_after > 86_000));
    report(&w, &w.ana, "casa", What::Card, Some(&keys[10])).unwrap();
    // Many hands in one workspace do not get around it, nor hold up another workspace.
    for n in 0..5 {
        let agent = w.agent("casa", &format!("bot-{n}"), Role::Member);
        for key in &keys[..10] {
            let _ = report(&w, &agent.actor, "casa", What::Card, Some(key));
        }
    }
    assert_eq!(w.count("SELECT count(*) FROM reports"), 50);
    let elsewhere = card(&w, "loja", "x");
    report(&w, &w.root, "loja", What::Card, Some(&elsewhere)).unwrap();
}

#[tokio::test]
async fn agents_report_over_the_api_and_mcp() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let key = card(&w, "casa", "bad");
    comments::create(&w.app, &w.ana, "casa", &key, "Buy these pills now".into()).unwrap();
    let body = json!({ "type": "card", "id": key, "reason": "spam" });
    let (status, answer) = w
        .api(&agent.token, "POST", "/workspaces/casa/reports", Some(body))
        .await;
    assert_eq!(status, 201);
    assert_eq!(answer["reference"].as_str().unwrap().len(), 12);
    // Sending is all there is.
    let (status, _) = w
        .api(&agent.token, "GET", "/workspaces/casa/reports", None)
        .await;
    assert_eq!(status, 405);

    let mcp = async |arguments: serde_json::Value| {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "report_abuse", "arguments": arguments } });
        let request = Request::post("/mcp")
            .header(header::HOST, "feedme.example.com")
            .header(header::AUTHORIZATION, format!("Bearer {}", agent.token))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(call.to_string()))
            .unwrap();
        text(w.send(request).await).await
    };
    let said = mcp(json!({ "card": key, "comment": "these pills", "reason": "spam" })).await;
    assert!(
        said.contains("reported to whoever runs this server"),
        "{said}"
    );
    assert_eq!(
        w.count("SELECT count(*) FROM reports WHERE body = 'Buy these pills now'"),
        1
    );
    let said = mcp(json!({ "card": key, "comment": "not there", "reason": "spam" })).await;
    assert!(
        said.contains("comment not found") && said.contains("get_card"),
        "{said}"
    );
    let file = attach(&w, &Owner::Card(key.clone()), "pills.txt", b"pills").file;
    let id = format!("attachment:{}", file.id);
    let said = mcp(json!({ "file": id, "reason": "spam" })).await;
    assert!(said.contains("reported to whoever"), "{said}");
    let of_file =
        "SELECT count(*) FROM reports WHERE subject_type = 'file' AND title = 'pills.txt'";
    assert_eq!(w.count(of_file), 1);
    let said = mcp(json!({ "file": "nothing", "reason": "spam" })).await;
    assert!(said.contains("list the files"), "{said}");
    let said = mcp(json!({ "card": key, "file": id, "reason": "spam" })).await;
    assert!(said.contains("report one thing"), "{said}");
    let said = mcp(json!({ "card": key, "page": "x", "reason": "spam" })).await;
    assert!(said.contains("report one thing"), "{said}");
}

fn attach(w: &World, owner: &Owner, name: &str, bytes: &[u8]) -> Attachment {
    let upload = Upload::new(name, bytes.to_vec()).unwrap();
    attachments::attach(&w.app, &w.ana, "casa", owner, &upload).unwrap()
}

/// What is said of the file, and never the file.
#[tokio::test]
async fn a_file_is_reported_by_what_is_known_about_it() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Viewer);
    let key = card(&w, "casa", "innocent");
    let file = attach(
        &w,
        &Owner::Card(key.clone()),
        "bad <b>.txt",
        b"zz secret bytes",
    );
    let send = async |slug: &str, id: &str| {
        let body = json!({ "type": "file", "id": id, "reason": "stolen" });
        let path = format!("/workspaces/{slug}/reports");
        w.api(&agent.token, "POST", &path, Some(body)).await
    };
    let (status, answer) = send("casa", &file.file.id).await;
    assert_eq!(status, 201, "{answer}");
    assert_eq!(send("casa", "nothing").await.0, 404);
    // Of another workspace.
    let spy = w.agent("loja", "spy", Role::Member);
    let body = json!({ "type": "file", "id": file.file.id, "reason": "x" });
    let elsewhere = w.api(&spy.token, "POST", "/workspaces/loja/reports", Some(body));
    assert_eq!(elsewhere.await.0, 404);

    // It is still told once the file is gone.
    attachments::remove(&w.app, &w.ana, "casa", &file.file.id).unwrap();
    let reference = answer["reference"].as_str().unwrap();
    let read = reports::read(&w.app, &w.root, Via::Web, reference).unwrap();
    assert_eq!(read.title, "bad <b>.txt");
    let told = serde_json::to_string(&read).unwrap();
    for part in ["text/plain", "15", &file.sha256] {
        assert!(told.contains(part), "{part} in {told}");
    }
    assert!(
        !told.contains("zz secret") && !told.contains("innocent"),
        "{told}"
    );
    assert_eq!(read.summary.author.unwrap().name, "ana");

    w.raw()
        .execute("UPDATE reports SET closed_at = 1", [])
        .unwrap();
    reports::forget(&w.app).unwrap();
    let read = reports::read(&w.app, &w.root, Via::Web, reference).unwrap();
    assert!(!serde_json::to_string(&read).unwrap().contains(&file.sha256));
}

#[tokio::test]
async fn a_person_reports_on_the_web_and_an_admin_deals_with_it() {
    let w = World::new();
    let key = card(&w, "casa", "bad <b>title</b>");
    let send = async |cookie: &str, method: &str, path: &str, form: &[(&str, &str)]| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serde_urlencoded::to_string(form).unwrap()))
            .unwrap();
        let response = w.send(request).await;
        (response.status(), text(response).await)
    };
    let log_in = |name| {
        format!(
            "feedme_session={}",
            auth::log_in(&w.app, name, PASSWORD, "x").unwrap()
        )
    };
    let csrf = |page: &str| {
        let (_, rest) = page.split_once("name=\"csrf\" value=\"").unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    let (rui, root) = (log_in("rui"), log_in("root"));

    let (_, page) = send(&rui, "GET", &format!("/w/casa/cards/{key}"), &[]).await;
    let form = format!("/w/casa/report?card={key}");
    assert!(page.contains(&format!("href=\"{form}\"")));
    let (_, page) = send(&rui, "GET", &form, &[]).await;
    let (what, token) = (format!("card:{key}"), csrf(&page));
    let (status, page) = send(
        &rui,
        "POST",
        &form,
        &[("csrf", &token), ("what", &what), ("reason", " ")],
    )
    .await;
    assert!(status == 422 && page.contains("role=\"alert\""));
    let (status, _) = send(&rui, "POST", &form, &[("what", &what), ("reason", "spam")]).await;
    assert!(status.is_client_error());
    let (status, page) = send(
        &rui,
        "POST",
        &form,
        &[("csrf", &token), ("what", &what), ("reason", "spam")],
    )
    .await;
    assert!(status == 200 && page.contains("Report sent"));

    let reference = reports::list(&w.app, &w.root, false, &Default::default())
        .unwrap()
        .items[0]
        .reference
        .clone();
    let path = format!("/admin/reports/{reference}");
    assert_eq!(send(&rui, "GET", &path, &[]).await.0, StatusCode::NOT_FOUND);
    let (_, page) = send(&root, "GET", "/admin", &[]).await;
    assert!(page.contains("1 report is waiting"));
    let (_, page) = send(&root, "GET", &path, &[]).await;
    // As text, whatever is in it.
    assert!(page.contains("about bad &lt;b&gt;title") && page.contains("/admin/users/rui"));
    assert_eq!(
        w.count("SELECT count(*) FROM audit WHERE action = 'read_report'"),
        1
    );
    let done = [("csrf", &*csrf(&page)), ("outcome", "removed")];
    assert_eq!(
        send(&root, "POST", &path, &done).await.0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&root, "POST", &path, &done).await.0,
        StatusCode::CONFLICT
    );
    // Back to those that wait, with the focus right before them.
    let (_, page) = send(
        &root,
        "GET",
        &format!("/admin/reports?done={reference}"),
        &[],
    )
    .await;
    assert_eq!(page.matches(" autofocus").count(), 1);
    let (_, said) = page.split_once(" autofocus").unwrap();
    assert!(
        said.split("</p>").next().unwrap().contains(&reference),
        "{page}"
    );
    let (_, page) = send(&root, "GET", "/admin/reports?done=%3Cb%3E", &[]).await;
    assert!(!page.contains(" autofocus"), "{page}");
    let (_, page) = send(&root, "GET", "/admin/log", &[]).await;
    assert!(page.contains("dealt with the report"));

    // A file of the card, or of a page: the admin is told what it is, with no way to it.
    let new = wiki::NewPage {
        title: "Offer".into(),
        ..Default::default()
    };
    let offer = wiki::create(&w.app, &w.ana, "casa", new).unwrap().slug;
    let on_page = attach(
        &w,
        &Owner::Page(offer.clone()),
        "leaflet.txt",
        b"zz leaflet",
    );
    let on_card = attach(&w, &Owner::Card(key.clone()), "bad <i>.txt", b"zz bytes");
    let (_, page) = send(&rui, "GET", &format!("/w/casa/report?page={offer}"), &[]).await;
    assert!(page.contains(&format!("value=\"file:{}\"", on_page.file.id)));
    let (_, page) = send(&rui, "GET", &form, &[]).await;
    let what = format!("file:{}", on_card.file.id);
    assert!(page.contains(&format!("value=\"{what}\"")) && !page.contains("leaflet"));
    let filled = [("csrf", &*token), ("what", &*what), ("reason", "stolen")];
    assert_eq!(send(&rui, "POST", &form, &filled).await.0, StatusCode::OK);
    let waiting = reports::list(&w.app, &w.root, false, &Default::default()).unwrap();
    let path = format!("/admin/reports/{}", waiting.items[0].reference);
    let (_, page) = send(&root, "GET", &path, &[]).await;
    for part in [
        "bad &lt;i&gt;.txt",
        "text/plain",
        "8\u{a0}bytes",
        &on_card.sha256,
    ] {
        assert!(page.contains(part), "{part} in {page}");
    }
    // To remove it, and no way to open it.
    assert!(page.contains(&format!("\"/admin/files/{}\"", on_card.file.id)));
    assert!(
        !page.contains("/w/") && !page.contains("zz bytes"),
        "{page}"
    );
}
