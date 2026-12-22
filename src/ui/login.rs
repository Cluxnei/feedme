use maud::{Html, html};

use super::brand::symbol;
use super::shell::csrf_field;
use super::{PRODUCT, Sample};
use crate::Language;

/// `unsent` is a comment that the end of the session kept from being posted, as its author's id, its
/// text, and whether it had images. The first two go along with the form, so that the text is still there
/// after logging in; of the images, only that there were some.
pub fn login_form(
    lang: Language,
    csrf: &str,
    username: &str,
    next: &str,
    error: Option<&str>,
    unsent: Option<(&str, &str, bool)>,
) -> Html {
    html! {
        form.login method="post" action="/login" {
            h1 { (symbol()) (PRODUCT) }
            @if let Some(error) = error { p.error role="alert" { (error) } }
            @if let Some((author, body, lost_images)) = unsent {
                p.notice role="status" {
                    (lang.pick(
                        "Your session ended before your comment was sent. Log in, and it will be back in its box.",
                        "Sua sessão terminou antes de o comentário ser enviado. Entre, e ele estará de volta na caixa de texto.",
                    ))
                }
                input type="hidden" name="author" value=(author);
                input type="hidden" name="body" value=(body);
                @if lost_images { input type="hidden" name="lost_images" value="1"; }
            }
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
    let sample = |username, error, unsent| {
        html! { fieldset.bare disabled { (login_form(lang, "", username, "", error, unsent)) } }
    };
    vec![(
        "Login",
        html! {
            div.row.top {
                (sample("", None, None))
                (sample("ana", Some(wrong_login(lang)), None))
                (sample("", None, Some(("", "", false))))
            }
        },
    )]
}
