use maud::{Html, html};

use super::brand::symbol;
use super::{Sample, Who, avatar};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Board,
    Wiki,
    Activity,
    Search,
}

impl Nav {
    const ALL: [Self; 4] = [Self::Board, Self::Wiki, Self::Activity, Self::Search];

    /// The label, the path under the workspace, and the icon's outline on a 16-unit grid.
    fn parts(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Board => (
                "Board",
                "board",
                "M2.5 2.5h3v11h-3zM6.5 2.5h3v7h-3zM10.5 2.5h3v9h-3z",
            ),
            Self::Wiki => ("Wiki", "wiki", "M3.5 2.5h9v11h-9zM6 5.5h4M6 8h4"),
            Self::Activity => ("Atividade", "activity", "M1.5 8.5h3l2-5 3 9 2-4h3"),
            Self::Search => (
                "Buscar",
                "search",
                "M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.5 10.5l3 3",
            ),
        }
    }
}

pub struct Shell<'a> {
    pub workspace: (&'a str, &'a str),
    /// Every workspace the person can switch to, as (slug, name).
    pub workspaces: &'a [(String, String)],
    pub user: &'a str,
    pub csrf: &'a str,
    pub current: Nav,
}

/// The navigation: a sidebar, or a top bar plus a bottom bar on a narrow screen.
pub fn navigation(shell: &Shell) -> Html {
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
            }
            nav aria-label="Principal" {
                @for item in Nav::ALL {
                    @let (label, path, icon) = item.parts();
                    a href={ "/w/" (slug) "/" (path) }
                      aria-current=[(item == shell.current).then_some("page")] {
                        svg viewBox="0 0 16 16" aria-hidden="true" { path d=(icon) {} }
                        (label)
                    }
                }
            }
            div.me {
                (avatar(Who::Human(shell.user)))
                span.name { (shell.user) }
                form method="post" action="/logout" {
                    (csrf_field(shell.csrf))
                    button.quiet { "Sair" }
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
pub fn page_header(title: &str, live: bool) -> Html {
    html! {
        div.page-header {
            h1 { (title) }
            @if live { span.live role="status" { span.on { "ao vivo" } span.off { "reconectando" } } }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    let workspaces = [
        ("casa".into(), "Casa".into()),
        ("loja".into(), "Loja".into()),
    ];
    let shell = Shell {
        workspace: ("casa", "Casa"),
        workspaces: &workspaces,
        user: "Ana Lima",
        csrf: "",
        current: Nav::Board,
    };
    vec![(
        "Navegação",
        html! { div.shell-sample { (navigation(&shell)) } },
    )]
}
