//! What a file is, from its bytes: whoever sent it may be wrong, or may be lying. Slow work, so all of
//! it is done before any transaction.

use std::io::Cursor;
use std::sync::{Mutex, PoisonError};

use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};
use sha2::{Digest, Sha256};

use super::kinds::{self, Examined};
use super::metadata;
use super::rules::Finding;
use crate::{Error, Result};

/// The largest image, in pixels and on a side: a browser spends four bytes on each pixel, however
/// small the file.
const MAX_PIXELS: u64 = 50_000_000;
const MAX_SIDE: u32 = 30_000;

/// The most memory that decoding an image may take here. A larger one is shown without a thumbnail.
const MAX_MEMORY: u64 = 128 * 1024 * 1024;

/// The longest side of a thumbnail, for tiles of half that on dense screens.
const THUMBNAIL: u32 = 320;
/// An image that is this small, in both senses, is its own thumbnail.
pub const SMALL: u64 = 64 * 1024;

const NAME_MAX: usize = 200;

/// A file ready to be attached.
pub struct Upload {
    pub name: String,
    pub kind: &'static str,
    /// What there is to say against it, the worst first.
    pub found: Vec<Finding>,
    pub sha256: String,
    pub bytes: Vec<u8>,
    pub image: Option<Picture>,
    /// Whether the antivirus is still to see what was sent, which is not what is kept.
    pub(super) unseen: bool,
}

/// An image that can be shown.
pub struct Picture {
    /// As it is seen, after turning it.
    pub width: u32,
    pub height: u32,
    /// Its type and bytes. None for an image that is small, or too large to make one.
    pub thumbnail: Option<(&'static str, Vec<u8>)>,
}

impl Upload {
    /// Finds out what the file is, and takes what a photo tells of its place and time out of it.
    ///
    /// For what comes from outside, `attachments::receive`: with an antivirus, a photo made here is refused.
    pub fn new(name: &str, bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() {
            return Err(Error::invalid("file", "is empty"));
        }
        let name = clean_name(name);
        let (shown, bytes, image, unseen) = match open_image(&bytes)? {
            Some((format, clean, image)) => {
                let changed = clean != bytes;
                (Some(format.to_mime_type()), clean, Some(image), changed)
            }
            None => {
                let clean = kinds::cleaned(&bytes).and_then(|kind| metadata::clean(kind, &bytes));
                let changed = clean.as_ref().is_some_and(|clean| *clean != bytes);
                (None, clean.unwrap_or(bytes), None, changed)
            }
        };
        let Examined { kind, found } = examine(&name, &bytes, shown);
        Ok(Self {
            name,
            kind,
            found,
            sha256: hash(&bytes),
            bytes,
            image,
            unseen,
        })
    }
}

/// In hexadecimal.
pub(super) fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether it begins as one of the images that are changed before they are kept.
pub(super) fn is_image(bytes: &[u8]) -> bool {
    image_format(bytes).is_some() || kinds::cleaned(bytes).is_some()
}

/// What a file is, one at a time: it may have to be unpacked in memory.
pub(super) fn examine(name: &str, bytes: &[u8], shown: Option<&'static str>) -> Examined {
    let _one = one_at_a_time();
    kinds::examine(name, bytes, shown)
}

/// The type of an image that is shown, as `kinds` takes it.
pub(super) fn shown_type(kind: &str) -> Option<&'static str> {
    ImageFormat::from_mime_type(kind).map(|format| format.to_mime_type())
}

/// Characters that do not show, or that turn the text around to make one extension look like another.
pub(super) fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                     | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// A name for a file on anyone's disk: without folders, nor characters that are unseen. Never empty.
pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !is_unseen(*c)).collect();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if name.is_empty() || name.chars().all(|c| c == '.') {
        return "file".into();
    }
    let length = name.chars().count();
    if length <= NAME_MAX {
        return name.to_owned();
    }
    // The end says what it is.
    let start: String = name.chars().take(NAME_MAX - 21).collect();
    let end: String = name.chars().skip(length - 20).collect();
    format!("{start}…{end}")
}

/// One of the four formats that every browser shows and none runs.
fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::WebP),
        _ => None,
    }
}

/// The image without its metadata, and what there is to know about it. None if it is not one that
/// can be read to the end.
fn open_image(bytes: &[u8]) -> Result<Option<(ImageFormat, Vec<u8>, Picture)>> {
    let Some(format) = image_format(bytes) else {
        return Ok(None);
    };
    // Before a decoder sees it, which would make room for a row of up to four billion pixels.
    if let (ImageFormat::Png, Some(size)) = (format, bytes.get(16..24)) {
        let side = |at: usize| u32::from_be_bytes(size[at..at + 4].try_into().expect("four bytes"));
        check_size(side(0), side(4))?;
    }
    let Some(clean) = metadata::strip(format, bytes) else {
        return Ok(None);
    };
    let Some(mut decoder) = decoder(format, &clean) else {
        return Ok(None);
    };
    let (width, height) = decoder.dimensions();
    check_size(width, height)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => Picture {
            width: height,
            height: width,
            thumbnail: None,
        },
        _ => Picture {
            width,
            height,
            thumbnail: None,
        },
    };
    if memory(format, &clean, &decoder) <= MAX_MEMORY {
        let _one = one_at_a_time();
        let Ok(image) = DynamicImage::from_decoder(decoder) else {
            return Ok(None);
        };
        let small = width.max(height) <= THUMBNAIL && clean.len() as u64 <= SMALL;
        if !small {
            let image = shrink(image, THUMBNAIL, orientation);
            picture.thumbnail = Some(encode(&image)?);
        }
    } else {
        drop(decoder);
    }
    Ok(Some((format, clean, picture)))
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if u64::from(width) * u64::from(height) > MAX_PIXELS || width.max(height) > MAX_SIDE {
        return Err(Error::invalid(
            "file",
            format!(
                "this image is {width}x{height}: use at most {} megapixels, and {MAX_SIDE} pixels on \
                 a side",
                MAX_PIXELS / 1_000_000
            ),
        ));
    }
    Ok(())
}

fn decoder(format: ImageFormat, bytes: &[u8]) -> Option<impl ImageDecoder> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    // For what is allocated in one piece; `memory` counts all of it.
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    reader.into_decoder().ok()
}

/// About what decoding takes at its peak, from how each decoder works.
fn memory(format: ImageFormat, bytes: &[u8], decoder: &impl ImageDecoder) -> u64 {
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    match format {
        // A progressive one is put together from coefficients of two bytes.
        ImageFormat::Jpeg if bytes.windows(2).any(|pair| pair == b"\xff\xc2") => {
            decoder.total_bytes() * 3
        }
        ImageFormat::WebP | ImageFormat::Gif => pixels * 8,
        _ => decoder.total_bytes(),
    }
}

/// So that a few large images or archives at once do not take the server's memory. Images and archives take
/// turns with each other too.
fn one_at_a_time() -> impl Drop {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// At most `side` pixels on its longest side, and the right way up.
fn shrink(image: DynamicImage, side: u32, orientation: Orientation) -> DynamicImage {
    let mut image = if image.width().max(image.height()) > side {
        image.thumbnail(side, side)
    } else {
        image
    };
    image.apply_orientation(orientation);
    image
}

fn encode(image: &DynamicImage) -> Result<(&'static str, Vec<u8>)> {
    let see_through =
        image.color().has_alpha() && image.to_rgba8().pixels().any(|pixel| pixel.0[3] < 255);
    if see_through {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image.to_rgba8())
            .write_to(&mut bytes, ImageFormat::Png)
            .map_err(Error::internal)?;
        return Ok((ImageFormat::Png.to_mime_type(), bytes.into_inner()));
    }
    Ok((ImageFormat::Jpeg.to_mime_type(), jpeg(&image.to_rgb8())?))
}

fn jpeg(image: &RgbImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 80)
        .encode_image(image)
        .map_err(Error::internal)?;
    Ok(bytes)
}

/// The longest side of an image for a model, which would shrink a larger one itself.
const FOR_MODEL: u32 = 1568;
/// The most bytes of an image that goes to a model as it is.
const FOR_MODEL_BYTES: usize = 512 * 1024;

/// An attached image at a size that a model takes: its type and bytes. None if it is too large to be
/// decoded here.
pub fn for_model(bytes: Vec<u8>) -> Result<Option<(&'static str, Vec<u8>)>> {
    let unreadable = || Error::internal(anyhow::anyhow!("an attached image cannot be read"));
    let format = image_format(&bytes).ok_or_else(unreadable)?;
    let mut decoder = decoder(format, &bytes).ok_or_else(unreadable)?;
    let (width, height) = decoder.dimensions();
    if width.max(height) <= FOR_MODEL && bytes.len() <= FOR_MODEL_BYTES {
        drop(decoder);
        return Ok(Some((format.to_mime_type(), bytes)));
    }
    if memory(format, &bytes, &decoder) > MAX_MEMORY {
        return Ok(None);
    }
    let _one = one_at_a_time();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let image = DynamicImage::from_decoder(decoder).map_err(Error::internal)?;
    let image = shrink(image, FOR_MODEL, orientation).to_rgba8();
    // Over white, since JPEG has no transparency.
    let flat = RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, alpha] = image.get_pixel(x, y).0;
        let over = |c: u8| {
            ((u32::from(c) * u32::from(alpha) + 255 * (255 - u32::from(alpha))) / 255) as u8
        };
        image::Rgb([over(r), over(g), over(b)])
    });
    Ok(Some((ImageFormat::Jpeg.to_mime_type(), jpeg(&flat)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(image: &DynamicImage) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn names_are_safe_on_any_disk() {
        for (name, clean) in [
            ("shot.png", "shot.png"),
            (" Tela de login.png ", "Tela de login.png"),
            ("../../etc/passwd", "passwd"),
            ("C:\\Users\\ana\\a.png", "a.png"),
            ("a\0b\r\nc\u{1b}[2J.txt", "abc[2J.txt"),
            ("invoice\u{202e}gpj.exe", "invoicegpj.exe"),
            ("", "file"),
            ("..", "file"),
            ("a/", "file"),
            ("\n", "file"),
        ] {
            assert_eq!(clean_name(name), clean, "{name:?}");
        }
        let long = clean_name(&format!("{}.png", "é".repeat(500)));
        assert_eq!(long.chars().count(), NAME_MAX);
        assert!(long.ends_with(".png"));
    }

    #[test]
    fn the_type_comes_from_the_bytes() {
        let kind = |name: &str, bytes: &[u8]| {
            let upload = Upload::new(name, bytes.to_vec()).unwrap();
            (upload.kind, upload.image.is_some())
        };
        let image = png(&DynamicImage::new_rgb8(3, 2));
        assert_eq!(kind("a.html", &image), ("image/png", true));
        for (name, bytes, expected) in [
            (
                "a.png",
                &b"<html><script>alert(1)</script>"[..],
                "text/html",
            ),
            ("a.svg", b"<svg onload='alert(1)'/>", "image/svg+xml"),
            (
                "a.png",
                b"\x89PNG\r\n\x1a\n<script>",
                "application/octet-stream",
            ),
            ("a.gif", b"GIF89a=1;alert(1)", "text/plain"),
            ("a.jpg", b"\xff\xd8\xff\xe0", "application/octet-stream"),
            ("a.pdf", b"%PDF-1.7", "application/pdf"),
            // The start of an image, and then nothing.
            ("a.png", &image[..40], "application/octet-stream"),
        ] {
            assert_eq!(kind(name, bytes), (expected, false), "{bytes:?}");
        }
        assert!(Upload::new("a", Vec::new()).is_err());
    }

    #[test]
    fn a_huge_canvas_is_refused_before_it_is_decoded() {
        let mut bytes = png(&DynamicImage::new_rgb8(1, 1));
        for (width, height) in [(100_000u32, 100_000u32), (u32::MAX, 1), (10_000, 10_000)] {
            bytes[16..20].copy_from_slice(&width.to_be_bytes());
            bytes[20..24].copy_from_slice(&height.to_be_bytes());
            let error = Upload::new("a.png", bytes.clone()).err().unwrap();
            assert!(error.to_string().contains("megapixels"), "{error}");
        }
        // Within bounds, but there is not that much in the file.
        bytes[16..20].copy_from_slice(&5000u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&5000u32.to_be_bytes());
        assert!(Upload::new("a.png", bytes).unwrap().image.is_none());
        let mut gif = b"GIF89a\xff\xff\xff\xff\0\0\0".to_vec();
        gif.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3b");
        assert!(Upload::new("a.gif", gif).is_err());
    }

    #[test]
    fn thumbnails_are_small_and_the_right_way_up() {
        let picture = |image: &DynamicImage| {
            let upload = Upload::new("a", png(image)).unwrap();
            upload.image.unwrap()
        };
        assert!(
            picture(&DynamicImage::new_rgb8(300, 20))
                .thumbnail
                .is_none()
        );
        for (image, kind) in [
            (DynamicImage::new_rgb8(1000, 500), "image/jpeg"),
            (DynamicImage::new_rgba8(1000, 500), "image/png"),
        ] {
            let found = picture(&image);
            assert_eq!((found.width, found.height), (1000, 500));
            let (found, bytes) = found.thumbnail.unwrap();
            assert_eq!(found, kind);
            let small = image::load_from_memory(&bytes).unwrap();
            assert_eq!((small.width(), small.height()), (320, 160));
        }

        // A JPEG on its side.
        let flat = jpeg(&RgbImage::new(1000, 500)).unwrap();
        let mut turned = flat[..2].to_vec();
        turned.extend(b"\xff\xe1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
        turned.extend(&flat[2..]);
        let upload = Upload::new("a.jpg", turned).unwrap();
        let image = upload.image.unwrap();
        assert_eq!((image.width, image.height), (500, 1000));
        let small = image::load_from_memory(&image.thumbnail.unwrap().1).unwrap();
        assert_eq!((small.width(), small.height()), (160, 320));
    }

    #[test]
    fn a_model_gets_a_bounded_image() {
        let small = png(&DynamicImage::new_rgb8(30, 20));
        assert_eq!(
            for_model(small.clone()).unwrap(),
            Some(("image/png", small))
        );
        let large = png(&DynamicImage::new_rgba8(4000, 1000));
        let (kind, bytes) = for_model(large).unwrap().unwrap();
        assert_eq!(kind, "image/jpeg");
        let seen = image::load_from_memory(&bytes).unwrap();
        assert_eq!((seen.width(), seen.height()), (1568, 392));
        // What was transparent is white.
        assert!(seen.to_rgb8().get_pixel(9, 9).0.iter().all(|c| *c > 250));
    }
}
