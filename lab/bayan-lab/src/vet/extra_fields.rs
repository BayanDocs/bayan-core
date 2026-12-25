//! ZIP extra fields: which extra fields the check accepts in a package's local and central directory headers, and in what form.
//!
//! Each header of a ZIP entry may end with extra fields (APPNOTE 4.5.1): a sequence of fields, each a 2-byte header ID, a 2-byte size and that many bytes of data. A field's data can hold any bytes, and no reader of the document needs to look at them, so the extra fields are a place inside the ZIP structures where a file can carry bytes that the rest of the check accounts for without reading. ECMA-376 Part 2 Annex B lets a package use two kinds of extra field and no other (Tables B.6 and B.7: a producer "should not use" every other kind, and a consumer need not read it). The check accepts one of them, and only in the form that its specification gives, so that no byte of an accepted field is left free:
//!
//! - **Office's padding**, the growth hint of ECMA-376 Part 2 §7.3.8 (header ID 0xA220; APPNOTE 4.6.10, "Microsoft Open Packaging Growth Hint"), which reserves room for a part to grow in place: only in a local header, where §7.3.1 (Table 1) puts it, and at most once there; its data must be the signature 0xA028, then the padding's length, then the padding, which must be zero bytes (Table 2). The length must be the padding's own: the specification calls it the padding's length when the writer created the entry, which a writer that later grows or shrinks the part in place keeps while the padding changes, and the check does not accept a number that no rule can tie to the field. In the public corpus, 1,143 documents carry 6,413 such fields, every one in a local header and with the signature; 131 of them, in 23 documents, are filled with a byte other than zero, and 6, in three documents, have a length other than their padding's.
//!
//! The other kind, **ZIP64 information** (header ID 0x0001, APPNOTE 4.5.3), is refused like every kind that the check does not accept. It carries an entry's sizes, its local header offset or its disk number when a header's own field is too small for the value and holds the marker `0xFFFFFFFF` (or `0xFFFF`) instead, and no package within the check's limits has such a value: a package is at most 512 MiB, an entry uncompresses to at most 256 MiB, and there is one disk (the test `no_size_offset_or_count_within_the_limits_needs_zip64` fails if a limit ever allows more). APPNOTE lets a writer set the markers for small values too (4.3.9.2), but ECMA-376 Part 2 Annex B uses ZIP64 records "only when needed" (Table B.1), bayan-opc's writer uses ZIP64 information only for values that need it, and no document of the public corpus has any; so an approved document never takes a reader through its handling of ZIP64, where readers differ most: bayan-opc reads only the values that markers call for and leaves the rest of the field unread, while other readers take the field's values wherever they find it, or at fixed places, or only the marked size of a local header. The data descriptor's width follows from it too: after a local header without ZIP64 information, its sizes are 4 bytes wide (APPNOTE 4.3.9 and 4.3.9.2), and the container check refuses a descriptor of the other width.
//!
//! Every other kind of extra field is refused, wherever it stands: among them NTFS times (0x000A, APPNOTE 4.5.5), Info-ZIP's extended timestamp (0x5455) and its Unix owner IDs (0x7875), which zip tools add when they pack a document again (35 documents of the public corpus have them) and which no document needs, and every kind that nobody registered. So are bytes at the end of the extra fields that form no field: bayan-opc accepts up to three zero bytes there, which some tools write.

use std::collections::BTreeSet;

use super::Rejection;

/// The header ID of Office's padding, the growth hint of ECMA-376 Part 2 §7.3.8 (APPNOTE 4.6.10).
pub const GROWTH_HINT: u16 = 0xA220;

/// The signature at the start of the growth hint's data (ECMA-376 Part 2 §7.3.8, Table 2).
pub const GROWTH_HINT_SIGNATURE: u16 = 0xA028;

/// The header whose extra fields are judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    /// A local file header.
    Local,
    /// A central directory header.
    Central,
}

/// Adds the reasons to refuse `extra`, the extra fields of a `header`.
pub fn check(extra: &[u8], header: Header, reasons: &mut BTreeSet<Rejection>) {
    let (fields, left_over) = fields(extra);
    if left_over {
        reasons.insert(Rejection::UnacceptedExtraField);
    }
    let mut growth_hints = 0_usize;
    for (id, data) in fields {
        if id == GROWTH_HINT && header == Header::Local {
            growth_hints += 1;
            if !is_growth_hint(data) {
                reasons.insert(Rejection::ExtraFieldContents);
            }
        } else {
            // Every other kind, ZIP64 information included, and Office's padding in a central directory header.
            reasons.insert(Rejection::UnacceptedExtraField);
        }
    }
    if growth_hints > 1 {
        reasons.insert(Rejection::UnacceptedExtraField);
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
