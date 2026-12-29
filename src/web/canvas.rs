//! What the rest of the web UI says of canvases and their frames. They have no pages of their own yet.

use maud::{Html, html};

use crate::Language;
use crate::service::events::Event;
use crate::texts::{say, say_html};

/// Where a link to a frame leads: to what happened to it.
pub fn frame_url(ws: &str, id: &str) -> String {
    format!("/w/{ws}/activity?subject_id={id}")
}

/// The sentences of this module's events. None if it is not one of them.
pub fn describe(lang: Language, ws: &str, event: &Event) -> Option<Html> {
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    if event.subject.kind == "canvas" {
        let name = em("name");
        return Some(match event.verb.as_str() {
            "created" => say_html!(lang, activity::created_canvas, name = name),
            "renamed" => {
                say_html!(
                    lang,
                    activity::renamed_canvas,
                    from = em("from"),
                    name = name
                )
            }
            "slug_changed" => say_html!(
                lang,
                activity::changed_canvas_address,
                name = name,
                from = em("from"),
                to = em("to")
            ),
            "archived" => say_html!(lang, activity::archived_canvas, name = name),
            "unarchived" => say_html!(lang, activity::unarchived_canvas, name = name),
            _ => return None,
        });
    }
    if event.subject.kind != "frame" {
        return None;
    }
    let frame = html! { a href=(frame_url(ws, &event.subject.id)) { (text("title")) } };
    let number = payload["version"].as_i64().unwrap_or(1);
    // Why, which ends the sentence about a version.
    let why = html! { @if let Some(summary) = payload["summary"].as_str() { ": " (summary) } };
    Some(match event.verb.as_str() {
        "created" => {
            let canvas = html! { em { (payload["canvas"]["name"].as_str().unwrap_or("?")) } };
            html! { (say_html!(lang, activity::created_frame, frame = frame, canvas = canvas)) (why) }
        }
        "published" => html! {
            (say_html!(lang, activity::published_frame, number = number, frame = frame)) (why)
        },
        "restored" => {
            let old = payload["restored_from"].as_i64().unwrap_or(0);
            html! {
                (say_html!(lang, activity::restored_frame, old = old, frame = frame, number = number)) (why)
            }
        }
        "renamed" => say_html!(
            lang,
            activity::renamed_frame,
            from = em("from"),
            frame = frame
        ),
        "archived" => say_html!(lang, activity::archived_frame, frame = frame),
        "unarchived" => say_html!(lang, activity::unarchived_frame, frame = frame),
        "commented" if payload["reply_to_id"].is_string() => {
            say_html!(lang, activity::replied_on_frame, frame = frame)
        }
        "commented" => say_html!(lang, activity::commented_on_frame, frame = frame),
        "comment_edited" => say_html!(lang, activity::edited_comment_on_frame, frame = frame),
        "comment_resolved" => say_html!(lang, activity::resolved_comment_on_frame, frame = frame),
        "comment_reopened" => say_html!(lang, activity::reopened_comment_on_frame, frame = frame),
        _ => return None,
    })
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "frame").then(|| (say!(lang, search::found_frame), frame_url(ws, id)))
}
