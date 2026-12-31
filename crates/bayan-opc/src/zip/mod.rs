//! The ZIP container under every package: a hardened reader and a deterministic writer, for the subset of ZIP that packages use (ECMA-376 Part 2 §7.3 and Annex B; the format itself is PKWARE's APPNOTE).
//!
//! **Reading** ([`ZipArchive`]) works on the whole archive in memory, as the engine receives it from the host. Before anything is decompressed, the reader checks the archive's structure and the [`Limits`](crate::Limits): it finds exactly one end-of-central-directory record, the one whose comment ends the input, and refuses the archive if an end-of-central-directory signature follows the start of that record, inside its comment, where readers that take the last signature they find (such as Python's zipfile) would read another record and see other entries; it follows the ZIP64 records when they are present, reads every central directory header, and compares it with the entry's local header and data descriptor, so that every tool sees the same names, sizes and checksums (Annex B.2). It refuses what packages must not contain (encryption, compression methods other than stored and DEFLATE, split archives, symbolic links and other special files), names that are unsafe or ambiguous (absolute paths, drive letters, backslashes, `.` and `..` segments, characters beyond ASCII without the flag that marks a name as UTF-8, a second name in an Info-ZIP Unicode Path extra field, duplicates, including names that differ only in the case of ASCII letters or in whether a character beyond ASCII is percent-encoded), and data that overlaps other data, a trick that lets one compressed stream appear under thousands of names. Decompression is pure Rust ([`miniz_oxide`]) into a buffer of exactly the declared size, followed by a CRC-32 check.
//!
//! **Writing** ([`ZipWriter`]) is deterministic: the same entries in the same order always give the same bytes, on every platform. Every entry gets the same timestamp (1980-01-01 00:00, the earliest a ZIP file can record, as Word writes it), no extra fields, comments or file attributes, and DEFLATE at the fixed level 6; ZIP64 records are written only when sizes or offsets need them. An entry can also be copied as it is ([`ZipWriter::add_raw`]): its compressed bytes are taken over unchanged from the original archive, which keeps untouched parts byte-identical (ADR-0018, rule 3).

mod crc32;
mod read;
mod write;

pub use read::{RawEntry, ZipArchive, ZipEntry};
pub use write::ZipWriter;

pub use crc32::crc32;

use core::cmp::Ordering;

use crate::ignore_case::common_beginning;
use crate::percent;

/// How an entry's data is stored. These are the only two methods packages may use (ECMA-376 Part 2 §7.3.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompressionMethod {
    /// Stored as it is (method 0).
    Stored,
    /// Compressed with DEFLATE (method 8).
    Deflated,
}

impl CompressionMethod {
    /// The method's number in ZIP headers.
    fn code(self) -> u16 {
        match self {
            CompressionMethod::Stored => 0,
            CompressionMethod::Deflated => 8,
        }
    }
}

/// The signature of a local file header.
const LOCAL_HEADER: u32 = 0x0403_4B50;
/// The signature of a central directory file header.
const CENTRAL_HEADER: u32 = 0x0201_4B50;
/// The signature of the end-of-central-directory record.
const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4B50;
/// The signature of the ZIP64 end-of-central-directory record.
const ZIP64_END_OF_CENTRAL_DIRECTORY: u32 = 0x0606_4B50;
/// The signature of the ZIP64 end-of-central-directory locator.
const ZIP64_LOCATOR: u32 = 0x0706_4B50;
/// The optional signature of a data descriptor.
const DATA_DESCRIPTOR: u32 = 0x0807_4B50;
/// The signature of the central directory's digital signature record, which readers ignore (Annex B, Table B.1).
const DIGITAL_SIGNATURE: u32 = 0x0505_4B50;
/// The header ID of the ZIP64 extended information extra field.
const ZIP64_EXTRA: u16 = 0x0001;
/// The header ID of the Info-ZIP Unicode Path extra field (APPNOTE 4.6.9), which carries a second, UTF-8 copy of an entry's name.
const UNICODE_PATH_EXTRA: u16 = 0x7075;

/// The fixed size of a local file header.
const LOCAL_HEADER_SIZE: usize = 30;
/// The fixed size of a central directory file header.
const CENTRAL_HEADER_SIZE: usize = 46;
/// The fixed size of the end-of-central-directory record.
const END_OF_CENTRAL_DIRECTORY_SIZE: usize = 22;
/// The size of the ZIP64 end-of-central-directory locator.
const ZIP64_LOCATOR_SIZE: usize = 20;
/// The fixed size of the ZIP64 end-of-central-directory record.
const ZIP64_END_OF_CENTRAL_DIRECTORY_SIZE: usize = 56;

/// General purpose flag bits.
mod flags {
    /// The entry is encrypted.
    pub(super) const ENCRYPTED: u16 = 1 << 0;
    /// Sizes and checksum follow the data in a data descriptor.
    pub(super) const DATA_DESCRIPTOR: u16 = 1 << 3;
    /// The entry holds patch data.
    pub(super) const PATCHED: u16 = 1 << 5;
    /// Strong encryption.
    pub(super) const STRONG_ENCRYPTION: u16 = 1 << 6;
    /// The name is UTF-8 (the language encoding flag).
    pub(super) const UTF8: u16 = 1 << 11;
    /// Local header values are masked (central directory encryption).
    pub(super) const MASKED: u16 = 1 << 13;
    /// The bits whose values the local and central headers must agree on. For a name beyond ASCII, [`UTF8`] must agree too, which the reader checks separately.
    pub(super) const COMPARED: u16 =
        ENCRYPTED | DATA_DESCRIPTOR | PATCHED | STRONG_ENCRYPTION | MASKED;
}

/// Checks that `name` is a safe entry name: not empty, relative, with forward slashes only, without a drive letter, control characters, or empty, `.` or `..` segments. A name that ends with `/` names a folder. Returns whether it does, or `None` for an unsafe name.
pub(crate) fn check_name(name: &str) -> Option<bool> {
    if name.starts_with('/')
        || name
            .chars()
            .any(|character| character == '\\' || character.is_control())
    {
        return None;
    }
    let (path, folder) = match name.strip_suffix('/') {
        Some(path) => (path, true),
        None => (name, false),
    };
    if path.is_empty() {
        return None;
    }
    for (index, segment) in path.split('/').enumerate() {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        // `C:` or `C:name` would make a Windows path that ignores the folder it is extracted to.
        let mut characters = segment.chars();
        if index == 0
            && characters
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic())
            && characters.next() == Some(':')
        {
            return None;
        }
    }
    Some(folder)
}

/// The key under which two entry names are the same: every character beyond ASCII percent-encoded in UTF-8, as a tool that turns names into URIs writes it, then ASCII letters, hexadecimal digits included, in lower case (the equivalence of part names, §6.2.2.3). So `é`, `%C3%A9` and `%c3%a9` are one name, and so are a character that part names may hold only percent-encoded, such as U+E000, and its encoding: [`PartName::from_zip_name`](crate::PartName::from_zip_name) reads the encoded form as a part and the raw one as no part at all, but other tools see one name twice. For part names, two keys are equal exactly when the part names are equivalent.
pub(crate) fn equivalence_key(name: &str) -> String {
    let mut key = percent::encode_non_ascii(name).into_owned();
    key.make_ascii_lowercase();
    key
}

/// How the [`equivalence_key`]s of two names compare, found on the names themselves: nothing here copies a name, because an archive may hold ten thousand names of a kilobyte each.
pub(crate) fn compare_keys(left: &str, right: &str) -> Ordering {
    // What a byte becomes in the key does not depend on the bytes around it, so what both names spell alike can be left out, also when that ends inside a character or a percent-encoded sequence.
    let after = |name, length| <[u8]>::get(name, length..).unwrap_or_default();
    let (mut left, mut right) = (left.as_bytes(), right.as_bytes());
    loop {
        let same = common_beginning(left, right);
        (left, right) = (after(left, same), after(right, same));
        if starts_with_encoded(right, left) {
            (left, right) = (after(left, 1), after(right, 3));
        } else if starts_with_encoded(left, right) {
            (left, right) = (after(left, 3), after(right, 1));
        } else {
            // Here the keys differ within the next three bytes, or a name ends.
            return key_bytes(left).cmp(key_bytes(right));
        }
    }
}

/// Whether `encoded` starts with the percent-encoded form of the byte that `raw` starts with, which is beyond ASCII.
fn starts_with_encoded(encoded: &[u8], raw: &[u8]) -> bool {
    raw.first()
        .is_some_and(|&byte| !byte.is_ascii() && percent::encoded_byte(encoded, 0) == Some(byte))
}

/// The bytes of the [`equivalence_key`] of `name`, one after the other: three for each byte beyond ASCII, and one for each other byte.
fn key_bytes(name: &[u8]) -> impl Iterator<Item = u8> {
    name.iter().flat_map(|&byte| {
        let (written, length) = if byte.is_ascii() {
            ([byte.to_ascii_lowercase(), 0, 0], 1)
        } else {
            (percent::encode_byte(byte), 3)
        };
        written.into_iter().take(length)
    })
}

/// An entry name while the reader looks for equivalent ones: two are equal exactly when their [`equivalence_key`]s are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EquivalentName<'a> {
    /// A hash of the key, FNV-1a, by which names are ordered first, because comparing two numbers is much faster than comparing two names. Names whose hashes are equal although their keys differ, which someone can make on purpose, are told apart by the keys, only more slowly.
    hash: u64,
    name: &'a str,
}

impl<'a> EquivalentName<'a> {
    /// `name`, ready to be compared.
    pub(crate) fn new(name: &'a str) -> Self {
        let hash = key_bytes(name.as_bytes()).fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
        });
        Self { hash, name }
    }
}

impl PartialEq for EquivalentName<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for EquivalentName<'_> {}

impl PartialOrd for EquivalentName<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for EquivalentName<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.hash.cmp(&other.hash)).then_with(|| compare_keys(self.name, other.name))
    }
}

/// The little-endian `u16` at `at`, if the input is long enough.
fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

/// The little-endian `u32` at `at`, if the input is long enough.
fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// The little-endian `u64` at `at`, if the input is long enough.
fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::ignore_case::every_sequence;

    #[test]
    fn accepts_ordinary_names_and_folders() {
        assert_eq!(check_name("[Content_Types].xml"), Some(false));
        assert_eq!(check_name("word/document.xml"), Some(false));
        assert_eq!(check_name("word/_rels/document.xml.rels"), Some(false));
        assert_eq!(check_name("word/"), Some(true));
        assert_eq!(check_name("média/é.png"), Some(false));
        assert_eq!(check_name("ab:/c"), Some(false));
        assert_eq!(check_name("x/a:b"), Some(false));
        assert_eq!(check_name(".rels/x"), Some(false));
        assert_eq!(check_name("x.y/..z"), Some(false));
    }

    #[test]
    fn refuses_unsafe_names() {
        for name in [
            "",
            "/",
            "/word/document.xml",
            "//server/share",
            "word\\document.xml",
            "..\\evil",
            "../evil",
            "word/../../evil",
            "word/./document.xml",
            "./word",
            "word/..",
            "word//document.xml",
            "word//",
            "C:/Windows/evil",
            "c:evil",
            "a:b/c",
            "word/doc\0.xml",
            "word/doc\n.xml",
            "word/doc\u{7f}.xml",
            "word/doc\u{85}.xml",
        ] {
            assert_eq!(check_name(name), None, "{name:?}");
        }
    }

    /// Every short name of what the key treats in its own way: a letter in both cases and a character between them, a character beyond ASCII, its percent-encoded bytes, one in each case, and a percent sign alone.
    fn short_names() -> Vec<String> {
        every_sequence(&["a", "A", "_", "é", "%c3", "%A9", "%"], 3)
    }

    #[test]
    fn compares_names_without_their_keys_as_the_keys_compare() {
        let names = short_names();
        let keys: Vec<String> = names.iter().map(|name| equivalence_key(name)).collect();
        for (left, left_key) in names.iter().zip(&keys) {
            for (right, right_key) in names.iter().zip(&keys) {
                let expected = left_key.cmp(right_key);
                assert_eq!(compare_keys(left, right), expected, "{left:?} {right:?}");
            }
        }
    }

    #[test]
    fn compares_names_that_begin_alike_however_long_their_beginning() {
        let endings = every_sequence(&["a", "B", "%C3%A9", "é", "É"], 2);
        for length in 0..40 {
            let beginning: String = "wORd/média%20".chars().cycle().take(length).collect();
            let other_beginning = beginning.to_ascii_uppercase();
            for left in &endings {
                for right in &endings {
                    let left = format!("{beginning}{left}");
                    let right = format!("{other_beginning}{right}");
                    assert_eq!(
                        compare_keys(&left, &right),
                        equivalence_key(&left).cmp(&equivalence_key(&right)),
                        "{left:?} {right:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn finds_exactly_the_equivalent_names_equal() {
        let names = short_names();
        for left in &names {
            for right in &names {
                let equivalent = equivalence_key(left) == equivalence_key(right);
                let (one, other) = (EquivalentName::new(left), EquivalentName::new(right));
                assert_eq!(one == other, equivalent, "{one:?} {other:?}");
                assert_eq!(one.cmp(&other).is_eq(), equivalent, "{one:?} {other:?}");
                // The hash alone tells these names apart, so that names rarely need to be compared.
                assert_eq!(one.hash == other.hash, equivalent, "{one:?} {other:?}");
            }
        }
    }

    #[test]
    fn tells_names_apart_whose_hashes_are_equal() {
        // Someone can choose names so that their hashes are equal: the names themselves then decide.
        let hash = 1;
        let names = ["b", "a", "A", "%C3", "é"].map(|name| EquivalentName { hash, name });
        let mut sorted = names;
        sorted.sort();
        assert_eq!(sorted.map(|name| name.name), ["%C3", "é", "a", "A", "b"]);
        let distinct: BTreeSet<_> = names.into_iter().collect();
        assert_eq!(distinct.len(), 4);
    }

    #[test]
    fn compares_names_like_part_names() {
        assert_eq!(equivalence_key("Word/Document.XML"), "word/document.xml");
        assert_eq!(equivalence_key("M%C3%A9dia/x"), equivalence_key("Média/X"));
        assert_ne!(equivalence_key("%C3%A9"), equivalence_key("%C3%89"));
        assert_ne!(equivalence_key("a%41"), equivalence_key("aa"));
        // Characters that part names hold only percent-encoded are the same raw and encoded too.
        assert_eq!(equivalence_key("a\u{E000}"), equivalence_key("A%ee%80%80"));
        assert_eq!(equivalence_key("\u{FFFE}"), equivalence_key("%EF%BF%BE"));
        assert_eq!(equivalence_key("\u{10FFFF}"), "%f4%8f%bf%bf");
        assert_ne!(equivalence_key("%EE%80%80"), equivalence_key("%EE%80%81"));
    }
}
