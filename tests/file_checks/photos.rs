//! What a photo tells of its place, its author and its camera does not get in, whatever kind of file it is.

use std::collections::BTreeSet;

use feedme::service::attachments::Upload;
use feedme::service::attachments::metadata::{IMAGES, Metadata};
use image::ImageFormat;

use crate::samples::*;

fn has(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|there| there == part)
}

/// What is kept of a file, which the second time is all of it.
fn kept(bytes: &[u8], kind: &str) -> Vec<u8> {
    let upload = Upload::new("a", bytes.to_vec()).unwrap();
    // An SVG is marked, as what can hold a script.
    let marks = usize::from(kind == "image/svg+xml");
    assert_eq!((upload.kind, upload.found.len()), (kind, marks));
    let again = Upload::new("a", upload.bytes.clone()).unwrap();
    assert_eq!(again.kind, kind);
    assert!(again.bytes == upload.bytes, "{kind} changes again");
    upload.bytes
}

/// Nothing is moved, and nothing else is changed than what is said to be gone.
fn is_in_place(before: &[u8], after: &[u8], part: &[u8]) {
    let at = |bytes: &[u8]| bytes.windows(part.len()).position(|there| there == part);
    let place = at(before);
    assert!(place.is_some());
    assert_eq!(place, at(after), "{}", String::from_utf8_lossy(part));
}

/// One of each type, with a place in it.
fn sample(kind: &str) -> Vec<u8> {
    let png = |before_end: &[u8]| {
        let plain = image_as(ImageFormat::Png);
        let end = plain.len() - 12;
        [&plain[..end], before_end, &plain[end..]].concat()
    };
    let text = |kind: &[u8]| {
        let mut sum = flate2::Crc::new();
        let body = [kind, PLACE].concat();
        sum.update(&body);
        let length = (PLACE.len() as u32).to_be_bytes();
        [&length[..], &body, &sum.sum().to_be_bytes()].concat()
    };
    match kind {
        "image/png" => png(&text(b"tEXt")),
        "image/jpeg" => jpeg_with_place(),
        "image/webp" => {
            let mut bytes = image_as(ImageFormat::WebP);
            bytes.extend(b"XMP \x15\0\0\0");
            bytes.extend(PLACE);
            bytes.push(0);
            let size = (bytes.len() as u32 - 8).to_le_bytes();
            bytes[4..8].copy_from_slice(&size);
            bytes
        }
        "image/gif" => {
            let plain = image_as(ImageFormat::Gif);
            [&plain[..plain.len() - 1], b"\x21\xfe\x15", PLACE, b"\0\x3b"].concat()
        }
        "image/heic" => heic(b"heic", b"hvc1"),
        "image/avif" => heic(b"avif", b"av01"),
        "image/tiff" => tiff(true),
        "image/svg+xml" => [b"<svg><metadata>", PLACE, b"</metadata></svg>"].concat(),
        "image/vnd.microsoft.icon" => [
            b"\0\0\x01\0\x01\0\x04\x02\0\0\x01\0\x20\0\0\0\0\0\x16\0\0\0",
            &png(&text(b"tEXt"))[..],
        ]
        .concat(),
        "image/bmp" => [b"BM\x46\0\0\0\0\0\0\0\x36", PLACE].concat(),
        "image/vnd.adobe.photoshop" => [b"8BPS\0\x01\0\0\0\0\0\0", PLACE].concat(),
        "image/jxl" => [
            &atom(b"JXL ", &[b"\r\n\x87\n"]),
            &atom(b"xml ", &[PLACE])[..],
        ]
        .concat(),
        "image/jp2" => [
            &atom(b"jP  ", &[b"\r\n\x87\n"]),
            &atom(b"xml ", &[PLACE])[..],
        ]
        .concat(),
        _ => panic!("{kind} is new: make one with a place in it"),
    }
}

#[test]
fn each_type_of_image_loses_its_metadata_or_the_documentation_says_that_it_does_not() {
    let sources = [
        include_str!("../../src/service/attachments/kinds.rs"),
        include_str!("../../src/service/attachments/archives.rs"),
        include_str!("../../src/service/attachments/compound.rs"),
        include_str!("../../src/service/attachments/pdf.rs"),
    ];
    let mut known: BTreeSet<&str> = [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::WebP,
        ImageFormat::Gif,
    ]
    .iter()
    .map(ImageFormat::to_mime_type)
    .collect();
    for source in sources {
        let types = source.split("\"image/").skip(1);
        let types = types.map(|rest| rest.split('"').next().unwrap());
        // `starts_with("image/")` is of no type.
        known.extend(types.filter(|name| !name.is_empty()).map(|name| {
            let whole = IMAGES
                .iter()
                .find(|(kind, _)| kind.strip_prefix("image/") == Some(name));
            whole
                .unwrap_or_else(|| panic!("image/{name} has no line in metadata::IMAGES"))
                .0
        }));
    }
    let answered: BTreeSet<&str> = IMAGES.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(known, answered);

    let documented = include_str!("../../docs/api.md");
    let said = documented
        .split("**Images lose their metadata**")
        .nth(1)
        .unwrap();
    let said = said.split("\n- **").next().unwrap();
    let (removed, stays) = said.split_once("Not these").unwrap();
    for (kind, answer) in IMAGES {
        let bytes = sample(kind);
        assert!(has(&bytes, PLACE));
        let stripped = !has(&kept(&bytes, kind), PLACE);
        assert_eq!(stripped, answer == Metadata::Removed, "{kind}");
        let name = format!("`{kind}`");
        let place = if stripped { removed } else { stays };
        assert!(
            place.contains(&name),
            "docs/api.md does not say it of {kind}"
        );
    }
}

#[test]
fn a_heic_or_avif_keeps_its_images_and_what_is_said_of_them() {
    for (brand, coded, kind) in [
        (b"heic", b"hvc1", "image/heic"),
        (b"mif1", b"hvc1", "image/heic"),
        (b"avif", b"av01", "image/avif"),
    ] {
        let bytes = heic(brand, coded);
        let clean = kept(&bytes, kind);
        assert!(!has(&clean, PLACE) && !has(&clean, b"SEFT"));
        assert_eq!(bytes.len() - clean.len(), 8 + PLACE.len());
        for part in PARTS {
            is_in_place(&bytes, &clean, part);
        }
        is_in_place(&bytes, &clean, &[LEFT_EYE, b"where"].concat());
        // The orientation, the colours, and what is of what.
        for part in [
            &b"\x09irot\x01"[..],
            b"\x09imir\x01",
            b"colrnclx\0\x01\0\x0d\0\x06\x80",
            b"auxC\0\0\0\0urn:mpeg:hevc:2015:auxid:2\0",
            b"thmb\0\x02\0\x01\0\x01",
            b"auxl\0\x03\0\x01\0\x01",
            b"cdsc\0\x04\0\x01\0\x01",
            b"ipma\0\0\0\0\0\0\0\x03\0\x01\x05\x81\x02\x83\x84\x05",
        ] {
            is_in_place(&bytes, &clean, part);
        }
        // Empty, and yet what readers expect: a block that says how it is turned, and a document.
        assert!(has(
            &clean,
            b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0"
        ));
        assert!(has(&clean, b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/> "));
        assert!(has(&clean, b"application/rdf+xml\0"));
    }
    // Not known by its first brand, but by the others.
    let mut bytes = heic(b"heic", b"hvc1");
    bytes[8..12].copy_from_slice(b"new1");
    assert!(!has(&kept(&bytes, "image/heic"), PLACE));
}

#[test]
fn a_sequence_keeps_its_images_and_not_where_the_camera_went() {
    let bytes = sequence();
    assert!(has(&bytes, b"whenwhen"));
    let clean = kept(&bytes, "image/avif");
    assert_eq!(bytes.len(), clean.len());
    assert!(!has(&clean, PLACE) && !has(&clean, b"when"));
    for part in PARTS {
        is_in_place(&bytes, &clean, part);
    }
}

#[test]
fn a_thumbnail_in_a_tiff_loses_its_metadata_whatever_its_compression() {
    for little in [true, false] {
        for compression in [None, Some(1), Some(32773)] {
            let mut tiff = Tiff::new(little);
            let strip = tiff.put(&[1; 32]);
            let length = tiff.long(32);
            let (width, height, bits) = (tiff.short(8), tiff.short(4), tiff.short(8));
            let mut tiff = tiff.directory(vec![
                (256, 3, width),
                (257, 3, height),
                (258, 3, bits),
                (273, 4, strip),
                (279, 4, length),
            ]);
            let small = jpeg_with_place();
            let at = tiff.put(&small);
            let length = tiff.long(small.len());
            let mut entries = vec![(513, 4, at), (514, 4, length)];
            if let Some(value) = compression {
                entries.insert(0, (259, 3, tiff.short(value)));
            }
            let bytes = tiff.directory(entries).bytes;
            assert!(has(&bytes, PLACE));
            let clean = kept(&bytes, "image/tiff");
            assert!(!has(&clean, PLACE), "{little} {compression:?}");
            is_in_place(&bytes, &clean, &[1; 32]);
            // What the thumbnail shows stays.
            let shown = |bytes: &[u8]| {
                let start = bytes.windows(2).position(|two| two == b"\xff\xd8").unwrap();
                image::load_from_memory_with_format(&bytes[start..], ImageFormat::Jpeg)
                    .unwrap()
                    .into_bytes()
            };
            assert_eq!(shown(&bytes), shown(&clean));
        }
    }
}

#[test]
fn a_tiff_keeps_its_strips_its_colours_and_how_it_is_turned() {
    for little in [true, false] {
        let bytes = tiff(little);
        let clean = kept(&bytes, "image/tiff");
        assert!(!has(&clean, PLACE) && !has(&clean, b"<x>"));
        for part in [&[1; 32][..], &[2; 32], b"<colours>"] {
            is_in_place(&bytes, &clean, part);
        }
        let short = |n: u16| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let long = |n: u32| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let turned = [&short(274)[..], &short(3), &long(1), &short(6), &[0, 0]].concat();
        assert!(has(&clean, &turned));
        for tag in [270, 315, 700, 33723, 34665, 34853, 305] {
            let entry = [short(tag), short(2)].concat();
            let other = [short(tag), short(4)].concat();
            assert!(!has(&clean, &entry) && !has(&clean, &other), "{tag}");
        }
    }
}

/// As a broken JPEG or PNG, which is no image to feedme either: it is kept as it came, and marked.
#[test]
fn one_that_cannot_be_cleaned_is_of_no_known_type() {
    let strange = |bytes: Vec<u8>| {
        let upload = Upload::new("a", bytes.clone()).unwrap();
        let found: Vec<&str> = upload.found.iter().map(|f| f.concern.code()).collect();
        assert_eq!(
            (upload.kind, found),
            ("application/octet-stream", vec!["unknown_type"])
        );
        assert!(upload.bytes == bytes);
    };
    let change = |bytes: &[u8], from: &[u8], to: &[u8]| {
        let at = bytes
            .windows(from.len())
            .position(|part| part == from)
            .unwrap();
        let mut bytes = bytes.to_vec();
        bytes[at..at + to.len()].copy_from_slice(to);
        bytes
    };
    let photo = heic(b"heic", b"hvc1");
    strange(photo[..40].to_vec());
    // Cut in the middle of the images.
    strange(photo[..photo.len() - 110].to_vec());
    // An image of a kind that is not known, and a property without which it is not shown right.
    strange(heic(b"heic", b"new1"));
    strange(change(&photo, b"imir", b"new1"));
    // The metadata is said to be where the image is.
    let places = photo.windows(4).position(|part| part == b"iloc").unwrap() + 12;
    let mut same = photo.clone();
    same.copy_within(places + 8..places + 12, places + 3 * 16 + 8);
    strange(same);

    let scan = tiff(true);
    strange(scan[..scan.len() - 60].to_vec());
    strange(b"II*\0\x08\0\0\0".to_vec());
    // A directory that comes after itself is read once.
    let first = u32::from_le_bytes(scan[4..8].try_into().unwrap()) as usize;
    let next = first + 2 + 16 * 12;
    let mut round = scan.clone();
    round.copy_within(4..8, next);
    assert!(!has(&Upload::new("a", round).unwrap().bytes, PLACE));
    // Strips that say to be shorter than they are, and the raw image of a camera.
    let length = [32u32.to_le_bytes(), 32u32.to_le_bytes()].concat();
    strange(change(&scan, &length, &[8]));
    let grey = [&262u16.to_le_bytes()[..], b"\x03\0\x01\0\0\0"].concat();
    let raw = [&grey[..], &32803u16.to_le_bytes()].concat();
    strange(change(&scan, &grey, &raw));
}
