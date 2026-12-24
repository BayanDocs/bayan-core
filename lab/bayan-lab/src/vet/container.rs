//! Bytes outside the package: the check that a `.docx` file is a ZIP package from its first byte to its last.
//!
//! bayan-opc finds a package from its end records and checks every structure it reads, but it accepts bytes before the first entry and between entries, as in a self-extracting archive, because the central directory gives every entry's position. A file can therefore begin as another format, such as RTF, and carry a clean `.docx` behind it, while Word recognizes a format from a file's content as well as its name. This module accounts for every byte of a package that bayan-opc has accepted: the local file headers, the entries' data and their data descriptors must follow one another from offset 0 without a gap up to the central directory, the central directory's headers must follow one another up to the end records, and the end records must end the file. It refuses, besides, the parts of these structures that hold any bytes a writer chooses and that no `.docx` needs: the archive comment, the entries' comments, a central directory signature (APPNOTE 4.3.13) and the extensible data of a ZIP64 end record.
//!
//! The walk reads only the fixed fields that it needs, from the structures that bayan-opc has already checked, and compares what it finds with bayan-opc's view: every local header it reaches must start the data of exactly one of bayan-opc's entries, recognized by the data's position in the file, and every entry must be reached once. Where it cannot account for a byte, it refuses the file.

use std::collections::{BTreeMap, BTreeSet};

use bayan_opc::zip::ZipArchive;

use super::Rejection;

/// The signature of a local file header.
const LOCAL_HEADER: u32 = 0x0403_4b50;
/// The fixed part of a local file header, before the name and the extra field.
const LOCAL_HEADER_SIZE: usize = 30;
/// The signature of a central directory header.
const CENTRAL_HEADER: u32 = 0x0201_4b50;
/// The fixed part of a central directory header, before the name, the extra field and the comment.
const CENTRAL_HEADER_SIZE: usize = 46;
/// The signature of the end-of-central-directory record.
const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4b50;
/// The size of the end-of-central-directory record, without its comment.
const END_OF_CENTRAL_DIRECTORY_SIZE: usize = 22;
/// The signature of the ZIP64 end-of-central-directory locator.
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
/// The size of the ZIP64 locator.
const ZIP64_LOCATOR_SIZE: usize = 20;
/// The size that a ZIP64 end-of-central-directory record without extensible data records in its size field (APPNOTE 4.3.14.1: the size of the remaining record, 56 bytes less the 12 of the signature and the size field).
const ZIP64_RECORD_WITHOUT_DATA: u64 = 44;
/// The signature of a data descriptor, which may precede it.
const DATA_DESCRIPTOR: u32 = 0x0807_4b50;
/// The general-purpose flag that announces a data descriptor.
const HAS_DATA_DESCRIPTOR: u16 = 0x0008;
/// The identifier of the ZIP64 extra field.
const ZIP64_EXTRA: u16 = 0x0001;
/// The longest comment an end-of-central-directory record can have.
const MAX_COMMENT: usize = 0xFFFF;

/// Adds the reasons to refuse `bytes`, a package that bayan-opc opened as `zip`, for bytes outside its structures and for structures that hold free-form bytes.
pub fn check(bytes: &[u8], zip: &ZipArchive<'_>, reasons: &mut BTreeSet<Rejection>) {
    let Some(directory) = directory(bytes, reasons) else {
        reasons.insert(Rejection::BytesOutsidePackage);
        return;
    };
    if !central_headers(bytes, zip, &directory, reasons) || !entries(bytes, zip, &directory) {
        reasons.insert(Rejection::BytesOutsidePackage);
    }
}

/// Where the central directory is.
struct Directory {
    /// The offset of its first header.
    start: usize,
    /// The offset where its headers must end: the ZIP64 end record if there is one, otherwise the end-of-central-directory record.
    end: usize,
}

/// Finds the central directory from the end records, as bayan-opc did, and adds a reason for an archive comment or ZIP64 extensible data. bayan-opc refuses a file in which another end-record signature follows the record whose comment ends the file, so that record holds the last signature of the file.
fn directory(bytes: &[u8], reasons: &mut BTreeSet<Rejection>) -> Option<Directory> {
    let last = bytes.len().checked_sub(END_OF_CENTRAL_DIRECTORY_SIZE)?;
    let first = last.saturating_sub(MAX_COMMENT);
    let end = (first..=last)
        .rev()
        .find(|&at| u32_at(bytes, at, 0) == Some(END_OF_CENTRAL_DIRECTORY))?;
    let comment = usize::from(u16_at(bytes, end, 20)?);
    if end + END_OF_CENTRAL_DIRECTORY_SIZE + comment != bytes.len() {
        return None;
    }
    if comment != 0 {
        reasons.insert(Rejection::ZipFreeFormBytes);
    }
    let locator = end
        .checked_sub(ZIP64_LOCATOR_SIZE)
        .filter(|&at| u32_at(bytes, at, 0) == Some(ZIP64_LOCATOR));
    let directory = match locator {
        None => Directory {
            start: usize::try_from(u32_at(bytes, end, 16)?).ok()?,
            end,
        },
        Some(locator) => {
            let record = usize::try_from(u64_at(bytes, locator, 8)?).ok()?;
            if u64_at(bytes, record, 4)? != ZIP64_RECORD_WITHOUT_DATA {
                reasons.insert(Rejection::ZipFreeFormBytes);
            }
            Directory {
                start: usize::try_from(u64_at(bytes, record, 48)?).ok()?,
                end: record,
            }
        }
    };
    (directory.start <= directory.end && directory.end <= bytes.len()).then_some(directory)
}

/// Walks the central directory's headers, in the order of bayan-opc's entries, and checks that they end exactly where the directory must end; adds a reason for an entry's comment and for a central directory signature after the headers. Returns whether every header was where bayan-opc found it.
fn central_headers(
    bytes: &[u8],
    zip: &ZipArchive<'_>,
    directory: &Directory,
    reasons: &mut BTreeSet<Rejection>,
) -> bool {
    let mut at = directory.start;
    for entry in zip.entries() {
        let (Some(CENTRAL_HEADER), Some(name), Some(extra), Some(comment)) = (
            u32_at(bytes, at, 0),
            u16_at(bytes, at, 28),
            u16_at(bytes, at, 30),
            u16_at(bytes, at, 32),
        ) else {
            return false;
        };
        let name_start = at + CENTRAL_HEADER_SIZE;
        if bytes.get(name_start..name_start + usize::from(name)) != Some(entry.name().as_bytes()) {
            return false;
        }
        if comment != 0 {
            reasons.insert(Rejection::ZipFreeFormBytes);
        }
        at = name_start + usize::from(name) + usize::from(extra) + usize::from(comment);
    }
    // bayan-opc accepts nothing between the last header and the end records but a central directory signature that fills the space exactly.
    match at.cmp(&directory.end) {
        core::cmp::Ordering::Equal => true,
        core::cmp::Ordering::Less => {
            reasons.insert(Rejection::ZipFreeFormBytes);
            true
        }
        core::cmp::Ordering::Greater => false,
    }
}

/// Walks the local file headers from offset 0 and checks that the entries, each with its header, data and data descriptor, follow one another without a gap up to the central directory, and that they are exactly bayan-opc's entries, each once.
fn entries(bytes: &[u8], zip: &ZipArchive<'_>, directory: &Directory) -> bool {
    // Each entry's data by its offset in the file. bayan-opc's raw data of an entry is a slice of `bytes`, so its position in `bytes` is the difference of the two addresses.
    let base = bytes.as_ptr().addr();
    let mut by_offset = BTreeMap::new();
    for index in 0..zip.entries().len() {
        let Ok(data) = zip.raw_data(index) else {
            return false;
        };
        let Some(offset) = data.as_ptr().addr().checked_sub(base) else {
            return false;
        };
        by_offset.insert(offset, index);
    }
    let mut visited = BTreeSet::new();
    let mut at = 0_usize;
    while at < directory.start {
        let Some(next) = entry_at(bytes, zip, &by_offset, at, &mut visited) else {
            return false;
        };
        at = next;
    }
    at == directory.start && visited.len() == zip.entries().len()
}

/// The end of the entry whose local header is at `at`, if it is one of bayan-opc's entries not seen yet.
fn entry_at(
    bytes: &[u8],
    zip: &ZipArchive<'_>,
    by_offset: &BTreeMap<usize, usize>,
    at: usize,
    visited: &mut BTreeSet<usize>,
) -> Option<usize> {
    if u32_at(bytes, at, 0)? != LOCAL_HEADER {
        return None;
    }
    let flags = u16_at(bytes, at, 6)?;
    let name = usize::from(u16_at(bytes, at, 26)?);
    let extra = usize::from(u16_at(bytes, at, 28)?);
    let extra_start = at + LOCAL_HEADER_SIZE + name;
    let data_start = extra_start + extra;
    let &index = by_offset.get(&data_start)?;
    if !visited.insert(index) {
        return None;
    }
    let entry = zip.entries().get(index)?;
    let data_end = data_start.checked_add(usize::try_from(entry.compressed_size()).ok()?)?;
    if flags & HAS_DATA_DESCRIPTOR == 0 {
        return Some(data_end);
    }
    let zip64 = has_zip64_extra(bytes.get(extra_start..data_start)?);
    let length = descriptor_length(bytes, data_end, entry, zip64)?;
    data_end.checked_add(length)
}

/// Whether the extra fields of a local header hold a ZIP64 extra field, which makes the data descriptor's sizes 8 bytes wide.
fn has_zip64_extra(extra: &[u8]) -> bool {
    let mut at = 0;
    while let (Some(id), Some(size)) = (u16_at(extra, at, 0), u16_at(extra, at, 2)) {
        if id == ZIP64_EXTRA {
            return true;
        }
        at += 4 + usize::from(size);
    }
    false
}

/// The length of the data descriptor at `at`, read in the order bayan-opc reads it: the expected width of its sizes first (8 bytes with a ZIP64 extra field, else 4), with a signature before it first, and its values equal to the central directory's.
fn descriptor_length(
    bytes: &[u8],
    at: usize,
    entry: &bayan_opc::zip::ZipEntry,
    zip64: bool,
) -> Option<usize> {
    let widths: [usize; 2] = if zip64 { [8, 4] } else { [4, 8] };
    let size_at = |offset: usize, width: usize| -> Option<u64> {
        if width == 8 {
            u64_at(bytes, at, offset)
        } else {
            u32_at(bytes, at, offset).map(u64::from)
        }
    };
    let matches = |start: usize, width: usize| -> bool {
        u32_at(bytes, at, start) == Some(entry.crc32())
            && size_at(start + 4, width) == Some(entry.compressed_size())
            && size_at(start + 4 + width, width) == Some(entry.uncompressed_size())
    };
    for width in widths {
        if u32_at(bytes, at, 0) == Some(DATA_DESCRIPTOR) && matches(4, width) {
            return Some(4 + 4 + 2 * width);
        }
        if matches(0, width) {
            return Some(4 + 2 * width);
        }
    }
    None
}

/// The little-endian field of `N` bytes at `at + offset`, if the file holds it.
fn field<const N: usize>(bytes: &[u8], at: usize, offset: usize) -> Option<[u8; N]> {
    let start = at.checked_add(offset)?;
    bytes.get(start..start.checked_add(N)?)?.try_into().ok()
}

fn u16_at(bytes: &[u8], at: usize, offset: usize) -> Option<u16> {
    field(bytes, at, offset).map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize, offset: usize) -> Option<u32> {
    field(bytes, at, offset).map(u32::from_le_bytes)
}

fn u64_at(bytes: &[u8], at: usize, offset: usize) -> Option<u64> {
    field(bytes, at, offset).map(u64::from_le_bytes)
}
