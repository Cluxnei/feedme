//! What people who do not see the page, or not well, need of it: a refusal tied to its field, and enough contrast.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::board::boards;
use feedme::service::board::cards::{self, NewCard};
use feedme::service::reports::{self, NewReport, What};
use feedme::service::{Role, agents, auth};

// ---- Refusals ----

struct Person<'w> {
    w: &'w World,
    cookie: String,
}

impl<'w> Person<'w> {
    fn new(w: &'w World, username: &str) -> Self {
        let session = auth::log_in(&w.app, username, PASSWORD, "test").unwrap();
        let cookie = format!("feedme_session={session}");
        Self { w, cookie }
    }

    async fn send(&self, method: &str, path: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "feedme.example.com")
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(serde_urlencoded::to_string(form).unwrap()));
        let response = self.w.send(request.unwrap()).await;
        (response.status(), text(response).await)
    }

    /// The page that refuses a form.
    async fn refused(&self, path: &str, form: &[(&str, &str)]) -> String {
        let (_, page) = self.send("GET", "/workspaces", &[]).await;
        let (_, rest) = page.split_once("name=\"csrf\" value=\"").unwrap();
        let csrf = rest.split('"').next().unwrap();
        let form = [form, &[("csrf", csrf)]].concat();
        let (status, page) = self.send("POST", path, &form).await;
        assert!(status.is_client_error(), "{status} {path} {form:?}");
        page
    }
}

/// The names of the fields that a page says are wrong. Each has to lead to the one refusal, and so has a page to have one.
#[track_caller]
fn wrong(page: &str) -> Vec<&str> {
    assert_eq!(page.matches("id=\"refusal\"").count(), 1, "{page}");
    let (_, refusal) = page.split_once("id=\"refusal\"").unwrap();
    let refusal = refusal.split('<').next().unwrap();
    assert!(refusal.contains("role=\"alert\"") && refusal.contains(' '));
    let tags = page.split('<').filter_map(|rest| rest.split('>').next());
    let marked: Vec<&str> = tags.filter(|tag| tag.contains("aria-invalid")).collect();
    let names = marked.iter().map(|tag| {
        assert!(tag.contains("aria-invalid=\"true\""), "{tag}");
        assert!(tag.contains("aria-describedby=\"refusal\""), "{tag}");
        let (_, name) = tag.split_once(" name=\"").expect(tag);
        name.split('"').next().unwrap()
    });
    names.collect()
}

fn card(w: &World) -> String {
    let new = NewCard {
        title: "Discuss".into(),
        ..NewCard::default()
    };
    cards::create(&w.app, &w.ana, "casa", new).unwrap().key
}

#[tokio::test]
async fn the_settings_of_a_board_name_the_field() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let board = boards::get(&w.app, &w.root, "casa", None).unwrap();
    let path = format!("/w/casa/boards/{}", board.id);
    let [first, second] = [0, 1].map(|at| &board.columns[at]);
    let page = root
        .refused(&path, &[("action", "rename_board"), ("name", "")])
        .await;
    assert_eq!(wrong(&page), ["name"]);
    // Only of the column that it is about, and not of the others, which have the same field.
    let form = [
        ("action", "rename_column"),
        ("column", first.id.as_str()),
        ("name", second.name.as_str()),
    ];
    let page = root.refused(&path, &form).await;
    assert_eq!(wrong(&page), ["name"]);
    // About no field.
    let form = [("action", "delete_column"), ("column", "gone")];
    let page = root.refused(&path, &form).await;
    assert!(wrong(&page).is_empty());
}

#[tokio::test]
async fn connecting_commenting_and_reporting_name_the_field() {
    let w = World::new();
    let (root, ana) = (Person::new(&w, "root"), Person::new(&w, "ana"));
    let page = root
        .refused(
            "/w/casa/connect",
            &[("action", "create"), ("name", "Not A Name")],
        )
        .await;
    assert_eq!(wrong(&page), ["name"]);

    let key = card(&w);
    let page = ana
        .refused(&format!("/w/casa/cards/{key}"), &[("body", " ")])
        .await;
    assert_eq!(wrong(&page), ["body"]);

    let what = format!("card:{key}");
    let form = [("what", what.as_str()), ("reason", " ")];
    let path = format!("/w/casa/report?card={key}");
    assert_eq!(wrong(&ana.refused(&path, &form).await), ["reason"]);
}

#[tokio::test]
async fn the_administration_names_the_field() {
    let w = World::new();
    let root = Person::new(&w, "root");
    for (path, name) in [
        ("/admin/find?kind=user&name=nobody-has-it", "name"),
        ("/admin/files/find?id=nothing", "id"),
    ] {
        // It leads back to the form, which says that there is none.
        let request = Request::get(path).header(header::COOKIE, &root.cookie);
        let response = w.send(request.body(Body::empty()).unwrap()).await;
        let page = match response.headers().get(header::LOCATION) {
            Some(to) => root.send("GET", to.to_str().unwrap(), &[]).await.1,
            None => text(response).await,
        };
        assert_eq!(wrong(&page), [name], "{path}");
    }

    let suspend = |reason: &'static str, password: &'static str| {
        [
            ("action", "suspend"),
            ("reason", reason),
            ("password", password),
            ("until", ""),
            ("note", ""),
        ]
    };
    let path = "/admin/users/rui";
    let page = root.refused(path, &suspend("spam", "not it")).await;
    assert_eq!(wrong(&page), ["password"]);

    let new = NewReport {
        what: What::Card,
        id: Some(card(&w)),
        reason: "spam".into(),
    };
    reports::create(&w.app, &w.ana, "casa", new).unwrap();
    let all = reports::list(&w.app, &w.root, false, &Default::default()).unwrap();
    let path = format!("/admin/reports/{}", all.items[0].reference);
    let page = root.refused(&path, &[("outcome", " ")]).await;
    assert_eq!(wrong(&page), ["outcome"]);
}

#[tokio::test]
async fn logging_in_marks_both_fields() {
    let w = World::new();
    let response = w
        .send(Request::get("/login").body(Body::empty()).unwrap())
        .await;
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let page = text(response).await;
    let (_, rest) = page.split_once("name=\"csrf\" value=\"").unwrap();
    let csrf = rest.split('"').next().unwrap();
    let form = [
        ("csrf", csrf),
        ("username", "ana"),
        ("password", "not it, by far"),
        ("next", ""),
    ];
    let request = Request::post("/login")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(serde_urlencoded::to_string(form).unwrap()));
    let page = text(w.send(request.unwrap()).await).await;
    // Which of them is wrong is not said, here as in the words.
    assert_eq!(wrong(&page), ["username", "password"]);
}

/// Its name stays taken for good, and it cannot have a token: advice to give it one would lead nowhere.
#[tokio::test]
async fn a_deactivated_agent_is_not_connected_again() {
    let w = World::new();
    let root = Person::new(&w, "root");
    let gone = w.agent("casa", "gone", Role::Member);
    agents::deactivate(&w.app, &w.root, "casa", "gone").unwrap();
    let ask = async |form: &[(&str, &str)]| root.refused("/w/casa/connect", form).await;
    for form in [
        [("action", "create"), ("name", "gone")],
        [("action", "again"), ("agent", &gone.id)],
    ] {
        let page = ask(&form).await;
        assert!(page.contains("deactivated for good"), "{form:?}");
        assert!(page.contains("another name"));
        assert!(!page.contains("give that one a new token"));
    }
}

// ---- Contrast ----

type Colour = [f64; 3];

/// A token of 00-tokens.css, in the light theme or in the dark one.
fn token(css: &str, name: &str, dark: bool) -> Colour {
    let (_, value) = css.split_once(&format!("  --{name}: ")).expect(name);
    let value = value.split(';').next().unwrap();
    if let Some(pair) = value.strip_prefix("light-dark(") {
        let mut pair = pair.trim_end_matches(')').split(", ");
        return hex(pair.nth(usize::from(dark)).unwrap());
    }
    if value.starts_with('#') {
        return hex(value);
    }
    let mix = value
        .strip_prefix("color-mix(in srgb, var(--")
        .expect(value);
    let (over, rest) = mix.split_once(") ").unwrap();
    let (share, under) = rest.split_once("%, var(--").unwrap();
    let share = share.parse::<f64>().unwrap() / 100.0;
    let over = token(css, over, dark);
    let under = token(css, under.trim_end_matches(')'), dark);
    [0, 1, 2].map(|at| over[at] * share + under[at] * (1.0 - share))
}

fn hex(colour: &str) -> Colour {
    let digits = colour.strip_prefix('#').unwrap();
    let long = match digits.len() {
        3 => digits.chars().flat_map(|digit| [digit; 2]).collect(),
        _ => digits.to_owned(),
    };
    [0, 2, 4].map(|at| f64::from(u8::from_str_radix(&long[at..at + 2], 16).unwrap()) / 255.0)
}

/// A colour of `oklch()` as the screen shows it: what it has no colour for is cut off.
fn oklch(light: f64, much: f64, hue: f64) -> Colour {
    let (b, a) = hue.to_radians().sin_cos();
    let (a, b) = (much * a, much * b);
    let l = (light + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (light - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (light - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    let linear = [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ];
    linear.map(|c| match c.clamp(0.0, 1.0) {
        c if c <= 0.003_130_8 => c * 12.92,
        c => 1.055 * c.powf(1.0 / 2.4) - 0.055,
    })
}

#[test]
fn a_label_can_be_read_in_each_of_its_colours() {
    let css = include_str!("../assets/css/30-components.css");
    let hues: Vec<f64> = (0..8)
        .map(|n| {
            let (_, rest) = css.split_once(&format!(".hue-{n} {{ --hue: ")).unwrap();
            rest.split(';').next().unwrap().parse().unwrap()
        })
        .collect();
    // `oklch(90% var(--much, .085) var(--hue))`, four times: the ground in light and dark, then the text.
    let rule = css.lines().find(|line| line.starts_with(".label {"));
    let parts: Vec<(f64, f64)> = rule
        .unwrap()
        .split("oklch(")
        .skip(1)
        .map(|part| {
            let (light, rest) = part.split_once("% ").unwrap();
            let much = rest.trim_start_matches("var(--much, ");
            let much = much.split([')', ' ']).next().unwrap();
            (light.parse::<f64>().unwrap() / 100.0, much.parse().unwrap())
        })
        .collect();
    let [ground, dark_ground, text, dark_text] = parts[..] else {
        panic!("{parts:?}")
    };
    for hue in hues {
        for (ground, text) in [(ground, text), (dark_ground, dark_text)] {
            let ratio = contrast(oklch(ground.0, ground.1, hue), oklch(text.0, text.1, hue));
            assert!(ratio >= 4.5, "a label of hue {hue} is {ratio:.2}:1");
        }
    }
}

/// As WCAG 2 defines it.
fn contrast(one: Colour, other: Colour) -> f64 {
    let light = |colour: Colour| {
        let [r, g, b] = colour.map(|part| match part {
            ..=0.04045 => part / 12.92,
            _ => ((part + 0.055) / 1.055).powf(2.4),
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (one, other) = (light(one), light(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[test]
fn what_is_read_and_typed_in_stands_out() {
    assert!((contrast(hex("#fff"), hex("#000")) - 21.0).abs() < 0.001);
    let css = include_str!("../assets/css/00-tokens.css");
    for dark in [false, true] {
        for under in ["bg", "surface", "list"] {
            // Text 4.5:1, and 3:1 what shows where a control is.
            for (name, least) in [
                ("text", 4.5),
                ("muted", 4.5),
                ("accent", 4.5),
                ("ok", 4.5),
                ("danger", 4.5),
                ("edge", 3.0),
            ] {
                let ratio = contrast(token(css, name, dark), token(css, under, dark));
                assert!(
                    ratio >= least,
                    "--{name} on --{under}, dark: {dark}, is {ratio:.2}:1, not {least}:1"
                );
            }
        }
    }
    // What is written on the ground of a board, on the head of a column, and on what is known of a claim.
    let white = hex("#fff");
    for dark in [false, true] {
        for ground in ["ground", "ground-end", "claim"] {
            let ratio = contrast(token(css, "text", dark), token(css, ground, dark));
            assert!(ratio >= 4.5, "--text on --{ground} is {ratio:.2}:1");
        }
        for state in ["blue", "violet", "green"] {
            let ratio = contrast(white, token(css, state, dark));
            assert!(ratio >= 4.5, "white on --{state} is {ratio:.2}:1");
        }
        let ratio = contrast(token(css, "muted", dark), token(css, "claim", dark));
        assert!(ratio >= 4.5, "--muted on --claim is {ratio:.2}:1");
        for icon in ["accent", "amber", "sky"] {
            let ratio = contrast(token(css, icon, dark), token(css, "surface", dark));
            assert!(ratio >= 4.5, "--{icon} on --surface is {ratio:.2}:1");
        }
    }
    let ratio = contrast(token(css, "on-brand", false), token(css, "yellow", false));
    assert!(ratio >= 4.5, "--on-brand on --yellow is {ratio:.2}:1");
    // What is written on the orange, which is the same in both themes.
    let ratio = contrast(token(css, "on-brand", false), token(css, "brand", false));
    assert!(ratio >= 4.5, "--on-brand on --brand is {ratio:.2}:1");
    // The fields have that edge, and the "#" beside a heading all of its colour once it shows.
    let base = include_str!("../assets/css/10-base.css");
    assert_eq!(base.matches("border: 1px solid var(--edge)").count(), 2);
    let rich = include_str!("../assets/rich.css");
    let anchors = rich.lines().filter(|line| line.contains(".anchor"));
    for line in anchors {
        for opacity in line.split("opacity: ").skip(1) {
            let opacity = opacity.split([';', ' ']).next().unwrap();
            assert!(opacity == "0" || opacity == "1", "{line}");
        }
    }
}
