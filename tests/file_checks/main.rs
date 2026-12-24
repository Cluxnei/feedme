//! Which files are taken, marked and refused, on every way in; the antivirus; and what the instance's admins do.

#[path = "../common/mod.rs"]
mod common;
mod fuzz;
mod photos;
mod samples;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{PASSWORD, World, text};
use feedme::service::attachments::checking::{self, Checking};
use feedme::service::attachments::rules::{Concern, Finding, Group, Policy, Refusal, parse_allow};
use feedme::service::attachments::scanner::{Address, ScannerConfig, WhenDown};
use feedme::service::attachments::{
    self, Attachment, Owner, Upload, Withheld, cleaning, kinds, records,
};
use feedme::service::audit::Via;
use feedme::service::board::cards::{self, NewCard};
use feedme::service::board::comments;
use feedme::service::events::{self, Filter};
use feedme::service::{Actor, Role, auth};
use feedme::{App, Config, Result};
use samples::*;
use serde_json::{Value, json};

/// The type of a file, and the codes of what there is to say against it.
fn examine(name: &str, bytes: &[u8]) -> (&'static str, Vec<&'static str>) {
    let examined = kinds::examine(name, bytes, None);
    let codes = examined.found.iter().map(|finding| finding.concern.code());
    (examined.kind, codes.collect())
}

#[track_caller]
fn finds(name: &str, bytes: &[u8], expected: &[&str]) {
    let (kind, found) = examine(name, bytes);
    assert_eq!(found, expected, "{name}, which is {kind}");
}

#[test]
fn what_agents_attach_every_day_is_taken_without_a_mark() {
    for (name, bytes, kind) in [
        ("main.rs", &b"fn main() {}"[..], "text/plain"),
        ("server.log", b"2026-12-23 started\n", "text/plain"),
        ("fix.patch", b"--- a/x\n+++ b/x\n", "text/plain"),
        ("deploy.sh", b"#!/bin/sh\nset -e\n", "text/plain"),
        ("build.ps1", b"Write-Host hello", "text/plain"),
        ("gradlew.bat", b"@echo off\r\n", "text/plain"),
        ("app.test.js", b"test('a', () => {})", "text/plain"),
        ("MZ.txt", b"MZ is how a program begins", "text/plain"),
        ("a.json", b"{\"a\": [1, 2]}", "application/json"),
        ("odd.json", b"{a: 1}", "text/plain"),
        ("a.csv", b"a,b\n1,2\n", "text/csv"),
        ("note", b"about %PDF- and <html>", "text/plain"),
        ("a.mp4", b"\0\0\0\x18ftypisom\0\0\0\0", "video/mp4"),
        ("a.m4a", b"\0\0\0\x18ftypM4A \0\0\0\0", "audio/mp4"),
        ("a.heic", &heic(b"heic", b"hvc1"), "image/heic"),
        ("a.avif", &heic(b"avif", b"av01"), "image/avif"),
        ("a.tif", &tiff(true), "image/tiff"),
        // Both are only pictures.
        ("a.jpg", &heic(b"heic", b"hvc1"), "image/heic"),
        ("a.mp3", b"ID3\x04\0\0\0\0\0\0", "audio/mpeg"),
        ("a.pdf", &pdf(&[]), "application/pdf"),
        (
            "a.zip",
            &zip(&[("src/main.rs", b"fn main() {}")]),
            "application/zip",
        ),
        (
            "a.tar",
            &tar(&[("src/", b""), ("src/a.c", b"int a;")]),
            "application/x-tar",
        ),
        (
            "a.tar.gz",
            &gz(&tar(&[("a.c", b"int a;")])),
            "application/gzip",
        ),
        ("a.log.gz", &gz(b"started"), "application/gzip"),
        (
            "a.docx",
            &docx(&[]),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (
            "a.odt",
            &zip(&[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", b"<a/>"),
            ]),
            "application/vnd.oasis.opendocument.text",
        ),
    ] {
        assert_eq!(examine(name, bytes), (kind, vec![]), "{name}");
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let units = std::iter::once(0xfeff).chain(text.encode_utf16());
    units.flat_map(u16::to_le_bytes).collect()
}

/// As Windows and older programs write it.
#[test]
fn text_is_text_in_the_encodings_of_before() {
    let big: Vec<u8> = utf16("não").chunks(2).flat_map(|c| [c[1], c[0]]).collect();
    for (name, bytes, kind) in [
        ("notes.txt", utf16("olá, 你好 🎉\r\n"), "text/plain"),
        ("notes.txt", big, "text/plain"),
        ("a.csv", utf16("a,b\r\n1,2\r\n"), "text/csv"),
        ("a.json", utf16("{\"a\": 1}"), "application/json"),
        ("setup.ps1", utf16("Write-Host olá"), "text/plain"),
        (
            "a.txt",
            b"N\xe3o h\xe1 sess\xe3o\r\n".to_vec(),
            "text/plain",
        ),
        // Quotes and a dash of Windows.
        (
            "a.txt",
            b"He said \x93so\x94 \x96 for 5 \x80".to_vec(),
            "text/plain",
        ),
        ("a.csv", b"pre\xe7o;1\n".to_vec(), "text/csv"),
        ("run.bat", b"@echo ol\xe1\r\n".to_vec(), "text/plain"),
    ] {
        assert_eq!(examine(name, &bytes), (kind, vec![]), "{name}");
    }
    // Longer than what is looked at first, which ends in the middle of a character.
    for n in 0..4 {
        let long = format!("{}{}", "a".repeat(n), "🎉".repeat(300_000));
        assert_eq!(examine("a.ts", &utf16(&long)), ("text/plain", vec![]));
    }
}

#[test]
fn nothing_else_passes_for_text_in_another_encoding() {
    // What is looked for in UTF-8 is found all the same.
    for page in [
        "<!doctype html><script>1</script>",
        "<?xml version='1.0'?><svg/>",
    ] {
        finds("a.txt", &utf16(page), &["web_page"]);
    }
    finds("a.html", b"<p>ol\xe1", &["web_page"]);
    finds(
        "a.hta",
        &utf16("<script>1</script>"),
        &["program", "web_page"],
    );
    finds(
        "a.hta",
        b"<script>'\xe1'</script>",
        &["program", "web_page"],
    );
    finds("invoice.pdf.js", &utf16("1"), &["double_extension"]);
    finds("a.scr", b"ol\xe1, tudo bem", &["program"]);
    finds("photo.png", &utf16("text"), &["disguised"]);
    finds(
        "a.zip",
        &zip(&[("a.pdf.js", &utf16("1"))]),
        &["double_extension"],
    );

    // Bytes that no text has, whatever they begin with.
    let mut odd = utf16("hello");
    odd.push(1);
    let lone = [utf16("a"), vec![0x00, 0xd8], vec![b'b', 0]].concat();
    for bytes in [
        &odd[..],
        &lone,
        &utf16("a\0b"),
        &utf16("a\u{1}b"),
        &utf16("a\u{ffff}b"),
        b"\xff\xfe\0\0a\0\0\0",
        b"caf\xe9\0",
        b"caf\xe9\x01 with a control",
        b"caf\xe9 and \x81 which is nothing",
        b"\xcf\xf0\xe8\xe2\xe5\xf2 \xec\xe8\xf0",
    ] {
        finds("a.bin", bytes, &["unknown_type"]);
    }
    // Without a mark at its start, UTF-16 is what it was.
    finds("a.txt", &utf16("hello")[2..], &["unknown_type"]);
}

#[test]
fn what_would_run_is_found_by_its_bytes_and_by_its_name() {
    finds("setup.exe", &exe(), &["program"]);
    // Whatever it is called.
    finds("notes", &elf(), &["program"]);
    finds("notes.txt", &exe(), &["program", "disguised"]);
    finds("a.class", b"\xca\xfe\xba\xbe\0\0\0\x41", &["program"]);
    finds("a", b"\xcf\xfa\xed\xfe\x07\0\0\x01", &["program"]);
    finds("a.deb", b"!<arch>\ndebian-binary   ", &["installer"]);
    finds("a.rpm", b"\xed\xab\xee\xdb\x03\0", &["installer"]);
    finds("a.iso", &iso(), &["disk_image"]);
    finds("backup", &iso(), &["disk_image"]);
    finds("a.msi", &compound(&[], Some(0x84), None), &["installer"]);
    finds(
        "a.jar",
        &zip(&[("META-INF/MANIFEST.MF", b"a")]),
        &["installer"],
    );
    finds(
        "a.zip",
        &zip(&[("AndroidManifest.xml", b"a")]),
        &["installer"],
    );
    finds(
        "site.url",
        b"[InternetShortcut]\nURL=https://example.com",
        &["shortcut"],
    );
    finds("a", b"L\0\0\0\x01\x14\x02\0\0\0\0\0", &["shortcut"]);
    finds("run.hta", b"<script>1</script>", &["program", "web_page"]);
    // A script that is not text is not one.
    finds("run.bat", &[0, 159, 146, 150], &["program", "unknown_type"]);
    finds("invoice.pdf.js", b"1", &["double_extension"]);
    finds("photo.png", b"<html>", &["disguised", "web_page"]);
    finds("photo.pdf", b"just text", &["disguised"]);
    finds("a.txt", &pdf(&[]), &["disguised"]);
    finds("page.html", b"<!doctype html><p>a", &["web_page"]);
    finds(
        "a.svg",
        b"<?xml version='1.0'?><!-- a --><svg/>",
        &["web_page"],
    );
    finds("core", &[0, 1, 2, 3], &["unknown_type"]);
    finds("a.7z", b"7z\xbc\xaf\x27\x1c\0\x04", &["unknown_archive"]);
}

#[test]
fn an_archive_of_another_kind_comes_with_the_command_that_makes_one_that_is_taken() {
    let policy = Policy::default();
    for (name, bytes, command) in [
        ("a.tar.zst", &b"\x28\xb5\x2f\xfd\0\0"[..], "zstd -dc"),
        ("a.tar.xz", b"\xfd7zXZ\0\0\0", "xz -dc"),
        ("a.tar.bz2", b"BZh91AY&SY\0", "bzip2 -dc"),
    ] {
        let examined = kinds::examine(name, bytes, None);
        let refusal = policy.check(examined.kind, &examined.found).unwrap_err();
        assert_eq!(refusal.code(), "unknown_archive");
        assert!(refusal.to_string().contains(command), "{refusal}");
        assert!(refusal.to_string().contains("tar.gz"), "{refusal}");
    }
}

#[test]
fn office_files_with_macros_are_found() {
    let macros = compound(&["VBA", "PROJECT"], None, None);
    finds(
        "a.docx",
        &docx(&[("word/vbaProject.bin", b"x")]),
        &["macros"],
    );
    // Called something else, it is still what it is.
    finds(
        "a.docx",
        &docx(&[("word/media/image1.png", &macros)]),
        &["macros"],
    );
    finds("a.docm", &docx(&[]), &["macros"]);
    let link = |target: &str| {
        let link = format!(
            "<Relationship Type=\"x/attachedTemplate\" Target=\"{target}\" TargetMode=\"External\"/>"
        );
        docx(&[("word/_rels/settings.xml.rels", link.as_bytes())])
    };
    finds("a.docx", &link("https://example.com/a.dotm"), &["macros"]);
    finds("a.docx", &link("file:///C:/Templates/Letter.dotx"), &[]);
    finds(
        "a.doc",
        &compound(&["WordDocument", "Macros", "VBA"], None, None),
        &["macros", "old_office"],
    );
    finds(
        "a.doc",
        &compound(&["WordDocument"], None, None),
        &["old_office"],
    );
    finds(
        "a.doc",
        &compound(&["WordDocument", "ObjectPool"], None, None),
        &["embedded", "old_office"],
    );
    finds(
        "a.docx",
        &compound(&["EncryptedPackage"], None, None),
        &["encrypted"],
    );
    // A sheet of macros of Excel 4, which is a kind of sheet and no VBA.
    let book = |kind: u8| {
        let mut book = b"\x09\x08\x04\0\0\x06\x05\0\x85\0\x08\0\0\0\0\0\0".to_vec();
        book.extend([kind, 0, 0, 0x0a, 0, 0, 0]);
        book.resize(5000, 0);
        compound(&[], None, Some(("Workbook", &book)))
    };
    finds("a.xls", &book(0), &["old_office"]);
    finds("a.xls", &book(1), &["macros", "old_office"]);
    let odt = b"application/vnd.oasis.opendocument.text";
    finds(
        "a.odt",
        &zip(&[("mimetype", odt), ("Basic/a.xml", b"a")]),
        &["macros"],
    );
    finds("a.rtf", b"{\\rtf1 {\\object\\objdata 0105}}", &["embedded"]);
}

#[test]
fn the_texts_of_a_project_are_not_taken_for_programs() {
    let snapshot: &[u8] = b"// Jest Snapshot v1\n\nexports[`App`] = `<div />`;\n";
    let site: &[u8] = b"server { server_name example.com; }\n";
    let mut long = "\u{e9}".repeat(40_000).into_bytes();
    long.insert(0, b'a');
    let files: [(&str, &[u8]); 4] = [
        ("app/__snapshots__/App.test.js.snap", snapshot),
        ("sites-available/example.com", site),
        ("ebin/my_app.app", b"{application, my_app, []}."),
        // What is read of it first ends in the middle of a letter.
        ("long.snap", &long),
    ];
    finds("a.zip", &zip(&files), &[]);
    finds("a.tar.gz", &gz(&tar(&files)), &[]);
    finds("App.test.js.snap", snapshot, &[]);
    finds("example.com", site, &[]);
    // What is not text is refused for the same names.
    let package = [&b"hsqs"[..], &[0; 90]].concat();
    finds("a.snap", &package, &["installer", "disk_image"]);
    finds(
        "a.zip",
        &zip(&[("b.com", &[0xb4, 9, 0, 0xcd, 0x21])]),
        &["program"],
    );
}

#[test]
fn a_pdf_says_what_it_does() {
    let link = b"3 0 obj <</S /URI /URI (https://example.com/docs/JavaScript/Launch)>> endobj";
    finds("a.pdf", &pdf(&[link]), &[]);
    let both = b"3 0 obj <</URI (https://example.com/Launch)/S/Launch>> endobj";
    finds("a.pdf", &pdf(&[both]), &["pdf_launch"]);
    finds(
        "a.pdf",
        &pdf(&[b"3 0 obj <</X (a)/S/JavaScript>> endobj"]),
        &["pdf_scripts"],
    );

    finds(
        "a.pdf",
        &pdf(&[b"3 0 obj <</S /JavaScript /JS (1)>> endobj"]),
        &["pdf_scripts"],
    );
    finds(
        "a.pdf",
        &pdf(&[b"3 0 obj <</S /Java#53cript>> endobj"]),
        &["pdf_scripts"],
    );
    finds(
        "a.pdf",
        &pdf(&[b"3 0 obj <</S /Launch /F (a)>> endobj"]),
        &["pdf_launch"],
    );
    let hidden = stream("/Type /ObjStm /N 1", b"3 0 <</S /Launch>>");
    finds("a.pdf", &pdf(&[&hidden]), &["pdf_launch"]);
    finds(
        "a.pdf",
        &pdf(&[b"trailer <</Encrypt 5 0 R>>"]),
        &["pdf_password"],
    );
    let invoice = stream("/Type /EmbeddedFile", b"<invoice/>");
    finds("a.pdf", &pdf(&[&invoice]), &["embedded"]);
    let program = stream("/Type /EmbeddedFile", &exe());
    finds("a.pdf", &pdf(&[&program]), &["program", "embedded"]);
    finds("a.pdf", b"\0\n%PDF-1.4 <</S /Launch>>", &["pdf_launch"]);
}

#[test]
fn archives_are_looked_into_and_one_that_cannot_be_is_refused() {
    let exe = exe();
    let with_program = zip(&[("readme.txt", b"a"), ("bin/tool", &exe)]);
    finds("a.zip", &with_program, &["program"]);
    let found = kinds::examine("a.zip", &with_program, None).found;
    assert_eq!(found[0].at.as_deref(), Some("bin/tool"));
    finds("a.tar.gz", &gz(&tar(&[("a", &exe)])), &["program"]);
    finds("a.gz", &gz(&exe), &["program"]);
    finds(
        "a.zip",
        &zip(&[("b.tar.gz", &gz(&tar(&[("c", &exe)])))]),
        &["program"],
    );
    finds("a.zip", &zip(&[("a.lnk", b"a")]), &["shortcut"]);
    finds(
        "a.zip",
        &zip(&[("gradlew.bat", b"@echo off")]),
        &["scripts"],
    );
    finds(
        "a.zip",
        &zip(&[("a.docx", &docx(&[("word/vbaProject.bin", b"x")]))]),
        &["macros"],
    );
    finds("a.zip", &zip(&[("../../.profile", b"a")]), &["disguised"]);
    finds("a.tar", &tar(&[("/etc/passwd", b"a")]), &["disguised"]);
    let long = format!("{}/setup.exe", "folder/".repeat(30));
    finds("a.tar", &tar(&[(&long, b"a")]), &["program"]);

    let locked = Odd {
        flags: 1,
        ..Odd::default()
    };
    finds(
        "a.zip",
        &odd_zip(&[("a.txt", b"a", locked.clone())]),
        &["encrypted"],
    );
    finds(
        "a.zip",
        &odd_zip(&[("a.exe", b"a", locked)]),
        &["program", "encrypted"],
    );
    let other = Odd {
        method: Some(14),
        ..Odd::default()
    };
    finds(
        "a.zip",
        &odd_zip(&[("a.txt", b"a", other)]),
        &["unknown_archive"],
    );
    for odd in [
        Odd {
            local_name: Some("b.txt"),
            ..Odd::default()
        },
        Odd {
            size: Some(0),
            ..Odd::default()
        },
        Odd {
            size: Some(9),
            ..Odd::default()
        },
    ] {
        finds("a.zip", &odd_zip(&[("a.txt", b"abc", odd)]), &["damaged"]);
    }
    finds("a.zip", &zip(&[("a", b"a"), ("a", b"b")]), &["damaged"]);
    let whole = zip(&[("a.txt", b"abc")]);
    finds("a.zip", &whole[..whole.len() - 5], &["damaged"]);
    // One that is there and that the list does not name.
    let mut hidden = zip(&[("a.txt", b"abc"), ("b.exe", &exe)]);
    let end = hidden.len() - 22;
    let list = u32::from_le_bytes(hidden[end + 16..end + 20].try_into().unwrap());
    let one = 46 + 5;
    hidden.splice(list as usize + one..end, []);
    let end = hidden.len() - 22;
    hidden[end + 8] = 1;
    hidden[end + 10] = 1;
    hidden[end + 12..end + 16].copy_from_slice(&(one as u32).to_le_bytes());
    finds("a.zip", &hidden, &["damaged"]);
    let packed = gz(&tar(&[("a", b"abc")]));
    finds("a.tar.gz", &packed[..packed.len() - 9], &["damaged"]);
    finds("a.gz", &[&gz(b"a")[..], b"more"].concat(), &["damaged"]);
    finds("a.gz", &[gz(b"a"), gz(b"b")].concat(), &[]);
    // A PDF to who looks at its start, and a zip to who looks at its end.
    let both = [pdf(&[]), zip(&[("a.class", b"\xca\xfe\xba\xbe")])].concat();
    finds("a.pdf", &both, &["program", "disguised"]);
}

#[test]
fn the_larger_forms_of_archives_are_read_too() {
    let exe = exe();
    finds("a.zip", &zip64(&[("a.txt", b"abc")]), &[]);
    finds(
        "a.zip",
        &zip64(&[("a.txt", b"abc"), ("b", &exe)]),
        &["program"],
    );
    // Where the larger record should be, there is something else.
    let mut broken = zip64(&[("a.txt", b"abc")]);
    let at = broken
        .windows(4)
        .position(|part| part == b"PK\x06\x06")
        .unwrap();
    broken[at] = b'X';
    finds("a.zip", &broken, &["damaged"]);

    // A name that is only in the longer header, and one that is only for all files.
    let long = pax("path", "folder/setup.exe");
    finds(
        "a.tar",
        &tar_records(&[("x", &long, b'x'), ("notes", b"a", b'0')]),
        &["program"],
    );
    let all = pax("comment", "setup.exe");
    finds(
        "a.tar",
        &tar_records(&[("x", &all, b'g'), ("notes", b"a", b'0')]),
        &[],
    );
    // The size there is the one that counts: with the other, what follows is read as something else.
    let size = pax("size", "3");
    finds(
        "a.tar",
        &tar_records(&[("x", &size, b'x'), ("notes", b"abc", b'0')]),
        &[],
    );
    for wrong in [&b"no length"[..], b"99 path=a\n", b"9 size=x\n"] {
        finds(
            "a.tar",
            &tar_records(&[("x", wrong, b'x'), ("a", b"a", b'0')]),
            &["damaged"],
        );
    }
    let huge = vec![b'a'; 70_000];
    finds(
        "a.tar",
        &tar_records(&[("x", &huge, b'L'), ("a", b"a", b'0')]),
        &["damaged"],
    );
}

#[test]
fn a_tar_that_is_cut_or_followed_by_something_is_damaged() {
    let whole = tar(&[("a.txt", &[b'a'; 700]), ("b.txt", b"b")]);
    finds("a.tar", &whole, &[]);
    // In the middle of a file, and of the header of the next.
    for length in [900, 512 + 1024 + 100] {
        finds("a.tar", &whole[..length], &["damaged"]);
    }
    // Without the zeros at its end, as some programs write it.
    finds("a.tar", &whole[..whole.len() - 1024], &[]);
    finds("a.tar", &[&whole[..], b"more"].concat(), &["damaged"]);
    let mut other = whole.clone();
    other[512 + 1024] ^= 1;
    finds("a.tar", &other, &["damaged"]);
}

#[test]
fn other_kinds_are_known_by_what_is_in_them() {
    let office = |folder: &str| zip(&[("[Content_Types].xml", b"<Types/>"), (folder, b"<a/>")]);
    let open = |kind: &'static str| zip(&[("mimetype", kind.as_bytes()), ("content.xml", b"<a/>")]);
    for (name, bytes, kind) in [
        (
            "a.xlsx",
            office("xl/workbook.xml"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        (
            "a.pptx",
            office("ppt/presentation.xml"),
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        ("a.nupkg", office("lib/a.txt"), "application/zip"),
        (
            "a.ods",
            open("application/vnd.oasis.opendocument.spreadsheet"),
            "application/vnd.oasis.opendocument.spreadsheet",
        ),
        (
            "a.odp",
            open("application/vnd.oasis.opendocument.presentation"),
            "application/vnd.oasis.opendocument.presentation",
        ),
        (
            "a.epub",
            open("application/epub+zip"),
            "application/epub+zip",
        ),
        ("a.wav", b"RIFF\0\0\0\0WAVE".to_vec(), "audio/wav"),
        ("a.avi", b"RIFF\0\0\0\0AVI ".to_vec(), "video/x-msvideo"),
        ("a.webm", b"\x1a\x45\xdf\xa3\0\0webm".to_vec(), "video/webm"),
        (
            "a.mkv",
            b"\x1a\x45\xdf\xa3\0\0matroska".to_vec(),
            "video/x-matroska",
        ),
        ("a.ogg", b"OggS\0\0vorbis".to_vec(), "audio/ogg"),
        (
            "a.mov",
            b"\0\0\0\x14ftypqt  \0\0".to_vec(),
            "video/quicktime",
        ),
        ("a.mp3", b"\xff\xfb\x90\0\0".to_vec(), "audio/mpeg"),
        ("a.bmp", b"BM\x46\0\0\0\0\0\0\0\x36".to_vec(), "image/bmp"),
        (
            "a.db",
            b"SQLite format 3\0".to_vec(),
            "application/vnd.sqlite3",
        ),
    ] {
        assert_eq!(examine(name, &bytes), (kind, vec![]), "{name}");
    }
    let locked = b"<manifest:encryption-data/>";
    let odt = b"application/vnd.oasis.opendocument.text";
    let locked = zip(&[("mimetype", odt), ("META-INF/manifest.xml", locked)]);
    finds("a.odt", &locked, &["encrypted"]);
    // An electronic mail, which has its attachments in it.
    let mail = compound(&["__properties_version1.0"], None, None);
    finds("a.msg", &mail, &["embedded"]);
    let mut broken = compound(&["WordDocument"], None, None);
    broken[30] = 3;
    finds("a.doc", &broken, &["damaged"]);
}

#[test]
fn every_refusal_says_what_is_wrong_and_what_to_do() {
    let mut said = std::collections::BTreeSet::new();
    let all = Concern::ALL.map(|concern| Refusal::Found(Finding::new(concern)));
    let groups = Group::ALL.map(Refusal::Group);
    for refusal in all.iter().chain(&groups) {
        let text = refusal.to_string();
        let (problem, advice) = text.split_once(". ").expect("two sentences");
        assert!(problem.starts_with("file: refused, since "), "{text}");
        assert!(advice.len() > 20, "{text}");
        assert!(said.insert(problem.to_owned()), "twice: {text}");
    }
    // Each group is one that an instance can refuse, by its own name.
    for (group, kind) in [
        ("pdf", "application/pdf"),
        ("office", "application/msword"),
        ("office", "application/vnd.ms-excel"),
        ("archive", "application/x-tar"),
        ("video", "video/mp4"),
        ("audio", "audio/mpeg"),
    ] {
        let policy = Policy::new(Vec::new(), vec![group.parse().unwrap()]);
        assert_eq!(
            policy.check(kind, &[]).unwrap_err().code(),
            "type_not_allowed"
        );
        policy.check("text/plain", &[]).unwrap();
    }
}

#[test]
fn an_archive_cannot_take_more_than_there_is() {
    let start = std::time::Instant::now();
    let zeros = vec![0; 64 * 1024 * 1024];
    let bomb = gz(&zeros);
    finds("a.gz", &bomb, &["too_complex"]);
    finds("a.zip", &zip(&[("a", &zeros)]), &["too_complex"]);
    // It lies about its size.
    let small = Odd {
        size: Some(3),
        ..Odd::default()
    };
    finds("a.zip", &odd_zip(&[("a", &zeros, small)]), &["damaged"]);
    let mut nested = b"a".to_vec();
    for _ in 0..4 {
        nested = zip(&[("a.zip", &nested)]);
    }
    finds("a.zip", &nested, &["too_complex"]);
    let names: Vec<String> = (0..10_001).map(|n| n.to_string()).collect();
    let many: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b""[..])).collect();
    finds("a.zip", &zip(&many), &["too_complex"]);
    finds("a.tar", &tar(&many), &["too_complex"]);
    // Names that all lead to one stream, and names with none.
    let pointers = b"/ObjStm /EmbeddedFile ".repeat(200_000);
    finds("a.pdf", &pdf(&[&pointers]), &["too_complex", "embedded"]);
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

// ---- Every way in ----

fn owner(w: &World, slug: &str) -> Owner {
    let new = NewCard {
        title: "Login".into(),
        ..NewCard::default()
    };
    Owner::Card(cards::create(&w.app, &w.root, slug, new).unwrap().key)
}

fn attach(
    app: &App,
    actor: &Actor,
    slug: &str,
    owner: &Owner,
    name: &str,
    bytes: &[u8],
) -> Result<Attachment> {
    let upload = attachments::receive(app, actor, slug, name, bytes.to_vec())?;
    attachments::attach(app, actor, slug, owner, &upload)
}

fn png(n: u8) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let image = image::RgbImage::from_pixel(9, 9, image::Rgb([n; 3]));
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// The reasons that were counted, and how often.
fn counts(w: &World) -> Vec<(String, i64)> {
    let rows = records::refusals(&w.app, &w.root).unwrap();
    rows.into_iter().map(|row| (row.reason, row.all)).collect()
}

#[tokio::test]
async fn a_program_is_refused_on_every_way_in_and_told_what_to_do() {
    let w = World::new();
    let Owner::Card(card) = owner(&w, "casa") else {
        unreachable!()
    };
    let bot = w.agent("casa", "bot", Role::Member);
    let send = async |path: &str, name: &str, bytes: Vec<u8>| {
        let request = Request::builder()
            .method("POST")
            .uri(format!("{path}{name}"))
            .header(header::AUTHORIZATION, format!("Bearer {}", bot.token));
        let answer = w.send(request.body(Body::from(bytes)).unwrap()).await;
        (answer.status(), text(answer).await)
    };
    let api = format!("/api/v1/workspaces/casa/cards/{card}/attachments?name=");
    let (status, answer) = send(&api, "tool.exe", exe()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    let error = &answer["error"];
    assert_eq!(
        (&error["code"], &error["field"]),
        (&json!("invalid"), &json!("file"))
    );
    assert_eq!(error["reason"], "program");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Attach its source")
    );

    let (status, answer) = send(&api, "report.html", b"<html>".to_vec()).await;
    assert_eq!(status, StatusCode::CREATED);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(
        (&answer["type"], &answer["marks"]),
        (&json!("text/html"), &json!(["web_page"]))
    );
    let (_, answer) = send(&api, "a.txt", b"a".to_vec()).await;
    assert!(
        !answer.contains("marks") && !answer.contains("withheld"),
        "{answer}"
    );

    // A comment, with a program that is called an image.
    let images = [Upload::new("a.png", exe()).unwrap()];
    let refused = comments::create_from_form(&w.app, &w.ana, "casa", &card, "a".into(), &images);
    assert!(refused.unwrap_err().to_string().contains("program"));
    assert_eq!(counts(&w), [("program".into(), 2)]);

    // Who may not attach is told so, and is not counted.
    let refused = attach(
        &w.app,
        &w.rui,
        "casa",
        &Owner::Card(card.clone()),
        "a.exe",
        &exe(),
    );
    assert_eq!(refused.unwrap_err().code(), "forbidden");
    assert_eq!(counts(&w), [("program".into(), 2)]);
    let stored = w.count("SELECT count(*) FROM unattached_files");
    assert_eq!(stored, 0, "what is refused is never stored");
}

#[tokio::test]
async fn a_script_is_downloaded_as_text_and_keeps_its_name() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let bot = w.agent("casa", "bot", Role::Member);
    let file = attach(&w.app, &w.ana, "casa", &owner, "build.ps1", b"Write-Host a")
        .unwrap()
        .file;
    assert_eq!((file.name.as_str(), file.marks.len()), ("build.ps1", 0));
    let request = Request::builder()
        .uri(format!(
            "/api/v1/workspaces/casa/attachments/{}/content",
            file.id
        ))
        .header(header::AUTHORIZATION, format!("Bearer {}", bot.token));
    let answer = w.send(request.body(Body::empty()).unwrap()).await;
    let name = answer.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap();
    assert!(name.contains("\"build.ps1.txt\""), "{name}");
}

#[tokio::test]
async fn a_deceptive_script_is_downloaded_as_text_too() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let bot = w.agent("casa", "bot", Role::Member);
    // Attached before they were refused.
    for name in ["invoice.pdf.js", "report.pdf       .bat"] {
        let id = attach_old(&w, "casa", &owner, name, b"1");
        let request = Request::builder()
            .uri(format!("/api/v1/workspaces/casa/attachments/{id}/content"))
            .header(header::AUTHORIZATION, format!("Bearer {}", bot.token));
        let answer = w.send(request.body(Body::empty()).unwrap()).await;
        let sent = answer.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap();
        assert!(sent.contains(&format!("\"{name}.txt\"")), "{sent}");
    }
}

#[test]
fn an_instance_decides_what_it_takes() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let app = App::open(Config {
        files: Policy::new(
            vec![parse_allow("program").unwrap()],
            vec!["archive".parse().unwrap(), "web_page".parse().unwrap()],
        ),
        ..common::config(&w.dir)
    })
    .unwrap();
    let attach = |name: &str, bytes: &[u8]| {
        attach(&app, &w.ana, "casa", &owner, name, bytes).map(|found| found.file.marks)
    };
    assert_eq!(attach("a.exe", &exe()).unwrap(), ["program"]);
    for (name, bytes) in [
        ("a.zip", zip(&[("a", b"a")])),
        ("a.html", b"<html>".to_vec()),
    ] {
        assert_eq!(attach(name, &bytes).unwrap_err().code(), "invalid");
    }
    let reasons: Vec<String> = counts(&w).into_iter().map(|(reason, _)| reason).collect();
    assert_eq!(reasons, ["type_not_allowed", "web_page"]);
}

// ---- Files that were there before ----

/// Attached as before there were checks: by a policy that allows all, with what they found taken out.
fn attach_old(w: &World, slug: &str, owner: &Owner, name: &str, bytes: &[u8]) -> String {
    let allowed = Concern::ALL
        .into_iter()
        .filter_map(|concern| parse_allow(concern.code()).ok());
    let app = App::open(Config {
        files: Policy::new(allowed.collect(), Vec::new()),
        ..common::config(&w.dir)
    })
    .unwrap();
    let id = attach(&app, &w.root, slug, owner, name, bytes)
        .unwrap()
        .file
        .id;
    let sql = "UPDATE attachments SET marks = '[]', checked = 0, scan = NULL, type = 'application/octet-stream'
               WHERE id = ?1";
    assert_eq!(w.execute(sql, [&id]).unwrap(), 1);
    id
}

fn check_all(app: &App) {
    let mut place = Checking::default();
    while checking::check_next(app, &mut place).unwrap() {}
}

#[test]
fn old_files_are_marked_and_still_there() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let program = attach_old(&w, "casa", &owner, "tool.exe", &exe());
    let page = attach_old(&w, "casa", &owner, "a.html", b"<html>");
    let lost = attach_old(&w, "casa", &owner, "b.html", b"<html>");
    let get = |id: &str| attachments::get(&w.app, &w.ana, "casa", id).unwrap().file;
    assert!(get(&program).marks.is_empty());
    for file in std::fs::read_dir(w.dir.path().join("files"))
        .into_iter()
        .flatten()
    {
        let _ = std::fs::remove_file(file.unwrap().path().join(&lost));
    }
    check_all(&w.app);
    assert_eq!(get(&program).marks, ["program"]);
    assert_eq!(get(&page).marks, ["web_page"]);
    assert_eq!(get(&page).kind, "text/html");
    let content = attachments::content(&w.app, &w.ana, "casa", &program, None);
    assert_eq!(content.unwrap(), exe());
    let done = w.count(&format!(
        "SELECT count(*) FROM attachments WHERE checked = {}",
        kinds::VERSION
    ));
    assert!(done >= 2);
}

#[test]
fn copying_files_to_another_store_looks_at_them_too() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let id = attach_old(&w, "casa", &owner, "tool.exe", &exe());
    let to = feedme::store::StorageConfig::Directory(w.dir.path().join("other"));
    let to = to.open().unwrap();
    let copied = cleaning::copy(&w.app, w.app.store(), &*to, |_| {}).unwrap();
    assert_eq!((copied.copied, copied.bad.len()), (1, 0));
    let file = attachments::get(&w.app, &w.ana, "casa", &id).unwrap().file;
    assert_eq!(file.marks, ["program"]);
}

// ---- The antivirus ----

/// A `clamd` that finds EICAR and nothing else, and what it was sent.
struct Clamd {
    address: String,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    /// Hangs up on everybody.
    down: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
}

impl Clamd {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let clamd = Self {
            address: listener.local_addr().unwrap().to_string(),
            seen: Arc::default(),
            down: Arc::default(),
            asked: Arc::default(),
        };
        let (seen, down, asked) = (clamd.seen.clone(), clamd.down.clone(), clamd.asked.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                asked.fetch_add(1, Ordering::SeqCst);
                if !down.load(Ordering::SeqCst) {
                    let _ = Self::answer(&mut stream.unwrap(), &seen);
                }
            }
        });
        clamd
    }

    fn answer(stream: &mut TcpStream, seen: &Mutex<Vec<Vec<u8>>>) -> std::io::Result<()> {
        let mut command = Vec::new();
        let mut byte = [0];
        while command.last() != Some(&0) {
            stream.read_exact(&mut byte)?;
            command.push(byte[0]);
        }
        if command == b"zPING\0" {
            return stream.write_all(b"PONG\0");
        }
        assert_eq!(command, b"zINSTREAM\0");
        let mut bytes = Vec::new();
        loop {
            let mut size = [0; 4];
            stream.read_exact(&mut size)?;
            let size = u32::from_be_bytes(size) as usize;
            if size == 0 {
                break;
            }
            let mut piece = vec![0; size];
            stream.read_exact(&mut piece)?;
            bytes.extend(piece);
        }
        let eicar = eicar();
        let found = bytes.windows(eicar.len()).any(|part| part == eicar);
        seen.lock().unwrap().push(bytes);
        stream.write_all(match found {
            true => b"stream: Eicar-Test-Signature FOUND\0",
            false => b"stream: OK\0",
        })
    }

    fn app(&self, w: &World, when_down: WhenDown) -> App {
        App::open(Config {
            scanner: Some(ScannerConfig {
                address: self.address.parse::<Address>().unwrap(),
                when_down,
            }),
            ..common::config(&w.dir)
        })
        .unwrap()
    }
}

#[test]
fn eicar_is_the_known_text() {
    let text = String::from_utf8(eicar()).unwrap();
    assert_eq!(text.len(), 68);
    assert!(
        text.starts_with("X5O!P%@AP") && text.ends_with("$H+H*"),
        "{text}"
    );
}

#[test]
fn with_an_antivirus_nothing_is_kept_before_it_was_found_clean() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let clamd = Clamd::start();
    let app = clamd.app(&w, WhenDown::Refuse);
    let clean = attach(&app, &w.ana, "casa", &owner, "a.txt", b"hello").unwrap();
    assert!(attachments::content(&app, &w.ana, "casa", &clean.file.id, None).is_ok());

    let refused = attach(&app, &w.ana, "casa", &owner, "b.txt", &eicar()).unwrap_err();
    assert_eq!(refused.code(), "invalid");
    assert!(refused.to_string().contains("malware"), "{refused}");
    assert_eq!(
        refused.reason().to_string(),
        "invalid:infected",
        "as /admin/overview counts it"
    );
    assert_eq!(counts(&w), [("infected".into(), 1)]);
    let found = records::infected(&app, &w.root, &Default::default())
        .unwrap()
        .items;
    assert_eq!(
        (found[0].author.as_str(), found[0].workspace.as_str()),
        ("ana", "casa")
    );
    assert_eq!(found[0].signature, "Eicar-Test-Signature");
    assert_eq!(
        records::infected(&app, &w.ana, &Default::default())
            .unwrap_err()
            .code(),
        "forbidden"
    );

    // A photo is seen as it was sent, and as it is kept: what hides in its metadata would be gone.
    let mut photo = png(1);
    let end = photo.len() - 12;
    let mut note = b"tEXt".to_vec();
    note.extend(b"a\0");
    note.extend(eicar());
    let mut crc = flate2::Crc::new();
    crc.update(&note);
    let chunk = [
        &(note.len() as u32 - 4).to_be_bytes()[..],
        &note,
        &crc.sum().to_be_bytes(),
    ]
    .concat();
    photo.splice(end..end, chunk);
    assert!(attach(&app, &w.ana, "casa", &owner, "a.png", &photo).is_err());
    let made = Upload::new("a.png", photo).unwrap();
    assert_eq!(made.kind, "image/png");
    let unseen = attachments::attach(&app, &w.ana, "casa", &owner, &made).unwrap_err();
    assert_eq!(unseen.code(), "internal", "no way in can forget to ask");

    clamd.seen.lock().unwrap().clear();
    let photo = attach(&app, &w.ana, "casa", &owner, "b.png", &png(2)).unwrap();
    let kept = attachments::content(&app, &w.ana, "casa", &photo.file.id, None).unwrap();
    assert_eq!(clamd.seen.lock().unwrap().last(), Some(&kept));
}

#[test]
fn while_the_antivirus_is_down_files_are_refused_or_held_and_never_let_through() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let clamd = Clamd::start();
    clamd.down.store(true, Ordering::SeqCst);
    let app = clamd.app(&w, WhenDown::Refuse);
    let refused = attach(&app, &w.ana, "casa", &owner, "a.txt", b"hello").unwrap_err();
    assert_eq!(
        (refused.code(), refused.status()),
        ("scanner_unavailable", 503)
    );
    assert!(app.scanner().unwrap().down_since().is_some());

    let app = clamd.app(&w, WhenDown::Hold);
    let clean = attach(&app, &w.ana, "casa", &owner, "a.png", &png(3))
        .unwrap()
        .file;
    let bad = attach(&app, &w.ana, "casa", &owner, "b.txt", &eicar())
        .unwrap()
        .file;
    assert_eq!(clean.withheld, Some(Withheld::Waiting));
    let read = |id: &str| attachments::content(&app, &w.ana, "casa", id, None);
    assert_eq!(read(&clean.id).unwrap_err().code(), "conflict");
    assert!(attachments::readable(&app, &w.ana, "casa", &clean.id).is_err());
    check_all(&app);
    assert!(read(&clean.id).is_err(), "it still does not answer");

    clamd.down.store(false, Ordering::SeqCst);
    app.scanner().unwrap().check();
    assert!(app.scanner().unwrap().down_since().is_none());
    check_all(&app);
    assert!(read(&clean.id).is_ok());
    assert!(read(&bad.id).is_err());
    let found = attachments::get(&app, &w.ana, "casa", &bad.id)
        .unwrap()
        .file;
    assert_eq!(found.withheld, Some(Withheld::Infected));
    let found = records::infected(&app, &w.root, &Default::default())
        .unwrap()
        .items;
    assert_eq!(found[0].attachment_id.as_ref(), Some(&bad.id));
    // Without an antivirus any more, what it found is still withheld.
    assert!(attachments::content(&w.app, &w.ana, "casa", &bad.id, None).is_err());
    attachments::remove(&app, &w.ana, "casa", &bad.id).unwrap();
}

#[test]
fn old_files_are_scanned_little_by_little_and_stay_until_then() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let clean = attach_old(&w, "casa", &owner, "a.txt", b"hello");
    let bad = attach_old(&w, "casa", &owner, "b.txt", &eicar());
    let clamd = Clamd::start();
    let app = clamd.app(&w, WhenDown::Refuse);
    let read = |id: &str| attachments::content(&app, &w.ana, "casa", id, None);
    assert!(read(&clean).is_ok() && read(&bad).is_ok());
    let mut place = Checking::default();
    assert!(checking::check_next(&app, &mut place).unwrap());
    assert_eq!(clamd.asked.load(Ordering::SeqCst), 1, "one at a time");
    check_all(&app);
    assert!(read(&clean).is_ok() && read(&bad).is_err());
    let asked = clamd.asked.load(Ordering::SeqCst);
    check_all(&app);
    assert_eq!(clamd.asked.load(Ordering::SeqCst), asked, "each once");
}

#[cfg(unix)]
#[test]
fn the_antivirus_may_listen_on_a_socket() {
    use std::os::unix::net::UnixListener;
    let w = World::new();
    let owner = owner(&w, "casa");
    let path = w.dir.path().join("clamd.sock");
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // All of "a.txt" and what is around it.
        let mut sent = [0; 10 + 4 + 5 + 4];
        stream.read_exact(&mut sent).unwrap();
        assert!(sent.ends_with(b"\0\0\0\x05hello\0\0\0\0"));
        stream.write_all(b"stream: OK\0").unwrap();
    });
    let app = App::open(Config {
        scanner: Some(ScannerConfig {
            address: path.to_str().unwrap().parse().unwrap(),
            when_down: WhenDown::Refuse,
        }),
        ..common::config(&w.dir)
    })
    .unwrap();
    attach(&app, &w.ana, "casa", &owner, "a.txt", b"hello").unwrap();
}

/// The binary itself: its settings, the background work, and the commands for the operator.
#[test]
fn a_server_takes_the_settings_and_works_through_old_files() {
    let w = World::new();
    if std::env::var_os("FEEDME_TEST_S3_ENDPOINT").is_some() {
        return; // The server would look in a directory.
    }
    let owner = owner(&w, "casa");
    let bad = attach_old(&w, "casa", &owner, "b.txt", &eicar());
    let program = attach_old(&w, "casa", &owner, "a.exe", &exe());
    let database = w.dir.path().join("test.db");
    let clamd = Clamd::start();
    let serve = |settings: &[(&str, &str)]| {
        let mut command = common::server(&database, "127.0.0.1:0");
        command
            .envs(settings.iter().copied())
            .stderr(std::process::Stdio::piped());
        command
    };
    for wrong in [
        ("FEEDME_CLAMAV", "nowhere"),
        ("FEEDME_FILES_ALLOW", "infected"),
    ] {
        let output = serve(&[wrong]).output().unwrap();
        assert!(!output.status.success(), "{wrong:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("use "),
            "{output:?}"
        );
    }
    // As a compose file passes what is not set.
    for settings in [
        [
            ("FEEDME_CLAMAV", ""),
            ("FEEDME_FILES_ALLOW", ""),
            ("FEEDME_FILES_REFUSE", ""),
        ],
        [
            ("FEEDME_CLAMAV", clamd.address.as_str()),
            ("FEEDME_FILES_ALLOW", "program, macros"),
            ("FEEDME_FILES_REFUSE", "web_page,video"),
        ],
    ] {
        let mut child = serve(&settings).spawn().unwrap();
        let start = std::time::Instant::now();
        let done = |sql: &str| w.count(sql) == 2;
        let checked = format!(
            "SELECT count(*) FROM attachments WHERE checked = {}",
            kinds::VERSION
        );
        let sql = match settings[0].1 {
            "" => &checked,
            _ => "SELECT count(*) FROM attachments WHERE scan IN ('clean', 'infected')",
        };
        while !done(sql) {
            assert!(child.try_wait().unwrap().is_none(), "it stopped");
            assert!(
                start.elapsed().as_secs() < 60,
                "nothing looks at the old files"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let get = |id: &str| attachments::get(&w.app, &w.ana, "casa", id).unwrap().file;
    assert_eq!(get(&bad).withheld, Some(Withheld::Infected));
    assert_eq!(
        (get(&program).marks, get(&program).withheld),
        (vec!["program".into()], None)
    );

    let admin = |arguments: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_feedme"));
        command
            .args(["admin", "--db"])
            .arg(&database)
            .args(arguments);
        let output = command.stdin(std::process::Stdio::null()).output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    let (_, said) = admin(&["files"]);
    assert!(
        said.contains("Eicar-Test-Signature user root") && said.contains(&bad),
        "{said}"
    );
    let (_, said) = admin(&["show-file", &program]);
    assert!(
        said.contains("portable-executable") && !said.contains("a.exe"),
        "{said}"
    );
    let every = [
        "remove-file",
        &bad,
        "--reason",
        "Malware",
        "--as",
        "root",
        "--every-copy",
    ];
    assert!(!admin(&every).0, "nobody said yes");
    assert!(admin(&[&every[..], &["--yes"]].concat()).0);
    assert!(
        admin(&every[..2]).1.is_empty(),
        "it needs a reason and a name"
    );
    assert!(attachments::get(&w.app, &w.ana, "casa", &bad).is_err());
}

/// What comes back when a person sends a comment with an image: the page.
async fn comment_with(
    app: &App,
    session: &str,
    card: &str,
    name: &str,
    image: &[u8],
) -> (StatusCode, String) {
    let router = feedme::http::router(app.clone());
    let cookie = format!("feedme_session={session}");
    let path = format!("/w/casa/cards/{card}");
    let page = Request::builder()
        .uri(&path)
        .header(header::COOKIE, &cookie);
    let page = page.body(Body::empty()).unwrap();
    let page = tower::ServiceExt::oneshot(router.clone(), page)
        .await
        .unwrap();
    let page = text(page).await;
    let (_, form) = page.split_once("class=\"comment-form\"").unwrap();
    let field = |name: &str| {
        let (_, rest) = form
            .split_once(&format!("name=\"{name}\" value=\""))
            .unwrap();
        rest.split('"').next().unwrap().to_owned()
    };
    let action = form
        .split_once("action=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let mut body = Vec::new();
    for (name, value) in [
        ("csrf", field("csrf")),
        ("author", field("author")),
        ("body", "Keep this".into()),
    ] {
        body.extend(
            format!(
                "--limit\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .bytes(),
        );
    }
    let head = format!(
        "--limit\r\nContent-Disposition: form-data; name=\"images\"; filename=\"{name}\"\r\n\r\n"
    );
    body.extend(head.bytes());
    body.extend(image);
    body.extend(b"\r\n--limit--\r\n");
    let request = Request::builder()
        .method("POST")
        .uri(action)
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=limit")
        .body(Body::from(body))
        .unwrap();
    let answer = tower::ServiceExt::oneshot(router, request).await.unwrap();
    (answer.status(), text(answer).await)
}

#[tokio::test]
async fn a_comment_whose_image_is_refused_goes_back_to_who_wrote_it() {
    let w = World::new();
    let Owner::Card(card) = owner(&w, "casa") else {
        unreachable!()
    };
    let session = auth::log_in(&w.app, "ana", PASSWORD, "test").unwrap();
    let clamd = Clamd::start();
    let app = clamd.app(&w, WhenDown::Refuse);
    let photo = [png(4), eicar()].concat();
    for (name, image, down, status, said) in [
        (
            "a.png",
            &exe(),
            false,
            StatusCode::UNPROCESSABLE_ENTITY,
            "Only PNG",
        ),
        (
            "a.png",
            &photo,
            false,
            StatusCode::UNPROCESSABLE_ENTITY,
            "found malware",
        ),
        (
            "a.png",
            &png(5),
            true,
            StatusCode::SERVICE_UNAVAILABLE,
            "does not answer",
        ),
    ] {
        clamd.down.store(down, Ordering::SeqCst);
        let (got, page) = comment_with(&app, &session, &card, name, image).await;
        assert_eq!(got, status, "{said}");
        assert!(page.contains(said), "{said}: {page}");
        assert!(page.contains("Keep this</textarea>"), "{said}");
    }
    assert_eq!(w.count("SELECT count(*) FROM card_comments"), 0);
    clamd.down.store(false, Ordering::SeqCst);
    let (got, _) = comment_with(&app, &session, &card, "a.png", &png(6)).await;
    assert_eq!(got, StatusCode::SEE_OTHER);
}

// ---- What the instance's admins do ----

#[test]
fn an_admin_removes_one_file_or_every_copy_of_it() {
    let w = World::new();
    let (casa, loja) = (owner(&w, "casa"), owner(&w, "loja"));
    let put = |slug: &str, owner: &Owner, name: &str| {
        attach(&w.app, &w.root, slug, owner, name, b"the same")
            .unwrap()
            .file
            .id
    };
    let (one, two, far) = (
        put("casa", &casa, "a.txt"),
        put("casa", &casa, "b.txt"),
        put("loja", &loja, "a.txt"),
    );
    let other = attach(&w.app, &w.root, "loja", &loja, "c.txt", b"another")
        .unwrap()
        .file
        .id;
    let remove = |actor: &Actor, id: &str| records::remove(&w.app, actor, Via::Web, id, "Phishing");
    assert_eq!(remove(&w.ana, &one).unwrap_err().code(), "forbidden");
    let facts = records::facts(&w.app, &w.root, &one).unwrap();
    assert_eq!((facts.copies, facts.workspaces), (3, 2));

    remove(&w.root, &one).unwrap();
    let there = |slug: &str, id: &str| attachments::get(&w.app, &w.root, slug, id).is_ok();
    assert!(!there("casa", &one) && there("casa", &two) && there("loja", &far));
    // Its people see who did it, and not why.
    let events = events::list(
        &w.app,
        &w.ana,
        "casa",
        &Filter::default(),
        &Default::default(),
    )
    .unwrap();
    let event = events
        .items
        .iter()
        .find(|event| event.verb == "file_removed")
        .unwrap();
    assert_eq!(event.actor.kind, "system");
    assert!(!format!("{event:?}").contains("Phishing"));

    let removed = records::remove_copies(&w.app, &w.root, Via::Cli, &two, "Phishing").unwrap();
    assert_eq!(removed, 2);
    assert!(!there("casa", &two) && !there("loja", &far) && there("loja", &other));
    assert_eq!(
        w.count("SELECT count(*) FROM audit WHERE action = 'removed_file'"),
        3
    );
}

#[tokio::test]
async fn people_see_what_a_file_is_before_they_download_it() {
    let w = World::new();
    let owner = owner(&w, "casa");
    let Owner::Card(card) = &owner else {
        unreachable!()
    };
    let put = |name: &str, bytes: &[u8]| {
        attach(&w.app, &w.ana, "casa", &owner, name, bytes)
            .unwrap()
            .file
            .id
    };
    let (page, plain, archive) = (
        put("a.html", b"<html>"),
        put("a.txt", b"a"),
        put("a.zip", &zip(&[("a", b"a")])),
    );
    let login = |name: &str| auth::log_in(&w.app, name, PASSWORD, "test").unwrap();
    let session = login("ana");
    let get = async |session: &str, path: String| {
        let request = Request::builder()
            .uri(path)
            .header(header::COOKIE, format!("feedme_session={session}"));
        text(w.send(request.body(Body::empty()).unwrap()).await).await
    };
    let shown = get(&session, format!("/w/casa/cards/{card}")).await;
    for id in [&page, &archive] {
        assert!(shown.contains(&format!("/w/casa/files/{id}/about\"")));
        assert!(!shown.contains(&format!("/w/casa/files/{id}\"")));
    }
    assert!(shown.contains(&format!("/w/casa/files/{plain}\"")));
    let about = get(&session, format!("/w/casa/files/{page}/about")).await;
    for part in [
        "text/html",
        "1\u{a0}KB",
        "ana",
        &format!("/w/casa/files/{page}\""),
    ] {
        assert!(about.contains(part), "{part} is not in {about}");
    }

    // The admins' page has the counts, and nothing of what they were.
    let refused = attach(&w.app, &w.ana, "casa", &owner, "my-secret-tool.exe", &exe());
    assert!(refused.is_err());
    let root = login("root");
    let admin = get(&root, "/admin/files".into()).await;
    assert!(admin.contains("<code class=\"muted\">program</code>"));
    assert!(!admin.contains("my-secret-tool"));
    // An id that is no file's comes back to be corrected, whatever is in it.
    let find = Request::get("/admin/files/find?id=01%26x%3D%22%3C")
        .header(header::COOKIE, format!("feedme_session={root}"));
    let answer = w.send(find.body(Body::empty()).unwrap()).await;
    let to = answer.headers()[header::LOCATION].to_str().unwrap();
    let lost = get(&root, to.to_owned()).await;
    assert!(lost.contains("There is no file with this id"), "{lost}");
    let kept = "name=\"id\" value=\"01&amp;x=&quot;&lt;\"";
    assert!(lost.contains(kept), "{lost}");
    let file = get(&root, format!("/admin/files/{page}")).await;
    assert!(file.contains("text/html") && !file.contains("a.html"));
    assert!(
        !get(&session, "/admin/files".into())
            .await
            .contains("program")
    );
}
