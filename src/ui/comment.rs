use maud::{Html, html};

use super::form::{Refused, refusal};
use super::{Author, Sample, Who, markdown, relative_time, shell::csrf_field};
use crate::Language;
use crate::texts::say;
use crate::time::Timestamp;

/// `body` is rendered already: its links to pages need a lookup. `edit` is where its author corrects it.
pub fn comment(
    lang: Language,
    id: &str,
    by: &Author,
    body: Html,
    at: Timestamp,
    edited: bool,
    edit: Option<&str>,
) -> Html {
    html! {
        article.comment id={ "comment-" (id) } {
            (by.avatar(lang))
            div {
                header { strong { (by.name()) } " " (relative_time(lang, at)) @if edited { span.muted { " · " (say!(lang, comment::edited)) } }
                    @if let Some(edit) = edit { " · " a href=(edit) { (say!(lang, comment::edit)) } }
                }
                (body)
            }
        }
    }
}

pub struct CommentForm<'a> {
    pub action: &'a str,
    pub csrf: &'a str,
    /// The id of who is writing: the text is given back to nobody else.
    pub author: &'a str,
    pub text: &'a str,
    /// Whether `text` was sent already and could not be taken.
    pub unsent: bool,
    /// Whether images were sent with it: those cannot be given back.
    pub lost_images: bool,
    /// Why it was not posted.
    pub refused: Option<Refused<'a>>,
    /// The most bytes of an image that comes with it. None for a form that takes none.
    pub images: Option<u64>,
    /// When the comment was last edited, if it was: a draft made from an older text is let go.
    pub edited_at: Option<Timestamp>,
    /// Where on a frame a new one is, as canvas.js writes it: a draft of another place is let go.
    pub place: Option<&'a str>,
    /// For a comment that exists: the way back without changing it.
    pub cancel: Option<&'a str>,
    /// Whether it answers a comment.
    pub reply: bool,
}

/// Posts `body`, and `images` when it takes them, to `action`. Keep it out of live regions.
/// assets/live.js keeps what is being written in the browser, by author and action, and shows the notice
/// when it brings it back. It also takes images that are pasted or dropped, and says before sending
/// when they are too much, or when there is neither text nor image: without it, the server says so.
pub fn comment_form(lang: Language, form: &CommentForm) -> Html {
    let edits = form.cancel.is_some();
    // Hidden, it waits for a draft. Beside news of the images it has to be true: the text was not taken for
    // want of a session, and there is some.
    let text_back = !form.lost_images || (form.unsent && !form.text.trim().is_empty());
    let (field, hint, send) = match form.reply {
        true => (
            say!(lang, canvas::reply_field),
            say!(lang, canvas::reply_hint),
            say!(lang, canvas::reply),
        ),
        false => (
            say!(lang, comment::field),
            say!(lang, comment::field_hint),
            say!(lang, comment::send),
        ),
    };
    html! {
        form.comment-form method="post" action=(form.action) data-edited=[form.edited_at.map(Timestamp::rfc3339).or(form.place.map(Into::into))]
             enctype=[form.images.map(|_| "multipart/form-data")] {
            (csrf_field(form.csrf))
            input type="hidden" name="author" value=(form.author);
            p.notice role="status" hidden[!(form.unsent || form.lost_images)] {
                @if text_back {
                    (say!(lang, comment::you_left_this_page_or))
                }
                @if form.lost_images {
                    @if text_back { " " }
                    (say!(lang, comment::images_you_had_chosen_could))
                }
            }
            @if let Some(refused) = form.refused { (refusal(refused.message)) }
            @let wrong = Refused::about(form.refused, "body");
            // With images, one alone is a comment: assets/live.js asks for text when there is none.
            textarea name="body" rows=(if edits { 10 } else { 3 }) maxlength="20000" required[form.images.is_none()]
                     autofocus[edits || form.unsent] aria-label=(field)
                     aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong]
                     placeholder=(hint) {
                // The parser drops a line break that comes first: let it be this one.
                "\n" (form.text)
            }
            @if let Some(max) = form.images { (image_field(lang, max, form.refused)) }
            @if let Some(cancel) = form.cancel {
                div.row {
                    button.primary { (say!(lang, comment::save)) }
                    a href=(cancel) { (say!(lang, comment::cancel)) }
                }
            } @else {
                button.primary { (send) }
            }
        }
    }
}

/// The images of a comment, of up to `max` bytes each and four times that together.
fn image_field(lang: Language, max: u64, refused: Option<Refused>) -> Html {
    let wrong = Refused::about(refused, "images");
    let mb = max / (1024 * 1024);
    let all = 4 * mb;
    html! {
        label {
            (say!(lang, comment::images_choose_paste_or_drop))
            input type="file" name="images" multiple accept="image/png,image/jpeg,image/webp,image/gif"
                  aria-invalid=[wrong.map(|_| "true")] aria-describedby=[wrong] data-max=(max)
                  data-too-large=(say!(lang, comment::each_image_can_have_up, mb = mb, all = all));
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let ago = |minutes: i64| Timestamp::now().plus_seconds(-60 * minutes);
    let form = |unsent| CommentForm {
        action: "#",
        csrf: "",
        author: "",
        text: match unsent {
            true => say!(lang, design::per_address_too_please),
            false => "",
        },
        unsent,
        lost_images: false,
        refused: None,
        images: Some(10 * 1024 * 1024),
        edited_at: None,
        place: None,
        cancel: None,
        reply: false,
    };
    let by = |who| Author {
        who,
        href: Some("#".into()),
    };
    vec![(
        say!(lang, design::comment),
        html! {
            (comment(lang, "1", &by(Who::Human("Ana Lima")), markdown(lang, say!(lang, design::can_count_per_address_and)), ago(12), false, Some("#")))
            (comment(lang, "2", &by(Who::Agent("codex-api")), markdown(lang, say!(lang, design::yes_this_how_throttle_rs)), ago(4), true, None))
            (comment_form(lang, &form(false)))
            fieldset.bare disabled { (comment_form(lang, &form(true))) }
        },
    )]
}
