//! The wiki: its service, its endpoints and its pages.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::page::PageRequest;
use feedme::service::auth::log_in;
use feedme::service::wiki::{
    self, Content, Edit, Filter, Move, NewPage, NewSection, PageInfo, Place, Replace, Restore,
    TreeNode, View,
};
use feedme::service::{Actor, Role, events, search};
use feedme::{Error, Result};
use serde_json::{Value, json};

fn all() -> PageRequest {
    PageRequest::default()
}

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

/// The wiki of `casa` as ana, a member, uses it.
struct Wiki {
    w: World,
}

impl Wiki {
    fn new() -> Self {
        Self { w: World::new() }
    }

    fn new_page(&self, new: NewPage) -> PageInfo {
        wiki::create(&self.w.app, &self.w.ana, "casa", new).unwrap()
    }

    fn page(&self, title: &str, body: &str) -> PageInfo {
        self.new_page(NewPage {
            title: title.into(),
            body: body.into(),
            ..NewPage::default()
        })
    }

    fn under(&self, title: &str, parent: &str) -> PageInfo {
        self.new_page(NewPage {
            title: title.into(),
            parent: Some(parent.into()),
            ..NewPage::default()
        })
    }

    fn loose(&self, title: &str) -> PageInfo {
        self.new_page(NewPage {
            title: title.into(),
            place: Place::Loose,
            ..NewPage::default()
        })
    }

    fn get(&self, page: &str) -> PageInfo {
        wiki::get(&self.w.app, &self.w.rui, "casa", page, View::Full)
            .unwrap()
            .info
    }

    fn body(&self, page: &str) -> String {
        let found = wiki::get(&self.w.app, &self.w.rui, "casa", page, View::Full).unwrap();
        match found.content {
            Content::Body(body) => body,
            other => panic!("{other:?}"),
        }
    }

    fn edit(&self, page: &str, edit: Edit) -> Result<PageInfo> {
        wiki::edit(&self.w.app, &self.w.ana, "casa", page, edit)
    }

    fn set_body(&self, page: &str, base_version: i64, body: &str) -> Result<PageInfo> {
        let edit = Edit {
            base_version,
            body: Some(body.into()),
            ..Edit::default()
        };
        self.edit(page, edit)
    }

    fn put(&self, page: &str, parent: Option<&str>, position: Option<usize>) -> Result<PageInfo> {
        let to = Move {
            project: None,
            place: Place::Wiki,
            parent: parent.map(Into::into),
            position,
        };
        wiki::move_to(&self.w.app, &self.w.ana, "casa", page, to)
    }

    fn loosen(&self, page: &str) -> Result<PageInfo> {
        let to = Move {
            project: None,
            place: Place::Loose,
            parent: None,
            position: None,
        };
        wiki::move_to(&self.w.app, &self.w.ana, "casa", page, to)
    }

    fn archive(&self, page: &str) -> Result<PageInfo> {
        wiki::archive(&self.w.app, &self.w.ana, "casa", page)
    }

    fn unarchive(&self, page: &str) -> Result<PageInfo> {
        wiki::unarchive(&self.w.app, &self.w.ana, "casa", page)
    }

    /// The tree as `a(b c(d)) e`.
    fn tree(&self) -> String {
        fn write(nodes: &[TreeNode]) -> String {
            let nodes: Vec<String> = nodes
                .iter()
                .map(|node| match write(&node.children) {
                    below if below.is_empty() => node.slug.clone(),
                    below => format!("{}({below})", node.slug),
                })
                .collect();
            nodes.join(" ")
        }
        write(&wiki::tree(&self.w.app, &self.w.rui, "casa").unwrap())
    }

    fn backlinks(&self, page: &str) -> Vec<String> {
        let list = wiki::backlinks(&self.w.app, &self.w.rui, "casa", page, &all()).unwrap();
        list.items.into_iter().map(|page| page.slug).collect()
    }

    fn found(&self, query: &str) -> usize {
        let hits = search::search(
            &self.w.app,
            &self.w.rui,
            "casa",
            query,
            Some("page"),
            &all(),
        );
        hits.unwrap().items.len()
    }

    /// The page events so far, oldest first, as (verb, payload).
    fn events(&self) -> Vec<(String, Value)> {
        events::since(&self.w.app, &self.w.rui, "casa", 0, 1000)
            .unwrap()
            .into_iter()
            .filter(|event| event.subject.kind == "page")
            .map(|event| (event.verb, event.payload))
            .collect()
    }

    fn last_event(&self) -> (String, Value) {
        self.events().pop().unwrap()
    }
}

/// Every write, as (name, result code).
fn writes(w: &World, actor: &Actor, ws: &str) -> Vec<(&'static str, &'static str)> {
    let app = &w.app;
    let stale = Edit {
        base_version: 1,
        body: Some("x".into()),
        ..Edit::default()
    };
    let to = Move {
        project: None,
        place: Place::Loose,
        parent: None,
        position: None,
    };
    let how = Restore {
        base_version: 1,
        summary: None,
    };
    let new = NewPage {
        title: "New".into(),
        ..NewPage::default()
    };
    let labels = ["l".to_owned()];
    vec![
        ("create", code(wiki::create(app, actor, ws, new))),
        ("rename", code(wiki::rename(app, actor, ws, "p", "q"))),
        (
            "labels",
            code(wiki::set_labels(app, actor, ws, "p", &labels)),
        ),
        ("move", code(wiki::move_to(app, actor, ws, "p", to))),
        ("restore", code(wiki::restore(app, actor, ws, "p", 1, how))),
        ("edit", code(wiki::edit(app, actor, ws, "p", stale))),
        ("archive", code(wiki::archive(app, actor, ws, "p"))),
        ("unarchive", code(wiki::unarchive(app, actor, ws, "p"))),
    ]
}

fn reads(w: &World, actor: &Actor, ws: &str) -> Vec<(&'static str, &'static str)> {
    let app = &w.app;
    let filter = Filter::default();
    vec![
        ("get", code(wiki::get(app, actor, ws, "p", View::Full))),
        ("list", code(wiki::list(app, actor, ws, &filter, &all()))),
        ("tree", code(wiki::tree(app, actor, ws))),
        ("ancestors", code(wiki::ancestors(app, actor, ws, "p"))),
        (
            "backlinks",
            code(wiki::backlinks(app, actor, ws, "p", &all())),
        ),
        (
            "versions",
            code(wiki::versions(app, actor, ws, "p", &all())),
        ),
        ("version", code(wiki::version(app, actor, ws, "p", 1))),
        (
            "compare",
            code(wiki::compare(app, actor, ws, "p", None, None)),
        ),
        ("linked", code(wiki::linked_pages(app, actor, ws, "[[p]]"))),
    ]
}

#[test]
fn viewers_read_and_members_change() {
    let t = Wiki::new();
    t.page("P", "body");
    let viewer = t.w.agent("casa", "viewer", Role::Viewer).actor;
    let member = t.w.agent("casa", "member", Role::Member).actor;
    for actor in [&t.w.root, &t.w.ana, &t.w.rui, &viewer, &member] {
        for (name, code) in reads(&t.w, actor, "casa") {
            assert_eq!(code, "ok", "{name}");
        }
    }
    let before = t.events().len();
    for actor in [&t.w.rui, &viewer] {
        for (name, code) in writes(&t.w, actor, "casa") {
            assert_eq!(code, "forbidden", "{name}");
        }
    }
    assert_eq!(t.events().len(), before);
    for (name, code) in writes(&t.w, &member, "casa") {
        assert_eq!(code, "ok", "{name}");
    }
}

#[test]
fn workspaces_do_not_see_each_other() {
    let t = Wiki::new();
    let ours = t.page("P", "[[theirs]]");
    let new = |title: &str| NewPage {
        title: title.into(),
        body: "[[p]]".into(),
        ..NewPage::default()
    };
    let theirs = wiki::create(&t.w.app, &t.w.root, "loja", new("Theirs")).unwrap();

    for ws in ["loja", "missing"] {
        for actor in [&t.w.ana, &t.w.outsider] {
            for (name, code) in [reads(&t.w, actor, ws), writes(&t.w, actor, ws)].concat() {
                assert_eq!(code, "not_found", "{name} in {ws}");
            }
        }
    }
    // Not through one's own workspace either, by slug or by id.
    for page in ["theirs", &theirs.id] {
        assert_eq!(
            code(wiki::get(&t.w.app, &t.w.ana, "casa", page, View::Full)),
            "not_found"
        );
        assert_eq!(code(t.put("p", Some(page), None)), "invalid");
        assert_eq!(code(t.archive(page)), "not_found");
    }
    let linked = wiki::linked_pages(&t.w.app, &t.w.ana, "casa", "[[theirs]] [[p]]").unwrap();
    assert_eq!(linked.keys().collect::<Vec<_>>(), ["p"]);
    assert_eq!(t.backlinks(&ours.id), [""; 0]);
    // Slugs are unique in a workspace, not across them.
    let same = wiki::create(&t.w.app, &t.w.root, "loja", new("P")).unwrap();
    assert_eq!(same.slug, "p");
}

#[test]
fn slugs_come_from_the_title_and_old_ones_still_work() {
    let t = Wiki::new();
    let page = t.page("Versões e Árvore", "");
    assert_eq!(page.slug, "versoes-e-arvore");
    assert_eq!(t.page("Versões e árvore", "").slug, "versoes-e-arvore-2");
    assert_eq!(t.page("日本", "").slug, "日本");

    let rename = |page: &str, to: &str| wiki::rename(&t.w.app, &t.w.ana, "casa", page, to);
    assert_eq!(rename(&page.id, "historia").unwrap().slug, "historia");
    assert_eq!(
        rename("versoes-e-arvore", "history").unwrap().slug,
        "history"
    );
    for reference in ["versoes-e-arvore", "historia", "history", &page.id] {
        let found = t.get(reference);
        assert_eq!(
            (found.id, found.slug.as_str()),
            (page.id.clone(), "history")
        );
    }
    let (verb, payload) = t.last_event();
    assert_eq!(verb, "renamed");
    assert_eq!(
        payload,
        json!({ "title": "Versões e Árvore", "from": "historia", "to": "history" })
    );
    // No version: a slug is not content.
    assert_eq!(t.get("history").version, 1);

    // Nobody else gets a former slug, asked for or generated. Its page can take it back.
    let other = t.page("Historia", "");
    assert_eq!(other.slug, "historia-2");
    assert_eq!(code(rename(&other.id, "historia")), "conflict");
    assert_eq!(code(rename(&other.id, &page.id)), "conflict");
    assert_eq!(rename("history", "historia").unwrap().slug, "historia");
    for bad in ["", "Maiúscula", "a b", "-a", "a--b", "a_b", &"a".repeat(65)] {
        assert_eq!(code(rename("historia", bad)), "invalid", "{bad}");
    }
    let count = t.events().len();
    rename("historia", "historia").unwrap();
    assert_eq!(t.events().len(), count);
}

#[test]
fn a_title_in_any_script_makes_an_address() {
    let wiki = Wiki::new();
    let app = &wiki.w.app;
    let slug = |title: &str| wiki.page(title, "").slug;
    assert_eq!(slug("設計メモ"), "設計メモ");
    assert_eq!(slug("設計メモ"), "設計メモ-2");
    assert_eq!(slug(&"語".repeat(80)), "語".repeat(64));
    assert_eq!(slug(&"語".repeat(80)), format!("{}-2", "語".repeat(62)));
    assert_eq!(slug("🚀"), "page");
    // However it is typed, as long as it is the same to who reads it.
    let kana = wiki.page("ガイド", "").id;
    let typed = |name: &str| wiki::get(app, &wiki.w.rui, "casa", name, View::Full);
    assert_eq!(typed("カ\u{3099}イト\u{3099}").unwrap().info.id, kana);
    assert_eq!(
        code(wiki::rename(app, &wiki.w.ana, "casa", "ガイド", "手引き")),
        "ok"
    );
    assert_eq!(typed("ガイド").unwrap().info.slug, "手引き");
    for bad in ["Отчёт", "a b", "é", "設計-", "❤\u{fe0f}"] {
        let renamed = wiki::rename(app, &wiki.w.ana, "casa", "手引き", bad);
        assert_eq!(code(renamed), "invalid", "{bad}");
    }

    // Pages from before have the address that only Latin letters made. Links to their titles still open them,
    // until a page with the whole name comes.
    let old = NewPage {
        title: "Tiếng Việt".into(),
        slug: Some("ti-ng-vi-t".into()),
        ..NewPage::default()
    };
    let old = wiki.new_page(old).id;
    let from = wiki.page("From", "[[Tiếng Việt]]").id;
    let opens = |link: &str| {
        let found = wiki::linked_pages(app, &wiki.w.rui, "casa", &format!("[[{link}]]")).unwrap();
        found.into_values().next().map(|page| page.id)
    };
    let linking = |page: &str| {
        let found = wiki::backlinks(app, &wiki.w.rui, "casa", page, &all()).unwrap();
        found
            .items
            .into_iter()
            .map(|page| page.id)
            .collect::<Vec<_>>()
    };
    let title = "Tiếng Việt";
    assert_eq!(
        (opens(title), linking(&old)),
        (Some(old.clone()), vec![from.clone()])
    );
    // By a title that it had, too.
    let retitled = Edit {
        base_version: 1,
        title: Some("Vietnamese".into()),
        ..Edit::default()
    };
    wiki::edit(app, &wiki.w.ana, "casa", &old, retitled).unwrap();
    assert_eq!(
        (opens(title), linking(&old)),
        (Some(old.clone()), vec![from.clone()])
    );
    let new = wiki.page(title, "").id;
    assert_eq!((opens(title), linking(&new)), (Some(new), vec![from]));
    assert_eq!(linking(&old), [""; 0]);

    // The Latin letters of a name are not the name: this is another page, before and after there is one.
    let api = wiki.page("API", "").id;
    let from = wiki.page("Design", "[[API 設計]]").id;
    assert_eq!((opens("API 設計"), linking(&api)), (None, vec![]));
    let design = wiki.page("API 設計", "").id;
    assert_eq!(
        (opens("API 設計"), linking(&design)),
        (Some(design.clone()), vec![from])
    );
    assert_eq!((opens("API"), linking(&api)), (Some(api.clone()), vec![]));
}

#[tokio::test]
async fn an_address_in_another_script_opens_in_the_browser() {
    let wiki = Wiki::new();
    let page = wiki.page("設計メモ", "");
    wiki.page("From", "[[設計メモ]]");
    let session = log_in(&wiki.w.app, "ana", PASSWORD, "test").unwrap();
    let get = async |path: &str| {
        let request = Request::get(path)
            .header(header::COOKIE, format!("feedme_session={session}"))
            .body(Body::empty());
        wiki.w.send(request.unwrap()).await
    };
    let address = "/w/casa/pages/%E8%A8%AD%E8%A8%88%E3%83%A1%E3%83%A2";
    assert_eq!(get(address).await.status(), StatusCode::OK);
    // From its id, as an event or a search gives it. A header takes only ASCII.
    let moved = get(&format!("/w/casa/pages/{}", page.id)).await;
    assert!(moved.status().is_redirection());
    assert_eq!(moved.headers()[header::LOCATION], address);
    let from = text(get("/w/casa/pages/from").await).await;
    assert!(from.contains(&format!("href=\"{address}\"")), "{from}");
}

#[test]
fn a_stale_edit_is_refused_with_the_current_version() {
    let t = Wiki::new();
    t.page("P", "one");
    assert_eq!(t.set_body("p", 1, "two").unwrap().version, 2);
    let count = t.events().len();
    let append = Edit {
        base_version: 1,
        append: Some("x".into()),
        ..Edit::default()
    };
    let how = Restore {
        base_version: 1,
        summary: None,
    };
    for refused in [
        t.set_body("p", 1, "three"),
        // Even when it would change nothing.
        t.set_body("p", 1, "two"),
        t.edit("p", append),
        wiki::restore(&t.w.app, &t.w.ana, "casa", "p", 1, how),
    ] {
        assert!(matches!(
            refused,
            Err(Error::Stale {
                base: 1,
                current: 2
            })
        ));
    }
    assert_eq!(code(t.set_body("p", 3, "future")), "conflict");
    assert_eq!((t.body("p").as_str(), t.events().len()), ("two", count));
}

#[test]
fn versions_are_saved_compared_and_restored() {
    let t = Wiki::new();
    let app = &t.w.app;
    t.page("P", "one\n");
    let edited = t.edit(
        "p",
        Edit {
            base_version: 1,
            summary: Some(" Explains more ".into()),
            title: Some("Page".into()),
            body: Some("one\r\ntwo\r\n".into()),
            ..Edit::default()
        },
    );
    assert_eq!(edited.unwrap().version, 2);
    let (verb, payload) = t.last_event();
    assert_eq!(verb, "edited");
    assert_eq!(
        payload,
        json!({ "title": "Page", "slug": "p", "version": 2,
                "summary": "Explains more", "previous_title": "P" })
    );

    // The same content again is no version and no event, whatever its line ends.
    let count = t.events().len();
    assert_eq!(t.set_body("p", 2, "one\ntwo\n").unwrap().version, 2);
    assert_eq!(t.set_body("p", 2, "one\r\ntwo\r\n").unwrap().version, 2);
    assert_eq!(t.events().len(), count);

    let old = wiki::version(app, &t.w.rui, "casa", "p", 1).unwrap();
    assert_eq!((old.info.title.as_str(), old.body.as_str()), ("P", "one\n"));
    for missing in [0, 3, -1] {
        assert_eq!(
            code(wiki::version(app, &t.w.rui, "casa", "p", missing)),
            "not_found"
        );
    }

    let restore = |number, base_version| {
        let how = Restore {
            base_version,
            summary: None,
        };
        wiki::restore(app, &t.w.root, "casa", "p", number, how)
    };
    let restored = restore(1, 2).unwrap();
    assert_eq!((restored.version, restored.title.as_str()), (3, "P"));
    assert_eq!(restored.author.name, "ana");
    assert_eq!(restored.updated_by.name, "root");
    assert_eq!(t.body("p"), "one\n");
    let (verb, payload) = t.last_event();
    assert_eq!(
        (verb.as_str(), &payload["restored_from"]),
        ("restored", &json!(1))
    );
    let count = t.events().len();
    assert_eq!(restore(3, 3).unwrap().version, 3);
    assert_eq!(restore(1, 3).unwrap().version, 3);
    assert_eq!(t.events().len(), count);

    let page = PageRequest {
        limit: Some(2),
        cursor: None,
    };
    let list = wiki::versions(app, &t.w.rui, "casa", "p", &page).unwrap();
    let numbers: Vec<_> = list
        .items
        .iter()
        .map(|v| (v.version, v.restored_from, v.summary.as_deref()))
        .collect();
    assert_eq!(
        numbers,
        [(3, Some(1), None), (2, None, Some("Explains more"))]
    );
    let rest = PageRequest {
        limit: Some(2),
        cursor: list.next_cursor,
    };
    let rest = wiki::versions(app, &t.w.rui, "casa", "p", &rest).unwrap();
    assert_eq!(rest.items[0].version, 1);

    let compare = |from, to| wiki::compare(app, &t.w.rui, "casa", "p", from, to);
    assert!(
        compare(None, Some(2))
            .unwrap()
            .unified()
            .contains("\n+two\n")
    );
    assert!(
        compare(Some(2), Some(1))
            .unwrap()
            .unified()
            .contains("\n-two\n")
    );
    assert!(compare(None, Some(1)).unwrap().unified().contains("+one\n"));
    assert_eq!(compare(Some(1), None).unwrap().unified(), "");
    assert_eq!(code(compare(Some(9), None)), "not_found");
}

#[test]
fn partial_edits() {
    let t = Wiki::new();
    t.page("P", "# A\n\none two one\n\n# B\n\nx\n\n# B\n\ny\n");
    let replace = |base_version, old: &str, new: &str| {
        let edit = Edit {
            base_version,
            replace: Some(Replace {
                old: old.into(),
                new: new.into(),
            }),
            ..Edit::default()
        };
        t.edit("p", edit)
    };
    let section = |base_version, heading: &str, body: &str| {
        let edit = Edit {
            base_version,
            section: Some(NewSection {
                heading: heading.into(),
                body: body.into(),
            }),
            ..Edit::default()
        };
        t.edit("p", edit)
    };
    let count = t.events().len();
    for refused in [
        replace(1, "three", "x"),
        replace(1, "one", "x"),
        replace(1, "", "x"),
        section(1, "C", "x"),
        section(1, "B", "x"),
    ] {
        assert_eq!(code(refused), "invalid");
    }
    assert_eq!((t.get("p").version, t.events().len()), (1, count));

    replace(1, "two", "2").unwrap();
    section(2, "b-2", "z").unwrap();
    let append = Edit {
        base_version: 3,
        append: Some("end".into()),
        ..Edit::default()
    };
    t.edit("p", append).unwrap();
    assert_eq!(
        t.body("p"),
        "# A\n\none 2 one\n\n# B\n\nx\n\n# B\n\nz\n\nend\n"
    );
    assert_eq!(t.events().len(), count + 3);
    // What an edit leaves as it was is not a version.
    assert_eq!(replace(4, "2", "2").unwrap().version, 4);
    assert_eq!(section(4, "A", "one 2 one").unwrap().version, 4);

    let nothing = Edit {
        base_version: 4,
        ..Edit::default()
    };
    let two = Edit {
        body: Some("x".into()),
        append: Some("x".into()),
        ..nothing.clone()
    };
    for refused in [nothing, two] {
        assert_eq!(code(t.edit("p", refused)), "bad_request");
    }
    let huge = "x".repeat(512 * 1024 + 1);
    assert_eq!(code(t.set_body("p", 4, &huge)), "invalid");
}

#[test]
fn moves_keep_a_tree() {
    let t = Wiki::new();
    for title in ["A", "B", "C"] {
        t.page(title, "");
    }
    t.under("A1", "a");
    t.under("A2", "a");
    t.under("A1x", "a1");
    assert_eq!(t.tree(), "a(a1(a1x) a2) b c");

    let count = t.events().len();
    for (page, parent) in [("a", "a"), ("a", "a1"), ("a", "a1x"), ("a1", "a1x")] {
        assert_eq!(code(t.put(page, Some(parent), None)), "invalid");
    }
    assert_eq!(code(t.put("a", Some("missing"), None)), "invalid");
    // Where it already is.
    t.put("a1", Some("a"), None).unwrap();
    t.put("a1", Some("a"), Some(0)).unwrap();
    t.put("c", None, Some(99)).unwrap();
    assert_eq!(t.events().len(), count);

    t.put("c", None, Some(0)).unwrap();
    assert_eq!(t.tree(), "c a(a1(a1x) a2) b");
    t.put("a1", Some("b"), None).unwrap();
    assert_eq!(t.tree(), "c a(a2) b(a1(a1x))");
    let (verb, payload) = t.last_event();
    assert_eq!(verb, "moved");
    assert_eq!(payload["from"]["parent"]["title"], "A");
    assert_eq!(payload["to"]["parent"]["title"], "B");
    // Positions close up behind it.
    assert_eq!(t.get("a2").position, Some(0));
    t.put("a", Some("b"), Some(0)).unwrap();
    assert_eq!(t.tree(), "c b(a(a2) a1(a1x))");
    let above = wiki::ancestors(&t.w.app, &t.w.rui, "casa", "a1x").unwrap();
    let above: Vec<_> = above.iter().map(|page| page.slug.as_str()).collect();
    assert_eq!(above, ["b", "a1"]);
}

#[test]
fn the_tree_has_a_depth_limit() {
    let t = Wiki::new();
    t.page("L1", "");
    for level in 2..=12 {
        t.under(&format!("L{level}"), &format!("l{}", level - 1));
    }
    let deeper = NewPage {
        title: "L13".into(),
        parent: Some("l12".into()),
        ..NewPage::default()
    };
    let count = t.events().len();
    assert_eq!(
        code(wiki::create(&t.w.app, &t.w.ana, "casa", deeper)),
        "invalid"
    );
    assert_eq!(t.events().len(), count);
    // A page counts with what is under it.
    t.page("X", "");
    t.under("Y", "x");
    assert_eq!(code(t.put("x", Some("l11"), None)), "invalid");
    assert_eq!(code(t.put("x", Some("l10"), None)), "ok");
}

#[test]
fn pages_go_loose_and_back() {
    let t = Wiki::new();
    t.page("A", "");
    t.under("A1", "a");
    let note = t.loose("Note");
    assert_eq!((note.place, note.position), (Place::Loose, None));
    assert_eq!(t.tree(), "a(a1)");

    assert_eq!(code(t.loosen("a")), "conflict");
    assert_eq!(t.loosen("a1").unwrap().parent, None);
    assert_eq!(t.tree(), "a");
    assert_eq!(code(t.put("a", Some("note"), None)), "invalid");
    let bad = Move {
        project: None,
        place: Place::Loose,
        parent: Some("a".into()),
        position: None,
    };
    let bad = wiki::move_to(&t.w.app, &t.w.ana, "casa", "note", bad);
    assert_eq!(code(bad), "invalid");
    t.put("note", Some("a"), None).unwrap();
    assert_eq!(t.tree(), "a(note)");

    let filter = Filter {
        place: Some(Place::Loose),
        ..Filter::default()
    };
    let list = wiki::list(&t.w.app, &t.w.rui, "casa", &filter, &all()).unwrap();
    let slugs: Vec<_> = list.items.iter().map(|page| page.slug.as_str()).collect();
    assert_eq!(slugs, ["a1"]);
}

#[test]
fn archiving_takes_the_subtree_and_brings_it_back() {
    let t = Wiki::new();
    t.page("A", "");
    t.page("B", "");
    t.under("A1", "a");
    t.under("A1x", "a1");
    t.under("A2", "a");
    // Archived before, on its own: it stays archived when `a` comes back.
    t.archive("a2").unwrap();
    t.archive("a").unwrap();
    assert_eq!(
        t.last_event(),
        ("archived".into(), json!({ "title": "A", "descendants": 2 }))
    );
    assert_eq!((t.tree().as_str(), t.found("a1")), ("b", 0));
    assert!(t.get("a1x").archived_at.is_some());
    let filter = Filter {
        archived: true,
        ..Filter::default()
    };
    let list = wiki::list(&t.w.app, &t.w.rui, "casa", &filter, &all()).unwrap();
    assert_eq!(list.items.len(), 4);

    // Read-only, and nothing goes under it.
    assert_eq!(code(t.set_body("a", 1, "x")), "conflict");
    assert_eq!(code(t.put("a1", None, None)), "conflict");
    assert_eq!(code(t.put("b", Some("a"), None)), "invalid");
    assert_eq!(code(t.unarchive("a1")), "conflict");
    let count = t.events().len();
    t.archive("a").unwrap();
    t.archive("a1").unwrap();
    t.unarchive("b").unwrap();
    assert_eq!(t.events().len(), count);

    t.unarchive("a").unwrap();
    assert_eq!(t.tree(), "a(a1(a1x)) b");
    assert_eq!(t.found("a1x"), 1);
    assert_eq!(t.last_event().0, "unarchived");
    t.unarchive("a2").unwrap();
    assert_eq!(t.tree(), "a(a1(a1x) a2) b");
    // Its parent is gone from the tree: it comes back at the top.
    t.archive("a2").unwrap();
    t.archive("a").unwrap();
    t.unarchive("a2").unwrap();
    assert_eq!(t.tree(), "b a2");
}

#[test]
fn links_give_backlinks() {
    let t = Wiki::new();
    let target = t.page("Target", "[[target]]");
    t.page("One", "See [[target]], [[target|again]] and [[later]].");
    t.page("Two", &format!("[[old-name]] and [[{}]]", target.id));
    t.page("Code", "`[[target]]`\n\n```\n[[target]]\n```\n");
    assert_eq!(t.backlinks("target"), ["one", "two"]);
    // A link works once its page exists, and follows it to a new slug.
    assert_eq!(t.page("Later", "").slug, "later");
    assert_eq!(t.backlinks("later"), ["one"]);
    wiki::rename(&t.w.app, &t.w.ana, "casa", "later", "now").unwrap();
    assert_eq!(t.backlinks("now"), ["one"]);

    t.set_body("one", 1, "Nothing").unwrap();
    assert_eq!(t.backlinks("target"), ["two"]);
    t.archive("two").unwrap();
    assert_eq!(t.backlinks("target"), [""; 0]);
    t.unarchive("two").unwrap();
    assert_eq!(t.backlinks("target"), ["two"]);
}

#[test]
fn labels_and_creation_are_recorded() {
    let t = Wiki::new();
    let page = t.new_page(NewPage {
        title: "P".into(),
        slug: Some("own".into()),
        labels: vec!["Infra".into(), "api".into(), "infra ".into()],
        ..NewPage::default()
    });
    assert_eq!(
        (page.slug.as_str(), &page.labels[..]),
        ("own", &["api".to_owned(), "infra".into()][..])
    );
    let (verb, payload) = t.last_event();
    assert_eq!(verb, "created");
    assert_eq!(
        payload,
        json!({ "title": "P", "slug": "own", "place": "wiki", "parent": null })
    );
    let set = |labels: &[&str]| {
        let labels: Vec<String> = labels.iter().map(|&label| label.into()).collect();
        wiki::set_labels(&t.w.app, &t.w.ana, "casa", "own", &labels)
    };
    let count = t.events().len();
    set(&["INFRA", "api"]).unwrap();
    assert_eq!(t.events().len(), count);
    assert_eq!(set(&["docs"]).unwrap().version, 1);
    assert_eq!(
        t.last_event(),
        (
            "labeled".into(),
            json!({ "title": "P", "from": ["api", "infra"], "to": ["docs"] })
        )
    );
    assert_eq!(code(set(&[""])), "invalid");
    let filter = Filter {
        label: Some("Docs".into()),
        ..Filter::default()
    };
    let list = wiki::list(&t.w.app, &t.w.rui, "casa", &filter, &all()).unwrap();
    assert_eq!(list.items.len(), 1);

    let taken = NewPage {
        title: "Q".into(),
        slug: Some("own".into()),
        ..NewPage::default()
    };
    assert_eq!(
        code(wiki::create(&t.w.app, &t.w.ana, "casa", taken)),
        "conflict"
    );
}

#[test]
fn the_list_is_paged_by_latest_change() {
    let t = Wiki::new();
    for n in 1..=5 {
        t.page(&format!("P{n}"), "");
    }
    // Saved in the same millisecond or not, no page is lost or repeated.
    t.set_body("p1", 1, "x").unwrap();
    let mut seen = Vec::new();
    let mut request = PageRequest {
        limit: Some(2),
        cursor: None,
    };
    loop {
        let list = wiki::list(&t.w.app, &t.w.rui, "casa", &Filter::default(), &request).unwrap();
        seen.extend(list.items.into_iter().map(|page| page.slug));
        match list.next_cursor {
            Some(cursor) => request.cursor = Some(cursor),
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, ["p1", "p2", "p3", "p4", "p5"]);
}

#[tokio::test]
async fn the_api() {
    let w = World::new();
    let agent = w.agent("casa", "writer", Role::Member);
    let t = &agent.token;
    let pages = "/workspaces/casa/pages";
    let body = "# Setup\n\nRun it.\n\n## Docker\n\nUse compose.\n";
    let new = json!({ "title": "Guia", "body": body, "labels": ["ops"] });
    let (status, page) = w.api(t, "POST", pages, Some(new)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        (&page["slug"], &page["version"]),
        (&json!("guia"), &json!(1))
    );
    assert_eq!(page["author"]["name"], "writer");
    assert!(page.get("body").is_none(), "a write does not echo the text");
    let child = json!({ "title": "Filha", "parent": "guia" });
    w.api(t, "POST", pages, Some(child)).await;

    // Lists and the tree carry no text.
    let (_, list) = w.api(t, "GET", &format!("{pages}?label=ops"), None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("Run it"));
    let (_, tree) = w.api(t, "GET", "/workspaces/casa/tree", None).await;
    assert_eq!(
        tree,
        json!({ "items": [{ "slug": "guia", "title": "Guia",
                            "children": [{ "slug": "filha", "title": "Filha" }] }] })
    );

    let guide = format!("{pages}/guia");
    let (_, full) = w.api(t, "GET", &guide, None).await;
    assert_eq!(full["body"], body);
    let (_, outline) = w
        .api(t, "GET", &format!("{guide}?view=outline"), None)
        .await;
    assert!(outline.get("body").is_none());
    assert_eq!(
        outline["outline"][1],
        json!({ "level": 2, "heading": "Docker", "anchor": "docker", "size": 12 })
    );
    let (_, part) = w
        .api(t, "GET", &format!("{guide}?section=Docker"), None)
        .await;
    assert_eq!(part["section"]["body"], "Use compose.");
    assert!(part.get("body").is_none());
    for (query, expected) in [
        ("section=Nope", 422),
        ("view=x", 400),
        ("view=outline&section=Docker", 400),
    ] {
        let (status, _) = w.api(t, "GET", &format!("{guide}?{query}"), None).await;
        assert_eq!(status.as_u16(), expected, "{query}");
    }

    let edit = json!({ "base_version": 1, "summary": "Podman",
                       "section": { "heading": "Docker", "body": "Use podman." } });
    let (status, edited) = w.api(t, "PATCH", &guide, Some(edit.clone())).await;
    assert_eq!((status, &edited["version"]), (StatusCode::OK, &json!(2)));
    let (status, stale) = w.api(t, "PATCH", &guide, Some(edit)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        (&stale["error"]["code"], &stale["error"]["current_version"]),
        (&json!("conflict"), &json!(2))
    );
    // A misspelt way to edit is not silently ignored.
    let typo = json!({ "base_version": 2, "title": "X", "apend": "y" });
    let (status, _) = w.api(t, "PATCH", &guide, Some(typo)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (_, versions) = w.api(t, "GET", &format!("{guide}/versions"), None).await;
    assert_eq!(versions["items"][0]["summary"], "Podman");
    assert!(versions["items"][0].get("body").is_none());
    let (_, first) = w.api(t, "GET", &format!("{guide}/versions/1"), None).await;
    assert_eq!(first["body"], body);
    let (_, diff) = w
        .api(t, "GET", &format!("{guide}/diff?from=1&to=2"), None)
        .await;
    let text = diff["diff"].as_str().unwrap();
    assert!(text.contains("-Use compose.\n+Use podman.\n"), "{text}");
    let restore = format!("{guide}/versions/1/restore");
    let (_, restored) = w
        .api(t, "POST", &restore, Some(json!({ "base_version": 2 })))
        .await;
    assert_eq!(restored["version"], 3);

    let to = json!({ "slug": "manual" });
    w.api(t, "PUT", &format!("{guide}/slug"), Some(to)).await;
    let (status, moved) = w.api(t, "GET", &guide, None).await;
    assert_eq!((status, &moved["slug"]), (StatusCode::OK, &json!("manual")));
    let labels = json!({ "labels": [] });
    let (_, bare) = w
        .api(t, "PUT", &format!("{guide}/labels"), Some(labels))
        .await;
    assert_eq!(bare["labels"], json!([]));
    let to = json!({ "place": "loose" });
    let child = format!("{pages}/filha");
    let (_, loose) = w.api(t, "POST", &format!("{child}/move"), Some(to)).await;
    assert_eq!(loose["place"], "loose");
    let append = json!({ "base_version": 1, "append": "[[guia]]" });
    w.api(t, "PATCH", &child, Some(append)).await;
    let (_, links) = w.api(t, "GET", &format!("{guide}/backlinks"), None).await;
    assert_eq!(links["items"][0]["slug"], "filha");
    let (_, gone) = w.api(t, "POST", &format!("{child}/archive"), None).await;
    assert!(gone["archived_at"].is_string());
    let (_, back) = w.api(t, "POST", &format!("{child}/unarchive"), None).await;
    assert!(back["archived_at"].is_null());
    for missing in ["nope", "guia/versions/9", "guia/versions/x"] {
        let (status, _) = w.api(t, "GET", &format!("{pages}/{missing}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
}

/// A page as rui, a viewer, sees it: the status, where it redirects to, and the HTML.
async fn browse(w: &World, path: &str) -> (StatusCode, String, String) {
    let session = log_in(&w.app, "rui", PASSWORD, "test").unwrap();
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, format!("feedme_session={session}"))
        .header(header::ACCEPT_LANGUAGE, "pt-BR")
        .body(Body::empty())
        .unwrap();
    let response = w.send(request).await;
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_owned());
    let status = response.status();
    (status, location.unwrap_or_default(), text(response).await)
}

#[tokio::test]
async fn the_pages() {
    let t = Wiki::new();
    let (_, _, empty) = browse(&t.w, "/w/casa/wiki").await;
    assert!(empty.contains("A wiki ainda está vazia"));

    let parent = t.page("Arquitetura <x>", "Veja [[eventos]] e [[nada|isto]].");
    let page = t.under("Eventos", &parent.id);
    t.set_body("eventos", 1, "[[arquitetura-x]] <script>alert(1)</script>")
        .unwrap();
    t.loose("Relatório");

    let (status, _, html) = browse(&t.w, "/w/casa/pages/eventos").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("<script>alert") && !html.contains("<x>"));
    let above = r#"href="/w/casa/pages/arquitetura-x""#;
    // In the breadcrumb, the tree, the text and the backlinks.
    assert_eq!(html.matches(above).count(), 4, "{html}");
    for part in [
        r#"href="/w/casa/pages/eventos" aria-current="page""#,
        "Citada em",
        "2 versões",
        &format!("data-live=\"/w/casa/pages/{}/content\"", page.id),
        &format!("data-live=\"/w/casa/wiki/tree?current={}\"", page.id),
    ] {
        assert!(html.contains(part), "{part} in {html}");
    }
    // Each live region gets exactly what the page was first drawn with.
    for region in [
        format!("/w/casa/pages/{}/content", page.id),
        format!("/w/casa/wiki/tree?current={}", page.id),
    ] {
        let (_, _, fragment) = browse(&t.w, &region).await;
        assert!(html.contains(&fragment), "{region}");
    }
    let (_, _, html) = browse(&t.w, "/w/casa/pages/arquitetura-x").await;
    assert!(html.contains(r#"<span class="missing" title="Esta página não existe">isto</span>"#));

    wiki::rename(&t.w.app, &t.w.ana, "casa", "eventos", "stream").unwrap();
    for old in ["eventos", &page.id] {
        let (status, location, _) = browse(&t.w, &format!("/w/casa/pages/{old}")).await;
        assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(location, "/w/casa/pages/stream");
    }

    for (path, part) in [
        ("wiki/changes", "Mudanças recentes"),
        ("pages", "Relatório"),
        ("pages/stream/versions", "/w/casa/pages/stream/diff?to=2"),
        ("pages/stream/versions/1", "Esta é uma versão antiga"),
        ("pages/stream/diff", "O que mudou na versão 2"),
        ("pages/stream/diff?from=2&amp;to=2", "O texto não mudou."),
        ("pages/stream/diff?from=0", "Tudo até a versão 2"),
        ("search?q=arquitetura", "página"),
    ] {
        let path = format!("/w/casa/{}", path.replace("&amp;", "&"));
        let (status, _, html) = browse(&t.w, &path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(html.contains(part), "{part} in {path}: {html}");
    }
    let (_, _, lists) = browse(&t.w, "/w/casa/pages").await;
    let (_, _, fragment) = browse(&t.w, "/w/casa/pages?list=true").await;
    assert!(lists.contains(&fragment));
    for missing in [
        "pages/nada",
        "pages/stream/versions/9",
        "pages/stream/versions/x",
    ] {
        let (status, _, _) = browse(&t.w, &format!("/w/casa/{missing}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
    let (status, _, _) = browse(&t.w, "/w/loja/wiki").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_wiki_opens_on_the_first_page_of_its_tree() {
    let t = Wiki::new();
    let changes = r#"href="/w/casa/wiki/changes""#;
    // Without a page in the tree, a loose one included, on what changed.
    for _ in 0..2 {
        let (status, _, html) = browse(&t.w, "/w/casa/wiki").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            html.contains(r#"data-live="/w/casa/wiki/recent""#),
            "{html}"
        );
        assert!(html.contains(&format!("{changes} aria-current=\"page\"")));
        t.loose("Relatório");
    }

    let first = t.page("Primeira", "");
    t.under("Dentro", &first.id);
    t.page("Segunda", "");
    let (status, location, _) = browse(&t.w, "/w/casa/wiki").await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(location, "/w/casa/pages/primeira");

    // What changed is still a click away: every page, in the tree or not, the last one first.
    let (_, _, html) = browse(&t.w, &location).await;
    assert!(html.contains(changes));
    let (_, _, html) = browse(&t.w, "/w/casa/wiki/changes").await;
    let live = "/w/casa/wiki/changes?list=true";
    assert!(html.contains(&format!("data-live=\"{live}\"")), "{html}");
    let (_, _, list) = browse(&t.w, live).await;
    assert!(html.contains(&list));
    let at = |slug: &str| list.find(&format!("/pages/{slug}\"")).expect(slug);
    assert!(at("segunda") < at("dentro") && at("dentro") < at("primeira"));
    assert!(at("primeira") < at("relatorio"));

    // The next one, once the first is archived.
    wiki::archive(&t.w.app, &t.w.ana, "casa", "primeira").unwrap();
    let (_, location, _) = browse(&t.w, "/w/casa/wiki").await;
    assert_eq!(location, "/w/casa/pages/segunda");
}

#[tokio::test]
async fn every_event_is_described() {
    let t = Wiki::new();
    t.page("A", "one");
    t.under("B", "a");
    let retitle = Edit {
        base_version: 1,
        title: Some("AA".into()),
        summary: Some("Nome melhor".into()),
        ..Edit::default()
    };
    t.edit("a", retitle).unwrap();
    t.set_body("a", 2, "two").unwrap();
    let how = Restore {
        base_version: 3,
        summary: None,
    };
    wiki::restore(&t.w.app, &t.w.ana, "casa", "a", 1, how).unwrap();
    wiki::rename(&t.w.app, &t.w.ana, "casa", "a", "z").unwrap();
    wiki::set_labels(&t.w.app, &t.w.ana, "casa", "a", &["infra".into()]).unwrap();
    t.archive("a").unwrap();
    t.unarchive("a").unwrap();
    t.put("b", None, Some(0)).unwrap();
    t.put("b", None, Some(1)).unwrap();
    t.put("b", Some("a"), None).unwrap();
    t.loosen("b").unwrap();
    let (_, _, html) = browse(&t.w, "/w/casa/activity?subject_type=page").await;
    for part in [
        "criou a página ",
        " em <em>A</em>",
        "mudou a página <em>A</em>, agora ",
        ": Nome melhor",
        "restaurou a versão 1 de ",
        " de <em>a</em> para <em>z</em>",
        " com <span class=\"label hue-7\">infra</span>",
        "arquivou ",
        " e uma página abaixo dela",
        "desarquivou ",
        " para o topo da árvore",
        "mudou a ordem de ",
        " para <em>A</em>",
        " da árvore",
    ] {
        assert!(html.contains(part), "{part} in {html}");
    }
    assert!(
        !html.contains("page: "),
        "an event is not described: {html}"
    );
}
