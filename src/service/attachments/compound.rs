//! The container of Office files from before 2007, of installers of Windows, and of what newer Office files
//! embed: a small file system. What its folders and files are called says enough.

/// The most sectors of folders that are read: far more than any document has.
const FOLDER_SECTORS: usize = 4096;
/// The most of an Excel workbook that is looked through for its list of sheets, which comes first.
const WORKBOOK: usize = 1024 * 1024;

const NONE: u32 = 0xffff_fffa;

pub(super) const MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Compound {
    pub kind: Option<&'static str>,
    pub installer: bool,
    pub macros: bool,
    pub encrypted: bool,
    pub embedded: bool,
}

struct File<'a> {
    bytes: &'a [u8],
    sector: usize,
    table: Vec<u32>,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn short(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

impl<'a> File<'a> {
    /// The last one may be cut short.
    fn sector(&self, index: u32) -> Option<&'a [u8]> {
        let start = (index as usize).checked_add(1)?.checked_mul(self.sector)?;
        let end = start.checked_add(self.sector)?.min(self.bytes.len());
        self.bytes
            .get(start..end)
            .filter(|sector| !sector.is_empty())
    }

    fn open(bytes: &'a [u8]) -> Option<Self> {
        let sector = match short(bytes, 30)? {
            9 => 512,
            12 => 4096,
            _ => return None,
        };
        let mut file = Self {
            bytes,
            sector,
            table: Vec::new(),
        };
        // Where the table of sectors is: a list in the header, which goes on in a chain.
        let most = bytes.len() / sector + 1;
        let mut places: Vec<u32> = (0..109).map_while(|i| number(bytes, 76 + i * 4)).collect();
        let mut next = number(bytes, 68)?;
        let mut turns = 0;
        while next < NONE {
            turns += 1;
            let list = file.sector(next)?;
            if turns > most || list.len() < sector {
                return None;
            }
            places.extend((0..sector / 4 - 1).filter_map(|i| number(list, i * 4)));
            next = number(list, sector - 4)?;
        }
        for place in places.into_iter().filter(|place| *place < NONE) {
            let part = file.sector(place)?;
            let (entries, _) = part.as_chunks();
            file.table
                .extend(entries.iter().map(|entry| u32::from_le_bytes(*entry)));
            // A table that names a sector twice would grow without an end.
            if file.table.len() > most + sector {
                return None;
            }
        }
        Some(file)
    }

    /// The sectors from `start` on, up to `most` bytes. None if they go in a circle, or nowhere.
    fn chain(&self, start: u32, most: usize) -> Option<Vec<u8>> {
        let mut read = Vec::new();
        let mut next = start;
        let mut left = self.table.len();
        while next < NONE && read.len() < most {
            left = left.checked_sub(1)?;
            read.extend_from_slice(self.sector(next)?);
            next = *self.table.get(next as usize)?;
        }
        Some(read)
    }
}

/// What a sheet list says: a sheet of macros of Excel 4, or a password.
fn read_workbook(book: &[u8], found: &mut Compound) {
    let mut at = 0;
    while let (Some(record), Some(length)) = (short(book, at), short(book, at + 2)) {
        match record {
            // The end of what is about the whole workbook.
            0x000a => return,
            0x002f => found.encrypted = true,
            0x0085 if book.get(at + 9) == Some(&1) => found.macros = true,
            _ => {}
        }
        at += 4 + length as usize;
    }
}

/// None if it is damaged.
pub(super) fn read(bytes: &[u8]) -> Option<Compound> {
    let file = File::open(bytes)?;
    let folder = file.chain(number(bytes, 48)?, FOLDER_SECTORS * file.sector)?;
    let mut found = Compound::default();
    let mut root = false;
    for entry in folder.as_chunks::<128>().0 {
        let kind = entry[66];
        if kind == 0 {
            continue;
        }
        let length = usize::from(short(entry, 64)?).min(64) / 2;
        let units = (0..length.saturating_sub(1)).filter_map(|i| short(entry, i * 2));
        let name: String = char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{fffd}'))
            .collect();
        let name = name.to_ascii_lowercase();
        if kind == 5 {
            root = true;
            // Of a package, a patch and a transform of Windows Installer.
            let id = &entry[80..96];
            let known = id[1..] == *b"\x10\x0c\x00\x00\x00\x00\x00\xc0\x00\x00\x00\x00\x00\x00\x46";
            if known && matches!(id[0], 0x82 | 0x84 | 0x86) {
                found.installer = true;
            }
            continue;
        }
        let kind = match name.as_str() {
            "worddocument" => "application/msword",
            "powerpoint document" => "application/vnd.ms-powerpoint",
            "workbook" | "book" => {
                // A small one is elsewhere, but no workbook with a sheet is that small.
                if let Some(book) = file.chain(number(entry, 116)?, WORKBOOK) {
                    read_workbook(&book, &mut found);
                }
                "application/vnd.ms-excel"
            }
            "__properties_version1.0" => {
                found.embedded = true;
                "application/vnd.ms-outlook"
            }
            "encryptedpackage" => {
                found.encrypted = true;
                continue;
            }
            "vba" | "_vba_project" | "_vba_project_cur" | "macros" => {
                found.macros = true;
                continue;
            }
            "objectpool" | "\u{1}ole10native" => {
                found.embedded = true;
                continue;
            }
            _ => continue,
        };
        found.kind = found.kind.or(Some(kind));
    }
    root.then_some(found)
}
