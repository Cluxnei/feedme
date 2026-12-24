use maud::{Html, html};

use super::brand::symbol;
use super::form::Refused;
use super::shell::csrf_field;
use super::{PRODUCT, Sample};
use crate::Language;
use crate::texts::say;

/// `unsent` is a comment that the end of the session kept from being posted, as its author's id, its
/// text, and whether it had images. The first two go along with the form, so that the text is still there
/// after logging in; of the images, only that there were some.
pub fn login_form(
    lang: Language,
    csrf: &str,
    username: &str,
    next: &str,
    error: Option<Refused>,
    unsent: Option<(&str, &str, bool)>,
) -> Html {
    // It does not say which of the two was wrong.
    let wrong = Refused::about(error, "password");
    let invalid = wrong.map(|_| "true");
    html! {
        form.login method="post" action="/login" {
            h1 { (symbol()) (PRODUCT) }
            @if let Some(error) = error { p.error #refusal role="alert" { (error.message) } }
            @if let Some((author, body, lost_images)) = unsent {
                p.notice role="status" {
                    (say!(lang, login::your_session_ended_before_your))
                }
                input type="hidden" name="author" value=(author);
                input type="hidden" name="body" value=(body);
                @if lost_images { input type="hidden" name="lost_images" value="1"; }
            }
            (csrf_field(csrf))
            input type="hidden" name="next" value=(next);
            label {
                (say!(lang, login::username))
                input name="username" value=(username) required autocomplete="username"
                      autocapitalize="none" spellcheck="false" autofocus[username.is_empty()]
                      aria-invalid=[invalid] aria-describedby=[wrong];
            }
            label {
                (say!(lang, login::password))
                input name="password" type="password" required autocomplete="current-password"
                      autofocus[!username.is_empty()] aria-invalid=[invalid] aria-describedby=[wrong];
            }
            button.primary { (say!(lang, login::log_in)) }
        }
    }
}

pub fn wrong_login(lang: Language) -> Refused<'static> {
    Refused {
        message: say!(lang, login::wrong_username_or_password),
        field: Some("password"),
    }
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
