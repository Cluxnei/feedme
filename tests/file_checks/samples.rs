//! Files to be refused, made as the tests run: harmless, since each has the marks of its kind and nothing else,
//! and never in the repository, where a scanner on somebody's machine would find them.

use std::io::Write;

use flate2::Compression;
use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};

/// The text that every antivirus agrees to find, for tests as these. Its halves are written backwards here.
pub fn eicar() -> Vec<u8> {
    let halves = [
        r"VITNA-DRADNATS-RACIE$}7)CC7)^P(45XZP\4[PA@%P!O5X",
        "*H+H$!ELIF-TSET-SURI",
    ];
    let turned = halves.map(|half| half.chars().rev().collect::<String>());
    turned.concat().into_bytes()
}

pub fn deflated(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

pub fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

pub fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// How a file in a zip differs from an honest one.
#[derive(Clone, Default)]
pub struct Odd {
    pub flags: u16,
    /// The name before its bytes, if it is not the one in the list.
    pub local_name: Option<&'static str>,
    /// The size that the list tells.
    pub size: Option<u32>,
    pub method: Option<u16>,
}

pub fn odd_zip(files: &[(&str, &[u8], Odd)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut list = Vec::new();
    for (name, bytes, odd) in files {
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        let packed = deflated(bytes);
        let start = out.len() as u32;
        let method = odd.method.unwrap_or(8);
        let sizes = |out: &mut Vec<u8>, size: u32| {
            out.extend(crc.sum().to_le_bytes());
            out.extend((packed.len() as u32).to_le_bytes());
            out.extend(size.to_le_bytes());
        };
        let size = odd.size.unwrap_or(bytes.len() as u32);
        let local = odd.local_name.unwrap_or(name);
        out.extend(b"PK\x03\x04\x14\0");
        out.extend(odd.flags.to_le_bytes());
        out.extend(method.to_le_bytes());
        out.extend([0; 4]);
        sizes(&mut out, size);
        out.extend((local.len() as u16).to_le_bytes());
        out.extend([0; 2]);
        out.extend(local.as_bytes());
        out.extend(&packed);
        list.extend(b"PK\x01\x02\x14\0\x14\0");
        list.extend(odd.flags.to_le_bytes());
        list.extend(method.to_le_bytes());
        list.extend([0; 4]);
        sizes(&mut list, size);
        list.extend((name.len() as u16).to_le_bytes());
        list.extend([0; 12]);
        list.extend(start.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let files: Vec<_> = files
        .iter()
        .map(|(name, bytes)| (*name, *bytes, Odd::default()))
        .collect();
    odd_zip(&files)
}

fn tar_header(name: &str, size: usize, kind: u8) -> [u8; 512] {
    let mut header = [0; 512];
    header[..name.len().min(100)].copy_from_slice(&name.as_bytes()[..name.len().min(100)]);
    header[100..108].copy_from_slice(b"0000644\0");
    header[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    header[156] = kind;
    header[257..265].copy_from_slice(b"ustar\x0000");
    header[148..156].copy_from_slice(b"        ");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    header
}

pub fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |name: &str, bytes: &[u8], kind| {
        out.extend(tar_header(name, bytes.len(), kind));
        out.extend(bytes);
        out.resize(out.len().next_multiple_of(512), 0);
    };
    for (name, bytes) in files {
        if name.len() > 100 {
            put("././@LongLink", format!("{name}\0").as_bytes(), b'L');
        }
        put(name, bytes, if name.ends_with('/') { b'5' } else { b'0' });
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// A tar of records as they are given, each with its kind, for what `tar` does not write.
pub fn tar_records(records: &[(&str, &[u8], u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, bytes, kind) in records {
        out.extend(tar_header(name, bytes.len(), *kind));
        out.extend(*bytes);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// A line of the longer header of a file in a tar, which begins with its own length.
pub fn pax(key: &str, value: &str) -> Vec<u8> {
    let rest = format!(" {key}={value}\n");
    let mut length = rest.len();
    while length != rest.len() + length.to_string().len() {
        length = rest.len() + length.to_string().len();
    }
    format!("{length}{rest}").into_bytes()
}

/// The same zip with the larger form of the record at its end, which has room for more files and bytes.
pub fn zip64(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip(files);
    let end = out.split_off(out.len() - 22);
    let field = |at: usize| u64::from(u32::from_le_bytes(end[at..at + 4].try_into().unwrap()));
    let (count, size, list) = (files.len() as u64, field(12), field(16));
    let start = out.len() as u64;
    out.extend(b"PK\x06\x06");
    out.extend(44u64.to_le_bytes());
    out.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for number in [count, count, size, list] {
        out.extend(number.to_le_bytes());
    }
    out.extend(b"PK\x06\x07\0\0\0\0");
    out.extend(start.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([0xff; 12]);
    out.extend([0; 2]);
    out
}

/// The container of old Office files, with these folders and files in it, and one with content, if any.
pub fn compound(names: &[&str], class: Option<u8>, stream: Option<(&str, &[u8])>) -> Vec<u8> {
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    let mut entries = Vec::new();
    let mut entry = |name: &str, kind: u8, class: Option<u8>, start: u32, size: usize| {
        let mut entry = [0; 128];
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        entry[..units.len()].copy_from_slice(&units);
        entry[64] = units.len() as u8 + 2;
        entry[66] = kind;
        if let Some(class) = class {
            entry[80..96].copy_from_slice(b"\0\x10\x0c\0\0\0\0\0\xc0\0\0\0\0\0\0\x46");
            entry[80] = class;
        }
        entry[116..120].copy_from_slice(&start.to_le_bytes());
        entry[120..124].copy_from_slice(&(size as u32).to_le_bytes());
        entries.extend(entry);
    };
    entry("Root Entry", 5, class, END, 0);
    for name in names {
        entry(name, 2, None, END, 0);
    }
    let folders = (names.len() + 1 + usize::from(stream.is_some())).div_ceil(4);
    let data = stream.map_or(&[][..], |(_, bytes)| bytes);
    if let Some((name, bytes)) = stream {
        entry(name, 2, None, 1 + folders as u32, bytes.len());
    }
    entries.resize(folders * 512, 0);

    let mut table = vec![0xffff_fffd];
    for length in [folders, data.len().div_ceil(512)]
        .into_iter()
        .filter(|length| *length > 0)
    {
        let first = table.len() as u32;
        table.extend((1..length as u32).map(|next| first + next));
        table.push(END);
    }
    assert!(table.len() <= 128);
    table.resize(128, FREE);

    let mut out = vec![0; 512];
    out[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
    out[30] = 9;
    out[48..52].copy_from_slice(&1u32.to_le_bytes());
    out[68..72].copy_from_slice(&END.to_le_bytes());
    out[76..512].fill(0xff);
    out[76..80].copy_from_slice(&0u32.to_le_bytes());
    out.extend(table.iter().flat_map(|next| next.to_le_bytes()));
    out.extend(entries);
    out.extend(data);
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

/// A word processor's document of today, with more parts.
pub fn docx(more: &[(&str, &[u8])]) -> Vec<u8> {
    let types = b"<Types><Override PartName=\"/word/document.xml\"/></Types>";
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types),
        ("word/document.xml", b"<w:document/>"),
    ];
    files.extend(more);
    zip(&files)
}

pub fn pdf(objects: &[&[u8]]) -> Vec<u8> {
    let mut out =
        b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj <</Type /Catalog /Pages 2 0 R>> endobj\n".to_vec();
    for object in objects {
        out.extend(*object);
        out.push(b'\n');
    }
    out.extend(b"trailer <</Root 1 0 R>>\n%%EOF\n");
    out
}

pub fn stream(dictionary: &str, bytes: &[u8]) -> Vec<u8> {
    let packed = zlib(bytes);
    let start = format!(
        "9 0 obj <<{dictionary} /Filter /FlateDecode /Length {}>>\nstream\n",
        packed.len()
    );
    [start.as_bytes(), &packed, b"\nendstream endobj"].concat()
}

/// Bytes that begin as a program of Windows does.
pub fn exe() -> Vec<u8> {
    [&b"MZ\x90\0"[..], &[0; 60], b"nothing that runs"].concat()
}

pub fn elf() -> Vec<u8> {
    [&b"\x7fELF"[..], &[2, 1, 1, 0], &[0; 60]].concat()
}

pub fn iso() -> Vec<u8> {
    let mut bytes = vec![0; 0x9000];
    bytes[0x8001..0x8006].copy_from_slice(b"CD001");
    bytes
}

// ---- Images ----

/// What nobody may find in a photo that was attached.
pub const PLACE: &[u8] = b"GPS 23.5505S 46.6333W";

/// Metadata of a camera as TIFF has it: where, who, with what, and how the image is turned.
pub fn exif() -> Vec<u8> {
    Tiff::new(false)
        .directory(vec![
            (271, 2, PLACE.to_vec()),
            (274, 3, vec![0, 6]),
            (315, 2, PLACE.to_vec()),
        ])
        .bytes
}

pub fn atom(kind: &[u8; 4], content: &[&[u8]]) -> Vec<u8> {
    let content = content.concat();
    let size = (content.len() as u32 + 8).to_be_bytes();
    [&size[..], kind, &content].concat()
}

fn ftyp(brand: &[u8; 4]) -> Vec<u8> {
    atom(b"ftyp", &[brand, &[0; 4], b"miaf", brand])
}

/// The bytes that the images of `heic` are made of: one, its thumbnail and its depth.
pub const PARTS: [&[u8]; 3] = [b"<the image>", b"<its thumbnail>", b"<its depth>"];

/// The name of what says from where an eye sees a spatial photo.
pub const LEFT_EYE: &[u8] = b"\x43\x63\xe9\x14\x5b\x7d\x4a\xab\x97\xae\xbe\xa6\x98\x03\xb4\x34";

/// A photo of a phone, but for what a decoder would make of it.
pub fn heic(brand: &[u8; 4], coded: &[u8; 4]) -> Vec<u8> {
    let [image, small, depth] = PARTS;
    let exif = [b"\0\0\0\x06Exif\0\0", &exif()[..]].concat();
    let xmp = [
        b"<x:xmpmeta xmlns:x='adobe:ns:meta/'>",
        PLACE,
        b"</x:xmpmeta>",
    ]
    .concat();
    let data = [image, &exif, small, &xmp, PLACE, depth];
    let item = |id: u8, kind: &[u8; 4], rest: &[u8]| {
        atom(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], kind, rest])
    };
    let name = [PLACE, b"\0"].concat();
    let items = atom(
        b"iinf",
        &[
            &[0, 0, 0, 0, 0, 5],
            &item(1, coded, &name),
            &item(2, coded, b"\0"),
            &item(3, coded, b"\0"),
            &item(4, b"Exif", b"\0"),
            &item(5, b"mime", &[&name[..], b"application/rdf+xml\0"].concat()),
        ],
    );
    let refers = |kind: &[u8; 4], from: u8| atom(kind, &[&[0, from, 0, 1, 0, 1]]);
    let references = atom(
        b"iref",
        &[
            &[0; 4],
            &refers(b"thmb", 2),
            &refers(b"auxl", 3),
            &refers(b"cdsc", 4),
            &refers(b"cdsc", 5),
        ],
    );
    let list = atom(
        b"ipco",
        &[
            &atom(b"ispe", &[&[0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 64]]),
            &atom(b"udes", &[&[0; 4], &name]),
            &atom(b"irot", &[&[1]]),
            &atom(b"imir", &[&[1]]),
            &atom(b"colr", &[b"nclx\0\x01\0\x0d\0\x06\x80"]),
            &atom(b"auxC", &[&[0; 4], b"urn:mpeg:hevc:2015:auxid:2\0"]),
            &atom(b"uuid", &[LEFT_EYE, b"where"]),
        ],
    );
    let uses: &[u8] = &[
        0, 0, 0, 0, 0, 0, 0, 3, 0, 1, 5, 0x81, 2, 0x83, 0x84, 5, 0, 2, 1, 0x81, 0, 3, 2, 0x81, 0x86,
    ];
    let properties = atom(b"iprp", &[&list, &atom(b"ipma", &[uses])]);
    let meta = |start: usize| {
        let mut places = vec![1, 0, 0, 0, 0x44, 0, 0, 5];
        for (id, part) in [(1, 0), (2, 2), (3, 5), (4, 1), (5, 3)] {
            let at = start + data[..part].concat().len();
            places.extend([0, id, 0, 0, 0, 0, 0, 1]);
            places.extend((at as u32).to_be_bytes());
            places.extend((data[part].len() as u32).to_be_bytes());
        }
        let handler = [&[0; 8], &b"pict"[..], &[0; 12], &name].concat();
        atom(
            b"meta",
            &[
                &[0; 4],
                &atom(b"hdlr", &[&handler]),
                &atom(b"pitm", &[&[0, 0, 0, 0, 0, 1]]),
                &items,
                &references,
                &properties,
                &atom(b"iloc", &[&places]),
                &atom(b"xml ", &[&[0; 4], PLACE]),
            ],
        )
    };
    let head = ftyp(brand);
    let start = head.len() + meta(0).len() + 8;
    [
        &head[..],
        &meta(start),
        &atom(b"mdat", &data),
        &atom(b"uuid", &[&[7; 16], PLACE]),
        &atom(b"mpvd", &[PLACE]),
        b"\xff\xff\xff\xffSEFT",
        PLACE,
    ]
    .concat()
}

/// Images one after the other, as a film, with where the camera went as a track of its own.
pub fn sequence() -> Vec<u8> {
    let head = ftyp(b"avis");
    let data = [PARTS[0], PARTS[1], PLACE, PARTS[2]];
    let full = |numbers: &[u32]| {
        let numbers = numbers.iter().flat_map(|n| n.to_be_bytes());
        [vec![0; 4], numbers.collect()].concat()
    };
    let time = [&[0; 4][..], b"when", b"when", &[0; 72]].concat();
    let user = atom(b"udta", &[PLACE]);
    let movie = |start: usize| {
        let at = |part: usize| (start + data[..part].concat().len()) as u32;
        let len = |part: usize| data[part].len() as u32;
        let track = |handler: &[u8; 4], sizes: &[u32], chunks: &[u32]| {
            let sizes = [&[0, sizes.len() as u32], sizes].concat();
            let first = if chunks.len() == 2 { 2 } else { 1 };
            let runs: &[u32] = &[2, 1, first, 1, 2, 1, 1];
            let runs = if chunks.len() == 2 {
                runs
            } else {
                &[1, 1, 1, 1]
            };
            let chunks = [&[chunks.len() as u32], chunks].concat();
            let table = atom(
                b"stbl",
                &[
                    &atom(b"stsd", &[&full(&[0])]),
                    &atom(b"stsz", &[&full(&sizes)]),
                    &atom(b"stsc", &[&full(runs)]),
                    &atom(b"stco", &[&full(&chunks)]),
                ],
            );
            let here = atom(b"url ", &[&[0, 0, 0, 1]]);
            let here = atom(b"dref", &[&full(&[1]), &here]);
            let info = atom(b"minf", &[&atom(b"dinf", &[&here]), &table]);
            let name = [&[0; 8], &handler[..], &[0; 12], PLACE].concat();
            let media = [atom(b"mdhd", &[&time]), atom(b"hdlr", &[&name]), info].concat();
            atom(
                b"trak",
                &[&atom(b"tkhd", &[&time]), &atom(b"mdia", &[&media]), &user],
            )
        };
        atom(
            b"moov",
            &[
                &atom(b"mvhd", &[&time]),
                // Two samples in the first chunk, and one in the second.
                &track(b"pict", &[len(0), len(1), len(3)], &[at(0), at(3)]),
                &track(b"meta", &[len(2)], &[at(2)]),
                &user,
            ],
        )
    };
    let start = head.len() + movie(0).len() + 8;
    [head, movie(start), atom(b"mdat", &data)].concat()
}

/// Puts a TIFF together, one directory after the other.
pub struct Tiff {
    little: bool,
    pub bytes: Vec<u8>,
    /// Where the place of the next directory is written.
    next: usize,
}

impl Tiff {
    pub fn new(little: bool) -> Self {
        let head = if little {
            b"II*\0\0\0\0\0"
        } else {
            b"MM\0*\0\0\0\0"
        };
        Self {
            little,
            bytes: head.to_vec(),
            next: 4,
        }
    }

    pub fn long(&self, n: usize) -> Vec<u8> {
        let n = n as u32;
        (if self.little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        })
        .to_vec()
    }

    pub fn short(&self, n: u16) -> Vec<u8> {
        (if self.little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        })
        .to_vec()
    }

    /// Where these bytes are, as the value of a tag.
    pub fn put(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.bytes.extend(bytes);
        self.long(self.bytes.len() - bytes.len())
    }

    /// A directory that is not in the row of the others, and where it is.
    pub fn aside(&mut self, entries: Vec<(u16, u16, Vec<u8>)>) -> Vec<u8> {
        let mut found = self.short(entries.len() as u16);
        for (tag, kind, mut value) in entries {
            let size = [1, 1, 2, 4, 8, 1, 1][usize::from(kind) - 1];
            let count = value.len() / size;
            if value.len() > 4 {
                value = self.put(&value);
            }
            value.resize(4, 0);
            let parts = [self.short(tag), self.short(kind), self.long(count), value];
            found.extend(parts.concat());
        }
        found.extend([0; 4]);
        self.put(&found)
    }

    pub fn directory(mut self, entries: Vec<(u16, u16, Vec<u8>)>) -> Self {
        let at = self.aside(entries);
        let next = self.next;
        self.bytes[next..next + 4].copy_from_slice(&at);
        self.next = self.bytes.len() - 4;
        self
    }
}

/// A scan with its thumbnail, and what a camera and a program say about it before, between and after.
pub fn tiff(little: bool) -> Vec<u8> {
    let mut tiff = Tiff::new(little);
    let first = tiff.put(&[1; 32]);
    let xmp = [b"<x>", PLACE, b"</x>"].concat();
    tiff.put(PLACE);
    let second = tiff.put(&[2; 32]);
    let place = tiff.aside(vec![(29, 2, PLACE.to_vec())]);
    let camera = vec![(37500, 7, PLACE.to_vec()), (42032, 2, PLACE.to_vec())];
    let camera = tiff.aside(camera);
    let length = [tiff.long(32), tiff.long(32)].concat();
    let short = |n| tiff.short(n);
    let entries = vec![
        (256, 3, short(8)),
        (257, 3, short(8)),
        (258, 3, short(8)),
        (259, 3, short(1)),
        (262, 3, short(1)),
        (270, 2, PLACE.to_vec()),
        (273, 4, [first, second].concat()),
        (274, 3, short(6)),
        (278, 3, short(4)),
        (279, 4, length),
        (315, 2, PLACE.to_vec()),
        (700, 1, xmp),
        (33723, 7, PLACE.to_vec()),
        (34665, 4, camera),
        (34675, 7, b"<colours>".to_vec()),
        (34853, 4, place),
    ];
    let mut tiff = tiff.directory(entries);
    let small = jpeg_with_place();
    let at = tiff.put(&small);
    let length = tiff.long(small.len());
    let compression = tiff.short(6);
    tiff.directory(vec![
        (259, 3, compression),
        (305, 2, PLACE.to_vec()),
        (513, 4, at),
        (514, 4, length),
    ])
    .bytes
}

pub fn image_as(format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let image = image::DynamicImage::new_rgb8(4, 2);
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

pub fn jpeg_with_place() -> Vec<u8> {
    let plain = image_as(image::ImageFormat::Jpeg);
    [b"\xff\xd8\xff\xfe\0\x17", PLACE, &plain[2..]].concat()
}
