use maud::{Html, html};

use super::brand::symbol;
use super::shell::csrf_field;
use super::{PRODUCT, Sample};
use crate::Language;

pub fn login_form(
    lang: Language,
    csrf: &str,
    username: &str,
    next: &str,
    error: Option<&str>,
) -> Html {
    html! {
        form.login method="post" action="/login" {
            h1 { (symbol()) (PRODUCT) }
            @if let Some(error) = error { p.error role="alert" { (error) } }
            (csrf_field(csrf))
            input type="hidden" name="next" value=(next);
            label {
                (lang.pick("Username", "Usuário"))
                input name="username" value=(username) required autocomplete="username"
                      autocapitalize="none" spellcheck="false" autofocus[username.is_empty()];
            }
            label {
                (lang.pick("Password", "Senha"))
                input name="password" type="password" required autocomplete="current-password"
                      autofocus[!username.is_empty()];
            }
            button.primary { (lang.pick("Log in", "Entrar")) }
        }
    }
}

pub fn wrong_login(lang: Language) -> &'static str {
    lang.pick(
        "Wrong username or password.",
        "Usuário ou senha incorretos.",
    )
}

pub fn samples(lang: Language) -> Vec<Sample> {
    // A fieldset that is disabled: the sample must not submit, nor take the focus.
    let sample = |username, error| {
        html! { fieldset.bare disabled { (login_form(lang, "", username, "", error)) } }
    };
    vec![(
        "Login",
        html! {
            div.row.top {
                (sample("", None))
                (sample("ana", Some(wrong_login(lang))))
            }
        },
    )]
}
