//! Attached files: a row of tiles, and the window that shows an image larger.

use maud::{Html, html};

use super::{Sample, tag};
use crate::Language;
use crate::service::attachments::Withheld;
use crate::service::attachments::rules::Concern;
use crate::texts::say;

pub struct File<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Where it is, or, if `about`, the page that says what it is before it is downloaded.
    pub href: &'a str,
    pub about: bool,
    pub size: i64,
    /// Its type and what there is to know before opening it, in a word or two.
    pub kind: &'a str,
    pub mark: Option<&'a str>,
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

/// What a type is called by people, on its own or before a comma.
pub fn type_words(lang: Language, kind: &str) -> &'static str {
    match kind {
        "text/plain" => say!(lang, files::type_text),
        "text/csv" => say!(lang, files::type_csv),
        "application/json" => say!(lang, files::type_json),
        "text/html" | "multipart/related" => say!(lang, files::type_web_page),
        "image/svg+xml" => say!(lang, files::type_svg),
        "application/pdf" => say!(lang, files::type_pdf),
        "application/rtf" => say!(lang, files::type_rtf),
        "application/msword"
        | "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            say!(lang, files::type_word)
        }
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            say!(lang, files::type_excel)
        }
        "application/vnd.ms-powerpoint"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            say!(lang, files::type_powerpoint)
        }
        "application/vnd.ms-outlook" => say!(lang, files::type_outlook),
        "application/epub+zip" => say!(lang, files::type_epub),
        "application/zip" => say!(lang, files::type_zip),
        "application/gzip" => say!(lang, files::type_gzip),
        "application/x-tar" => say!(lang, files::type_tar),
        "application/vnd.sqlite3" => say!(lang, files::type_sqlite),
        "application/x-disk-image" => say!(lang, files::type_disk_image),
        "application/vnd.microsoft.portable-executable" => {
            say!(lang, files::type_windows_program)
        }
        "application/x-elf" => say!(lang, files::type_linux_program),
        "application/x-mach-binary" => say!(lang, files::type_mac_program),
        _ if kind.starts_with("application/vnd.oasis") => {
            say!(lang, files::type_opendocument)
        }
        _ if kind.starts_with("image/") => say!(lang, files::type_image),
        _ if kind.starts_with("video/") => say!(lang, files::type_video),
        _ if kind.starts_with("audio/") => say!(lang, files::type_audio),
        _ if kind.starts_with("font/") => say!(lang, files::type_font),
        "application/octet-stream" => say!(lang, files::type_unknown),
        _ => say!(lang, files::type_other),
    }
}

/// A code of `Concern`, or of `Refusal`, in a word or two.
pub fn mark_words(lang: Language, code: &str) -> &'static str {
    use Concern::*;
    let Some(concern) = Concern::of_code(code) else {
        return say!(lang, files::mark_not_taken);
    };
    match concern {
        Infected => say!(lang, files::mark_malware),
        Program => say!(lang, files::mark_program),
        Installer => say!(lang, files::mark_installer),
        DiskImage => say!(lang, files::mark_disk_image),
        Shortcut => say!(lang, files::mark_shortcut),
        Macros => say!(lang, files::mark_macros),
        Disguised => say!(lang, files::mark_disguised),
        DoubleExtension => say!(lang, files::mark_hidden_extension),
        Launch => say!(lang, files::mark_starts_programs),
        Encrypted | PdfPassword => say!(lang, files::mark_password),
        Damaged => say!(lang, files::mark_damaged),
        TooComplex => say!(lang, files::mark_too_large_to_check),
        UnknownArchive => say!(lang, files::mark_cannot_be_checked),
        PdfScripts | Scripts => say!(lang, files::mark_has_scripts),
        Embedded => say!(lang, files::mark_files_inside),
        OldOffice => say!(lang, files::mark_old_format),
        WebPage => say!(lang, files::mark_can_run_scripts),
        UnknownType => say!(lang, files::mark_unknown_type),
    }
}

/// What a code of `Concern` means for who is about to open the file.
pub fn mark_advice(lang: Language, code: &str) -> &'static str {
    use Concern::*;
    let Some(concern) = Concern::of_code(code) else {
        return "";
    };
    match concern {
        Infected => say!(lang, files::about_infected),
        Program => say!(lang, files::about_program),
        Installer | DiskImage => say!(lang, files::about_installer),
        Shortcut => say!(lang, files::about_shortcut),
        Macros => say!(lang, files::about_macros),
        Disguised => say!(lang, files::about_disguised),
        DoubleExtension => say!(lang, files::about_hidden_extension),
        Launch => say!(lang, files::about_starts_programs),
        Encrypted | PdfPassword => say!(lang, files::about_password),
        Damaged | TooComplex | UnknownArchive => say!(lang, files::about_not_checked),
        PdfScripts => say!(lang, files::about_pdf_scripts),
        Embedded => say!(lang, files::about_files_inside),
        OldOffice => say!(lang, files::about_old_format),
        Scripts => say!(lang, files::about_scripts),
        WebPage => say!(lang, files::about_web_page),
        UnknownType => say!(lang, files::about_unknown_type),
    }
}

/// Why nobody can download a file, in a word or two and in a sentence.
pub fn withheld_words(lang: Language, why: Withheld) -> (&'static str, &'static str) {
    match why {
        Withheld::Waiting => (
            say!(lang, files::mark_waiting),
            say!(lang, files::about_waiting),
        ),
        Withheld::Infected => (
            say!(lang, files::mark_malware),
            say!(lang, files::about_withheld),
        ),
    }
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

/// assets/live.js and view.js open the images in `viewer`. Without it, each is a link to the whole image.
pub fn file_list(lang: Language, files: &[File]) -> Html {
    html! {
        ul.files {
            @for file in files {
                li id={ "file-" (file.id) } {
                    a href=(file.href) title=(file.name) data-image=[file.image.then_some(file.name)] download[!file.image && !file.about] {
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
                    span.muted { @let size = file_size(lang, file.size);
                        @if file.image { (size) } @else { (say!(lang, files::type_and_size, kind = file.kind, size = size)) } }
                    @if let Some(mark) = file.mark { (tag(mark)) }
                }
            }
        }
    }
}

/// Where images and diagrams open: assets/view.js asks for it when the first one does.
pub fn viewer(lang: Language) -> Html {
    let button = |action: &'static str, says: &str, shows: &str| {
        html! { button type="button" data-do=(action) aria-label=(says) title=(says) { (shows) } }
    };
    html! {
        dialog.viewer aria-labelledby="viewer-name" closedby="any" {
            // What goes full screen: a dialog cannot.
            div {
                form.row method="dialog" {
                    strong #viewer-name {}
                    span.zoom {
                        (button("out", say!(lang, files::zoom_out), "−"))
                        output { "100%" }
                        (button("in", say!(lang, files::zoom_in), "+"))
                        button type="button" data-do="fit" { (say!(lang, files::fit)) }
                        button type="button" data-do="actual" { "100%" }
                        button type="button" data-do="full" aria-label=(say!(lang, files::full_screen)) title=(say!(lang, files::full_screen)) {
                            svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.6" {
                                path d="M2 6V2h4M10 2h4v4M14 10v4h-4M6 14H2v-4" {}
                            }
                        }
                    }
                    a href="" download { (say!(lang, files::download)) }
                    button { (say!(lang, files::close)) }
                }
                div.stage tabindex="0" autofocus role="group" aria-label=(say!(lang, files::how_to_move)) {
                    img alt="" draggable="false";
                }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let file = |id, name, size, kind, mark: Option<&str>, thumbnail: Option<&'static str>| File {
        id,
        name,
        href: thumbnail.unwrap_or("#"),
        about: thumbnail.is_none(),
        size,
        kind: type_words(lang, kind),
        mark: mark.map(|mark| mark_words(lang, mark)),
        image: thumbnail.is_some(),
        thumbnail,
    };
    let files = [
        file(
            "s1",
            say!(lang, design::symbol_svg),
            2_400,
            "image/png",
            None,
            Some("/assets/favicon.svg"),
        ),
        file(
            "s2",
            say!(lang, design::load_report_with_long_name),
            1_310_720,
            "application/pdf",
            None,
            None,
        ),
        file("s3", "server.log", 48_000, "text/plain", None, None),
        file(
            "s4",
            say!(lang, design::load_test_html),
            91_000,
            "text/html",
            Some("web_page"),
            None,
        ),
    ];
    vec![(
        say!(lang, design::files),
        html! { (file_list(lang, &files)) (viewer(lang)) },
    )]
}
