//! The parsers read what an attacker wrote. Whatever it is, they answer, soon, and never let through a program
//! that they were shown plainly. The rounds are the same in every run; FEEDME_HOSTILE_ROUNDS=1000000 looks
//! further than CI does, and FEEDME_HOSTILE_SEED=N somewhere else.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use feedme::service::attachments::kinds;

use crate::samples::*;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        (self.next() % end.max(1) as u64) as usize
    }
}

fn from_environment(name: &str, usual: u64) -> u64 {
    let given = std::env::var(name).ok();
    given.and_then(|given| given.parse().ok()).unwrap_or(usual)
}

/// Whole files of each kind, small, so that a change is likely to hit what matters.
fn whole() -> Vec<Vec<u8>> {
    let folder = tar(&[
        ("a/", b""),
        ("a/b.txt", b"hello"),
        (&"long/".repeat(30), b""),
    ]);
    let inner = zip(&[("a.txt", b"hello"), ("b.pdf", &pdf(&[]))]);
    let macros = compound(
        &["WordDocument", "VBA"],
        None,
        Some(("Workbook", &[0x85, 0, 8, 0, 0, 0, 0, 0, 0, 1])),
    );
    let odt = b"application/vnd.oasis.opendocument.text";
    vec![
        zip(&[("a.txt", b"hello"), ("b/", b""), ("c.tar.gz", &gz(&folder))]),
        zip(&[("a.zip", &inner), ("b.bin", &macros)]),
        zip(&[("mimetype", odt), ("META-INF/manifest.xml", b"<a/>")]),
        docx(&[
            ("word/_rels/a.rels", b"<a/>"),
            ("word/embeddings/a.bin", &macros),
        ]),
        folder.clone(),
        gz(&folder),
        gz(&zip(&[("a", b"a")])),
        macros,
        pdf(&[
            &stream("/Type /ObjStm", b"3 0 <</S /JavaScript>>"),
            &stream("/Type /EmbeddedFile", &inner),
            b"4 0 obj <</S /J#61vaScript>> endobj",
        ]),
        b"<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY a 'b'>]><!-- a --><svg/>".to_vec(),
    ]
}

/// Numbers that parsers trip over, in each size.
fn odd_number(random: &mut Random) -> Vec<u8> {
    let number = [
        0,
        1,
        0x7f,
        0xff,
        0xffff,
        0x7fff_ffff,
        0xffff_fffe,
        0xffff_ffff,
        u64::MAX,
    ][random.below(9)];
    number.to_le_bytes()[..[1, 2, 4, 8][random.below(4)]].to_vec()
}

fn change(random: &mut Random, bytes: &mut Vec<u8>, others: &[Vec<u8>]) {
    let at = random.below(bytes.len());
    match random.below(8) {
        0 => bytes[at] = random.next() as u8,
        1 => bytes[at] ^= 1 << random.below(8),
        2 => {
            let odd = odd_number(random);
            let end = (at + odd.len()).min(bytes.len());
            bytes.splice(at..end, odd);
        }
        3 => bytes.truncate(at.max(1)),
        4 => {
            let end = (at + random.below(200)).min(bytes.len());
            let part = bytes[at..end].to_vec();
            let to = random.below(bytes.len());
            bytes.splice(to..to, part);
        }
        5 => {
            let end = (at + random.below(60)).min(bytes.len());
            bytes.drain(at..end);
        }
        6 => {
            let other = &others[random.below(others.len())];
            let start = random.below(other.len());
            let end = (start + random.below(400)).min(other.len());
            bytes.splice(at..at, other[start..end].iter().copied());
        }
        _ => {
            // What a record begins with, elsewhere.
            let marks: [&[u8]; 9] = [
                b"PK\x01\x02",
                b"PK\x03\x04",
                b"PK\x05\x06",
                b"PK\x06\x06",
                b"PK\x06\x07",
                b"\x1f\x8b\x08",
                b"/ObjStm stream\n",
                b"%PDF-",
                b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
            ];
            let mark = marks[random.below(marks.len())];
            bytes.splice(at..at, mark.iter().copied());
        }
    }
    if bytes.is_empty() {
        bytes.push(0);
    }
}

#[test]
fn a_hostile_file_gets_an_answer_and_soon() {
    let whole = whole();
    for file in &whole {
        let found = kinds::examine("a", file, None).found;
        assert!(
            !found.iter().any(|f| f.concern.code() == "damaged"),
            "{found:?}"
        );
    }
    let mut random = Random(from_environment("FEEDME_HOSTILE_SEED", 0x5eed).max(1));
    let mut slowest = Duration::ZERO;
    for _ in 0..from_environment("FEEDME_HOSTILE_ROUNDS", 20_000) {
        let mut bytes = whole[random.below(whole.len())].clone();
        for _ in 0..=random.below(6) {
            change(&mut random, &mut bytes, &whole);
        }
        // As the content of a gz it gets past the sum that would have stopped it.
        if random.below(8) == 0 {
            bytes = gz(&bytes);
        }
        let start = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| kinds::examine("a.zip", &bytes, None)));
        let shown = || URL_SAFE_NO_PAD.encode(&bytes);
        assert!(result.is_ok(), "it panics on {}", shown());
        let took = start.elapsed();
        assert!(took < Duration::from_secs(5), "{took:?} on {}", shown());
        slowest = slowest.max(took);
    }
    println!("the slowest took {slowest:?}");
}

#[test]
fn a_program_is_found_whatever_is_around_it() {
    let mut random = Random(0xf00d);
    for _ in 0..300 {
        let fill: Vec<u8> = (0..random.below(3000))
            .map(|_| random.next() as u8)
            .collect();
        let program = [exe(), fill.clone()].concat();
        let mut files: Vec<(&str, &[u8])> = vec![("a.txt", b"a"), ("b", &fill)];
        files.insert(random.below(3), ("c", &program));
        let packed = [
            zip(&files),
            tar(&files),
            gz(&tar(&files)),
            zip(&[("d.tgz", &gz(&tar(&files)))]),
        ];
        for bytes in packed {
            let found = kinds::examine("a", &bytes, None).found;
            assert!(
                found.iter().any(|f| f.concern.code() == "program"),
                "{found:?}"
            );
        }
    }
}
