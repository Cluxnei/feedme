use maud::{Html, html};

use super::{PRODUCT, Sample};
use crate::Language;

/// Whose avatar. The shape tells agents from people at a glance: agents square, people round. The
/// fill tells which agents are at work.
#[derive(Clone, Copy)]
pub enum Who<'a> {
    Human(&'a str),
    /// Not known to be working, which is also what an old event or a version of a page can say.
    Agent(&'a str),
    /// An agent under an active claim. Only where the claim is at hand: never look one up for this.
    Working(&'a str),
    System,
}

impl<'a> Who<'a> {
    pub fn name(self) -> &'a str {
        match self {
            Self::Human(name) | Self::Agent(name) | Self::Working(name) => name,
            Self::System => PRODUCT,
        }
    }
}

/// Someone as the author of something, with the address of all they did. None for the system.
#[derive(Clone)]
pub struct Author<'a> {
    pub who: Who<'a>,
    pub href: Option<String>,
}

impl Author<'_> {
    /// The avatar, for beside the `name`. The keyboard stops at the name only.
    pub fn avatar(&self, lang: Language) -> Html {
        html! {
            @if let Some(href) = &self.href {
                a.who.face href=(href) tabindex="-1" { (avatar(lang, self.who)) }
            } @else { (avatar(lang, self.who)) }
        }
    }

    pub fn name(&self) -> Html {
        html! {
            @if let Some(href) = &self.href { a.who href=(href) { (self.who.name()) } }
            @else { (self.who.name()) }
        }
    }
}

/// The initials of the first two words, or the first two letters of a single one.
fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let first = words.next().unwrap_or("?");
    match words.next() {
        Some(second) => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
        None => first.chars().take(2).collect(),
    }
}

/// Only the picture. Where it stands for who did something, `Author` links it.
pub fn avatar(lang: Language, who: Who) -> Html {
    let (class, kind) = match who {
        Who::Human(_) => ("avatar human", lang.pick("human", "pessoa")),
        Who::Agent(_) => ("avatar agent", lang.pick("agent", "agente")),
        Who::Working(_) => (
            "avatar agent at-work",
            lang.pick("agent, working", "agente, trabalhando"),
        ),
        Who::System => ("avatar system", lang.pick("system", "sistema")),
    };
    let label = format!("{} ({kind})", who.name());
    html! {
        span class=(class) role="img" aria-label=(label) title=(label) { (initials(who.name())) }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let linked = Author {
        who: Who::Agent("codex-api"),
        href: Some("#".into()),
    };
    vec![(
        "Avatar",
        html! {
            div.row {
                (avatar(lang, Who::Working("codex-api"))) span { "codex-api" }
                span.muted { (lang.pick("under an active claim", "com um claim ativo")) }
                (avatar(lang, Who::Agent("codex-api"))) span { "codex-api" }
                span.muted { (lang.pick("otherwise", "nos outros casos")) }
            }
            div.row {
                (avatar(lang, Who::Human("Ana Lima"))) span { "Ana Lima" }
                (avatar(lang, Who::System)) span { (PRODUCT) }
            }
            div.row {
                (linked.avatar(lang)) span { (linked.name()) }
                span.muted { (lang.pick("links to what they did", "leva ao que a pessoa ou o agente fez")) }
            }
        },
    )]
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_of_names() {
        assert_eq!(initials("Ana Lima"), "AL");
        assert_eq!(initials("codex-api"), "ca");
        assert_eq!(initials("érica"), "ér");
        assert_eq!(initials("--"), "?");
    }
}
