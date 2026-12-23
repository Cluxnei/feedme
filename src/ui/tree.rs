use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::texts::say;

pub struct Node<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub href: &'a str,
    pub current: bool,
    pub children: Vec<Node<'a>>,
}

/// The wiki's tree of pages. Branches fold, and start open.
pub fn tree(lang: Language, nodes: &[Node]) -> Html {
    html! { nav.tree aria-label=(say!(lang, wiki::pages)) { (branch(nodes)) } }
}

fn branch(nodes: &[Node]) -> Html {
    html! {
        ul {
            @for node in nodes {
                @let link = html! {
                    a href=(node.href) aria-current=[node.current.then_some("page")] { (node.title) }
                };
                li id={ "node-" (node.id) } {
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
                leaf("a1", say!(lang, design::authentication), true),
                Node {
                    children: vec![leaf("a2a", say!(lang, design::reconnection), false)],
                    ..leaf("a2", say!(lang, design::live_events), false)
                },
            ],
            ..leaf("a", say!(lang, design::architecture), false)
        },
        leaf("b", say!(lang, design::decisions), false),
    ];
    vec![(say!(lang, design::tree_wiki), tree(lang, &nodes))]
}
