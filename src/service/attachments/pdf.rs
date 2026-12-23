//! What a PDF does besides being read: names in it that say so, wherever they are written, and those that
//! are in its compressed lists of objects.

use std::io::Read;

use flate2::read::ZlibDecoder;

use super::archives::{Look, Stop};
use super::rules::{Concern, Finding};

/// Between a dictionary's start and its stream there are a few hundred bytes.
const DICTIONARY: usize = 4096;

fn find(bytes: &[u8], word: &[u8]) -> Option<usize> {
    bytes.windows(word.len()).position(|part| part == word)
}

/// The name that starts at this slash, with what `#4a` stands for, if it is no longer than the ones looked for.
fn name(bytes: &[u8]) -> Vec<u8> {
    let mut name = Vec::new();
    let mut at = 1;
    while let Some(&byte) = bytes.get(at) {
        if byte <= b' ' || b"()<>[]{}/%".contains(&byte) || name.len() > 16 {
            break;
        }
        let hex = bytes.get(at + 1..at + 3).filter(|_| byte == b'#');
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                name.push(byte);
                at += 3;
            }
            None => {
                name.push(byte);
                at += 1;
            }
        }
    }
    name
}

/// Whether this slash is inside of a text, as that of a link: `(https://example.com/Launch)`. Only if the text
/// opens right before the word that it is in: whatever is between the two is then in it as well.
fn is_in_text(bytes: &[u8], at: usize) -> bool {
    let before = &bytes[at.saturating_sub(DICTIONARY)..at];
    let ends = |byte: &u8| *byte <= b' ' || b"()<>[]{}%".contains(byte);
    before.iter().rfind(|byte| ends(byte)) == Some(&b'(')
}

/// The bytes of the stream whose dictionary is here, to the end of the file: whoever reads it knows where it ends.
fn stream(bytes: &[u8]) -> Option<&[u8]> {
    let near = &bytes[..bytes.len().min(DICTIONARY)];
    let start = find(near, b"stream")? + 6;
    let rest = &bytes[start..];
    let rest = rest.strip_prefix(b"\r").unwrap_or(rest);
    Some(rest.strip_prefix(b"\n").unwrap_or(rest))
}

pub(super) fn read(bytes: &[u8], look: &mut Look, depth: usize) -> Result<(), Stop> {
    scan(bytes, look, depth, true)
}

fn scan(bytes: &[u8], look: &mut Look, depth: usize, streams: bool) -> Result<(), Stop> {
    // Streams that were read, so that many names before one do not have it read as many times.
    let mut read = 0;
    for (at, _) in bytes.iter().enumerate().filter(|(_, b)| **b == b'/') {
        match name(&bytes[at..]).as_slice() {
            b"JavaScript" if !look.has(Concern::PdfScripts) && !is_in_text(bytes, at) => {
                look.add(Finding::new(Concern::PdfScripts));
            }
            b"Launch" if !look.has(Concern::Launch) && !is_in_text(bytes, at) => {
                look.add(Finding::new(Concern::Launch));
            }
            b"Encrypt" => look.add(Finding::new(Concern::PdfPassword)),
            b"EmbeddedFiles" => look.add(Finding::new(Concern::Embedded)),
            b"EmbeddedFile" => {
                look.add(Finding::new(Concern::Embedded));
                look.count()?;
                let Some(stream) = stream(&bytes[at..]).filter(|_| streams) else {
                    continue;
                };
                let start = bytes.len() - stream.len();
                if start <= read {
                    continue;
                }
                read = start;
                // Its name is somewhere else in the PDF.
                if stream.first().is_some_and(|byte| byte & 0x0f == 8) {
                    look.inside("embedded file", ZlibDecoder::new(stream), depth)?;
                } else {
                    let end = find(stream, b"endstream").unwrap_or(stream.len());
                    read = start + end;
                    look.inside("embedded file", &stream[..end], depth)?;
                }
            }
            b"ObjStm" => {
                look.count()?;
                let Some(stream) = stream(&bytes[at..]).filter(|_| streams) else {
                    continue;
                };
                let start = bytes.len() - stream.len();
                if start <= read {
                    continue;
                }
                read = start;
                let mut objects = Vec::new();
                let most = look.free_memory();
                // One that is damaged, or has a password, is read as far as it goes: so do those who open it.
                let _ = ZlibDecoder::new(stream)
                    .take(most as u64 + 1)
                    .read_to_end(&mut objects);
                look.unpacked(objects.len() as u64)?;
                if objects.len() > most {
                    return Err(look.too_much());
                }
                scan(&objects, look, depth, false)?;
            }
            _ => {}
        }
    }
    Ok(())
}
