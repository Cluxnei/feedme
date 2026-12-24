//! The parsers read what an attacker wrote. Whatever it is, they answer, soon, and never let through a program
//! that they were shown plainly. The rounds are the same in every run; FEEDME_HOSTILE_ROUNDS=1000000 looks
//! further than CI does, and FEEDME_HOSTILE_SEED=N somewhere else.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use feedme::service::attachments::{Upload, kinds, metadata};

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
        heic(b"heic", b"hvc1"),
        tiff(false),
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
            let marks: [&[u8]; 9 + 6] = [
                b"PK\x01\x02",
                b"PK\x03\x04",
                b"PK\x05\x06",
                b"PK\x06\x06",
                b"PK\x06\x07",
                b"\x1f\x8b\x08",
                b"/ObjStm stream\n",
                b"%PDF-",
                b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
                b"\0\0\0\0mdat",
                b"\0\0\0\x08free",
                b"\0\0\0\x01meta\0\0\0\0\0\0\0\x20",
                b"\x4a\x01\x04\0\xff\xff\xff\xff\x08\0\0\0",
                b"\x11\x01\x04\0\x02\0\0\0\x08\0\0\0",
                b"\xff\xd8\xff\xe1\0\x02",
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

/// Whatever is said of the places in a photo, what is kept is no longer than what came, and says no more.
#[test]
fn a_hostile_photo_gets_an_answer_and_soon() {
    let whole = [
        heic(b"heic", b"hvc1"),
        // Its images are whole ones, which are looked into.
        heic(b"heic", b"jpeg"),
        heic(b"avif", b"av01"),
        sequence(),
        tiff(true),
        tiff(false),
    ];
    let mut random = Random(from_environment("FEEDME_HOSTILE_SEED", 0xf070).max(1));
    let (mut slowest, mut cleaned) = (Duration::ZERO, 0);
    let rounds = from_environment("FEEDME_HOSTILE_ROUNDS", 40_000);
    for _ in 0..rounds {
        let mut bytes = whole[random.below(whole.len())].clone();
        for _ in 0..=random.below(3) {
            change(&mut random, &mut bytes, &whole);
        }
        let start = Instant::now();
        let clean =
            |bytes: &[u8]| ["image/heic", "image/tiff"].map(|kind| metadata::clean(kind, bytes));
        let result = catch_unwind(AssertUnwindSafe(|| {
            for once in clean(&bytes).into_iter().flatten() {
                assert!(once.len() <= bytes.len() + 4);
                let twice = clean(&once).into_iter().flatten().next();
                assert!(
                    twice.is_some_and(|twice| twice == once),
                    "not the same again"
                );
                cleaned += 1;
            }
        }));
        let shown = || URL_SAFE_NO_PAD.encode(&bytes);
        assert!(result.is_ok(), "it goes wrong on {}", shown());
        let took = start.elapsed();
        assert!(took < Duration::from_secs(5), "{took:?} on {}", shown());
        slowest = slowest.max(took);
    }
    // Most would say little if all were refused at the first box.
    assert!(cleaned > rounds / 20, "only {cleaned} were cleaned");
    println!("{cleaned} were cleaned, and the slowest took {slowest:?}");
}

/// As large as they come, and made of what costs the most: each says to be, or to have, all of the file.
#[test]
fn a_large_hostile_photo_gets_an_answer_and_soon() {
    const SIZE: usize = 10 * 1024 * 1024;
    let mut files = Vec::new();
    // Directories that lie over each other, all as long as they can be.
    let mut over = b"II*\0\x08\0\0\0".to_vec();
    over.resize(SIZE, 0xff);
    files.push(over);
    // One after the other, and each strip the whole file.
    let mut row = Tiff::new(true);
    let all = row.long(SIZE);
    while row.bytes.len() < SIZE {
        let entries = vec![(273, 4, vec![0; 4]), (279, 4, all.clone())];
        row = row.directory(entries);
    }
    row.bytes.truncate(SIZE);
    files.push(row.bytes);
    // One with a million strips.
    let mut strips = Tiff::new(true);
    let places = 40u32.to_le_bytes().repeat(SIZE / 8 - 100);
    let entries = vec![
        (259, 3, vec![7, 0]),
        (273, 4, places.clone()),
        (279, 4, places),
    ];
    strips = strips.directory(entries);
    files.push(strips.bytes);
    // Boxes as small as they can be, at the top and in the list of properties.
    let head = atom(b"ftyp", &[b"heic\0\0\0\0heic"]);
    let small = b"\0\0\0\x08free".repeat(SIZE / 8);
    files.push([&head[..], &small].concat());
    files.push([&head[..], &atom(b"meta", &[&[0; 4], &small])].concat());
    // Items that all have all of the file.
    let photo = heic(b"heic", b"jpeg");
    let at = photo.windows(4).position(|part| part == b"mdat").unwrap() + 4;
    let mut wide = photo[..at].to_vec();
    wide.resize(SIZE, 0xff);
    wide[at - 8..at - 4].copy_from_slice(&((SIZE - at + 8) as u32).to_be_bytes());
    let places = photo.windows(4).position(|part| part == b"iloc").unwrap() + 12;
    for item in 0..5 {
        let place = places + item * 16 + 8;
        wide[place..place + 4].copy_from_slice(&(at as u32).to_be_bytes());
        wide[place + 4..place + 8].copy_from_slice(&((SIZE - at) as u32).to_be_bytes());
    }
    files.push(wide);
    for (n, file) in files.into_iter().enumerate() {
        let start = Instant::now();
        let kind = Upload::new("a", file).unwrap().kind;
        let took = start.elapsed();
        println!("{n}: {kind} after {took:?}");
        assert!(took < Duration::from_secs(5), "{n}: {took:?}");
    }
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
