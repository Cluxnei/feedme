use maud::{Html, html};

use super::brand::symbol;
use super::{Sample, Who, avatar};
use crate::Language;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Board,
    Wiki,
    Activity,
    Agents,
    Search,
}

impl Nav {
    const ALL: [Self; 5] = [
        Self::Board,
        Self::Wiki,
        Self::Activity,
        Self::Agents,
        Self::Search,
    ];

    /// The label, the path under the workspace, and the icon's outline on a 16-unit grid.
    fn parts(self, lang: Language) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Board => (
                lang.pick("Board", "Board"),
                "board",
                "M2.5 2.5h3v11h-3zM6.5 2.5h3v7h-3zM10.5 2.5h3v9h-3z",
            ),
            Self::Wiki => (
                lang.pick("Wiki", "Wiki"),
                "wiki",
                "M3.5 2.5h9v11h-9zM6 5.5h4M6 8h4",
            ),
            Self::Activity => (
                lang.pick("Activity", "Atividade"),
                "activity",
                "M1.5 8.5h3l2-5 3 9 2-4h3",
            ),
            Self::Agents => (
                lang.pick("Agents", "Agentes"),
                "agents",
                "M3 5.5h10v8H3zM8 5.5v-3M6 8.5v2M10 8.5v2",
            ),
            Self::Search => (
                lang.pick("Search", "Buscar"),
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
                @if shell.is_admin { a.apart href="/admin" { (lang.pick("Administration", "Administração")) } }
            }
            nav aria-label=(lang.pick("Main", "Principal")) {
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
                    button.quiet { (lang.pick("Log out", "Sair")) }
                }
            }
        }
    }
}

/// A button for each other language, named in itself. It leads back to `here`.
pub fn language_switch(lang: Language, csrf: &str, here: &str) -> Html {
    html! {
        form.language method="post" action="/login/language" {
            (csrf_field(csrf))
            input type="hidden" name="next" value=(here);
            @for other in Language::ALL {
                @if other != lang {
                    button.quiet name="language" value=(other.code()) lang=(other.code()) { (other.name()) }
                }
            }
        }
    }
}

/// Every form that posts needs this: `web::CsrfForm` refuses it otherwise.
pub fn csrf_field(token: &str) -> Html {
    html! { input type="hidden" name="csrf" value=(token); }
}

/// The page's heading row. With `live`, it shows whether the page is following events.
pub fn page_header(lang: Language, title: &str, live: bool) -> Html {
    page_header_with(lang, title, live, html! {})
}

/// `page_header`, with links to what else can be done here at its end.
pub fn page_header_with(lang: Language, title: &str, live: bool, links: Html) -> Html {
    html! {
        div.page-header {
            h1 { (title) }
            @if live { span.live role="status" { span.on { (lang.pick("live", "ao vivo")) } span.off { (lang.pick("reconnecting", "reconectando")) } } }
            (links)
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let workspaces = [
        ("casa".into(), lang.pick("Home", "Casa").into()),
        ("loja".into(), lang.pick("Shop", "Loja").into()),
    ];
    let shell = Shell {
        lang,
        workspace: ("casa", lang.pick("Home", "Casa")),
        workspaces: &workspaces,
        user: "Ana Lima",
        is_admin: false,
        user_href: "#",
        csrf: "",
        current: Nav::Board,
        here: "/design",
    };
    vec![(
        lang.pick("Navigation", "Navegação"),
        html! { div.shell-sample { (navigation(&shell)) } },
    )]
}
