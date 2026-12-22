use maud::{Html, html};

use super::Sample;

pub struct Node<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub current: bool,
    pub children: Vec<Node<'a>>,
}

/// The wiki's tree of pages. Branches fold, and start open.
pub fn tree(nodes: &[Node]) -> Html {
    html! { nav.tree aria-label="Páginas" { (branch(nodes)) } }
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

pub fn samples() -> Vec<Sample> {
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
                leaf("a1", "Autenticação", true),
                Node {
                    children: vec![leaf("a2a", "Reconexão", false)],
                    ..leaf("a2", "Eventos ao vivo", false)
                },
            ],
            ..leaf("a", "Arquitetura", false)
        },
        leaf("b", "Decisões", false),
    ];
    vec![("Árvore da wiki", tree(&nodes))]
}
