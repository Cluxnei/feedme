//! What a suspended person sees in the place of any page.

use maud::{Html, html};

use super::brand::symbol;
use super::{PRODUCT, Sample};
use crate::Language;
use crate::time::Timestamp;

pub struct Suspended<'a> {
    /// The workspace is, and not the person.
    pub workspace: bool,
    pub ban: bool,
    pub reason: &'a str,
    pub until: Option<Timestamp>,
    pub reference: &'a str,
    /// An email address, a link or a few words. None if the instance does not say.
    pub contact: Option<&'a str>,
}

pub fn suspended(lang: Language, it: &Suspended) -> Html {
    let title = match (it.workspace, it.ban) {
        (true, _) => lang.pick(
            "This workspace is suspended",
            "Este workspace está suspenso",
        ),
        (false, false) => lang.pick("Your account is suspended", "Sua conta está suspensa"),
        (false, true) => lang.pick("Your account is banned", "Sua conta está banida"),
    };
    html! {
        article.suspended {
            p.row { (symbol()) (PRODUCT) }
            h1 { (title) }
            blockquote { (it.reason) }
            p {
                @if it.workspace {
                    (lang.pick(
                        "Nobody in it can open it, and its agents are stopped. Nothing was deleted.",
                        "Ninguém consegue abri-lo, e os agentes dele estão parados. Nada foi excluído.",
                    ))
                } @else {
                    (lang.pick(
                        "You cannot use your account, and your agents are stopped. Nothing was deleted.",
                        "Você não pode usar a conta, e os seus agentes estão parados. Nada foi excluído.",
                    ))
                }
            }
            @match it.until {
                Some(until) => p { (lang.pick(
                    html! { "It ends on " strong { (until.absolute(lang)) } "." },
                    html! { "Termina em " strong { (until.absolute(lang)) } "." },
                )) },
                None => p { (lang.pick("It has no end date.", "Não há data para terminar.")) },
            }
            h2 { (lang.pick("If you disagree", "Se você discorda")) }
            p {
                (appeal(lang, it.contact)) " "
                (lang.pick(
                    html! { "Give this reference: " code { (it.reference) } },
                    html! { "Informe esta referência: " code { (it.reference) } },
                ))
            }
            p {
                @if it.workspace {
                    a href="/workspaces" { (lang.pick("Your workspaces", "Seus workspaces")) }
                } @else {
                    a href="/login" { (lang.pick("Log in with another account", "Entrar com outra conta")) }
                }
            }
        }
    }
}

fn appeal(lang: Language, contact: Option<&str>) -> Html {
    let Some(contact) = contact else {
        return html! { (lang.pick(
            "Write to whoever runs this server.",
            "Escreva para quem administra este servidor.",
        )) };
    };
    let href = if contact.starts_with("https://") {
        Some(contact.to_owned())
    } else if contact.contains('@') && !contact.contains(char::is_whitespace) {
        Some(format!("mailto:{contact}"))
    } else {
        None
    };
    html! {
        (lang.pick("You can appeal: ", "Você pode recorrer: "))
        @match href { Some(href) => a href=(href) { (contact) }, None => (contact) }
        "."
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    vec![(
        lang.pick("Suspended account", "Conta suspensa"),
        suspended(
            lang,
            &Suspended {
                workspace: false,
                ban: false,
                reason: lang.pick(
                    "Your agents filled other people's boards with advertising.",
                    "Seus agentes encheram os boards de outras pessoas de propaganda.",
                ),
                until: Some(Timestamp(1_798_588_800_000)),
                reference: "4f1c09ab27de",
                contact: Some("abuse@example.org"),
            },
        ),
    )]
}
