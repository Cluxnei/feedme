//! Attached files: a row of tiles, and the window that shows an image larger.

use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::texts::say;

pub struct File<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub href: &'a str,
    pub size: i64,
    /// Whether it can be shown. Anything else is a download.
    pub image: bool,
    /// The address of a small copy of the image.
    pub thumbnail: Option<&'a str>,
}

/// `340 KB`, `1.2 MB`, or `1,2 MB`, on one line.
pub fn file_size(lang: Language, bytes: i64) -> String {
    let kb = (bytes + 1023) / 1024;
    if kb < 1000 {
        return say!(lang, common::kilobytes, number = kb);
    }
    let mb = lang.decimal(bytes as f64 / (1024.0 * 1024.0));
    say!(lang, common::megabytes, number = mb)
}

/// The end of a name, on the tile of a file that has no picture: `PDF`.
fn extension(name: &str) -> String {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    let short = (1..=4).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric());
    if short {
        end.to_uppercase()
    } else {
        "…".into()
    }
}

/// assets/live.js opens the images in `viewer`. Without it, each is a link to the whole image.
pub fn file_list(lang: Language, files: &[File]) -> Html {
    html! {
        ul.files {
            @for file in files {
                li id={ "file-" (file.id) } {
                    a href=(file.href) title=(file.name) data-image=[file.image.then_some(file.name)] download[!file.image] {
                        span.file-tile {
                            @if let Some(thumbnail) = file.thumbnail {
                                // The name is right below.
                                img src=(thumbnail) alt="" loading="lazy";
                            } @else {
                                span aria-hidden="true" { (extension(file.name)) }
                            }
                        }
                        span.file-name { (file.name) }
                    }
                    span.muted { (file_size(lang, file.size)) }
                }
            }
        }
    }
}

/// Where images open. One is enough for a page, outside of its live regions.
pub fn viewer(lang: Language) -> Html {
    html! {
        dialog.viewer aria-labelledby="viewer-name" closedby="any" {
            form.row method="dialog" {
                strong #viewer-name {}
                a href="" download { (say!(lang, files::download)) }
                button { (say!(lang, files::close)) }
            }
            img alt="";
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let file = |id, name, size, thumbnail: Option<&'static str>| File {
        id,
        name,
        href: thumbnail.unwrap_or("#"),
        size,
        image: thumbnail.is_some(),
        thumbnail,
    };
    let files = [
        file(
            "s1",
            say!(lang, design::symbol_svg),
            2_400,
            Some("/assets/favicon.svg"),
        ),
        file(
            "s2",
            say!(lang, design::load_report_with_long_name),
            1_310_720,
            None,
        ),
        file("s3", "server.log", 48_000, None),
    ];
    vec![(
        say!(lang, design::files),
        html! { (file_list(lang, &files)) (viewer(lang)) },
    )]
}
