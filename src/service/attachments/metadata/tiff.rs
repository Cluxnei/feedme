//! TIFF: directories of tags, each with its value or the place of it, which may be anywhere in the file.
//!
//! What the image is made of is copied to where it was, and all else is blank: so nothing has to be known about
//! what cameras and programs add, nor about where they put it. The directories get shorter, in their place.

use std::collections::HashSet;
use std::ops::Range;

use super::ranges::{MANY, Merged, Ranges, clean_jpegs};

/// Tags that change how the image looks, or how it is read. The names are those of the specification.
const KEPT: &[u16] = &[
    254, 255, // NewSubfileType, SubfileType
    256, 257, 258, 259, // ImageWidth, ImageLength, BitsPerSample, Compression
    262, 263, 264, 265,
    266, // PhotometricInterpretation, Threshholding, CellWidth, CellLength, FillOrder
    273, 274, 277, 278,
    279, // StripOffsets, Orientation, SamplesPerPixel, RowsPerStrip, StripByteCounts
    280, 281, // MinSampleValue, MaxSampleValue
    282, 283, 284, // XResolution, YResolution, PlanarConfiguration
    286, 287, // XPosition, YPosition, on the page
    290, 291, 292, 293, // GrayResponseUnit, GrayResponseCurve, T4Options, T6Options
    296, 297, // ResolutionUnit, PageNumber
    301, 317, 318, 319, 320, 321, // TransferFunction to HalftoneHints
    322, 323, 324, 325, // TileWidth, TileLength, TileOffsets, TileByteCounts
    326, 327, 328, // BadFaxLines, CleanFaxData, ConsecutiveBadFaxLines
    330, // SubIFDs
    332, 333, 334, 336, // InkSet, InkNames, NumberOfInks, DotRange
    338, 339, 340, 341,
    342, // ExtraSamples, SampleFormat, SMinSampleValue, SMaxSampleValue, TransferRange
    346, 347, // Indexed, JPEGTables
    512, 513, 514, 515, 517, 518, // JPEGProc to JPEGPointTransforms
    529, 530, 531, 532, // YCbCrCoefficients to ReferenceBlackWhite
    559, // StripRowCounts
    32995, 32996, 32997, 32998, // Matteing, DataType, ImageDepth, TileDepth
    34675, // InterColorProfile
    37439, // StoNits
    42113, // GDAL_NODATA, the value of what is transparent
    50674, // LercParameters
];

/// Compressions that need no other tag than those. Of any other the image might be lost.
const READABLE: &[u32] = &[
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 32766, 32771, 32773, 32809, 32895, 32896, 32897, 32898, 32908,
    32909, 32946, 33003, 33005, 34661, 34676, 34677, 34712, 34887, 34925, 50000, 50001, 50002,
];

const SUB_DIRECTORIES: u16 = 330;
/// Of EXIF, GPS and Interoperability.
const DROPPED_DIRECTORIES: [u16; 3] = [34665, 34853, 40965];
const DNG_VERSION: u16 = 50706;

struct Tiff<'a> {
    bytes: &'a [u8],
    little: bool,
    /// How much of the file may still be read. Directories that lie over each other would be read for ever.
    budget: usize,
    /// And how many entries of directories.
    entries: usize,
}

struct Entry {
    /// Its twelve bytes.
    at: usize,
    tag: u16,
    /// Of one of its numbers. 0 if nobody knows the type.
    size: usize,
    /// Where the value is, which may be the entry itself. None if that is not in the file.
    value: Option<Range<usize>>,
}

struct Directory {
    at: usize,
    entries: Vec<Entry>,
    next: usize,
}

impl Tiff<'_> {
    fn short(&self, at: usize) -> Option<u16> {
        let bytes = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn long(&self, at: usize) -> Option<u32> {
        let bytes = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }

    fn spend(&mut self, bytes: usize) -> Option<()> {
        let left = self.budget.checked_sub(bytes);
        self.budget = left.unwrap_or(0);
        left.map(|_| ())
    }

    fn directory(&mut self, at: usize) -> Option<Directory> {
        let count = usize::from(self.short(at)?);
        self.bytes.get(at..at.checked_add(2 + count * 12)?)?;
        self.spend(2 + count * 12)?;
        self.entries = self.entries.checked_sub(count)?;
        let entry = |at: usize| {
            let size = match self.short(at + 2)? {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => 0,
            };
            let length = size * self.long(at + 4)? as usize;
            let start = if length <= 4 {
                at + 8
            } else {
                self.long(at + 8)? as usize
            };
            let value = start..start.checked_add(length)?;
            Some(Entry {
                at,
                tag: self.short(at)?,
                size,
                value: Some(value).filter(|value| value.end <= self.bytes.len()),
            })
        };
        let entries: Option<Vec<Entry>> = (0..count).map(|n| entry(at + 2 + n * 12)).collect();
        let end = at + 2 + count * 12;
        Some(Directory {
            at,
            entries: entries?,
            // Some leave the last one out at the end of the file.
            next: self.long(end).unwrap_or(0) as usize,
        })
    }

    /// The whole numbers of a value.
    fn numbers(&mut self, entry: &Entry) -> Option<Vec<u32>> {
        let value = entry.value.clone()?;
        self.spend(value.len())?;
        let numbers = value.step_by(entry.size.max(1));
        match entry.size {
            1 => numbers
                .map(|at| self.bytes.get(at).map(|n| (*n).into()))
                .collect(),
            2 => numbers.map(|at| self.short(at).map(u32::from)).collect(),
            4 => numbers.map(|at| self.long(at)).collect(),
            _ => None,
        }
    }
}

impl Directory {
    fn entry(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.tag == tag)
    }

    fn end(&self, entries: usize) -> usize {
        self.at + 2 + entries * 12 + 4
    }
}

/// Where the image of a directory is, or none if it cannot be told for sure.
fn image(tiff: &mut Tiff, directory: &Directory, jpegs: &mut Vec<Range<usize>>) -> Option<Ranges> {
    let bytes = tiff.bytes;
    let mut numbers = |tag: u16| match directory.entry(tag) {
        Some(entry) => tiff.numbers(entry).map(Some),
        None => Some(None),
    };
    let first = |numbers: Option<Vec<u32>>| numbers.and_then(|numbers| numbers.first().copied());
    let compression = first(numbers(259)?).unwrap_or(1);
    let colours = first(numbers(262)?);
    // What a camera's sensor saw is not to be read without what the camera says about itself.
    let raw = matches!(colours, Some(32803 | 34892)) || directory.entry(DNG_VERSION).is_some();
    // The tables of the first kind of JPEG are somewhere, with no length.
    let tables = (519..=521).any(|tag| directory.entry(tag).is_some());
    if raw || tables || !READABLE.contains(&compression) {
        return None;
    }
    let mut found = Ranges::default();
    let mut whole = Vec::new();
    let mut any = false;
    for (offsets_tag, lengths_tag) in [(273, 279), (324, 325), (513, 514)] {
        let (offsets, lengths) = match (numbers(offsets_tag)?, numbers(lengths_tag)?) {
            (None, None) => continue,
            (Some(offsets), Some(lengths)) if offsets.len() == lengths.len() => (offsets, lengths),
            _ => return None,
        };
        any = true;
        for (start, length) in offsets.into_iter().zip(lengths) {
            let range = start as usize..(start as usize).checked_add(length as usize)?;
            // 513 is where a whole JPEG is, whatever Compression says; in strips and tiles FFD8 may be chance.
            let jpeg = offsets_tag == 513 || matches!(compression, 6 | 7);
            if jpeg && bytes.get(range.clone())?.starts_with(b"\xff\xd8") {
                whole.push(range.clone());
            }
            bytes.get(range.clone())?;
            found.add(range)?;
        }
    }
    if !any {
        return None;
    }
    // Some programs write a length that is too short, and readers know better.
    if compression == 1 && colours != Some(6) && directory.entry(273).is_some() {
        let width = u64::from(first(numbers(256)?)?);
        let height = u64::from(first(numbers(257)?)?);
        let samples = first(numbers(277)?).map_or(1, u64::from);
        let bits = match numbers(258)?.as_deref() {
            None => samples,
            Some([all]) => u64::from(*all) * samples,
            Some(each) => each.iter().map(|bits| u64::from(*bits)).sum(),
        };
        let row = width.checked_mul(bits)?.div_ceil(8);
        let there: u64 = found.iter().map(|range| range.len() as u64).sum();
        if there < row.checked_mul(height)? {
            return None;
        }
    }
    // The first kind of JPEG has it whole, and strips that begin inside of it: nothing in it may move.
    if directory.entry(273).is_some() && directory.entry(513).is_some() {
        for range in &whole {
            tiff.spend(range.len())?;
            let image = bytes.get(range.clone())?;
            if super::jpeg(image)? != image {
                return None;
            }
        }
    } else {
        jpegs.extend(whole);
    }
    Some(found)
}

/// Where what goes was, as far as it can be told.
fn dropped(
    tiff: &mut Tiff,
    directory: &Directory,
    to_drop: &mut Vec<usize>,
    places: &mut Ranges,
) -> Option<()> {
    for entry in &directory.entries {
        if let Some(value) = &entry.value {
            places.add(value.clone())?;
        }
        if DROPPED_DIRECTORIES.contains(&entry.tag)
            && let Some([at, ..]) = tiff.numbers(entry).as_deref()
        {
            to_drop.push(*at as usize);
        }
    }
    Some(())
}

pub fn clean(bytes: &[u8]) -> Option<Vec<u8>> {
    let little = match bytes.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    // Raw files of cameras that say so at once, and have what they saw where only their own tags tell.
    if matches!(bytes.get(8..12), Some(b"CR\x02\0" | b"IIII" | b"MMMM")) {
        return None;
    }
    let mut tiff = Tiff {
        bytes,
        little,
        budget: bytes.len().saturating_mul(4),
        entries: MANY,
    };
    let mut waiting = vec![tiff.long(4)? as usize];
    let mut seen = HashSet::new();
    let (mut kept, mut directories, mut jpegs) = (Ranges::default(), Vec::new(), Vec::new());
    let (mut gone, mut to_drop) = (Ranges::default(), Vec::new());
    while let Some(at) = waiting.pop() {
        if at < 8 {
            return None;
        }
        // Smaller copies of an image are found by more than one way, and a file that goes round has no end.
        if !seen.insert(at) {
            continue;
        }
        let mut directory = tiff.directory(at)?;
        for range in image(&mut tiff, &directory, &mut jpegs)?.iter() {
            kept.add(range.clone())?;
        }
        if let Some(entry) = directory.entry(SUB_DIRECTORIES) {
            waiting.extend(tiff.numbers(entry)?.into_iter().map(|at| at as usize));
        }
        if directory.next != 0 {
            waiting.push(directory.next);
        }
        let was = directory.end(directory.entries.len()).min(bytes.len());
        let (needed, others) = directory
            .entries
            .into_iter()
            .partition(|entry| KEPT.contains(&entry.tag) && entry.size > 0);
        directory.entries = others;
        dropped(&mut tiff, &directory, &mut to_drop, &mut gone)?;
        directory.entries = needed;
        for entry in &directory.entries {
            let value = entry.value.clone()?;
            if value.start != entry.at + 8 {
                kept.add(value)?;
            }
        }
        directories.push((directory, was));
    }
    while let Some(at) = to_drop.pop() {
        if !seen.insert(at) {
            continue;
        }
        if let Some(directory) = tiff.directory(at) {
            gone.add(at..directory.end(directory.entries.len()).min(bytes.len()))?;
            dropped(&mut tiff, &directory, &mut to_drop, &mut gone)?;
        }
    }
    if tiff.budget == 0 {
        return None;
    }
    let kept = kept.merged();
    write(bytes, &kept, &gone, &directories, jpegs)
}

fn write(
    bytes: &[u8],
    kept: &Merged,
    gone: &Ranges,
    directories: &[(Directory, usize)],
    jpegs: Vec<Range<usize>>,
) -> Option<Vec<u8>> {
    // What is part of the image too cannot be taken out of it.
    for (directory, was) in directories {
        if kept.overlaps(&(directory.at..*was)) {
            return None;
        }
    }
    if gone.iter().any(|range| kept.overlaps(range)) || kept.overlaps(&(0..8)) {
        return None;
    }
    let mut out = vec![0; bytes.len()];
    out[..8].copy_from_slice(&bytes[..8]);
    for range in kept.iter() {
        out[range.clone()].copy_from_slice(&bytes[range.clone()]);
    }
    let mut end = kept.iter().last().map_or(8, |range| range.end);
    for (directory, _) in directories {
        let count = directory.entries.len();
        // The last one may be left without the place of a next one: there is room then, unless nothing went.
        let whole = directory.end(count);
        out.resize(out.len().max(whole), 0);
        let mut place = directory.at + 2;
        let little = bytes[0] == b'I';
        let number = count as u16;
        out[directory.at..place].copy_from_slice(&if little {
            number.to_le_bytes()
        } else {
            number.to_be_bytes()
        });
        for entry in &directory.entries {
            out[place..place + 12].copy_from_slice(&bytes[entry.at..entry.at + 12]);
            // What a short value leaves free of its four bytes.
            if let Some(value) = entry.value.as_ref().filter(|v| v.start == entry.at + 8) {
                out[place + 8 + value.len()..place + 12].fill(0);
            }
            place += 12;
        }
        let next = directory.next as u32;
        out[place..place + 4].copy_from_slice(&if little {
            next.to_le_bytes()
        } else {
            next.to_be_bytes()
        });
        end = end.max(whole);
    }
    clean_jpegs(&mut out, jpegs)?;
    out.truncate(end);
    Some(out)
}
