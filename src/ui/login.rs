use maud::{Html, html};

use super::brand::symbol;
use super::shell::csrf_field;
use super::{PRODUCT, Sample};

pub fn login_form(csrf: &str, username: &str, next: &str, error: Option<&str>) -> Html {
    html! {
        form.login method="post" action="/login" {
            h1 { (symbol()) (PRODUCT) }
            @if let Some(error) = error { p.error role="alert" { (error) } }
            (csrf_field(csrf))
            input type="hidden" name="next" value=(next);
            label {
                "Usuário"
                input name="username" value=(username) required autocomplete="username"
                      autocapitalize="none" spellcheck="false" autofocus[username.is_empty()];
            }
            label {
                "Senha"
                input name="password" type="password" required autocomplete="current-password"
                      autofocus[!username.is_empty()];
            }
            button.primary { "Entrar" }
        }
    }
}

pub fn samples() -> Vec<Sample> {
    // A fieldset that is disabled: the sample must not submit, nor take the focus.
    let sample = |username, error| {
        html! { fieldset.bare disabled { (login_form("", username, "", error)) } }
    };
    vec![(
        "Login",
        html! {
            div.row.top {
                (sample("", None))
                (sample("ana", Some("Usuário ou senha incorretos.")))
            }
        },
    )]
}
