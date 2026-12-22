use maud::{Html, html};

use super::{PRODUCT, Sample};

/// Whose avatar. The shape tells agents from people at a glance: agents square, people round.
#[derive(Clone, Copy)]
pub enum Who<'a> {
    Human(&'a str),
    Agent(&'a str),
    System,
}

impl<'a> Who<'a> {
    pub fn name(self) -> &'a str {
        match self {
            Self::Human(name) | Self::Agent(name) => name,
            Self::System => PRODUCT,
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

pub fn avatar(who: Who) -> Html {
    let (class, kind) = match who {
        Who::Human(_) => ("avatar human", "pessoa"),
        Who::Agent(_) => ("avatar agent", "agente"),
        Who::System => ("avatar system", "sistema"),
    };
    let label = format!("{} ({kind})", who.name());
    html! {
        span class=(class) role="img" aria-label=(label) title=(label) { (initials(who.name())) }
    }
}

pub fn samples() -> Vec<Sample> {
    vec![(
        "Avatar",
        html! {
            div.row {
                (avatar(Who::Agent("codex-api"))) span { "codex-api" }
                (avatar(Who::Human("Ana Lima"))) span { "Ana Lima" }
                (avatar(Who::System)) span { (PRODUCT) }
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
