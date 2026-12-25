//! Bytes outside the package: the check that a `.docx` file is a ZIP package from its first byte to its last.
//!
//! bayan-opc finds a package from its end records and checks every structure it reads, but it accepts bytes before the first entry and between entries, as in a self-extracting archive, because the central directory gives every entry's position. A file can therefore begin as another format, such as RTF, and carry a clean `.docx` behind it, while Word recognizes a format from a file's content as well as its name. This module accounts for every byte of a package that bayan-opc has accepted: the local file headers, the entries' data and their data descriptors must follow one another from offset 0 without a gap up to the central directory, the central directory's headers must follow one another up to the end records, and the end records must end the file. It refuses, besides, the parts of these structures that hold any bytes a writer chooses and that no `.docx` needs: the archive comment, the entries' comments, a central directory signature (APPNOTE 4.3.13) and the extensible data of a ZIP64 end record; and the ZIP64 end records themselves, which an archive needs only for more entries or a larger central directory than any package within the check's limits has.
//!
//! The walk reads only the fixed fields that it needs, from the structures that bayan-opc has already checked, and compares what it finds with bayan-opc's view: it must reach every entry exactly where bayan-opc found the entry's local header ([`ZipEntry::header_offset`], the offset that the entry's central directory header gives), and that local header must end exactly where bayan-opc found the entry's data ([`ZipEntry::data_offset`]); every entry must be reached once. A local header that no central directory header points to, such as a fake one whose name runs over hidden bytes up to a real entry's data, is never taken for an entry. Where it cannot account for a byte, it refuses the file.
//!
//! The extra fields of every local header and every central directory header, which hold any bytes a writer chooses inside the structures that the walk accounts for, are judged by [`extra_fields`]: only Office's padding, in a local header and in the form its specification gives.
//!
//! A data descriptor's sizes must be as wide as its local header calls for: 8 bytes after ZIP64 information, which the check refuses, and 4 bytes otherwise (APPNOTE 4.3.9 and 4.3.9.2). bayan-opc reads the other width too, because some tools write it, and the walk reads descriptors as bayan-opc does to account for their bytes; but a reader that follows the local header would read such a descriptor otherwise and look for the next header elsewhere, so the check refuses it.

use std::collections::{BTreeMap, BTreeSet};

use bayan_opc::zip::{ZipArchive, ZipEntry};

use super::Rejection;
use super::extra_fields::{self, Header};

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

/// Adds the reasons to refuse `bytes`, a package that bayan-opc opened as `zip`, for bytes outside its structures, for structures that hold free-form bytes, and for extra fields that the check does not accept.
pub fn check(bytes: &[u8], zip: &ZipArchive<'_>, reasons: &mut BTreeSet<Rejection>) {
    let accounted = directory(bytes, reasons).is_some_and(|directory| {
        central_headers(bytes, zip, &directory, reasons) && entries(bytes, zip, &directory)
    });
    if !accounted {
        reasons.insert(Rejection::BytesOutsidePackage);
    }
    // Every local header is judged, also where the walk stopped before it.
    for entry in zip.entries() {
        if local_header(bytes, entry, reasons).is_none() {
            reasons.insert(Rejection::BytesOutsidePackage);
        }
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
            // An archive needs ZIP64 end records only for more than 65,535 entries or a central directory beyond 4 GiB (ECMA-376 Part 2 Annex B, Table B.1: "used only when needed"), which no package within the check's limits has.
            reasons.insert(Rejection::Zip64EndRecords);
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

/// Walks the central directory's headers, in the order of bayan-opc's entries, and checks that they end exactly where the directory must end; adds the reasons for each header's comment and extra fields ([`central_header`]) and for a central directory signature after the headers. Returns `false` if a header was not where bayan-opc found it.
fn central_headers(
    bytes: &[u8],
    zip: &ZipArchive<'_>,
    directory: &Directory,
    reasons: &mut BTreeSet<Rejection>,
) -> bool {
    let mut at = directory.start;
    for entry in zip.entries() {
        let Some(next) = central_header(bytes, at, entry, reasons) else {
            return false;
        };
        at = next;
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

/// The end of the central directory header at `at`, which must be `entry`'s; adds a reason for its comment and for extra fields that the check does not accept. `None` if it is not there.
fn central_header(
    bytes: &[u8],
    at: usize,
    entry: &ZipEntry,
    reasons: &mut BTreeSet<Rejection>,
) -> Option<usize> {
    if u32_at(bytes, at, 0)? != CENTRAL_HEADER {
        return None;
    }
    let name = usize::from(u16_at(bytes, at, 28)?);
    let extra = usize::from(u16_at(bytes, at, 30)?);
    let comment = usize::from(u16_at(bytes, at, 32)?);
    let name_start = at.checked_add(CENTRAL_HEADER_SIZE)?;
    let extra_start = name_start.checked_add(name)?;
    if bytes.get(name_start..extra_start)? != entry.name().as_bytes() {
        return None;
    }
    let extra_end = extra_start.checked_add(extra)?;
    extra_fields::check(bytes.get(extra_start..extra_end)?, Header::Central, reasons);
    if comment != 0 {
        reasons.insert(Rejection::ZipFreeFormBytes);
    }
    extra_end.checked_add(comment)
}

/// Adds the reasons to refuse `entry`'s local header, which bayan-opc found at [`ZipEntry::header_offset`]: for its extra fields, which end where bayan-opc found the entry's data, and, if the header announces a data descriptor, for the width of the descriptor's sizes after the data. `None` if a field is not there, which cannot be for a header and a descriptor that bayan-opc read.
fn local_header(bytes: &[u8], entry: &ZipEntry, reasons: &mut BTreeSet<Rejection>) -> Option<()> {
    let at = usize::try_from(entry.header_offset()).ok()?;
    let flags = u16_at(bytes, at, 6)?;
    let name = usize::from(u16_at(bytes, at, 26)?);
    let extra_start = at.checked_add(LOCAL_HEADER_SIZE)?.checked_add(name)?;
    let data_start = usize::try_from(entry.data_offset()).ok()?;
    let extra = bytes.get(extra_start..data_start)?;
    extra_fields::check(extra, Header::Local, reasons);
    if flags & HAS_DATA_DESCRIPTOR != 0 {
        let data_end = data_start.checked_add(usize::try_from(entry.compressed_size()).ok()?)?;
        if !descriptor(bytes, data_end, entry, zip64_extra(extra).is_some())?.expected_width {
            reasons.insert(Rejection::DescriptorWidth);
        }
    }
    Some(())
}

/// Walks the local file headers from offset 0 and checks that the entries, each with its header, data and data descriptor, follow one another without a gap up to the central directory, each starting exactly where bayan-opc found its local header, and that they are exactly bayan-opc's entries, each once.
fn entries(bytes: &[u8], zip: &ZipArchive<'_>, directory: &Directory) -> bool {
    // Each entry by the offset of its local header.
    let mut by_header = BTreeMap::new();
    for (index, entry) in zip.entries().iter().enumerate() {
        let Ok(header) = usize::try_from(entry.header_offset()) else {
            return false;
        };
        if by_header.insert(header, index).is_some() {
            return false;
        }
    }
    let mut visited = 0_usize;
    let mut at = 0_usize;
    while at < directory.start {
        // The walk only moves forward, so each entry is reached at most once.
        let Some(&index) = by_header.get(&at) else {
            return false;
        };
        let Some(next) = zip
            .entries()
            .get(index)
            .and_then(|entry| entry_at(bytes, entry, at))
        else {
            return false;
        };
        visited += 1;
        at = next;
    }
    at == directory.start && visited == zip.entries().len()
}

/// The end of `entry`, whose local header is at `at`: the local header must end exactly where bayan-opc found the entry's data.
fn entry_at(bytes: &[u8], entry: &ZipEntry, at: usize) -> Option<usize> {
    if u32_at(bytes, at, 0)? != LOCAL_HEADER {
        return None;
    }
    let flags = u16_at(bytes, at, 6)?;
    let name = usize::from(u16_at(bytes, at, 26)?);
    let extra = usize::from(u16_at(bytes, at, 28)?);
    let extra_start = at.checked_add(LOCAL_HEADER_SIZE)?.checked_add(name)?;
    let data_start = usize::try_from(entry.data_offset()).ok()?;
    if extra_start.checked_add(extra)? != data_start {
        return None;
    }
    let data_end = data_start.checked_add(usize::try_from(entry.compressed_size()).ok()?)?;
    if flags & HAS_DATA_DESCRIPTOR == 0 {
        return Some(data_end);
    }
    let zip64 = zip64_extra(bytes.get(extra_start..data_start)?).is_some();
    data_end.checked_add(descriptor(bytes, data_end, entry, zip64)?.length)
}

/// The data of the ZIP64 extra field among the extra fields `extra`, if they hold one, read as bayan-opc reads it. In a local header, it makes the data descriptor's sizes 8 bytes wide (APPNOTE 4.3.9.2).
fn zip64_extra(extra: &[u8]) -> Option<&[u8]> {
    let mut at = 0_usize;
    while let (Some(id), Some(size)) = (u16_at(extra, at, 0), u16_at(extra, at, 2)) {
        let start = at.checked_add(4)?;
        let end = start.checked_add(usize::from(size))?;
        if id == ZIP64_EXTRA {
            return extra.get(start..end);
        }
        at = end;
    }
    None
}

/// A data descriptor as bayan-opc reads it.
struct Descriptor {
    /// Its length, the signature included.
    length: usize,
    /// Whether its sizes are as wide as the local header calls for.
    expected_width: bool,
}

/// The data descriptor at `at`, read in the order bayan-opc reads it: with the width of its sizes that the local header calls for first (8 bytes with a ZIP64 extra field, else 4; APPNOTE 4.3.9 and 4.3.9.2), then with the other width, which bayan-opc reads too because some tools write it, each with a signature before it first, and its values equal to the central directory's.
fn descriptor(bytes: &[u8], at: usize, entry: &ZipEntry, zip64: bool) -> Option<Descriptor> {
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
    for (index, width) in widths.into_iter().enumerate() {
        let expected_width = index == 0;
        if u32_at(bytes, at, 0) == Some(DATA_DESCRIPTOR) && matches(4, width) {
            return Some(Descriptor {
                length: 4 + 4 + 2 * width,
                expected_width,
            });
        }
        if matches(0, width) {
            return Some(Descriptor {
                length: 4 + 2 * width,
                expected_width,
            });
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
