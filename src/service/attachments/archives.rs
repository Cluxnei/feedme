//! What is inside of a zip, a tar or a gz, read in memory and never written anywhere. Whoever made it may want
//! this to take forever, to run out of memory, or to see something other than who opens it: so there are limits
//! on everything, and what two programs could read in two ways is refused as damaged.

use std::collections::HashSet;
use std::io::{self, Read};

use flate2::Crc;
use flate2::bufread::{DeflateDecoder, GzDecoder};

use super::kinds::{self, Container};
use super::rules::{self, Concern, Finding};

/// The most files in it, those in archives inside of it included.
const FILES: usize = 10_000;
/// The most that is unpacked, all together.
const UNPACKED: u64 = 256 * 1024 * 1024;
/// And as many times the size of the file, once it is more than a little.
const RATIO: u64 = 200;
const LITTLE: u64 = 10 * 1024 * 1024;
/// Archives inside one another.
const DEPTH: usize = 3;
/// The most memory for the archives inside of it, all together. One at a time is looked into.
const MEMORY: usize = 32 * 1024 * 1024;
/// What is read of a file to tell what it is. The mark of a disk image is at 32 KB.
pub(super) const HEAD: usize = 40 * 1024;
/// Some have their mark at the end.
const TAIL: usize = 512;
/// The most of the names of the files, each and together, in a tar.
const LONG_NAME: u64 = 64 * 1024;

/// A limit was reached, which is among what was found.
pub(super) struct Stop;

/// What was found so far, and what is left to look with.
pub(super) struct Look {
    pub found: Vec<Finding>,
    files: usize,
    left: u64,
    held: usize,
    /// The file it is in, inside of the one that was sent.
    path: Vec<String>,
}

impl Look {
    /// Into a file of so many bytes.
    pub fn new(size: usize) -> Self {
        Self {
            found: Vec::new(),
            files: 0,
            left: UNPACKED.min((size as u64).saturating_mul(RATIO).max(LITTLE)),
            held: 0,
            path: Vec::new(),
        }
    }

    pub fn has(&self, concern: Concern) -> bool {
        self.found.iter().any(|finding| finding.concern == concern)
    }

    /// Of each concern, only the first is kept.
    pub fn add(&mut self, mut finding: Finding) {
        if self.has(finding.concern) {
            return;
        }
        if finding.at.is_none() && !self.path.is_empty() {
            let path = self.path.join("/");
            let shown = path.chars().filter(|c| !super::content::is_unseen(*c));
            let mut shown: Vec<char> = shown.collect();
            if shown.len() > 80 {
                shown.drain(..shown.len() - 79);
                shown.insert(0, '…');
            }
            finding.at = Some(shown.into_iter().collect());
        }
        self.found.push(finding);
    }

    pub fn too_much(&mut self) -> Stop {
        self.add(Finding::new(Concern::TooComplex));
        Stop
    }

    fn damaged(&mut self) {
        self.add(Finding::new(Concern::Damaged));
    }

    pub fn count(&mut self) -> Result<(), Stop> {
        self.files += 1;
        if self.files > FILES {
            return Err(self.too_much());
        }
        Ok(())
    }

    pub fn unpacked(&mut self, bytes: u64) -> Result<(), Stop> {
        match self.left.checked_sub(bytes) {
            Some(left) => self.left = left,
            None => return Err(self.too_much()),
        }
        Ok(())
    }

    pub fn free_memory(&self) -> usize {
        MEMORY - self.held
    }

    /// Reads a file that is inside of another one to its end. `depth` is of the one it is in.
    /// False if it cannot be read to the end.
    pub fn inside(&mut self, name: &str, reader: impl Read, depth: usize) -> Result<bool, Stop> {
        self.path.push(name.to_owned());
        let result = self.read_inside(name, reader, depth);
        self.path.pop();
        result
    }

    fn read_inside(
        &mut self,
        name: &str,
        mut reader: impl Read,
        depth: usize,
    ) -> Result<bool, Stop> {
        self.count()?;
        let mut head = Vec::new();
        let read = reader.by_ref().take(HEAD as u64).read_to_end(&mut head);
        self.unpacked(head.len() as u64)?;
        let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
        if let Some(concern) = rules::of_name(base, kinds::starts_as_text(&head)) {
            self.add(Finding::new(concern));
        }
        let mut whole = read.is_ok();
        let Some(container) = kinds::container(&head) else {
            let mut tail = head[head.len().saturating_sub(TAIL)..].to_vec();
            let mut piece = [0; 16 * 1024];
            while whole {
                match reader.read(&mut piece) {
                    Ok(0) => break,
                    Ok(count) => {
                        self.unpacked(count as u64)?;
                        tail.extend_from_slice(&piece[..count]);
                        tail.drain(..tail.len().saturating_sub(TAIL));
                    }
                    Err(_) => whole = false,
                }
            }
            if let Some(finding) = kinds::recognise(&head, &tail).and_then(|(_, finding)| finding) {
                self.add(finding);
            }
            return Ok(whole);
        };
        if depth + 1 >= DEPTH {
            return Err(self.too_much());
        }
        let most = self.free_memory();
        if whole {
            let before = head.len();
            let rest = reader.take(most as u64 + 1).read_to_end(&mut head);
            self.unpacked((head.len() - before) as u64)?;
            whole = rest.is_ok();
        }
        if head.len() > most {
            return Err(self.too_much());
        }
        if whole {
            let size = head.len();
            self.held += size;
            let result = kinds::look_into(container, &head, self, depth + 1);
            self.held -= size;
            result?;
        }
        Ok(whole)
    }
}

// ---- Zip ----

struct Entry<'a> {
    name: String,
    method: u16,
    flags: u16,
    crc: u32,
    size: u64,
    data: &'a [u8],
}

struct Zip<'a> {
    entries: Vec<Entry<'a>>,
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

fn from(bytes: &[u8], at: u64) -> Option<Fields<'_>> {
    bytes.get(usize::try_from(at).ok()?..).map(Fields)
}

/// Where the list of files is, from the record that a zip ends with.
struct End {
    /// Of the record.
    at: usize,
    files: u64,
    list: u64,
    list_size: u64,
}

fn end_of_zip(bytes: &[u8]) -> Option<End> {
    // After it there can only be a comment, of up to 64 KB.
    let earliest = bytes.len().saturating_sub(22 + 0xffff);
    let at = (earliest..=bytes.len().checked_sub(22)?).rev().find(|at| {
        let comment = |record: &[u8]| usize::from(u16::from_le_bytes([record[20], record[21]]));
        let record = &bytes[*at..];
        record.starts_with(b"PK\x05\x06") && at + 22 + comment(record) == bytes.len()
    })?;
    // Most programs take the last thing that looks like one, without a look at how long its comment is.
    if bytes[at + 4..].windows(4).any(|part| part == b"PK\x05\x06") {
        return None;
    }
    let mut fields = from(bytes, at as u64 + 4)?;
    let disks = (fields.u16()?, fields.u16()?);
    let here = fields.u16()?;
    let files = fields.u16()?;
    let (list_size, list) = (fields.u32()?, fields.u32()?);
    if files == 0xffff || list_size == u32::MAX || list == u32::MAX {
        // The larger form of the same record, and where it is right before this one.
        let mut locator = from(bytes, at.checked_sub(20)? as u64)?;
        if locator.take(4)? == b"PK\x06\x07" {
            locator.u32()?;
            let start = locator.u64()?;
            let mut fields = from(bytes, start)?;
            if fields.take(4)? != b"PK\x06\x06" {
                return None;
            }
            fields.take(20)?;
            let (here, files) = (fields.u64()?, fields.u64()?);
            let (list_size, list) = (fields.u64()?, fields.u64()?);
            return (here == files).then_some(End {
                at: usize::try_from(start).ok()?,
                files,
                list,
                list_size,
            });
        }
    }
    (disks == (0, 0) && here == files).then_some(End {
        at,
        files: files.into(),
        list: list.into(),
        list_size: list_size.into(),
    })
}

impl<'a> Zip<'a> {
    /// Its list of files, checked against what is before each of them. None if it is damaged, or made so that
    /// some programs would see other files in it than others.
    fn open(bytes: &'a [u8], end: &End) -> Option<Self> {
        let list_end = end.list.checked_add(end.list_size)?;
        // Something may be before the zip, which then counts from its own start.
        let shift = (end.at as u64).checked_sub(list_end)?;
        let mut fields = from(bytes, end.list + shift)?;
        fields.0 = fields.0.get(..usize::try_from(end.list_size).ok()?)?;
        let mut entries = Vec::new();
        let mut places = Vec::new();
        for _ in 0..end.files {
            if fields.take(4)? != b"PK\x01\x02" {
                return None;
            }
            fields.take(4)?;
            let (flags, method) = (fields.u16()?, fields.u16()?);
            fields.take(4)?;
            let crc = fields.u32()?;
            let (mut packed, mut size) = (u64::from(fields.u32()?), u64::from(fields.u32()?));
            let (name, extra, comment) = (fields.u16()?, fields.u16()?, fields.u16()?);
            fields.take(8)?;
            let mut start = u64::from(fields.u32()?);
            let name = fields.take(name.into())?;
            let mut extra = Fields(fields.take(extra.into())?);
            fields.take(comment.into())?;
            while let (Some(id), Some(length)) = (extra.u16(), extra.u16()) {
                let mut large = Fields(extra.take(length.into())?);
                if id == 1 {
                    for field in [&mut size, &mut packed, &mut start] {
                        if *field == u64::from(u32::MAX) {
                            *field = large.u64()?;
                        }
                    }
                }
                // Another name, for programs that know of it.
                if id == 0x7075 && large.0.get(5..).is_some_and(|other| other != name) {
                    let ascii = name.is_ascii();
                    if ascii {
                        return None;
                    }
                }
            }
            let start = start.checked_add(shift)?;
            let mut local = from(bytes, start)?;
            if local.take(4)? != b"PK\x03\x04" {
                return None;
            }
            local.take(4)?;
            let local_method = local.u16()?;
            local.take(16)?;
            let (local_name, local_extra) = (local.u16()?, local.u16()?);
            if local.take(local_name.into())? != name || local_method != method {
                return None;
            }
            local.take(local_extra.into())?;
            let data = local.take(usize::try_from(packed).ok()?)?;
            let data_end = bytes.len() - local.0.len();
            places.push((usize::try_from(start).ok()?, data_end));
            entries.push(Entry {
                name: String::from_utf8_lossy(name).into_owned(),
                method,
                flags,
                crc,
                size,
                data,
            });
        }
        let names: HashSet<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        if names.len() < entries.len() {
            return None;
        }
        // Nothing twice, which is how a small file unpacks to more than any disk holds, and nothing hidden.
        places.sort_unstable();
        let mut last = usize::try_from(shift).ok()?;
        places.push((usize::try_from(end.list + shift).ok()?, 0));
        for (start, end) in places {
            let between = bytes.get(last..start)?;
            if between.windows(4).any(|part| part == b"PK\x03\x04") {
                return None;
            }
            last = end;
        }
        Some(Self { entries })
    }

    /// The whole of a small file in it, whatever the case of its name.
    fn read(&self, name: &str, look: &mut Look) -> Option<Vec<u8>> {
        let mut entries = self.entries.iter();
        entries
            .find(|entry| entry.name.eq_ignore_ascii_case(name))?
            .read_small(look)
    }
}

impl<'a> Entry<'a> {
    /// None if it is packed in a way that is not known here.
    fn reader(&self) -> Option<Box<dyn Read + 'a>> {
        match self.method {
            0 => Some(Box::new(self.data)),
            8 => Some(Box::new(DeflateDecoder::new(self.data))),
            _ => None,
        }
    }

    fn read_small(&self, look: &mut Look) -> Option<Vec<u8>> {
        const SMALL: u64 = 1024 * 1024;
        let mut read = Vec::new();
        let result = self.reader()?.take(SMALL).read_to_end(&mut read);
        look.unpacked(read.len() as u64).ok()?;
        result.ok()?;
        Some(read)
    }

    fn is_locked(&self) -> bool {
        self.flags & 0x2041 != 0 || self.method == 99
    }
}

/// Counts what passes, and sums it up.
struct Summed<R> {
    reader: R,
    crc: Crc,
    size: u64,
}

impl<R: Read> Read for Summed<R> {
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(piece)?;
        self.crc.update(&piece[..count]);
        self.size += count as u64;
        Ok(count)
    }
}

/// The type of what looks like a zip.
pub(super) fn zip(bytes: &[u8], look: &mut Look, depth: usize) -> Result<&'static str, Stop> {
    const ZIP: &str = "application/zip";
    let Some(end) = end_of_zip(bytes) else {
        look.damaged();
        return Ok(ZIP);
    };
    if end.files > FILES as u64 {
        return Err(look.too_much());
    }
    let Some(zip) = Zip::open(bytes, &end) else {
        look.damaged();
        return Ok(ZIP);
    };
    // Before any is unpacked.
    let sizes = zip.entries.iter().map(|entry| entry.size);
    if sizes.fold(0u64, u64::saturating_add) > look.left {
        return Err(look.too_much());
    }
    let kind = kind_of_zip(&zip, look);
    for entry in &zip.entries {
        look.path.push(entry.name.clone());
        if leads_out(&entry.name) {
            look.add(Finding::new(Concern::Disguised));
        }
        if entry.is_locked() {
            look.add(Finding::new(Concern::Encrypted));
        }
        let reader = entry.reader();
        if reader.is_none() && !entry.is_locked() {
            look.add(Finding {
                instead: Some("unzip FILE.zip -d DIR && tar czf FILE.tar.gz DIR"),
                ..Finding::new(Concern::UnknownArchive)
            });
        }
        look.path.pop();
        if entry.name.ends_with('/') && entry.data.is_empty() {
            look.count()?;
            continue;
        }
        let Some(reader) = reader.filter(|_| !entry.is_locked()) else {
            // Its name is there to be read all the same.
            look.inside(&entry.name, io::empty(), depth)?;
            continue;
        };
        let mut reader = Summed {
            reader: reader.take(entry.size.saturating_add(1)),
            crc: Crc::new(),
            size: 0,
        };
        let whole = look.inside(&entry.name, &mut reader, depth)?;
        if !whole || reader.size != entry.size || reader.crc.sum() != entry.crc {
            look.path.push(entry.name.clone());
            look.damaged();
            look.path.pop();
        }
    }
    Ok(kind)
}

/// Whether it would be written outside of the folder that an archive is unpacked in.
fn leads_out(name: &str) -> bool {
    let drive = name.as_bytes().get(1) == Some(&b':');
    drive || name.starts_with(['/', '\\']) || name.split(['/', '\\']).any(|part| part == "..")
}

/// Office files, OpenDocument, and packages of programs are zips that hold certain files.
fn kind_of_zip(zip: &Zip, look: &mut Look) -> &'static str {
    let names: Vec<String> = zip
        .entries
        .iter()
        .map(|e| e.name.to_ascii_lowercase())
        .collect();
    let has = |name: &str| names.iter().any(|own| own == name);
    let has_in = |folder: &str| names.iter().any(|own| own.starts_with(folder));
    let contains = |text: &[u8], word: &str| {
        let word = word.as_bytes();
        text.windows(word.len())
            .any(|part| part.eq_ignore_ascii_case(word))
    };
    if has("androidmanifest.xml")
        || has("appxmanifest.xml")
        || has("appxmetadata/appxbundlemanifest.xml")
        || has("extension.vsixmanifest")
        || has("meta-inf/mozilla.rsa")
    {
        look.add(Finding::new(Concern::Installer));
    }
    if let Some(types) = zip.read("[Content_Types].xml", look) {
        // A binary workbook is called so with macros or without.
        let types = String::from_utf8_lossy(&types)
            .to_ascii_lowercase()
            .replace("sheet.binary.macroenabled", "");
        let macros = ["macroenabled", "vbaproject", "macrosheet"]
            .iter()
            .any(|word| types.contains(word))
            || names.iter().any(|name| {
                name.ends_with("vbaproject.bin") || name.starts_with("xl/macrosheets/")
            })
            || zip.entries.iter().any(|entry| {
                entry.name.to_ascii_lowercase().ends_with(".rels")
                    && entry
                        .read_small(look)
                        .is_some_and(|links| has_far_template(&links))
            });
        if macros {
            look.add(Finding::new(Concern::Macros));
        }
        let objects = names.iter().any(|name| {
            name.contains("/activex/") || name.contains("/embeddings/") && name.ends_with(".bin")
        });
        let kind = if has_in("word/") {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        } else if has_in("xl/") {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        } else if has_in("ppt/") {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        } else {
            return "application/zip";
        };
        if objects {
            look.add(Finding::new(Concern::Embedded));
        }
        return kind;
    }
    let first = zip.read("mimetype", look).unwrap_or_default();
    let kind = match first.trim_ascii() {
        b"application/vnd.oasis.opendocument.text" => "application/vnd.oasis.opendocument.text",
        b"application/vnd.oasis.opendocument.spreadsheet" => {
            "application/vnd.oasis.opendocument.spreadsheet"
        }
        b"application/vnd.oasis.opendocument.presentation" => {
            "application/vnd.oasis.opendocument.presentation"
        }
        b"application/vnd.oasis.opendocument.graphics" => {
            "application/vnd.oasis.opendocument.graphics"
        }
        b"application/epub+zip" => return "application/epub+zip",
        other if other.starts_with(b"application/vnd.oasis") => {
            "application/vnd.oasis.opendocument"
        }
        _ => return "application/zip",
    };
    if has_in("basic/") || has_in("scripts/") {
        look.add(Finding::new(Concern::Macros));
    }
    // Its files are packed, and their password is only told of in the list of them.
    if zip
        .read("META-INF/manifest.xml", look)
        .is_some_and(|list| contains(&list, "encryption-data"))
    {
        look.add(Finding::new(Concern::Encrypted));
    }
    kind
}

/// Whether a document takes its template, and the macros in that, from another machine.
fn has_far_template(links: &[u8]) -> bool {
    let links = String::from_utf8_lossy(links).to_ascii_lowercase();
    links.split('<').any(|link| {
        let far = ["\"http:", "\"https:", "\"\\\\", "\"file://\\\\"];
        link.contains("attachedtemplate") && far.iter().any(|start| link.contains(start))
    })
}

/// Whether there is a zip at the end of something else. It opens as one, whatever it begins with.
pub(super) fn ends_as_zip(bytes: &[u8]) -> bool {
    end_of_zip(bytes).is_some_and(|end| end.files > 0 && Zip::open(bytes, &end).is_some())
}

// ---- Gzip ----

/// Several gz after one another, which are one file.
struct Members<'a> {
    /// None at the end.
    now: Option<GzDecoder<&'a [u8]>>,
}

impl Read for Members<'_> {
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        if piece.is_empty() {
            return Ok(0);
        }
        while let Some(now) = &mut self.now {
            let count = now.read(piece)?;
            if count > 0 {
                return Ok(count);
            }
            let rest = *now.get_ref();
            // Tapes and some programs fill the end with zeros.
            self.now = if rest.iter().all(|byte| *byte == 0) {
                None
            } else if rest.starts_with(&[0x1f, 0x8b]) {
                Some(GzDecoder::new(rest))
            } else {
                return Err(io::Error::other("something follows the gz"));
            };
        }
        Ok(0)
    }
}

pub(super) fn gzip(bytes: &[u8], look: &mut Look, depth: usize) -> Result<(), Stop> {
    let first = GzDecoder::new(bytes);
    // The name that it had before, which some programs give it back.
    let own = first.header().and_then(|header| header.filename());
    let own = own.map(|own| String::from_utf8_lossy(own).into_owned());
    let mut members = Members { now: Some(first) };
    let mut head = Vec::new();
    let read = members.by_ref().take(HEAD as u64).read_to_end(&mut head);
    if read.is_err() {
        look.damaged();
        return Ok(());
    }
    if kinds::container(&head) == Some(Container::Tar) {
        return tar(head.as_slice().chain(members), look, depth);
    }
    if !look.inside(
        own.as_deref().unwrap_or("content"),
        head.as_slice().chain(members),
        depth,
    )? {
        look.damaged();
    }
    Ok(())
}

// ---- Tar ----

/// Whether it is the start of a file in a tar: its sum is of itself.
pub(super) fn is_tar(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..512) else {
        return false;
    };
    let sum: u64 = header
        .iter()
        .enumerate()
        .map(|(at, byte)| {
            u64::from(if (148..156).contains(&at) {
                b' '
            } else {
                *byte
            })
        })
        .sum();
    header[0] != 0 && number(&header[148..156]) == Some(sum)
}

/// In octal text, or in binary if it is too large for that.
fn number(field: &[u8]) -> Option<u64> {
    if field[0] == 0x80 {
        let large = &field[field.len().checked_sub(8)?..];
        return Some(u64::from_be_bytes(large.try_into().ok()?));
    }
    let text = std::str::from_utf8(field).ok()?;
    let text = text.trim_matches(['\0', ' ']);
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

fn text(field: &[u8]) -> String {
    let end = field.iter().position(|byte| *byte == 0);
    String::from_utf8_lossy(&field[..end.unwrap_or(field.len())]).into_owned()
}

/// The path in the longer header of a file: lines of `LENGTH KEY=VALUE`.
fn long_path(records: &[u8]) -> Option<(Option<String>, Option<u64>)> {
    let (mut path, mut size) = (None, None);
    let mut rest = records;
    while !rest.is_empty() && rest[0] != 0 {
        let space = rest.iter().take(20).position(|byte| *byte == b' ')?;
        let length: usize = std::str::from_utf8(&rest[..space]).ok()?.parse().ok()?;
        let record = rest.get(space + 1..length)?;
        rest = &rest[length..];
        if let Some(value) = record.strip_prefix(b"path=") {
            path = Some(String::from_utf8_lossy(value.trim_ascii_end()).into_owned());
        } else if let Some(value) = record.strip_prefix(b"size=") {
            size = Some(
                std::str::from_utf8(value.trim_ascii_end())
                    .ok()?
                    .parse()
                    .ok()?,
            );
        }
    }
    Some((path, size))
}

/// Reads to the end of what is asked for. None if there is less.
fn exactly(reader: &mut impl Read, count: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(count).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == count).then_some(bytes)
}

fn padding(size: u64) -> u64 {
    size.wrapping_neg() % 512
}

pub(super) fn tar(mut reader: impl Read, look: &mut Look, depth: usize) -> Result<(), Stop> {
    let (mut long, mut long_size) = (None, None);
    loop {
        let mut header = Vec::new();
        let read = reader.by_ref().take(512).read_to_end(&mut header);
        look.unpacked(header.len() as u64)?;
        // It ends with zeros, or, from some programs, with nothing.
        if read.is_ok()
            && (header.is_empty() || header.len() == 512 && header.iter().all(|b| *b == 0))
        {
            return end_of_tar(reader, look);
        }
        let size = is_tar(&header).then(|| number(&header[124..136])).flatten();
        let Some(mut size) = size else {
            look.damaged();
            return Ok(());
        };
        let kind = header[156];
        if matches!(kind, b'L' | b'K' | b'x' | b'g') {
            look.count()?;
            let records = Some(size).filter(|size| *size <= LONG_NAME);
            let records = records.and_then(|size| exactly(&mut reader, size + padding(size)));
            let Some(mut records) = records else {
                look.damaged();
                return Ok(());
            };
            look.unpacked(records.len() as u64)?;
            records.truncate(size as usize);
            match kind {
                b'L' => long = Some(text(&records)),
                b'x' => {
                    let Some((path, size)) = long_path(&records) else {
                        look.damaged();
                        return Ok(());
                    };
                    long = path.or(long);
                    long_size = size;
                }
                _ => {}
            }
            continue;
        }
        let name = long.take().unwrap_or_else(|| {
            let (name, folder) = (text(&header[..100]), text(&header[345..500]));
            // Before `ustar` there was no such field, and in GNU's it is something else.
            if folder.is_empty() || &header[257..263] != b"ustar\0" {
                name
            } else {
                format!("{folder}/{name}")
            }
        });
        size = long_size.take().unwrap_or(size);
        if size > look.left {
            return Err(look.too_much());
        }
        if leads_out(&name) {
            look.path.push(name.clone());
            look.add(Finding::new(Concern::Disguised));
            look.path.pop();
        }
        let mut content = reader.by_ref().take(size);
        let whole = if kind == b'5' {
            look.count()?;
            look.unpacked(size)?;
            io::copy(&mut content, &mut io::sink()).is_ok()
        } else {
            look.inside(&name, &mut content, depth)?
        };
        let cut = content.limit() > 0;
        if !whole || cut || exactly(&mut reader, padding(size)).is_none() {
            look.damaged();
            return Ok(());
        }
    }
}

/// After the end there are only zeros. To the end, so that a gz is found damaged there too.
fn end_of_tar(mut reader: impl Read, look: &mut Look) -> Result<(), Stop> {
    let mut piece = [0; 16 * 1024];
    loop {
        match reader.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                look.unpacked(count as u64)?;
                if piece[..count].iter().any(|byte| *byte != 0) {
                    look.damaged();
                    return Ok(());
                }
            }
            Err(_) => {
                look.damaged();
                return Ok(());
            }
        }
    }
}
