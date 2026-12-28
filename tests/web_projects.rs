//! The web UI of a workspace with several projects, and of one with a single project, which says nothing of them.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::board::boards::{self, NewBoard};
use feedme::service::board::cards::{self, Card, NewCard};
use feedme::service::projects::{self, NewProject, Project, ProjectPatch};
use feedme::service::wiki::{self, NewPage, PageInfo};
use feedme::service::{Role, auth};

struct Site {
    w: World,
    /// Of ana, a member; rui, a viewer; and root, an admin.
    sessions: [String; 3],
}

const ANA: usize = 0;
const RUI: usize = 1;
const ROOT: usize = 2;

struct Answer {
    status: StatusCode,
    to: String,
    cookie: String,
    page: String,
}

impl Answer {
    #[track_caller]
    fn has(&self, text: &str) -> &Self {
        assert!(self.page.contains(text), "no {text} in {}", self.page);
        self
    }

    #[track_caller]
    fn has_not(&self, text: &str) -> &Self {
        assert!(!self.page.contains(text), "{text} in {}", self.page);
        self
    }

    /// What is between two texts, the first time.
    #[track_caller]
    fn between(&self, before: &str, after: &str) -> &str {
        let (_, rest) = self.page.split_once(before).expect(before);
        rest.split_once(after).expect(after).0
    }

    /// The menu of the projects in the bar: where each leads, and its name.
    #[track_caller]
    fn choices(&self) -> Vec<(String, String)> {
        let menu = self.between("id=\"bar:projects\"", "</div>");
        let links = menu.split("href=\"").skip(1);
        links
            .map(|link| {
                let (href, rest) = link.split_once('"').unwrap();
                let name = rest.split_once('>').unwrap().1.split('<').next().unwrap();
                (href.replace("&amp;", "&"), name.to_owned())
            })
            .collect()
    }

    /// The project that the bar says the page is in.
    #[track_caller]
    fn project(&self) -> &str {
        let button = self.between("project-switcher", "</button>");
        let (_, name) = button.split_once("class=\"name\">").unwrap();
        name.split('<').next().unwrap()
    }
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
    all.iter().map(own).collect()
}

impl Site {
    fn new() -> Self {
        let w = World::new();
        let session = |name: &str| {
            let secret = auth::log_in(&w.app, name, PASSWORD, "test").unwrap();
            format!("feedme_session={secret}")
        };
        let sessions = [session("ana"), session("rui"), session("root")];
        Self { w, sessions }
    }

    /// With a second project, `site`, and an archived one, `old`.
    fn several() -> (Self, Project, Project) {
        let site = Self::new();
        let new = site.project("Site");
        let old = site.project("Old");
        site.archive("old");
        (site, new, old)
    }

    fn project(&self, name: &str) -> Project {
        let new = NewProject {
            name: name.into(),
            ..NewProject::default()
        };
        projects::create(&self.w.app, &self.w.root, "casa", new).unwrap()
    }

    fn archive(&self, project: &str) {
        let patch = ProjectPatch {
            archived: Some(true),
            ..ProjectPatch::default()
        };
        projects::update(&self.w.app, &self.w.root, "casa", project, patch).unwrap();
    }

    fn card(&self, project: &str, title: &str) -> Card {
        let new = NewCard {
            title: title.into(),
            project: Some(project.into()),
            ..NewCard::default()
        };
        cards::create(&self.w.app, &self.w.ana, "casa", new).unwrap()
    }

    fn page(&self, project: &str, title: &str) -> PageInfo {
        let new = NewPage {
            title: title.into(),
            project: Some(project.into()),
            ..NewPage::default()
        };
        wiki::create(&self.w.app, &self.w.ana, "casa", new).unwrap()
    }

    fn board(&self, project: &str) -> String {
        let board = boards::get_in(&self.w.app, &self.w.root, "casa", Some(project), None);
        board.unwrap().id
    }

    async fn ask(&self, who: usize, path: &str, more: &str, form: Option<String>) -> Answer {
        let cookie = format!("{}{more}", self.sessions[who]);
        let request = Request::builder()
            .method(if form.is_some() { "POST" } else { "GET" })
            .uri(path)
            .header(header::HOST, "feedme.example.com")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.unwrap_or_default()))
            .unwrap();
        let answer = self.w.send(request).await;
        let of = |name| {
            let value = answer.headers().get(name);
            value.map_or("", |value| value.to_str().unwrap()).to_owned()
        };
        Answer {
            status: answer.status(),
            to: of(header::LOCATION),
            cookie: of(header::SET_COOKIE),
            page: text(answer).await,
        }
    }

    async fn get(&self, path: &str) -> Answer {
        self.ask(ANA, path, "", None).await
    }

    /// A page that is there.
    async fn see(&self, path: &str) -> Answer {
        let answer = self.get(path).await;
        assert_eq!(answer.status, 200, "{path} leads to {:?}", answer.to);
        answer
    }

    /// Where an address leads, in the end.
    async fn follow(&self, path: &str) -> (String, Answer) {
        let mut at = path.to_owned();
        for _ in 0..4 {
            let answer = self.get(&at).await;
            if answer.to.is_empty() {
                assert_eq!(answer.status, 200, "{at}");
                return (at, answer);
            }
            assert_eq!(answer.status, StatusCode::TEMPORARY_REDIRECT, "{at}");
            at = answer.to;
        }
        panic!("{path} leads around in circles");
    }

    async fn post(&self, who: usize, path: &str, fields: &[(&str, &str)]) -> Answer {
        let page = self.ask(who, "/w/casa/board", "", None).await;
        let page = match page.to.as_str() {
            "" => page,
            to => self.ask(who, to, "", None).await,
        };
        let csrf = page.between("name=\"csrf\" value=\"", "\"").to_owned();
        let mut fields = fields.to_vec();
        fields.push(("csrf", &csrf));
        let form = serde_urlencoded::to_string(fields).unwrap();
        self.ask(who, path, "", Some(form)).await
    }
}

// ---- One project ----

#[tokio::test]
async fn one_project_is_never_mentioned() {
    let site = Site::new();
    let card = site.card("casa", "First");
    let page = site.page("casa", "Guide").slug;
    let board = site.board("casa");
    for path in [
        "board".into(),
        "board/columns".into(),
        format!("board?board={board}"),
        "wiki/recent".into(),
        "wiki/changes".into(),
        "wiki/tree".into(),
        "pages".into(),
        format!("pages/{page}"),
        format!("cards/{}", card.key),
        "activity".into(),
        "search?q=First".into(),
        "agents".into(),
        "analytics".into(),
        "connect".into(),
        format!("boards/{board}"),
    ] {
        for who in [ANA, ROOT] {
            let answer = site.ask(who, &format!("/w/casa/{path}"), "", None).await;
            if who == ANA && answer.status == 403 {
                continue;
            }
            assert_eq!(answer.status, 200, "{path}");
            assert_eq!(answer.cookie, "", "{path}");
            for sign in [
                "/p/",
                "bar:projects",
                "of-project",
                "All projects",
                "move_board",
            ] {
                answer.has_not(sign);
            }
            assert!(!answer.page.contains("live-on=\"page project"), "{path}");
            // The one thing that is new, for who may change them.
            let whole = answer.page.starts_with("<!");
            let ways = answer.page.matches("/w/casa/projects\"").count();
            assert_eq!(ways, usize::from(whole && who == ROOT), "{path}");
        }
    }
    // An address with the project in it is good all the same.
    site.see("/w/casa/p/casa/board")
        .await
        .has("First")
        .has_not("href=\"/w/casa/p/")
        .has_not("data-live=\"/w/casa/p/");
    assert_eq!(site.get("/w/casa/p/casa").await.to, "/w/casa/board");
    assert_eq!(site.get("/w/casa/p/nothing/board").await.status, 404);
}

// ---- Several: where things are ----

#[tokio::test]
async fn old_addresses_lead_to_the_project_they_are_about() {
    let (site, new, _) = Site::several();
    let app = &site.w.app;
    site.card("casa", "At home");
    site.card("site", "On the web");
    let (first, second) = (site.board("casa"), site.board("site"));
    let called = |id: &str| {
        boards::get(app, &site.w.root, "casa", Some(id))
            .unwrap()
            .name
    };
    for (old, now) in [
        ("board".to_owned(), "p/casa/board".to_owned()),
        (
            format!("board?board={first}"),
            format!("p/casa/board?board={first}"),
        ),
        (
            format!("board?board={second}"),
            format!("p/site/board?board={second}"),
        ),
        // By a name that both have since: the one that had it when there was one project.
        (
            format!("board?board={}", called(&first)),
            format!("p/casa/board?board={first}"),
        ),
        // With the project that it is not of, or by the id of the one it is of.
        (
            format!("p/casa/board?board={second}"),
            format!("p/site/board?board={second}"),
        ),
        (format!("p/{}/board", new.id), "p/site/board".to_owned()),
        ("p/site".to_owned(), "p/site/board".to_owned()),
        ("wiki".to_owned(), "p/casa/wiki".to_owned()),
        ("wiki/changes".to_owned(), "p/casa/wiki/changes".to_owned()),
        ("pages".to_owned(), "p/casa/pages".to_owned()),
    ] {
        let (at, _) = site.follow(&format!("/w/casa/{old}")).await;
        assert_eq!(at, format!("/w/casa/{now}"), "{old}");
    }
    assert_eq!(site.get("/w/casa").await.to, "/w/casa/board");
    assert_eq!(site.get("/w/casa/board?board=nothing").await.status, 404);

    // The first that is not archived.
    site.archive("casa");
    let (at, page) = site.follow("/w/casa/board").await;
    assert_eq!(at, "/w/casa/p/site/board");
    page.has("On the web").has_not("At home");
}

/// What a tab asks for that was open when the second project was made: only redirects make it load again.
#[tokio::test]
async fn a_tab_from_before_there_were_several_goes_on() {
    let site = Site::new();
    let card = site.card("casa", "At home");
    let page = site.page("casa", "Guide");
    let mut regions = Vec::new();
    for path in [
        "/w/casa/board".to_owned(),
        "/w/casa/wiki/changes".into(),
        "/w/casa/pages".into(),
        "/w/casa/activity".into(),
        format!("/w/casa/cards/{}", card.key),
        format!("/w/casa/pages/{}", page.slug),
    ] {
        let answer = site.see(&path).await;
        for region in answer.page.split("data-live=\"").skip(1) {
            let url = region.split('"').next().unwrap().replace("&amp;", "&");
            regions.push((url, path.clone()));
        }
    }
    assert!(regions.len() >= 9, "{regions:?}");
    let mut before = Vec::new();
    for (url, _) in &regions {
        before.push(site.see(url).await.page);
    }
    site.project("Site");
    site.card("site", "On the web");
    site.page("site", "Elsewhere");
    for ((url, path), before) in regions.iter().zip(before) {
        let now = site.see(url).await;
        if !url.contains("/activity") {
            now.has_not("On the web").has_not("Elsewhere");
        }
        assert!(
            before.contains("At home") == now.page.contains("At home"),
            "{url} of {path}"
        );
        assert!(
            before.contains("Guide") == now.page.contains("Guide"),
            "{url} of {path}"
        );
    }
    // The wiki without a page in its tree, too.
    let recent = site.see("/w/casa/wiki/recent").await;
    recent.has("Guide").has_not("Elsewhere");
}

#[tokio::test]
async fn a_board_and_a_wiki_show_their_project_and_no_other() {
    let (site, new, _) = Site::several();
    let app = &site.w.app;
    let ours = site.card("casa", "At home");
    let theirs = site.card("site", "On the web");
    site.page("casa", "Guide");
    let there = site.page("site", "Elsewhere");
    let more = NewBoard {
        name: "Second".into(),
        project: Some("site".into()),
    };
    let second = boards::create(app, &site.w.root, "casa", more).unwrap().id;

    let board = site.see("/w/casa/p/site/board").await;
    board.has("On the web").has_not("At home");
    // Its other boards, and none of the other project.
    let first = site.board("site");
    let tabs = board.between("<nav class=\"tabs\"", "</nav>");
    for id in [&first, &second] {
        assert!(
            tabs.contains(&format!("/w/casa/p/site/board?board={id}")),
            "{tabs}"
        );
    }
    assert_eq!(tabs.matches("<a ").count(), 2);
    assert_eq!(board.project(), "Site");
    board.has("<title>");
    assert!(
        board
            .between("<title>", "</title>")
            .ends_with(" · Site · Casa · feedme")
    );
    // By the project's id, which stays when it gets another slug.
    let live = format!(
        "data-live=\"/w/casa/p/{}/board/columns?board={first}\"",
        new.id
    );
    board.has(&live);

    for (path, project) in [
        (format!("/w/casa/cards/{}", ours.key), "Casa"),
        (format!("/w/casa/cards/{}", theirs.key), "Site"),
        (format!("/w/casa/pages/{}", there.slug), "Site"),
        (format!("/w/casa/pages/{}/versions", there.slug), "Site"),
        ("/w/casa/p/site/pages".into(), "Site"),
        ("/w/casa/p/site/wiki/changes".into(), "Site"),
    ] {
        assert_eq!(site.see(&path).await.project(), project, "{path}");
    }
    // The way back from a card and from a page is in their project.
    let card = site.see(&format!("/w/casa/cards/{}", theirs.key)).await;
    card.has(&format!("href=\"/w/casa/p/site/board?board={first}\""));
    card.has(&format!(
        "href=\"/w/casa/p/site/board?board={first}#column-"
    ));
    let page = site.see("/w/casa/pages/elsewhere").await;
    page.has("href=\"/w/casa/p/site/wiki\"").has_not("Guide");
    let (at, _) = site.follow("/w/casa/p/site/wiki").await;
    assert_eq!(at, "/w/casa/pages/elsewhere");

    let settings = format!("/w/casa/boards/{second}");
    let settings = site.ask(ROOT, &settings, "", None).await;
    assert_eq!(settings.project(), "Site");
}

#[tokio::test]
async fn the_switcher_leads_to_the_same_place_in_the_other_project() {
    let (site, _, _) = Site::several();
    site.page("casa", "Guide");
    let places = |place: &str| {
        let to = |project: &str| format!("/w/casa/p/{project}/{place}");
        let (casa, new) = (to("casa"), to("site"));
        pairs(&[
            (&casa, "Casa"),
            (&new, "Site"),
            ("/w/casa/projects", "Projects"),
        ])
    };
    // An archived one is not offered.
    assert_eq!(
        site.see("/w/casa/p/site/board").await.choices(),
        places("board")
    );
    for path in ["pages/guide", "p/site/wiki", "p/site/pages"] {
        let (_, page) = site.follow(&format!("/w/casa/{path}")).await;
        assert_eq!(page.choices(), places("wiki"), "{path}");
    }
    // What is the whole workspace's leads to the boards, and what can be narrowed is.
    for path in ["analytics", "agents"] {
        let page = site.see(&format!("/w/casa/{path}")).await;
        assert_eq!(page.project(), "All projects");
        assert_eq!(page.choices(), places("board"), "{path}");
    }
    let activity = site
        .see("/w/casa/activity?subject_type=card&project=site")
        .await;
    assert_eq!(activity.project(), "Site");
    let to = |project: &str| format!("/w/casa/activity?{project}subject_type=card");
    let expected = pairs(&[
        (&to(""), "All projects"),
        (&to("project=casa&"), "Casa"),
        (&to("project=site&"), "Site"),
        ("/w/casa/projects", "Projects"),
    ]);
    assert_eq!(activity.choices(), expected);
}

/// The activity is of no project: its way to the board is to the one that was open before.
#[tokio::test]
async fn pages_of_no_project_lead_back_to_the_last_one() {
    let (site, new, old) = Site::several();
    let board = site.see("/w/casa/p/site/board").await;
    let kept = board.cookie.split(';').next().unwrap().to_owned();
    assert_eq!(kept, format!("feedme_project={}", new.id));
    for part in ["Path=/w/casa", "HttpOnly", "SameSite=Lax"] {
        assert!(board.cookie.contains(part), "{}", board.cookie);
    }
    // Whatever is opened in a project counts, also straight from a search.
    let there = site.page("casa", "Guide").slug;
    let card = site.card("casa", "At home").key;
    let first = projects::get(&site.w.app, &site.w.root, "casa", "casa")
        .unwrap()
        .id;
    for path in [
        format!("pages/{there}"),
        format!("pages/{there}/versions"),
        format!("pages/{there}/versions/1"),
        format!("pages/{there}/diff"),
        format!("cards/{card}"),
        "p/casa/wiki/changes".into(),
    ] {
        let page = site.see(&format!("/w/casa/{path}")).await;
        let kept = format!("feedme_project={first};");
        assert!(page.cookie.starts_with(&kept), "{path}: {}", page.cookie);
    }
    let way = |cookie: String| {
        let site = &site;
        async move {
            let page = site.ask(ANA, "/w/casa/activity", &cookie, None).await;
            assert_eq!(page.status, 200);
            page.between("<nav aria-label=\"Main\">", "</nav>")
                .to_owned()
        }
    };
    let nav = way(format!("; {kept}")).await;
    assert!(nav.contains("\"/w/casa/p/site/board\"") && nav.contains("\"/w/casa/p/site/wiki\""));
    // Without one, or with one that is archived or is not there, the first.
    for cookie in [
        String::new(),
        "; feedme_project=nothing".into(),
        format!("; feedme_project={}", old.id),
    ] {
        let nav = way(cookie).await;
        assert!(nav.contains("\"/w/casa/p/casa/board\""), "{nav}");
    }
}

#[tokio::test]
async fn what_moves_to_another_project_takes_the_open_page_along() {
    let (site, new, _) = Site::several();
    let (app, root) = (&site.w.app, &site.w.root);
    let more = NewBoard {
        name: "Second".into(),
        project: Some("casa".into()),
    };
    let board = boards::create(app, root, "casa", more).unwrap().id;
    let page = site.page("casa", "Guide");
    let first = projects::get(app, root, "casa", "casa").unwrap().id;
    let columns = format!("/w/casa/p/{first}/board/columns?board={board}");
    let tree = format!("/w/casa/p/{first}/wiki/tree?current={}", page.id);
    site.see(&columns).await;
    site.see(&tree).await;

    boards::move_to(app, root, "casa", &board, "site", None).unwrap();
    let to = wiki::Move {
        project: Some(new.id),
        ..wiki::Move::default()
    };
    wiki::move_to(app, root, "casa", &page.id, to).unwrap();
    // live.js loads a page again whose region is redirected.
    assert_eq!(site.get(&columns).await.status, 307);
    assert_eq!(site.get(&tree).await.status, 307);
    let (at, _) = site
        .follow(&format!("/w/casa/p/casa/board?board={board}"))
        .await;
    assert_eq!(at, format!("/w/casa/p/site/board?board={board}"));
    assert_eq!(site.see("/w/casa/pages/guide").await.project(), "Site");
}

// ---- Empty and archived ----

#[tokio::test]
async fn an_empty_project_says_what_to_do_next() {
    let (site, _, _) = Site::several();
    let empty = site.see("/w/casa/p/site/board").await;
    empty.has("Connect an agent").has_not("<code>site</code>");
    // Once one has connected, there is somebody to ask.
    let agent = site.w.agent("casa", "bot", Role::Member);
    let (status, _) = site.w.api(&agent.token, "GET", "/me", None).await;
    assert_eq!(status, 200);
    site.card("casa", "At home");
    site.page("casa", "Guide");
    let board = site.see("/w/casa/p/site/board").await;
    board
        .has("Your agents create the cards")
        .has("<code>site</code>");
    // Nothing that people wrote is in what is copied, a slug included.
    let said = board.see_copied();
    assert!(!said.contains("site"), "{said}");
    let (_, wiki) = site.follow("/w/casa/p/site/wiki").await;
    wiki.has("The wiki is still empty").has("<code>site</code>");
    site.see("/w/casa/p/casa/board")
        .await
        .has_not("Your agents create the cards");
    site.card("site", "On the web");
    site.see("/w/casa/p/site/board")
        .await
        .has_not("Your agents create the cards");
}

impl Answer {
    fn see_copied(&self) -> String {
        match self.page.split_once("<div class=\"copy\">") {
            Some((_, rest)) => rest.split_once("</div>").unwrap().0.to_owned(),
            None => String::new(),
        }
    }
}

#[tokio::test]
async fn an_archived_project_can_still_be_read() {
    let site = Site::new();
    let new = site.project("Site");
    let card = site.card("site", "On the web");
    site.page("site", "Elsewhere");
    let board = site.board("site");
    site.archive("site");
    let archived = "This project is archived.";
    let shown = site.see("/w/casa/p/site/board").await;
    shown.has("On the web").has(archived);
    assert_eq!(shown.project(), "Site");
    site.see(&format!("/w/casa/p/{}/board/columns?board={board}", new.id))
        .await
        .has(archived);
    site.see("/w/casa/p/site/wiki")
        .await
        .has("Elsewhere")
        .has(archived);
    site.see("/w/casa/p/site/wiki/changes")
        .await
        .has("Elsewhere")
        .has(archived);
    site.see("/w/casa/pages/elsewhere")
        .await
        .has("The project of this page is archived");
    assert_eq!(
        site.see(&format!("/w/casa/cards/{}", card.key))
            .await
            .project(),
        "Site"
    );
    // Its board changes with it, and only comes back with it.
    let settings = site
        .ask(ROOT, &format!("/w/casa/boards/{board}"), "", None)
        .await;
    settings.has("href=\"/w/casa/projects\"");
    for button in ["restore", "create_board", "move_board", "rename_board"] {
        settings.has_not(&format!("value=\"{button}\""));
    }
}

// ---- Activity and search ----

#[tokio::test]
async fn activity_and_search_name_the_project_and_are_narrowed_to_one() {
    let (site, new, _) = Site::several();
    site.card("casa", "Zebra at home");
    site.card("site", "Zebra on the web");
    site.page("site", "Zebra elsewhere");
    let of = |name: &str| format!("<span class=\"unseen\">Project </span>{name}</span>");
    for path in ["activity", "search?q=zebra"] {
        let all = site.see(&format!("/w/casa/{path}")).await;
        all.has("at home")
            .has("on the web")
            .has(&of("Casa"))
            .has(&of("Site"));
        let sign = if path.contains('?') { '&' } else { '?' };
        let one = site.see(&format!("/w/casa/{path}{sign}project=site")).await;
        one.has("on the web")
            .has("elsewhere")
            .has_not("at home")
            .has_not(&of("Casa"));
        assert_eq!(one.project(), "Site");
        assert_eq!(
            site.get(&format!("/w/casa/{path}{sign}project=nothing"))
                .await
                .status,
            404
        );
        // One that is archived is only among the choices while it is the one.
        let old = site.see(&format!("/w/casa/{path}{sign}project=old")).await;
        let tabs = |page: &Answer| page.between("<nav class=\"tabs\"", "</nav>").to_owned();
        assert!(tabs(&old).contains("project=old") && !tabs(&one).contains("project=old"));
    }
    // What a search is narrowed to stays with the next one, and with the kinds.
    let one = site
        .see("/w/casa/search?q=zebra&kind=card&project=site")
        .await;
    one.has("name=\"project\" value=\"site\"")
        .has("name=\"kind\" value=\"card\"");
    one.has("/w/casa/search?q=zebra&amp;kind=page&amp;project=site")
        .has_not("elsewhere");
    // The feed goes on in its project, also when that gets another slug.
    let feed = site.see("/w/casa/activity?project=site").await;
    feed.has(&format!(
        "/w/casa/activity/feed?project={}&amp;oldest=",
        new.id
    ));
    // An event about a project says so itself.
    let feed = site.see("/w/casa/activity?subject_type=project").await;
    feed.has("created the project")
        .has_not("class=\"of-project\"");
}

// ---- The projects' page ----

#[tokio::test]
async fn admins_manage_projects_and_everybody_else_reads_them() {
    let site = Site::new();
    let here = "/w/casa/projects";
    let done = |answer: Answer| {
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.page);
        answer.to
    };
    let new = [
        ("action", "create_project"),
        ("name", "Loja virtual"),
        ("prefix", ""),
    ];
    let to = done(site.post(ROOT, here, &new).await);
    let app = &site.w.app;
    let made = projects::get(app, &site.w.ana, "casa", "loja-virtual").unwrap();
    assert_eq!(to, format!("{here}?done=created&project={}", made.id));
    // The prefix that came out of the name is said, and can be changed right there.
    let page = site.ask(ROOT, &to, "", None).await;
    page.has("Its first card will be <span class=\"key\">LOJ-1</span>")
        .has("value=\"LOJ\"");
    assert_eq!(page.page.matches(" autofocus").count(), 1);

    let id = made.id.as_str();
    for (action, field, value, done_as) in [
        ("rename_project", "name", "Loja", "renamed"),
        ("set_slug", "slug", "loja", "slug"),
        ("set_prefix", "prefix", "lj", "prefix"),
        ("archive_project", "", "", "archived"),
        ("restore_project", "", "", "restored"),
    ] {
        let form = [("action", action), ("project", id), (field, value)];
        // Of the people, only admins change them.
        for who in [ANA, RUI] {
            assert_eq!(site.post(who, here, &form).await.status, 403, "{action}");
        }
        let to = done(site.post(ROOT, here, &form).await);
        assert_eq!(to, format!("{here}?done={done_as}&project={id}"));
        let page = site.ask(ROOT, &to, "", None).await;
        // What was just done has the focus, so that it is read out.
        assert_eq!(page.page.matches(" autofocus").count(), 1, "{action}");
    }
    let now = projects::get(app, &site.w.ana, "casa", "loja").unwrap();
    assert_eq!((&*now.name, &*now.card_prefix), ("Loja", "LJ"));
    assert!(now.archived_at.is_none());

    site.project("Old");
    site.archive("old");
    // It is no place of the navigation.
    let page = site.ask(ROOT, here, "", None).await;
    let nav = page.between("<nav aria-label=\"Main\">", "</nav>");
    assert!(!nav.contains("aria-current"), "{nav}");
    for who in [ANA, RUI] {
        let page = site.ask(who, here, "", None).await;
        page.has("Loja")
            .has("<code class=\"muted\">loja</code>")
            .has("LJ")
            .has("archived");
        page.has_not("value=\"rename_project\"")
            .has_not("value=\"create_project\"");
    }
}

#[tokio::test]
async fn a_board_is_made_in_its_neighbours_project_and_moved_in_its_settings() {
    let (site, new, _) = Site::several();
    let (app, root) = (&site.w.app, &site.w.root);
    let first = site.board("site");
    let here = format!("/w/casa/boards/{first}");
    let form = [("action", "create_board"), ("name", "Second")];
    let made = site.post(ROOT, &here, &form).await;
    assert_eq!(made.status, 303, "{}", made.page);
    let get = |name: &str| boards::get(app, root, "casa", Some(name)).unwrap();
    let second = get("Second");
    assert_eq!(second.project.id, new.id);

    let casa = projects::get(app, root, "casa", "casa").unwrap();
    let settings = site
        .ask(ROOT, &format!("/w/casa/boards/{}", second.id), "", None)
        .await;
    let choice = settings.between("<select id=\"project\"", "</select>");
    // Neither its own nor an archived one.
    assert!(choice.contains("Casa") && !choice.contains("Site") && !choice.contains("Old"));
    let form = [
        ("action", "move_board"),
        ("project", &*casa.id),
        ("name", "Third"),
    ];
    let moved = site
        .post(ROOT, &format!("/w/casa/boards/{}", second.id), &form)
        .await;
    assert_eq!(
        moved.to,
        format!("/w/casa/boards/{}?sent=true", second.id),
        "{}",
        moved.page
    );
    assert_eq!(get("Third").project.id, casa.id);
    let page = site.ask(ROOT, &moved.to, "", None).await;
    page.has("<strong>Third</strong> is in the project <strong>Casa</strong> now.");
    assert_eq!(page.project(), "Casa");
}

// ---- What agents are told ----

#[tokio::test]
async fn who_connects_an_agent_tells_it_of_several_projects_alone() {
    let told = |site: Site| async move {
        let form = [("action", "create"), ("name", "helper")];
        let answer = site.post(ROOT, "/w/casa/connect", &form).await;
        assert_eq!(answer.status, 200, "{}", answer.page);
        answer.see_copied()
    };
    let one = told(Site::new()).await;
    assert!(
        one.contains("feedme card create") && !one.contains("--project"),
        "{one}"
    );
    let (site, _, _) = Site::several();
    let several = told(site).await;
    for part in [
        "feedme project list",
        "--body \"What and why\" --project PROJECT",
    ] {
        assert!(several.replace("&quot;", "\"").contains(part), "{several}");
    }
    // One that is archived takes nothing: there is only one to say.
    let site = Site::new();
    site.project("Old");
    site.archive("old");
    assert!(!told(site).await.contains("--project"));
}

/// Projects are the workspace's own: an address of one says nothing of another's.
#[tokio::test]
async fn a_project_of_another_workspace_is_not_found() {
    let (site, new, _) = Site::several();
    for path in [
        format!("p/{}/board", new.id),
        "p/site/board".into(),
        "p/site/wiki".into(),
        format!("activity?project={}", new.id),
        format!("search?q=a&project={}", new.id),
    ] {
        let answer = site.ask(ROOT, &format!("/w/loja/{path}"), "", None).await;
        assert_eq!(answer.status, 404, "{path}");
    }
}
