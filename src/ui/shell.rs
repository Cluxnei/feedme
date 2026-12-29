use maud::{Html, html};

use super::brand::lockup;
use super::{Sample, Who, avatar};
use crate::Language;
use crate::texts::say;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Board,
    Wiki,
    Canvas,
    Activity,
    Analytics,
    Agents,
    Search,
}

impl Nav {
    const ALL: [Self; 7] = [
        Self::Board,
        Self::Wiki,
        Self::Canvas,
        Self::Activity,
        Self::Analytics,
        Self::Agents,
        Self::Search,
    ];

    /// The label, the path under the workspace, and the icon's outline on a 16-unit grid.
    fn parts(self, lang: Language) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Board => (
                say!(lang, shell::board),
                "board",
                "M2.5 2.5h3v11h-3zM6.5 2.5h3v7h-3zM10.5 2.5h3v9h-3z",
            ),
            Self::Wiki => (
                say!(lang, shell::wiki),
                "wiki",
                "M3.5 2.5h9v11h-9zM6 5.5h4M6 8h4",
            ),
            Self::Canvas => (
                say!(lang, shell::canvas),
                "canvas",
                "M1.5 2.5h7v6h-7zM10.5 5.5h4v8h-9v-3",
            ),
            Self::Activity => (
                say!(lang, shell::activity),
                "activity",
                "M1.5 8.5h3l2-5 3 9 2-4h3",
            ),
            Self::Analytics => (
                say!(lang, shell::analytics),
                "analytics",
                "M2.5 8.5h3v5h-3zM6.5 2.5h3v11h-3zM10.5 5.5h3v8h-3z",
            ),
            Self::Agents => (
                say!(lang, shell::agents),
                "agents",
                "M3 5.5h10v8H3zM8 5.5v-3M6 8.5v2M10 8.5v2",
            ),
            Self::Search => (
                say!(lang, shell::search),
                "search",
                "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.5 10.5l3 3",
            ),
        }
    }
}

/// The icon of a place, which is also the one of what is in it.
pub(super) fn icon(lang: Language, of: Nav) -> Html {
    let (_, _, outline) = of.parts(lang);
    html! { svg viewBox="0 0 16 16" aria-hidden="true" { path d=(outline) {} } }
}

pub struct Shell<'a> {
    pub lang: Language,
    pub workspace: (&'a str, &'a str),
    /// Every workspace the person can switch to, as (slug, name).
    pub workspaces: &'a [(String, String)],
    /// None if the workspace has one project, of which nothing is said then.
    pub projects: Option<Projects<'a>>,
    /// The page of the workspace's projects. Whoever may change them always gets the way to it.
    pub projects_page: &'a str,
    pub may_manage: bool,
    pub user: &'a str,
    /// Instance admins get the way to /admin.
    pub is_admin: bool,
    /// All that the person did here.
    pub user_href: &'a str,
    pub csrf: &'a str,
    /// None on a page that is no place of the navigation.
    pub current: Option<Nav>,
    /// The page's own address, to come back to in another language.
    pub here: &'a str,
}

/// The projects of a workspace with several.
pub struct Projects<'a> {
    /// The one that the page is in. None if it is of the whole workspace.
    pub current: Option<&'a str>,
    /// Where each one leads, its name, and whether it is the current one.
    pub choices: Vec<(String, &'a str, bool)>,
    /// The same page of all of them, where there is one.
    pub all: Option<String>,
    /// Where the board, the wiki and the canvases of the navigation are.
    pub board: String,
    pub wiki: String,
    pub canvas: String,
}

/// The ids of the headings of a text have no colon, and one may well be called “Projects”.
const PROJECTS: &str = "bar:projects";

/// Which project the page is in, and the way to the same place in another.
fn project_switcher(shell: &Shell, projects: &Projects) -> Html {
    let lang = shell.lang;
    let all = say!(lang, shell::all_projects);
    let change = say!(lang, shell::change_project);
    html! {
        button.switcher.project-switcher type="button" popovertarget=(PROJECTS) title=(change) {
            span.name { (projects.current.unwrap_or(all)) }
            span.chevron aria-hidden="true" {}
        }
        div.menu.projects-menu #(PROJECTS) popover role="group" aria-label=(change) {
            @if let Some(href) = &projects.all {
                a href=(href) aria-current=[projects.current.is_none().then_some("true")] { (all) }
            }
            @for (href, name, current) in &projects.choices {
                a href=(href) aria-current=[current.then_some("true")] { (name) }
            }
            a.apart href=(shell.projects_page) { (say!(lang, shell::projects_page)) }
        }
    }
}

/// The bar at the top, in the brand's orange. On a narrow screen the places are in a bar at the bottom, and the search is
/// one of them; on a wide one there is a field for it.
pub fn navigation(shell: &Shell) -> Html {
    let lang = shell.lang;
    let (slug, name) = shell.workspace;
    html! {
        header.shell {
            (lockup())
            button.switcher type="button" popovertarget="workspaces" {
                span.name { (name) }
                span.chevron aria-hidden="true" {}
            }
            div.menu #workspaces popover {
                @for (other, name) in shell.workspaces {
                    a href={ "/w/" (other) "/board" } aria-current=[(other == slug).then_some("true")] {
                        (name)
                    }
                }
                @if shell.may_manage { a.apart href=(shell.projects_page) { (say!(lang, shell::projects_page)) } }
                @if shell.is_admin { a.apart href="/admin" { (say!(lang, shell::administration)) } }
            }
            @if let Some(projects) = &shell.projects { (project_switcher(shell, projects)) }
            nav aria-label=(say!(lang, shell::main)) {
                @for item in Nav::ALL {
                    @let (label, path, icon) = item.parts(lang);
                    @let href = match (&shell.projects, item) {
                        (Some(projects), Nav::Board) => projects.board.clone(),
                        (Some(projects), Nav::Wiki) => projects.wiki.clone(),
                        (Some(projects), Nav::Canvas) => projects.canvas.clone(),
                        _ => format!("/w/{slug}/{path}"),
                    };
                    a.finds[item == Nav::Search] href=(href)
                      aria-current=[(Some(item) == shell.current).then_some("page")] {
                        svg viewBox="0 0 16 16" aria-hidden="true" { path d=(icon) {} }
                        (label)
                    }
                }
            }
            // The page of the search has its own.
            @if shell.current != Some(Nav::Search) {
                @let (label, path, icon) = Nav::Search.parts(lang);
                form.find role="search" action={ "/w/" (slug) "/" (path) } {
                    svg viewBox="0 0 16 16" aria-hidden="true" { path d=(icon) {} }
                    input type="search" name="q" placeholder=(label) aria-label=(label);
                }
            }
            (language_switch(lang, shell.csrf, shell.here))
            button.account type="button" popovertarget="account" { (avatar(lang, Who::Human(shell.user))) }
            div.menu.account-menu #account popover {
                a.name href=(shell.user_href) { (shell.user) }
                form.logout method="post" action="/logout" {
                    (csrf_field(shell.csrf))
                    button.quiet { (say!(lang, shell::log_out)) }
                }
            }
        }
    }
}

/// The languages, each named in itself, behind a button with the one of the page. It leads back to `here`. No script:
/// the list is a popover, and each language in it sends the form.
pub fn language_switch(lang: Language, csrf: &str, here: &str) -> Html {
    html! {
        form.language method="post" action="/login/language" {
            (csrf_field(csrf))
            input type="hidden" name="next" value=(here);
            button.quiet type="button" popovertarget="languages" title=(say!(lang, shell::change_language)) {
                svg viewBox="0 0 16 16" aria-hidden="true" {
                    path d="M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM1.5 8h13M8 1.5c-5 5-5 8 0 13M8 1.5c5 5 5 8 0 13" {}
                }
                span.unseen { (say!(lang, shell::change_language)) }
                span.name lang=(lang.code()) { (lang.name()) }
            }
            div.menu.languages #languages popover role="group" aria-label=(say!(lang, shell::language)) {
                @for other in Language::offered() {
                    button.quiet name="language" value=(other.code()) lang=(other.code()) dir=(other.direction())
                      aria-current=[(other == lang).then_some("true")] { (other.name()) }
                }
            }
        }
    }
}

/// Every form that posts needs this: `web::CsrfForm` refuses it otherwise.
pub fn csrf_field(token: &str) -> Html {
    html! { input type="hidden" name="csrf" value=(token); }
}

/// The page's heading row. With `live`, it shows whether the page is following events,
/// and live.js tells a screen reader when that changes.
pub fn page_header(lang: Language, title: &str, live: bool) -> Html {
    page_header_with(lang, title, live, html! {})
}

/// Whether the page is following events.
pub fn following(lang: Language) -> Html {
    html! { span.live { span.on { (say!(lang, shell::live)) } span.off { (say!(lang, shell::reconnecting)) } } }
}

/// `page_header`, with links to what else can be done here at its end.
pub fn page_header_with(lang: Language, title: &str, live: bool, links: Html) -> Html {
    html! {
        div.page-header {
            h1 { (title) }
            @if live { (following(lang)) }
            (links)
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let workspaces = [
        ("casa".into(), say!(lang, design::home).into()),
        ("loja".into(), say!(lang, design::shop).into()),
    ];
    let garden = say!(lang, design::garden);
    let several = Projects {
        current: Some(garden),
        choices: vec![
            ("#".into(), say!(lang, design::home), false),
            ("#".into(), garden, true),
        ],
        all: None,
        board: "#".into(),
        wiki: "#".into(),
        canvas: "#".into(),
    };
    let shell = Shell {
        lang,
        workspace: ("casa", say!(lang, design::home)),
        workspaces: &workspaces,
        projects: Some(several),
        projects_page: "#",
        may_manage: true,
        user: "Ana Lima",
        is_admin: false,
        user_href: "#",
        csrf: "",
        current: Some(Nav::Board),
        here: "/design",
    };
    vec![(
        say!(lang, design::navigation),
        html! { div.shell-sample { (navigation(&shell)) } },
    )]
}
