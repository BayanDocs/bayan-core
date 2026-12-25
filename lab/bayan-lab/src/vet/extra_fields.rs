//! ZIP extra fields: which extra fields the check accepts in a package's local and central directory headers, and in what form.
//!
//! Each header of a ZIP entry may end with extra fields (APPNOTE 4.5.1): a sequence of fields, each a 2-byte header ID, a 2-byte size and that many bytes of data. A field's data can hold any bytes, and no reader of the document needs to look at them, so the extra fields are a place inside the ZIP structures where a file can carry bytes that the rest of the check accounts for without reading. ECMA-376 Part 2 Annex B lets a package use two kinds of extra field and no other (Tables B.6 and B.7: a producer "should not use" every other kind, and a consumer need not read it), and the check accepts exactly these two, each only in the form that its specification gives, so that no byte of an accepted field is left free:
//!
//! - **Office's padding**, the growth hint of ECMA-376 Part 2 §7.3.8 (header ID 0xA220; APPNOTE 4.6.10, "Microsoft Open Packaging Growth Hint"), which reserves room for a part to grow in place: only in a local header, where §7.3.1 (Table 1) puts it, and at most once there; its data must be the signature 0xA028, then the padding's length, then the padding, which must be zero bytes (Table 2). The length must be the padding's own: the specification calls it the padding's length when the writer created the entry, which a writer that later grows or shrinks the part in place keeps while the padding changes, and the check does not accept a number that no rule can tie to the field. In the public corpus, 1,143 documents carry 6,413 such fields, every one in a local header and with the signature; 131 of them, in 23 documents, are filled with a byte other than zero, and 6, in three documents, have a length other than their padding's.
//! - **ZIP64 information** (header ID 0x0001, APPNOTE 4.5.3) where its header calls for it and as it calls for it, at most once: a field of the header that holds the marker (`0xFFFFFFFF`, or `0xFFFF` for the disk number) sends readers to the ZIP64 information for its value, and only such fields' values may stand there (APPNOTE: they "MUST only appear if the corresponding Local or Central directory record field is set to 0xFFFF or 0xFFFFFFFF"). In a central directory header, the field must hold exactly the values of the fields that hold the marker, in APPNOTE's order (the uncompressed size, the compressed size and the local header offset, 8 bytes each, then the disk number, 4 bytes), and they must be the entry's values as bayan-opc reads them (the disk number 0). In a local header, it must hold exactly both sizes, uncompressed first, and only when both size fields hold the marker (APPNOTE: "This entry in the Local header MUST include BOTH original and compressed file size fields"); the sizes must be the entry's, or both zero where a data descriptor follows the data and gives them (APPNOTE 4.4.4). No document of the public corpus has ZIP64 information. bayan-opc reads only the values that markers call for and leaves the rest of the field unread, so a field that no marker calls for, or one with more values than the markers call for, would let a reader that takes the field's values wherever it finds them, or at fixed places, read other sizes or another offset than bayan-opc; and with one size marker in a local header, bayan-opc reads both sizes from the field, while a reader that reads only the marked size from it reads the field's first value. Where the two headers give an entry different sizes, bayan-opc refuses the package itself.
//!
//! Every other kind of extra field is refused, wherever it stands: among them NTFS times (0x000A, APPNOTE 4.5.5), Info-ZIP's extended timestamp (0x5455) and its Unix owner IDs (0x7875), which zip tools add when they pack a document again (35 documents of the public corpus have them) and which no document needs, and every kind that nobody registered. So are bytes at the end of the extra fields that form no field: bayan-opc accepts up to three zero bytes there, which some tools write.

use std::collections::BTreeSet;

use bayan_opc::zip::ZipEntry;

use super::Rejection;

/// The header ID of ZIP64 information (APPNOTE 4.5.3).
pub const ZIP64: u16 = 0x0001;

/// The header ID of Office's padding, the growth hint of ECMA-376 Part 2 §7.3.8 (APPNOTE 4.6.10).
pub const GROWTH_HINT: u16 = 0xA220;

/// The signature at the start of the growth hint's data (ECMA-376 Part 2 §7.3.8, Table 2).
pub const GROWTH_HINT_SIGNATURE: u16 = 0xA028;

/// The value of a 32-bit size or offset field that sends readers to the ZIP64 information.
const MARKER: u32 = u32::MAX;

/// The value of a central directory header's disk number field that sends readers to the ZIP64 information.
const DISK_MARKER: u16 = u16::MAX;

/// The fields of a header that decide what its extra fields may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    /// A local file header.
    Local {
        /// Its compressed size field.
        compressed: u32,
        /// Its uncompressed size field.
        uncompressed: u32,
        /// Whether a data descriptor follows the entry's data (general-purpose flag 3).
        descriptor: bool,
    },
    /// A central directory header.
    Central {
        /// Its compressed size field.
        compressed: u32,
        /// Its uncompressed size field.
        uncompressed: u32,
        /// Its field with the offset of the entry's local header.
        offset: u32,
        /// Its field with the number of the disk on which the entry starts.
        disk: u16,
    },
}

/// Adds the reasons to refuse `extra`, the extra fields of `header`, which is one of `entry`'s two headers.
pub fn check(extra: &[u8], header: Header, entry: &ZipEntry, reasons: &mut BTreeSet<Rejection>) {
    let (fields, left_over) = fields(extra);
    if left_over {
        reasons.insert(Rejection::UnacceptedExtraField);
    }
    let mut growth_hints = 0_usize;
    let mut zip64 = None;
    for (id, data) in fields {
        match (id, header) {
            (GROWTH_HINT, Header::Local { .. }) => {
                growth_hints += 1;
                if !is_growth_hint(data) {
                    reasons.insert(Rejection::ExtraFieldContents);
                }
            }
            // bayan-opc refuses a second ZIP64 field.
            (ZIP64, _) if zip64.is_none() => zip64 = Some(data),
            // Every other kind; Office's padding in a central directory header; a second ZIP64 field.
            _ => {
                reasons.insert(Rejection::UnacceptedExtraField);
            }
        }
    }
    if growth_hints > 1 {
        reasons.insert(Rejection::UnacceptedExtraField);
    }
    if !zip64_as_called_for(zip64, header, entry) {
        reasons.insert(Rejection::ExtraFieldContents);
    }
}

/// The fields of `extra`, in order, each its header ID and its data, and whether bytes are left after them that form no field.
fn fields(mut extra: &[u8]) -> (Vec<(u16, &[u8])>, bool) {
    let mut fields = Vec::new();
    while let Some((&[id_low, id_high, size_low, size_high], rest)) = extra.split_first_chunk::<4>()
    {
        let size = usize::from(u16::from_le_bytes([size_low, size_high]));
        let Some((data, rest)) = rest.split_at_checked(size) else {
            return (fields, true);
        };
        fields.push((u16::from_le_bytes([id_low, id_high]), data));
        extra = rest;
    }
    (fields, !extra.is_empty())
}

/// Whether `data` is the data of Office's padding in the form its specification gives (ECMA-376 Part 2 §7.3.8, Table 2): the signature 0xA028, the padding's length, and the padding, zero bytes.
fn is_growth_hint(data: &[u8]) -> bool {
    let Some((signature, rest)) = data.split_first_chunk::<2>() else {
        return false;
    };
    let Some((length, padding)) = rest.split_first_chunk::<2>() else {
        return false;
    };
    u16::from_le_bytes(*signature) == GROWTH_HINT_SIGNATURE
        && usize::from(u16::from_le_bytes(*length)) == padding.len()
        && padding.iter().all(|&byte| byte == 0)
}

/// Whether `zip64`, the data of the header's ZIP64 information if it has any, is exactly what `header` calls for, with `entry`'s values as bayan-opc reads them (see the module's documentation).
fn zip64_as_called_for(zip64: Option<&[u8]>, header: Header, entry: &ZipEntry) -> bool {
    let mut sizes = entry.uncompressed_size().to_le_bytes().to_vec();
    sizes.extend_from_slice(&entry.compressed_size().to_le_bytes());
    match header {
        Header::Local {
            compressed,
            uncompressed,
            descriptor,
        } => match (uncompressed == MARKER, compressed == MARKER, zip64) {
            (false, false, None) => true,
            (true, true, Some(data)) => data == sizes || (descriptor && data == [0; 16]),
            _ => false,
        },
        Header::Central {
            compressed,
            uncompressed,
            offset,
            disk,
        } => {
            let mut called_for = Vec::new();
            if uncompressed == MARKER {
                called_for.extend_from_slice(&entry.uncompressed_size().to_le_bytes());
            }
            if compressed == MARKER {
                called_for.extend_from_slice(&entry.compressed_size().to_le_bytes());
            }
            if offset == MARKER {
                called_for.extend_from_slice(&entry.header_offset().to_le_bytes());
            }
            if disk == DISK_MARKER {
                called_for.extend_from_slice(&0_u32.to_le_bytes());
            }
            match zip64 {
                // bayan-opc refuses a marker without ZIP64 information already.
                None => called_for.is_empty(),
                Some(data) => !called_for.is_empty() && data == called_for,
            }
        }
    }
}
