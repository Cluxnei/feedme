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
