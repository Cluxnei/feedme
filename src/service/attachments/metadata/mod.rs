//! Takes what a photo says about where, when and with what it was taken out of its file, without
//! touching the image: the pixels are copied as they are compressed. How the image is turned and its
//! colour profile stay, since it would look wrong without them.
//!
//! Each function walks its format's blocks, keeps those it knows to be needed and drops the rest,
//! along with whatever follows the image: phones put second photos and videos there. None if the
//! blocks do not hold together, which is then not an image to feedme.
//!
//! HEIC, AVIF and TIFF say where their parts are by the place in the file. There what goes is overwritten, and
//! nothing moves (`boxes`, `tiff`, `ranges`).

mod boxes;
mod ranges;
mod tiff;

use image::ImageFormat;

/// What happens to the metadata of the images that `kinds` knows, each of which has its line here: a test looks.
/// docs/api.md says the same.
pub const IMAGES: [(&str, Metadata); 13] = [
    ("image/png", Metadata::Removed),
    ("image/jpeg", Metadata::Removed),
    ("image/webp", Metadata::Removed),
    ("image/gif", Metadata::Removed),
    ("image/heic", Metadata::Removed),
    ("image/avif", Metadata::Removed),
    ("image/tiff", Metadata::Removed),
    // Text, which comes back byte for byte.
    ("image/svg+xml", Metadata::Kept),
    ("image/vnd.microsoft.icon", Metadata::Kept),
    ("image/bmp", Metadata::Kept),
    ("image/vnd.adobe.photoshop", Metadata::Kept),
    ("image/jxl", Metadata::Kept),
    ("image/jp2", Metadata::Kept),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metadata {
    Removed,
    Kept,
}

/// Whether `clean` is for this type of file. The images that are shown go through `strip`.
pub fn is_cleaned(kind: &str) -> bool {
    matches!(kind, "image/heic" | "image/avif" | "image/tiff")
}

/// A file of one of these types without its metadata, or none if that cannot be done without a doubt about the
/// image.
pub fn clean(kind: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    match kind {
        "image/heic" | "image/avif" => boxes::clean(bytes),
        "image/tiff" => tiff::clean(bytes),
        _ => None,
    }
}

pub(super) fn strip(format: ImageFormat, bytes: &[u8]) -> Option<Vec<u8>> {
    match format {
        ImageFormat::Jpeg => jpeg(bytes),
        ImageFormat::Png => png(bytes),
        ImageFormat::WebP => webp(bytes),
        ImageFormat::Gif => gif(bytes),
        _ => None,
    }
}

/// The whole of an EXIF block that only says how the image is turned.
fn exif(orientation: u8) -> [u8; 26] {
    let mut tiff = *b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\0\0\0\0\0\0\0\0";
    tiff[18] = orientation;
    tiff
}

/// How an EXIF block says the image is turned, if it is.
fn orientation(tiff: &[u8]) -> Option<u8> {
    let little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| -> Option<u16> {
        let bytes = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let bytes = tiff.get(4..8)?.try_into().ok()?;
    let directory = if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    } as usize;
    let entry = |n: usize| directory.checked_add(2 + n * 12);
    let entries = usize::from(short(directory)?);
    let entry = (0..entries)
        .map_while(entry)
        .find(|at| short(*at) == Some(0x0112))?;
    let value = short(entry.checked_add(8)?)?;
    u8::try_from(value)
        .ok()
        .filter(|value| (2..=8).contains(value))
}

fn jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = bytes
        .strip_prefix(b"\xff\xd8")
        .map(|_| b"\xff\xd8".to_vec())?;
    out.reserve(bytes.len());
    let (mut at, mut turned, mut exif_at) = (2, None, 2);
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        while *bytes.get(at)? == 0xff {
            at += 1;
        }
        let marker = bytes[at];
        at += 1;
        match marker {
            0xd9 => break,
            0x01 | 0xd0..=0xd7 => {
                out.extend([0xff, marker]);
                continue;
            }
            0x00 | 0xd8 => return None,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let segment = bytes.get(at..at + length).filter(|_| length >= 2)?;
        at += length;
        let data = &segment[2..];
        let kept = match marker {
            0xe0 => data.starts_with(b"JFIF\0"),
            0xe2 => data.starts_with(b"ICC_PROFILE\0"),
            0xee => data.starts_with(b"Adobe"),
            0xe1 => {
                turned = turned.or(data.strip_prefix(b"Exif\0\0").and_then(orientation));
                false
            }
            0xe3..=0xef | 0xfe => false,
            _ => true,
        };
        if kept {
            out.extend([0xff, marker]);
            out.extend(segment);
        }
        if marker == 0xe0 && kept {
            exif_at = out.len();
        }
        if marker == 0xda {
            // The compressed image, up to a marker that is not part of it.
            let start = at;
            while !(*bytes.get(at)? == 0xff && !matches!(*bytes.get(at + 1)?, 0x00 | 0xd0..=0xd7)) {
                at += 1;
            }
            out.extend(&bytes[start..at]);
        }
    }
    out.extend(b"\xff\xd9");
    if let Some(turned) = turned {
        let block = [&b"\xff\xe1\0\x22Exif\0\0"[..], &exif(turned)].concat();
        out.splice(exif_at..exif_at, block);
    }
    Some(out)
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    // What changes how the image looks, animation included.
    const KEPT: [&[u8]; 11] = [
        b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"sBIT", b"bKGD", b"acTL", b"fcTL",
        b"fdAT",
    ];
    let mut out = bytes.strip_prefix(PNG).map(|_| PNG.to_vec())?;
    out.reserve(bytes.len());
    let (mut at, mut turned, mut exif_at) = (PNG.len(), None, 0);
    loop {
        let length = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let chunk = bytes.get(at..at.checked_add(length)?.checked_add(12)?)?;
        at += chunk.len();
        let kind = &chunk[4..8];
        if kind == b"eXIf" {
            turned = turned.or(orientation(&chunk[8..8 + length]));
        } else if kind[0].is_ascii_uppercase() || KEPT.contains(&kind) {
            out.extend(chunk);
        }
        if exif_at == 0 {
            exif_at = out.len();
        }
        if kind == b"IEND" {
            break;
        }
    }
    if let Some(turned) = turned {
        let body = [&b"eXIf"[..], &exif(turned)].concat();
        let mut chunk = 26u32.to_be_bytes().to_vec();
        chunk.extend(&body);
        chunk.extend(crc32(&body).to_be_bytes());
        out.splice(exif_at..exif_at, chunk);
    }
    Some(out)
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

fn webp(bytes: &[u8]) -> Option<Vec<u8>> {
    const KEPT: [&[u8]; 7] = [
        b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP",
    ];
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WEBP" {
        return None;
    }
    let end = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    let bytes = bytes.get(..end.checked_add(8)?)?;
    let mut out = bytes.get(..12)?.to_vec();
    let (mut at, mut turned) = (12, None);
    while at < bytes.len() {
        let length = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let data = bytes.get(at + 8..(at + 8).checked_add(length)?)?;
        let kind = &bytes[at..at + 4];
        if kind == b"EXIF" {
            turned = turned.or(orientation(data.strip_prefix(b"Exif\0\0").unwrap_or(data)));
        } else if KEPT.contains(&kind) {
            out.extend(&bytes[at..at + 8]);
            out.extend(data);
            out.resize(out.len() + length % 2, 0);
        }
        at += 8 + length + length % 2;
    }
    // Only the extended form has metadata, and says in its flags which.
    if out.get(12..16)? == b"VP8X" {
        let flags = out.get_mut(20)?;
        *flags &= !0x0c;
        if let Some(turned) = turned {
            *flags |= 0x08;
            out.extend(b"EXIF\x1a\0\0\0");
            out.extend(exif(turned));
        }
    }
    let size = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

fn gif(bytes: &[u8]) -> Option<Vec<u8>> {
    fn table(flags: u8) -> usize {
        if flags & 0x80 == 0 {
            0
        } else {
            3 << ((flags & 7) + 1)
        }
    }
    // Where the blocks of data that start here end.
    let blocks = |mut at: usize| loop {
        let length = usize::from(*bytes.get(at)?);
        at += 1 + length;
        if length == 0 {
            return Some(at);
        }
    };
    let mut at = 13 + table(*bytes.get(10)?);
    let mut out = bytes.get(..at)?.to_vec();
    out.reserve(bytes.len());
    loop {
        // Not all end as they should, and every browser shows those too.
        let kind = bytes.get(at).copied().unwrap_or(0x3b);
        let (end, kept) = match kind {
            0x3b => break,
            0x2c => (blocks(at + 11 + table(*bytes.get(at + 9)?))?, true),
            0x21 => {
                let kept = match *bytes.get(at + 1)? {
                    0xff => {
                        let name = bytes.get(at + 3..at + 14)?;
                        name == b"NETSCAPE2.0" || name == b"ANIMEXTS1.0"
                    }
                    0xfe => false,
                    _ => true,
                };
                (blocks(at + 2)?, kept)
            }
            _ => return None,
        };
        if kept {
            out.extend(bytes.get(at..end)?);
        }
        at = end;
    }
    out.push(0x3b);
    Some(out)
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
    use std::io::Cursor;

    use super::*;

    const PLACE: &[u8] = b"GPS 23.5505S 46.6333W";

    /// An EXIF block that says how the image is turned, and where it was taken.
    fn exif_with_place(orientation: u8) -> Vec<u8> {
        let mut tiff = b"MM\0*\0\0\0\x08\0\x02".to_vec();
        tiff.extend(b"\x01\x0e\0\x02\0\0\0\x15\0\0\0\x26");
        tiff.extend([1, 0x12, 0, 3, 0, 0, 0, 1, 0, orientation, 0, 0]);
        tiff.extend([0; 4]);
        tiff.extend(PLACE);
        tiff
    }

    fn image(format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let image = DynamicImage::new_rgb8(4, 2);
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let body = [kind, data].concat();
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], &body, &crc32(&body).to_be_bytes()].concat()
    }

    fn has_place(bytes: &[u8]) -> bool {
        bytes.windows(PLACE.len()).any(|part| part == PLACE)
    }

    /// Strips, and checks that the place is gone and the image still is the same, turned the same.
    fn check(format: ImageFormat, bytes: &[u8], turned: Orientation) {
        assert!(has_place(bytes));
        let clean = strip(format, bytes).unwrap();
        assert!(!has_place(&clean), "{format:?}");
        let open = |bytes: Vec<u8>| {
            let mut reader = ImageReader::new(Cursor::new(bytes));
            reader.set_format(format);
            let mut decoder = reader.into_decoder().unwrap();
            let turned = decoder.orientation().unwrap();
            (DynamicImage::from_decoder(decoder).unwrap(), turned)
        };
        let (before, after) = (open(bytes.to_vec()), open(clean.clone()));
        assert_eq!(before.0, after.0, "{format:?}");
        assert_eq!(after.1, turned, "{format:?}");
        assert_eq!(strip(format, &clean).unwrap(), clean, "{format:?}");
    }

    #[test]
    fn a_photo_forgets_where_it_was_taken_but_not_how_it_is_turned() {
        for (value, turned) in [(1, Orientation::NoTransforms), (6, Orientation::Rotate90)] {
            let exif = exif_with_place(value);

            let plain = image(ImageFormat::Jpeg);
            let block = [b"Exif\0\0", &exif[..]].concat();
            let length = (block.len() as u16 + 2).to_be_bytes();
            let photo = [
                b"\xff\xd8\xff\xe1",
                &length[..],
                &block,
                b"\xff\xfe\0\x17",
                PLACE,
                &plain[2..],
                // A second photo after the first, with a place of its own.
                &plain[..2],
                PLACE,
            ];
            check(ImageFormat::Jpeg, &photo.concat(), turned);

            let plain = image(ImageFormat::Png);
            let photo = [
                &plain[..33],
                &chunk(b"eXIf", &exif),
                &chunk(b"tEXt", PLACE),
                &plain[33..],
                PLACE,
            ];
            check(ImageFormat::Png, &photo.concat(), turned);

            let plain = image(ImageFormat::WebP);
            let mut photo = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x0c\0\0\0\x03\0\0\x01\0\0".to_vec();
            photo.extend(&plain[12..]);
            photo.extend(b"EXIF");
            photo.extend((exif.len() as u32).to_le_bytes());
            photo.extend(&exif);
            photo.resize(photo.len() + exif.len() % 2, 0);
            photo.extend(b"XMP \x15\0\0\0");
            photo.extend(PLACE);
            photo.push(0);
            let size = (photo.len() as u32 - 8).to_le_bytes();
            photo[4..8].copy_from_slice(&size);
            check(ImageFormat::WebP, &photo, turned);
        }

        let plain = image(ImageFormat::Gif);
        let end = plain.len() - 1;
        let photo = [&plain[..end], b"\x21\xfe\x15", PLACE, b"\0\x3b", PLACE].concat();
        check(ImageFormat::Gif, &photo, Orientation::NoTransforms);
    }

    #[test]
    fn broken_files_are_refused_and_never_panic() {
        for format in [
            ImageFormat::Jpeg,
            ImageFormat::Png,
            ImageFormat::WebP,
            ImageFormat::Gif,
        ] {
            let whole = image(format);
            for end in 0..whole.len() {
                strip(format, &whole[..end]);
            }
            for at in 0..whole.len() {
                for value in [0, 0x7f, 0xff] {
                    let mut bytes = whole.clone();
                    bytes[at] = value;
                    strip(format, &bytes);
                }
            }
            assert!(strip(format, b"").is_none());
            assert!(strip(format, b"<html>").is_none());
        }
    }
}
