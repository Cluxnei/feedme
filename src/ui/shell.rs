use maud::{Html, html};

use super::brand::symbol;
use super::{Sample, Who, avatar};
use crate::Language;
use crate::texts::say;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Board,
    Wiki,
    Activity,
    Analytics,
    Agents,
    Search,
}

impl Nav {
    const ALL: [Self; 6] = [
        Self::Board,
        Self::Wiki,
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

pub struct Shell<'a> {
    pub lang: Language,
    pub workspace: (&'a str, &'a str),
    /// Every workspace the person can switch to, as (slug, name).
    pub workspaces: &'a [(String, String)],
    pub user: &'a str,
    /// Instance admins get the way to /admin.
    pub is_admin: bool,
    /// All that the person did here.
    pub user_href: &'a str,
    pub csrf: &'a str,
    pub current: Nav,
    /// The page's own address, to come back to in another language.
    pub here: &'a str,
}

/// The navigation: a sidebar, or a top bar plus a bottom bar on a narrow screen.
pub fn navigation(shell: &Shell) -> Html {
    let lang = shell.lang;
    let (slug, name) = shell.workspace;
    html! {
        header.shell {
            button.switcher type="button" popovertarget="workspaces" {
                (symbol())
                span.name { (name) }
                span.chevron aria-hidden="true" {}
            }
            div.menu #workspaces popover {
                @for (other, name) in shell.workspaces {
                    a href={ "/w/" (other) "/board" } aria-current=[(other == slug).then_some("true")] {
                        (name)
                    }
                }
                @if shell.is_admin { a.apart href="/admin" { (say!(lang, shell::administration)) } }
            }
            nav aria-label=(say!(lang, shell::main)) {
                @for item in Nav::ALL {
                    @let (label, path, icon) = item.parts(lang);
                    a href={ "/w/" (slug) "/" (path) }
                      aria-current=[(item == shell.current).then_some("page")] {
                        svg viewBox="0 0 16 16" aria-hidden="true" { path d=(icon) {} }
                        (label)
                    }
                }
            }
            div.me {
                a.who href=(shell.user_href) {
                    (avatar(lang, Who::Human(shell.user)))
                    span.name { (shell.user) }
                }
                (language_switch(lang, shell.csrf, shell.here))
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

/// `page_header`, with links to what else can be done here at its end.
pub fn page_header_with(lang: Language, title: &str, live: bool, links: Html) -> Html {
    html! {
        div.page-header {
            h1 { (title) }
            @if live { span.live { span.on { (say!(lang, shell::live)) } span.off { (say!(lang, shell::reconnecting)) } } }
            (links)
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let workspaces = [
        ("casa".into(), say!(lang, design::home).into()),
        ("loja".into(), say!(lang, design::shop).into()),
    ];
    let shell = Shell {
        lang,
        workspace: ("casa", say!(lang, design::home)),
        workspaces: &workspaces,
        user: "Ana Lima",
        is_admin: false,
        user_href: "#",
        csrf: "",
        current: Nav::Board,
        here: "/design",
    };
    vec![(
        say!(lang, design::navigation),
        html! { div.shell-sample { (navigation(&shell)) } },
    )]
}
