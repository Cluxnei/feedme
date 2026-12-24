//! HEIC and AVIF: boxes in boxes (ISO 14496-12), and the images in one as items (ISO 23008-12), whose bytes are
//! anywhere in the file. A sequence of images has them as samples of a track too, as a film.
//!
//! What is not known to be of the image is overwritten in its place, and a box becomes a free one, which every
//! reader skips. So nothing moves, and all that is said about the images by number stays true: how they are
//! turned, their colours, their thumbnails and their depth.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use super::ranges::{MANY, Merged, Ranges, clean_jpegs};

type Kind = [u8; 4];

/// Items that are images, or say how to make one of others.
const IMAGES: [&Kind; 17] = [
    b"hvc1", b"hev1", b"lhv1", b"hvt1", b"av01", b"avc1", b"vvc1", b"evc1", b"jpeg", b"j2k1",
    b"unci", b"mski", b"grid", b"iovl", b"iden", b"tmap", b"sato",
];

/// Items that are not: metadata of each standard. One of a kind that is in neither list may be an image that is new to us.
const OTHERS: [&Kind; 4] = [b"Exif", b"mime", b"uri ", b"iptc"];

/// What is said of an image, by its place in the list.
const PROPERTIES: [&Kind; 42] = [
    // How it is decoded.
    b"hvcC", b"lhvC", b"av1C", b"avcC", b"vvcC", b"evcC", b"jpgC", b"j2kH", b"uncC", b"cmpd",
    b"cmpC", b"icef", b"tilC", b"tols", b"oinf", b"lsel", b"a1lx", b"a1op", b"ispe", b"pixi",
    b"cdef", b"cpat", b"splz", b"mskC", b"rref", b"dvcC", b"dvvC",
    // How it is shown.
    b"irot", b"imir", b"clap", b"rloc", b"pasp", b"colr", b"clli", b"mdcv", b"cclv", b"amve",
    b"reve", b"ndwt", b"iscl", // From where each eye sees it.
    b"cmin", b"cmex",
];
/// The last two, as they were written before they had names of their own.
const EYES: [&[u8; 16]; 2] = [
    b"\x22\xcc\x04\xc7\xd6\xd9\x4e\x07\x9d\x90\x4e\xb6\xec\xba\xf3\xa3",
    b"\x43\x63\xe9\x14\x5b\x7d\x4a\xab\x97\xae\xbe\xa6\x98\x03\xb4\x34",
];
/// What the image is for: of transparency, or of depth.
const PURPOSE: &Kind = b"auxC";

/// An XMP document that says nothing.
const NO_XMP: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
const XMP: &[u8] = b"application/rdf+xml";

struct Found {
    kind: Kind,
    all: Range<usize>,
    content: Range<usize>,
}

fn number(bytes: &[u8], at: usize, size: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(size)?)?;
    let number = bytes
        .iter()
        .fold(0u64, |all, byte| (all << 8) | u64::from(*byte));
    usize::try_from(number).ok()
}

/// The box that starts at `at` and ends by `end`.
fn one(bytes: &[u8], at: usize, end: usize) -> Option<Found> {
    let kind: Kind = bytes.get(at + 4..at + 8)?.try_into().ok()?;
    let (head, size) = match number(bytes, at, 4)? {
        0 => (8, end.checked_sub(at)?),
        1 => (16, number(bytes, at + 8, 8)?),
        size => (8, size),
    };
    let all = at..at.checked_add(size)?;
    (size >= head && all.end <= end).then_some(Found {
        kind,
        content: at + head..all.end,
        all,
    })
}

/// All that is in `within`, which they fill.
fn list(bytes: &[u8], within: Range<usize>) -> Option<Vec<Found>> {
    let (mut found, mut at) = (Vec::new(), within.start);
    while at < within.end {
        let next = one(bytes, at, within.end)?;
        at = next.all.end;
        found.push(next);
        if found.len() > MANY {
            return None;
        }
    }
    Some(found)
}

/// The rest of a box after its version and flags.
fn versioned(found: &Found, bytes: &[u8]) -> Option<(u8, usize)> {
    (found.content.len() >= 4).then(|| (bytes[found.content.start], found.content.start + 4))
}

/// What is done to the file at the end, since the bytes are read until then.
#[derive(Default)]
struct Plan {
    /// What is overwritten, and what comes first in its place.
    blank: Vec<(Range<usize>, Vec<u8>)>,
    /// What is needed of the bytes that others point to.
    needed: Ranges,
    /// Where those bytes are.
    data: Ranges,
    jpegs: Vec<Range<usize>>,
}

impl Plan {
    fn free(&mut self, found: &Found) {
        self.blank
            .push((found.all.start + 4..found.all.start + 8, b"free".to_vec()));
        self.blank.push((found.content.clone(), Vec::new()));
    }

    /// Frees the boxes that are none of these.
    fn keep(&mut self, found: &[Found], kept: &[&Kind]) {
        for found in found.iter().filter(|found| !kept.contains(&&found.kind)) {
            self.free(found);
        }
    }

    /// The name of who handles it is of the program or the camera that made the file.
    fn handler(&mut self, bytes: &[u8], found: &Found) -> Option<Kind> {
        let start = found.content.start;
        let handler = bytes.get(start + 8..start + 12)?.try_into().ok()?;
        if found.content.len() > 24 {
            self.blank.push((start + 24..found.content.end, Vec::new()));
        }
        Some(handler)
    }

    /// When it was made and changed, in the three boxes that say so.
    fn times(&mut self, bytes: &[u8], found: &Found) -> Option<()> {
        let (version, at) = versioned(found, bytes)?;
        let end = at + if version == 1 { 16 } else { 8 };
        (end <= found.content.end).then(|| self.blank.push((at..end, Vec::new())))
    }
}

fn only<'a>(found: &'a [Found], kind: &Kind) -> Option<&'a Found> {
    let mut those = found.iter().filter(|found| found.kind == *kind);
    let first = those.next()?;
    // Two readers would take one each.
    those.next().is_none().then_some(first)
}

// ---- Items ----

struct Item {
    kind: Kind,
    is_xmp: bool,
}

/// The items by their ids. Those that are no images lose their names.
fn items(bytes: &[u8], found: &Found, plan: &mut Plan) -> Option<BTreeMap<usize, Item>> {
    let (version, at) = versioned(found, bytes)?;
    let start = at + if version == 0 { 2 } else { 4 };
    if start > found.content.end {
        return None;
    }
    let mut items = BTreeMap::new();
    for entry in list(bytes, start..found.content.end)? {
        let (version, at) = versioned(&entry, bytes)?;
        let id_size = match version {
            2 => 2,
            3 => 4,
            // Of before there were images in it.
            _ => return None,
        };
        let kind_at = at + id_size + 2;
        let rest = kind_at + 4..entry.content.end;
        if entry.kind != *b"infe" || rest.start > rest.end {
            return None;
        }
        let kind: Kind = bytes[kind_at..rest.start].try_into().ok()?;
        if !IMAGES.contains(&&kind) && !OTHERS.contains(&&kind) {
            return None;
        }
        // Its name, and after that what a file of its own would be.
        let mut words = bytes[rest.clone()].split(|byte| *byte == 0);
        let is_xmp = kind == *b"mime" && words.nth(1) == Some(XMP);
        let says = if is_xmp {
            [b"\0", XMP].concat()
        } else {
            Vec::new()
        };
        plan.blank.push((rest, says));
        let item = Item { kind, is_xmp };
        if items.insert(number(bytes, at, id_size)?, item).is_some() {
            return None;
        }
    }
    Some(items)
}

/// Reads one number after the other.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self, size: usize) -> Option<usize> {
        let number = number(self.bytes, self.at, size)?;
        self.at += size;
        Some(number)
    }
}

/// Where the bytes of each item are.
fn places(
    bytes: &[u8],
    found: &Found,
    inside: Option<&Range<usize>>,
) -> Option<BTreeMap<usize, Vec<Range<usize>>>> {
    let (version, at) = versioned(found, bytes)?;
    let bytes = &bytes[..found.content.end];
    let mut read = Reader { bytes, at };
    let sizes = read.next(2)?;
    let size = |shift: usize| Some(sizes >> shift & 15).filter(|size| matches!(size, 0 | 4 | 8));
    let (offset, length, base, index) = (size(12)?, size(8)?, size(4)?, size(0)?);
    let index = if version == 0 { 0 } else { index };
    let id = match version {
        0 | 1 => 2,
        2 => 4,
        _ => return None,
    };
    let mut places = BTreeMap::new();
    let mut room = MANY;
    for _ in 0..read.next(id)? {
        let item = read.next(id)?;
        let method = if version == 0 { 0 } else { read.next(2)? & 15 };
        let source = read.next(2)?;
        let base = read.next(base)?;
        let count = read.next(2)?;
        room = room.checked_sub(1 + count)?;
        // One without a length would take no room here, however many there are.
        if source != 0 || length == 0 && count > 0 {
            return None;
        }
        let within = match method {
            0 => 0,
            1 => inside?.start,
            _ => return None,
        };
        let mut parts = Vec::new();
        for _ in 0..count {
            read.next(index)?;
            let start = read.next(offset)?.checked_add(base)?.checked_add(within)?;
            let part = start..start.checked_add(read.next(length)?)?;
            if method == 1 && part.end > inside?.end {
                return None;
            }
            parts.push(part);
        }
        if places.insert(item, parts).is_some() {
            return None;
        }
    }
    Some(places)
}

/// Frees the properties that nobody here knows. None if an image cannot be shown without one of those.
fn properties(bytes: &[u8], found: &Found, plan: &mut Plan) -> Option<()> {
    let found = list(bytes, found.content.clone())?;
    plan.keep(&found, &[b"ipco", b"ipma"]);
    let mut unknown = HashSet::new();
    let all = list(bytes, only(&found, b"ipco")?.content.clone())?;
    for (n, property) in all.iter().enumerate() {
        let is_of_eyes = || {
            let name = &bytes[property.content.clone()];
            property.kind == *b"uuid" && EYES.iter().any(|eye| name.starts_with(*eye))
        };
        let known = PROPERTIES.contains(&&property.kind) || property.kind == *PURPOSE;
        if !known && !is_of_eyes() {
            plan.free(property);
            unknown.insert(n + 1);
        }
    }
    for uses in found.iter().filter(|found| found.kind == *b"ipma") {
        let (version, at) = versioned(uses, bytes)?;
        let wide = bytes[at - 1] & 1 == 1;
        let bytes = &bytes[..uses.content.end];
        let mut read = Reader { bytes, at };
        for _ in 0..read.next(4)? {
            read.next(if version == 0 { 2 } else { 4 })?;
            for _ in 0..read.next(1)? {
                let property = read.next(if wide { 2 } else { 1 })?;
                let essential = if wide { 0x8000 } else { 0x80 };
                if property & essential != 0 && unknown.contains(&(property & !essential)) {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn meta(bytes: &[u8], found: &Found, plan: &mut Plan) -> Option<Vec<Replaced>> {
    let (_, at) = versioned(found, bytes)?;
    let found = list(bytes, at..found.content.end)?;
    plan.keep(
        &found,
        &[
            b"hdlr", b"pitm", b"iloc", b"iinf", b"iprp", b"iref", b"idat", b"grpl", b"ipro",
        ],
    );
    if plan.handler(bytes, only(&found, b"hdlr")?)? != *b"pict" {
        return None;
    }
    let inside = match found.iter().any(|found| found.kind == *b"idat") {
        true => Some(only(&found, b"idat")?.content.clone()),
        false => None,
    };
    let items = items(bytes, only(&found, b"iinf")?, plan)?;
    let (version, at) = versioned(only(&found, b"pitm")?, bytes)?;
    let primary = number(bytes, at, if version == 0 { 2 } else { 4 })?;
    if !IMAGES.contains(&&items.get(&primary)?.kind) {
        return None;
    }
    let places = places(bytes, only(&found, b"iloc")?, inside.as_ref())?;
    properties(bytes, only(&found, b"iprp")?, plan)?;
    plan.data.add(inside.unwrap_or_default())?;
    let mut replaced = Vec::new();
    for (id, parts) in places {
        let item = items.get(&id);
        let Some(item) = item.filter(|item| IMAGES.contains(&&item.kind)) else {
            replaced.push(Replaced {
                is_exif: item.is_some_and(|item| item.kind == *b"Exif"),
                is_xmp: item.is_some_and(|item| item.is_xmp),
                parts,
            });
            continue;
        };
        // None of its bytes may mean all that there are.
        if item.kind != *b"iden" && parts.iter().any(|part| part.is_empty()) {
            return None;
        }
        if item.kind == *b"jpeg" {
            // It is a whole one, with metadata of its own.
            let [part] = parts.as_slice() else {
                return None;
            };
            plan.jpegs.push(part.clone());
        }
        for part in parts {
            plan.needed.add(part)?;
        }
    }
    Some(replaced)
}

/// An item that is none of the image, and is left with nothing in it.
struct Replaced {
    is_exif: bool,
    is_xmp: bool,
    parts: Vec<Range<usize>>,
}

impl Replaced {
    fn write(&self, bytes: &[u8], out: &mut [u8]) {
        // In one piece, or it is left blank.
        let [part] = self.parts.as_slice() else {
            return;
        };
        // An empty one may be said to be anywhere.
        let (Some(was), Some(place)) = (bytes.get(part.clone()), out.get_mut(part.clone())) else {
            return;
        };
        if self.is_exif {
            // It starts with how far it is to the block. The block keeps how the image is turned.
            let start = number(was, 0, 4).and_then(|skip| skip.checked_add(4));
            let turned = start.and_then(|start| super::orientation(was.get(start..)?));
            let block = super::exif(turned.unwrap_or(1));
            if let Some(place) = place.get_mut(4..4 + block.len()) {
                place.copy_from_slice(&block);
            }
        } else if self.is_xmp && place.len() >= NO_XMP.len() {
            place.fill(b' ');
            place[..NO_XMP.len()].copy_from_slice(NO_XMP);
        }
    }
}

// ---- Sequences ----

fn movie(bytes: &[u8], found: &Found, plan: &mut Plan) -> Option<()> {
    let found = list(bytes, found.content.clone())?;
    plan.keep(&found, &[b"mvhd", b"trak"]);
    // The images would be in fragments, which are elsewhere.
    if found.iter().any(|found| found.kind == *b"mvex") {
        return None;
    }
    plan.times(bytes, only(&found, b"mvhd")?)?;
    for track in found.iter().filter(|found| found.kind == *b"trak") {
        if plan.blank.len() > MANY {
            return None;
        }
        let parts = list(bytes, track.content.clone())?;
        let media = list(bytes, only(&parts, b"mdia")?.content.clone())?;
        let mut track_plan = Plan::default();
        let handler = track_plan.handler(bytes, only(&media, b"hdlr")?)?;
        // Where the camera went is a track too.
        if !matches!(&handler, b"pict" | b"vide" | b"auxv" | b"soun") {
            plan.free(track);
            continue;
        }
        plan.blank.append(&mut track_plan.blank);
        plan.keep(&parts, &[b"tkhd", b"edts", b"mdia", b"tref"]);
        plan.times(bytes, only(&parts, b"tkhd")?)?;
        plan.keep(&media, &[b"mdhd", b"hdlr", b"minf"]);
        plan.times(bytes, only(&media, b"mdhd")?)?;
        let info = list(bytes, only(&media, b"minf")?.content.clone())?;
        plan.keep(&info, &[b"vmhd", b"smhd", b"nmhd", b"dinf", b"stbl"]);
        // The samples are in this file, and not where it says.
        const HERE: &[u8] =
            b"\0\0\0\x24dinf\0\0\0\x1cdref\0\0\0\0\0\0\0\x01\0\0\0\x0curl \0\0\0\x01";
        if bytes[only(&info, b"dinf")?.all.clone()] != *HERE {
            return None;
        }
        let table = list(bytes, only(&info, b"stbl")?.content.clone())?;
        plan.keep(
            &table,
            &[
                b"stsd", b"stts", b"ctts", b"cslg", b"stsc", b"stsz", b"stco", b"co64", b"stss",
                b"stsh", b"padb", b"stdp", b"sdtp", b"sbgp", b"sgpd", b"subs",
            ],
        );
        samples(bytes, &table, plan)?;
    }
    Some(())
}

/// Where the samples of a track are: they are in chunks, and only of those is it said where.
fn samples(bytes: &[u8], table: &[Found], plan: &mut Plan) -> Option<()> {
    let open = |kind: &Kind| {
        let found = only(table, kind)?;
        let (_, at) = versioned(found, bytes)?;
        let bytes = &bytes[..found.content.end];
        Some(Reader { bytes, at })
    };
    let mut sizes = open(b"stsz")?;
    let each = sizes.next(4)?;
    let count = sizes.next(4)?;
    let wide = table.iter().any(|found| found.kind == *b"co64");
    let mut chunks = open(if wide { b"co64" } else { b"stco" })?;
    let mut runs = open(b"stsc")?;
    let mut runs_left = runs.next(4)?;
    let mut run = |left: &mut usize| {
        *left = left.checked_sub(1)?;
        let run = (runs.next(4)?, runs.next(4)?);
        runs.next(4)?;
        Some(run)
    };
    let mut next = run(&mut runs_left);
    let (mut in_chunk, mut seen) = (0usize, 0usize);
    for chunk in 1..=chunks.next(4)? {
        if let Some((first, samples)) = next
            && first <= chunk
        {
            in_chunk = samples;
            next = run(&mut runs_left);
        }
        let start = chunks.next(if wide { 8 } else { 4 })?;
        seen = seen.checked_add(in_chunk).filter(|seen| *seen <= count)?;
        let length = if each > 0 {
            each.checked_mul(in_chunk)?
        } else {
            let mut all = 0usize;
            for _ in 0..in_chunk {
                all = all.checked_add(sizes.next(4)?)?;
            }
            all
        };
        plan.needed.add(start..start.checked_add(length)?)?;
    }
    (seen == count).then_some(())
}

// ---- The file ----

pub fn clean(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut plan = Plan::default();
    let (mut found, mut at) = (Vec::new(), 0);
    // Phones put films and data of their own after the image, and not always as boxes.
    while let Some(next) = one(bytes, at, bytes.len()) {
        at = next.all.end;
        found.push(next);
        if found.len() > MANY {
            return None;
        }
    }
    let end = at;
    if found.first()?.kind != *b"ftyp" || found.iter().any(|found| found.kind == *b"moof") {
        return None;
    }
    plan.keep(&found, &[b"ftyp", b"meta", b"moov", b"mdat"]);
    let has = |kind: &Kind| found.iter().any(|found| found.kind == *kind);
    let mut replaced = Vec::new();
    if has(b"meta") {
        replaced = meta(bytes, only(&found, b"meta")?, &mut plan)?;
    } else if !has(b"moov") {
        return None;
    }
    if has(b"moov") {
        movie(bytes, only(&found, b"moov")?, &mut plan)?;
    }
    for found in found.iter().filter(|found| found.kind == *b"mdat") {
        plan.data.add(found.content.clone())?;
    }
    write(&bytes[..end], plan, &replaced)
}

fn write(bytes: &[u8], plan: Plan, replaced: &[Replaced]) -> Option<Vec<u8>> {
    let data = plan.data.merged();
    let needed: Merged = plan.needed.merged();
    // Something that is pointed to in a box of another kind, or cut off, or part of the image and of what goes.
    if !needed.iter().all(|range| data.cover(range)) {
        return None;
    }
    let mut parts = replaced.iter().flat_map(|item| &item.parts);
    if parts.any(|part| !data.cover(part) || needed.overlaps(part)) {
        return None;
    }
    // Many may be in the same place, and the time that each takes is as long as it is.
    let length: usize = replaced
        .iter()
        .flat_map(|item| &item.parts)
        .map(Range::len)
        .sum();
    if length > bytes.len() {
        return None;
    }
    let mut out = bytes.to_vec();
    for (place, start) in plan.blank {
        let (first, rest) = out[place].split_at_mut_checked(start.len())?;
        first.copy_from_slice(&start);
        rest.fill(0);
    }
    for place in data.iter() {
        needed.blank_others(&mut out, place.clone());
    }
    for item in replaced {
        item.write(bytes, &mut out);
    }
    clean_jpegs(&mut out, plan.jpegs)?;
    Some(out)
}
