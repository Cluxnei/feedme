use maud::{Html, html};

use super::Sample;
use crate::Language;

pub struct Node<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub current: bool,
    pub children: Vec<Node<'a>>,
}

/// The wiki's tree of pages. Branches fold, and start open.
pub fn tree(lang: Language, nodes: &[Node]) -> Html {
    html! { nav.tree aria-label=(lang.pick("Pages", "Páginas")) { (branch(nodes)) } }
}

fn branch(nodes: &[Node]) -> Html {
    html! {
        ul {
            @for node in nodes {
                @let link = html! {
                    a href=(node.href) aria-current=[node.current.then_some("page")] { (node.title) }
                };
                li {
                    @if node.children.is_empty() {
                        (link)
                    } @else {
                        details id={ "tree-" (node.id) } open {
                            summary { (link) }
                            (branch(&node.children))
                        }
                    }
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let leaf = |id, title, current| Node {
        id,
        title,
        href: "#",
        current,
        children: vec![],
    };
    let nodes = [
        Node {
            children: vec![
                leaf("a1", lang.pick("Authentication", "Autenticação"), true),
                Node {
                    children: vec![leaf("a2a", lang.pick("Reconnection", "Reconexão"), false)],
                    ..leaf("a2", lang.pick("Live events", "Eventos ao vivo"), false)
                },
            ],
            ..leaf("a", lang.pick("Architecture", "Arquitetura"), false)
        },
        leaf("b", lang.pick("Decisions", "Decisões"), false),
    ];
    vec![(
        lang.pick("Tree of the wiki", "Árvore da wiki"),
        tree(lang, &nodes),
    )]
}
