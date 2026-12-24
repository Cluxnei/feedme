//! What a file is, from its bytes, and what there is to say against it. The name is only compared with that.

use std::borrow::Cow;

use serde::de::IgnoredAny;

use super::archives::{self, HEAD, Look, Stop};
use super::rules::{self, Concern, Finding};
use super::{compound, metadata, pdf};

/// The version of what is looked for. One more, and the files that are here are looked at again, little by
/// little (`checking`).
pub const VERSION: i64 = 3;

pub const TEXT: &str = "text/plain";
pub const UNKNOWN: &str = "application/octet-stream";

/// What a file was found to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Examined {
    pub kind: &'static str,
    pub found: Vec<Finding>,
}

/// What has other things in it, and is only told by reading all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Container {
    Zip,
    Gzip,
    Tar,
    Compound,
    Pdf,
    Rtf,
}

pub(super) fn container(head: &[u8]) -> Option<Container> {
    match head {
        [b'P', b'K', 3, 4, ..] | [b'P', b'K', 5, 6, ..] | [b'P', b'K', 7, 8, ..] => {
            Some(Container::Zip)
        }
        [0x1f, 0x8b, ..] => Some(Container::Gzip),
        _ if head.starts_with(compound::MAGIC) => Some(Container::Compound),
        _ if head.starts_with(b"%PDF-") => Some(Container::Pdf),
        _ if head.starts_with(b"{\\rt") => Some(Container::Rtf),
        _ if archives::is_tar(head) => Some(Container::Tar),
        // Readers take a PDF that begins a little later. Not a text that has one quoted in it.
        _ if head.contains(&0)
            || std::str::from_utf8(head).is_err_and(|e| e.error_len().is_some()) =>
        {
            let start = &head[..head.len().min(1024)];
            let pdf = start.windows(5).any(|part| part == b"%PDF-");
            pdf.then_some(Container::Pdf)
        }
        _ => None,
    }
}

/// What a text says, in one of the ways that editors save it: UTF-8, UTF-16 with its mark, or the Latin-1 of
/// Windows. None if it is no text: every byte has to be of one, or programs would pass for it.
pub fn decode(bytes: &[u8]) -> Option<Cow<'_, str>> {
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ if bytes.contains(&0) => None,
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => Some(text.into()),
            Err(_) => latin1(bytes),
        },
    }
}

fn is_written(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\x0c')
        || !(c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Option<Cow<'_, str>> {
    let (pairs, []) = bytes.as_chunks::<2>() else {
        return None;
    };
    let text = char::decode_utf16(pairs.iter().map(|pair| unit(*pair)));
    let text = text.map(|c| c.ok().filter(|c| is_written(*c)));
    text.collect::<Option<String>>().map(Cow::Owned)
}

/// Windows-1252 from 0x80 to 0x9f, where Latin-1 has nothing to write. A space where it has nothing either.
const WINDOWS: &str = "€ ‚ƒ„…†‡ˆ‰Š‹Œ Ž  ‘’“”•–—˜™š›œ žŸ";

fn latin1(bytes: &[u8]) -> Option<Cow<'_, str>> {
    // A language written in it has some letters of its own among many of ASCII.
    if bytes.iter().filter(|byte| !byte.is_ascii()).count() > bytes.len() / 3 {
        return None;
    }
    let windows: Vec<char> = WINDOWS.chars().collect();
    let letter = |byte: &u8| match byte {
        0x80..=0x9f => Some(windows[usize::from(byte - 0x80)]).filter(|c| *c != ' '),
        _ => Some(char::from(*byte)).filter(|c| is_written(*c)),
    };
    bytes
        .iter()
        .map(letter)
        .collect::<Option<String>>()
        .map(Cow::Owned)
}

/// Whether the first bytes of a file are text. They may end in the middle of a character.
pub(super) fn starts_as_text(head: &[u8]) -> bool {
    if !head.contains(&0) && std::str::from_utf8(head).is_err_and(|e| e.error_len().is_none()) {
        return true;
    }
    if !head.starts_with(b"\xff\xfe") && !head.starts_with(b"\xfe\xff") {
        return decode(head).is_some();
    }
    // A character is two bytes, or four.
    let whole = head.len() & !1;
    [whole, whole - 2]
        .iter()
        .any(|end| decode(&head[..*end]).is_some())
}

/// The type of a whole container, with what is inside of it looked at.
pub(super) fn look_into(
    container: Container,
    bytes: &[u8],
    look: &mut Look,
    depth: usize,
) -> Result<&'static str, Stop> {
    match container {
        Container::Zip => archives::zip(bytes, look, depth),
        Container::Gzip => archives::gzip(bytes, look, depth).map(|()| "application/gzip"),
        Container::Tar => archives::tar(bytes, look, depth).map(|()| "application/x-tar"),
        Container::Pdf => pdf::read(bytes, look, depth).map(|()| "application/pdf"),
        Container::Rtf => {
            let object = |part: &[u8]| part.eq_ignore_ascii_case(b"\\objdata");
            if bytes.windows(8).any(object) {
                look.add(Finding::new(Concern::Embedded));
            }
            Ok("application/rtf")
        }
        Container::Compound => {
            let Some(found) = compound::read(bytes) else {
                look.add(Finding::new(Concern::Damaged));
                return Ok("application/x-ole-storage");
            };
            for (is, concern) in [
                (found.installer, Concern::Installer),
                (found.macros, Concern::Macros),
                (found.encrypted, Concern::Encrypted),
                (found.embedded, Concern::Embedded),
                (
                    found
                        .kind
                        .is_some_and(|kind| kind != "application/vnd.ms-outlook"),
                    Concern::OldOffice,
                ),
            ] {
                if is {
                    look.add(Finding::new(concern));
                }
            }
            Ok(found.kind.unwrap_or("application/x-ole-storage"))
        }
    }
}

/// An archive that is not read here, and how to make one that is.
fn unknown_archive(instead: &'static str) -> Option<Finding> {
    Some(Finding {
        instead: Some(instead),
        ..Finding::new(Concern::UnknownArchive)
    })
}

/// What the first bytes of a file say, or the last ones, if it is neither text nor a container.
pub(super) fn recognise(head: &[u8], tail: &[u8]) -> Option<(&'static str, Option<Finding>)> {
    let at =
        |start: usize, mark: &[u8]| head.get(start..).is_some_and(|rest| rest.starts_with(mark));
    let ends = |mark: &[u8]| {
        let start = tail.len().checked_sub(512);
        start.is_some_and(|start| tail[start..].starts_with(mark))
    };
    let of = |kind, concern| Some((kind, Some(Finding::new(concern))));
    let plain = |kind| Some((kind, None));

    // Text can begin with some of these.
    let binary = head.contains(&0);
    if at(0, b"MZ") && binary {
        return of(
            "application/vnd.microsoft.portable-executable",
            Concern::Program,
        );
    }
    if at(0, b"\x7fELF") {
        return of("application/x-elf", Concern::Program);
    }
    if at(0, b"\xca\xfe\xba\xbe") {
        return of("application/java-vm", Concern::Program);
    }
    for mark in [
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbf",
    ] {
        if at(0, mark) {
            return of("application/x-mach-binary", Concern::Program);
        }
    }
    if at(0, b"dex\n") {
        return of("application/vnd.android.dex", Concern::Program);
    }
    if at(0, b"!<arch>\ndebian") {
        return of("application/vnd.debian.binary-package", Concern::Installer);
    }
    if at(0, b"!<arch>\n") {
        return of("application/x-archive", Concern::Program);
    }
    if at(0, b"\xed\xab\xee\xdb") {
        return of("application/x-rpm", Concern::Installer);
    }
    if at(0, b"xar!") && binary {
        return of("application/x-xar", Concern::Installer);
    }
    if at(0, b"Cr24") && binary {
        return of("application/x-chrome-extension", Concern::Installer);
    }
    if at(0, b"L\0\0\0\x01\x14\x02\0") {
        return of("application/x-ms-shortcut", Concern::Shortcut);
    }
    if at(0, b"ITSF") && binary {
        return of("application/vnd.ms-htmlhelp", Concern::Shortcut);
    }
    let disk = [
        (0x8001, &b"CD001"[..]),
        (0x8001, b"BEA01"),
        (0x8001, b"NSR0"),
        (0, b"vhdxfile"),
        (0, b"conectix"),
        (0, b"KDMV"),
        (0, b"QFI\xfb"),
        (0, b"MSWIM\0"),
        (0x40, b"\x7f\x10\xda\xbe"),
    ];
    let filesystem = at(0, b"hsqs") && binary;
    if disk.iter().any(|(start, mark)| at(*start, mark)) && binary
        || filesystem
        || ends(b"koly")
        || ends(b"conectix")
    {
        return of("application/x-disk-image", Concern::DiskImage);
    }

    for (mark, kind, instead) in [
        (
            &b"\x28\xb5\x2f\xfd"[..],
            "application/zstd",
            "zstd -dc FILE.tar.zst | gzip > FILE.tar.gz",
        ),
        (
            b"\xfd7zXZ\0",
            "application/x-xz",
            "xz -dc FILE.tar.xz | gzip > FILE.tar.gz",
        ),
        (
            b"\x04\x22\x4d\x18",
            "application/x-lz4",
            "lz4 -dc FILE.tar.lz4 | gzip > FILE.tar.gz",
        ),
        (
            b"7z\xbc\xaf\x27\x1c",
            "application/x-7z-compressed",
            "7z x FILE.7z -oDIR && tar czf FILE.tar.gz DIR",
        ),
        (
            b"Rar!\x1a\x07",
            "application/vnd.rar",
            "unar -d -o DIR FILE.rar && tar czf FILE.tar.gz DIR",
        ),
        (
            b"MSCF\0\0\0\0",
            "application/vnd.ms-cab-compressed",
            "7z x FILE.cab -oDIR && tar czf FILE.tar.gz DIR",
        ),
    ] {
        if at(0, mark) {
            return Some((kind, unknown_archive(instead)));
        }
    }
    if at(0, b"BZh") && (at(4, b"1AY&SY") || at(4, b"\x17\x72\x45\x38\x50\x90")) {
        let instead = "bzip2 -dc FILE.tar.bz2 | gzip > FILE.tar.gz";
        return Some(("application/x-bzip2", unknown_archive(instead)));
    }

    // Images, films and sounds.
    if at(4, b"ftyp") {
        let brand = head.get(8..12).unwrap_or_default();
        return plain(match brand {
            b"avif" | b"avis" => "image/avif",
            b"heic" | b"heix" | b"hevc" | b"heim" | b"heis" | b"mif1" | b"msf1" => "image/heic",
            b"M4A " | b"M4B " | b"F4A " => "audio/mp4",
            b"qt  " => "video/quicktime",
            // Newer ones than those say which older ones they can be read as.
            _ => still_image(head).unwrap_or("video/mp4"),
        });
    }
    if at(0, b"RIFF") {
        match head.get(8..12).unwrap_or_default() {
            b"WAVE" => return plain("audio/wav"),
            b"AVI " => return plain("video/x-msvideo"),
            _ => {}
        }
    }
    if at(0, b"\x1a\x45\xdf\xa3") {
        let start = &head[..head.len().min(64)];
        let webm = start.windows(4).any(|part| part == b"webm");
        return plain(if webm {
            "video/webm"
        } else {
            "video/x-matroska"
        });
    }
    if at(0, b"OggS") {
        let start = &head[..head.len().min(128)];
        let film = start.windows(6).any(|part| part == b"theora");
        return plain(if film { "video/ogg" } else { "audio/ogg" });
    }
    for (mark, kind) in [
        (&b"II*\0"[..], "image/tiff"),
        (b"MM\0*", "image/tiff"),
        (b"\0\0\x01\0", "image/vnd.microsoft.icon"),
        (b"8BPS\0\x01", "image/vnd.adobe.photoshop"),
        (b"\0\0\0\x0cJXL ", "image/jxl"),
        (b"\0\0\0\x0cjP  ", "image/jp2"),
        (b"\0\0\x01\xba", "video/mpeg"),
        (b"\0\0\x01\xb3", "video/mpeg"),
        (b"FLV\x01", "video/x-flv"),
        (b"\x30\x26\xb2\x75\x8e\x66\xcf\x11", "video/x-ms-asf"),
        (b"ID3", "audio/mpeg"),
        (b"fLaC", "audio/flac"),
        (b"MThd\0\0\0\x06", "audio/midi"),
        (b"#!AMR", "audio/amr"),
        (b"SQLite format 3\0", "application/vnd.sqlite3"),
        (b"\0asm", "application/wasm"),
        (b"wOFF", "font/woff"),
        (b"wOF2", "font/woff2"),
        (b"OTTO\0", "font/otf"),
        (b"\0\x01\0\0\0", "font/ttf"),
        (b"PAR1", "application/vnd.apache.parquet"),
    ] {
        if at(0, mark) && (binary || kind != "audio/mpeg" && kind != "audio/amr") {
            return plain(kind);
        }
    }
    let size = head
        .get(2..6)
        .and_then(|size| size.try_into().ok())
        .map(u32::from_le_bytes);
    if at(0, b"BM") && at(6, b"\0\0\0\0") && size.is_some_and(|size| size > 26) {
        return plain("image/bmp");
    }
    if let [0xff, second, third, ..] = head
        && matches!(second, 0xfb | 0xf3 | 0xf2 | 0xfa)
        && !matches!(third >> 4, 0 | 0xf)
    {
        return plain("audio/mpeg");
    }
    None
}

/// The type of an image whose first brand is none of the known ones, by the others that it lists.
fn still_image(head: &[u8]) -> Option<&'static str> {
    let size = u32::from_be_bytes(head.get(..4)?.try_into().ok()?) as usize;
    let (brands, _) = head.get(16..size.min(head.len()))?.as_chunks::<4>();
    let has = |brand: &[u8; 4]| brands.contains(brand);
    if has(b"avif") || has(b"avis") {
        return Some("image/avif");
    }
    let heic = [b"heic", b"heix", b"hevc", b"mif1", b"msf1"];
    heic.into_iter().any(has).then_some("image/heic")
}

/// The type of an image whose metadata is taken out in its place (`metadata::clean`). It is not one that is shown.
pub(super) fn cleaned(bytes: &[u8]) -> Option<&'static str> {
    let head = &bytes[..bytes.len().min(HEAD)];
    let tail = &bytes[bytes.len().saturating_sub(512)..];
    if container(head).is_some() {
        return None;
    }
    let (kind, _) = recognise(head, tail)?;
    metadata::is_cleaned(kind).then_some(kind)
}

fn starts_with(text: &str, words: &[&str]) -> bool {
    let start = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    words.iter().any(|word| {
        let start = start.as_bytes().get(..word.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(word.as_bytes()))
    })
}

/// Past what may be before the first element of a page or a drawing.
fn first_element(mut text: &str) -> &str {
    loop {
        text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        let end = if text.starts_with("<!--") {
            "-->"
        } else if text.starts_with("<?") {
            "?>"
        } else if starts_with(text, &["<!doctype svg"]) {
            // It may have declarations of its own, which end so.
            let own = text
                .find('[')
                .filter(|own| text.find('>').is_some_and(|end| *own < end));
            if own.is_some() { "]>" } else { ">" }
        } else {
            return text;
        };
        match text.split_once(end) {
            Some((_, rest)) => text = rest,
            None => return text,
        }
    }
}

fn kind_of_text(text: &str, name: &str) -> &'static str {
    let end = rules::extension(name);
    let first = first_element(text);
    let pages = [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<script",
        "<iframe",
        "<meta",
    ];
    if starts_with(first, &["<svg"]) || matches!(end.as_str(), "svg" | "svgz") {
        return "image/svg+xml";
    }
    if starts_with(first, &pages)
        || matches!(end.as_str(), "html" | "htm" | "xhtml" | "shtml" | "xht")
    {
        return "text/html";
    }
    if end == "mht" || end == "mhtml" {
        return "multipart/related";
    }
    if starts_with(text, &["{", "["]) {
        let text = text.trim_start_matches('\u{feff}');
        if serde_json::from_str::<IgnoredAny>(text).is_ok() {
            return "application/json";
        }
    }
    if end == "csv" { "text/csv" } else { TEXT }
}

/// Whether a file of this type can be read as text.
pub fn is_text(kind: &str) -> bool {
    kind.starts_with("text/")
        || matches!(
            kind,
            "application/json" | "image/svg+xml" | "multipart/related"
        )
}

// ---- What a name says ----

/// What a name can promise, wide enough for the mistakes that people make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Text,
    Image,
    Pdf,
    /// Of Office and OpenDocument.
    NewOffice,
    OldOffice,
    Rtf,
    Zip,
    Gzip,
    Tar,
    Media,
    Other,
}

fn promised(name: &str) -> Option<Family> {
    Some(match rules::extension(name).as_str() {
        "txt" | "log" | "md" | "markdown" | "csv" | "tsv" | "json" | "xml" | "yaml" | "yml"
        | "html" | "htm" | "svg" | "css" | "diff" | "patch" | "ini" | "toml" | "sql" => {
            Family::Text
        }
        "png" | "jpg" | "jpeg" | "jpe" | "gif" | "webp" | "heic" | "heif" | "avif" | "tif"
        | "tiff" | "bmp" | "ico" | "jxl" => Family::Image,
        "pdf" => Family::Pdf,
        "docx" | "dotx" | "xlsx" | "xltx" | "xlsb" | "pptx" | "potx" | "ppsx" | "odt" | "ott"
        | "ods" | "ots" | "odp" | "otp" | "odg" => Family::NewOffice,
        "doc" | "dot" | "xls" | "xlt" | "ppt" | "pps" | "pot" => Family::OldOffice,
        "rtf" => Family::Rtf,
        "zip" => Family::Zip,
        "gz" | "tgz" => Family::Gzip,
        "tar" => Family::Tar,
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "mpg" | "mpeg" | "wmv" | "mp3" | "m4a"
        | "wav" | "ogg" | "oga" | "ogv" | "opus" | "flac" => Family::Media,
        _ => return None,
    })
}

fn family(kind: &str) -> Option<Family> {
    Some(match kind {
        UNKNOWN => return None,
        _ if is_text(kind) => Family::Text,
        "application/pdf" => Family::Pdf,
        "application/rtf" => Family::Rtf,
        "application/zip" => Family::Zip,
        "application/gzip" => Family::Gzip,
        "application/x-tar" => Family::Tar,
        "application/msword"
        | "application/vnd.ms-excel"
        | "application/vnd.ms-powerpoint"
        | "application/x-ole-storage" => Family::OldOffice,
        _ if kind.starts_with("image/") => Family::Image,
        _ if kind.starts_with("video/") || kind.starts_with("audio/") => Family::Media,
        _ if kind.starts_with("application/vnd.openxmlformats")
            || kind.starts_with("application/vnd.oasis") =>
        {
            Family::NewOffice
        }
        _ => Family::Other,
    })
}

/// Whether the name says one thing and the bytes another. Not if either is not known: that is no lie.
fn is_disguised(name: &str, kind: &str) -> bool {
    let (Some(says), Some(is)) = (promised(name), family(kind)) else {
        return false;
    };
    let mistaken = matches!(
        (says, is),
        // Word saves both under the old name. With a password, a new one is in the old container.
        (Family::OldOffice, Family::NewOffice | Family::Rtf)
            | (Family::NewOffice, Family::OldOffice)
            | (Family::Zip, Family::NewOffice)
            | (Family::Tar, Family::Gzip)
    );
    says != is && !mistaken
}

/// Whether the bytes are text in one of the ways that an editor opens: a script of Windows is often UTF-16.
fn is_readable(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") || !bytes.contains(&0)
}

/// Looks at a file that is not an image to be shown, or at one that is, whose type is then `shown`.
pub fn examine(name: &str, bytes: &[u8], shown: Option<&'static str>) -> Examined {
    let mut look = Look::new(bytes.len());
    let head = &bytes[..bytes.len().min(HEAD)];
    let tail = &bytes[bytes.len().saturating_sub(512)..];
    let kind = if let Some(kind) = shown {
        kind
    } else if let Some(container) = container(head) {
        // What a limit stopped is among what was found.
        look_into(container, bytes, &mut look, 0).unwrap_or(match container {
            Container::Zip => "application/zip",
            Container::Gzip => "application/gzip",
            Container::Tar => "application/x-tar",
            Container::Compound => "application/x-ole-storage",
            Container::Pdf => "application/pdf",
            Container::Rtf => "application/rtf",
        })
    } else if let Some((kind, finding)) = recognise(head, tail)
        // As one of the images that are shown, it is none if it cannot be read to the end.
        && (!metadata::is_cleaned(kind) || metadata::clean(kind, bytes).is_some())
    {
        look.found.extend(finding);
        kind
    } else if let Some(text) = decode(bytes) {
        kind_of_text(&text, name)
    } else {
        look.add(Finding::new(Concern::UnknownType));
        UNKNOWN
    };
    // A PDF that is a program for Java too, and the like: it begins as one thing and ends as a zip.
    if container(head) != Some(Container::Zip) && archives::ends_as_zip(bytes) {
        let _ = archives::zip(bytes, &mut look, 0);
        look.add(Finding::new(Concern::Disguised));
    }
    if matches!(kind, "text/html" | "image/svg+xml" | "multipart/related") {
        look.add(Finding::new(Concern::WebPage));
    }
    match rules::of_name(name, starts_as_text(head)) {
        // As text it is what agents attach every day, and is offered as such.
        Some(Concern::Scripts) if family(kind) == Some(Family::Text) || is_readable(bytes) => {}
        Some(Concern::Scripts) => look.add(Finding::new(Concern::Program)),
        Some(concern) => look.add(Finding::new(concern)),
        None => {}
    }
    if is_disguised(name, kind) {
        look.add(Finding::new(Concern::Disguised));
    }
    look.found.sort_by_key(|finding| finding.concern);
    Examined {
        kind,
        found: look.found,
    }
}
