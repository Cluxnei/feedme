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

/// The most pages of a tree that starts with every branch open. In a larger one, only those that lead to the open page
/// do: the rest of it would be all there is to see.
const OPEN: usize = 30;

impl Node<'_> {
    fn has_current(&self) -> bool {
        self.current || self.children.iter().any(Node::has_current)
    }
}

fn count(nodes: &[Node]) -> usize {
    nodes.iter().map(|node| 1 + count(&node.children)).sum()
}

/// The wiki's tree of pages. Its branches fold.
pub fn tree(lang: Language, nodes: &[Node]) -> Html {
    html! { nav.tree aria-label=(say!(lang, wiki::pages)) { (branch(nodes, count(nodes) <= OPEN)) } }
}

fn branch(nodes: &[Node], open: bool) -> Html {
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
                        details id={ "tree-" (node.id) } open[open || node.has_current()] {
                            summary { (link) }
                            (branch(&node.children, open))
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

#[cfg(test)]
mod tests {
    use super::{Node, tree};
    use crate::Language::English;

    #[test]
    fn a_large_tree_opens_only_the_way_to_the_open_page() {
        let node = |id, current, children| Node {
            id,
            title: id,
            href: "#",
            current,
            children,
        };
        let html = |others: usize| {
            let mut nodes = vec![
                node("a", false, vec![node("a1", true, vec![])]),
                node("b", false, vec![node("b1", false, vec![])]),
            ];
            nodes.extend((0..others).map(|_| node("c", false, vec![])));
            tree(English, &nodes).into_string()
        };
        assert_eq!(html(5).matches(" open>").count(), 2);
        let large = html(40);
        assert!(large.contains("id=\"tree-a\" open>"), "{large}");
        assert!(large.contains("id=\"tree-b\">"), "{large}");
    }
}
