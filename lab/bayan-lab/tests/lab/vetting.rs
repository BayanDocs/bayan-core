//! The document safety check of LAB-002 (AC-5), through its public interface: a crafted package for each of its rules, each refused for that rule, and clean packages, accepted.
//!
//! Every package is built here, in memory, by `support`, so that a checkout of bayan-core brings no hostile file onto the reference machine; the instructions of the fields that fetch or run something name nothing that exists. The packages are clean but for the one flaw each test gives them, so each refusal shows that its rule, and not another, refuses it; where the scanner or bayan-opc accept a flaw that the check refuses, the test shows that too.

use std::collections::BTreeSet;

use bayan_lab::hash::Sha256;
use bayan_lab::manifest::{Document, GroundTruth, Provenance, Tier};
use bayan_lab::scan::{Limits, scan};
use bayan_lab::vet::fields::ACTIVE;
use bayan_lab::vet::policy::{Samples, policy};
use bayan_lab::vet::{Rejection, vet};
use bayan_opc::{PackageWriter, PartName, Relationship, RelationshipSource, TargetMode};
use proptest::prelude::*;

use crate::support::{
    DOCUMENT_TYPE, Docx, ZipEntry, ZipLayout, document_xml, local_header, rel, zip, zip_with,
};

/// WordprocessingML's namespace declaration.
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
/// The namespace declarations of the parts that hold stories, like the main document's.
const STORY: &str = concat!(
    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
    r#"xmlns:v="urn:schemas-microsoft-com:vml" "#,
    r#"xmlns:o="urn:schemas-microsoft-com:office:office""#,
);

const STYLES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
const SETTINGS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";
const WEB_SETTINGS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.webSettings+xml";
const FONT_TABLE_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml";
const HEADER_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const FOOTER_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
const FOOTNOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml";
const ENDNOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml";
const COMMENTS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const GLOSSARY_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.glossary+xml";
const CHART_TYPE: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const THEME_TYPE: &str = "application/vnd.openxmlformats-officedocument.theme+xml";
const CORE_TYPE: &str = "application/vnd.openxmlformats-package.core-properties+xml";
const APP_TYPE: &str = "application/vnd.openxmlformats-officedocument.extended-properties+xml";
const PEOPLE_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml";
const CUSTOM_XML_PROPS_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

/// The relationship types of Microsoft's extensions that the tests use.
mod ms {
    pub const VBA_PROJECT: &str =
        "http://schemas.microsoft.com/office/2006/relationships/vbaProject";
    pub const KEY_MAP: &str =
        "http://schemas.microsoft.com/office/2006/relationships/keyMapCustomizations";
    pub const RIBBON: &str =
        "http://schemas.microsoft.com/office/2007/relationships/ui/extensibility";
    pub const ACTIVEX_BINARY: &str =
        "http://schemas.microsoft.com/office/2006/relationships/activeXControlBinary";
    pub const WEB_EXTENSION: &str =
        "http://schemas.microsoft.com/office/2011/relationships/webextension";
    pub const PEOPLE: &str = "http://schemas.microsoft.com/office/2011/relationships/people";
}

fn reasons(bytes: &[u8]) -> BTreeSet<Rejection> {
    let first = vet(bytes, &Limits::DEFAULT);
    // The check is deterministic: the same bytes always get the same verdict.
    assert_eq!(vet(bytes, &Limits::DEFAULT), first);
    first
}

#[track_caller]
fn assert_accepted(bytes: &[u8]) {
    let found = reasons(bytes);
    assert!(found.is_empty(), "refused: {found:?}");
}

#[track_caller]
fn assert_refused(bytes: &[u8], reason: Rejection) {
    let found = reasons(bytes);
    assert!(
        found.contains(&reason),
        "{reason:?} expected, found {found:?}"
    );
}

#[track_caller]
fn assert_refused_only(bytes: &[u8], reason: Rejection) {
    assert_eq!(reasons(bytes), BTreeSet::from([reason]));
}

/// A package whose main document part's body is `body`.
fn body(body: &str) -> Vec<u8> {
    Docx::new(body).bytes()
}

/// A paragraph with a complex field whose instruction is written in runs, one per piece of `instruction`.
fn complex(instruction: &[&str]) -> String {
    let mut xml = String::from(r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#);
    for piece in instruction {
        xml.push_str(&format!(
            r#"<w:r><w:instrText xml:space="preserve">{piece}</w:instrText></w:r>"#
        ));
    }
    xml.push_str(r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#);
    xml
}

/// A paragraph with a simple field.
fn simple(instruction: &str) -> String {
    format!(
        r#"<w:p><w:fldSimple w:instr="{instruction}"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#
    )
}

/// A clean package with many kinds of accepted parts and markup.
fn rich() -> Docx {
    let header = format!(
        r#"<w:hdr {STORY}>{}</w:hdr>"#,
        complex(&[" PAGE ", "\\* MERGEFORMAT "])
    );
    let footer = format!(r#"<w:ftr {STORY}>{}</w:ftr>"#, simple("NUMPAGES"));
    let footnotes = format!(
        r#"<w:footnotes {STORY}><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
        complex(&["NOTEREF _Ref1 \\h"])
    );
    let endnotes =
        format!(r#"<w:endnotes {STORY}><w:endnote w:id="1"><w:p/></w:endnote></w:endnotes>"#);
    let comments = format!(
        r#"<w:comments {STORY}><w:comment w:id="0" w:author="A">{}</w:comment></w:comments>"#,
        simple("DATE \\@ &quot;d MMMM yyyy&quot;")
    );
    let glossary = format!(
        r#"<w:glossaryDocument {STORY}><w:docParts><w:docPart><w:docPartBody>{}</w:docPartBody></w:docPart></w:docParts></w:glossaryDocument>"#,
        complex(&["AUTOTEXT Signature"])
    );
    let settings = format!(
        r#"<w:settings {W}><w:embedTrueTypeFonts w:val="false"/><w:attachedSchema w:val="urn:example:schema"/><w:docVars><w:docVar w:name="a" w:val="b"/></w:docVars></w:settings>"#
    );
    let fonts = format!(r#"<w:fonts {W}><w:font w:name="Calibri"/></w:fonts>"#);
    let chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart/></c:chartSpace>"#;
    let main = format!(
        "{}{}{}{}{}{}{}",
        complex(&["TOC \\o ", "\"1-3\" \\h \\z \\u"]),
        complex(&["HYPERLINK \\l \"_Toc1\""]),
        complex(&["IF ", "1 = 1 "]),
        // A nested field after the type: the outer type is IF whatever the nested result.
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>IF </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>MERGEFIELD Name</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText> = "x" "y" "z"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        // Whole fields in both branches of Markup Compatibility.
        r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></mc:Choice><mc:Fallback><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></mc:Fallback></mc:AlternateContent></w:p>"#,
        // A field inserted as a whole with tracked changes, and one deleted as a whole.
        r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>SEQ Figure</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins><w:del w:id="2" w:author="A"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText>REF x</w:delInstrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:del></w:p>"#,
        r#"<w:p><w:hyperlink w:anchor="_Toc1"><w:r><w:t>Contents</w:t></w:r></w:hyperlink></w:p>"#,
    );
    Docx::new(&main)
        .typed_part("word/document.xml", "word/styles.xml", &rel::of("styles"), STYLES_TYPE, format!(r#"<w:styles {W}/>"#).as_bytes())
        .typed_part("word/document.xml", "word/settings.xml", &rel::of("settings"), SETTINGS_TYPE, settings.as_bytes())
        .typed_part("word/document.xml", "word/webSettings.xml", &rel::of("webSettings"), WEB_SETTINGS_TYPE, format!(r#"<w:webSettings {W}/>"#).as_bytes())
        .typed_part("word/document.xml", "word/fontTable.xml", &rel::of("fontTable"), FONT_TABLE_TYPE, fonts.as_bytes())
        .typed_part("word/document.xml", "word/theme/theme1.xml", &rel::of("theme"), THEME_TYPE, br#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="T"/>"#)
        .typed_part("word/document.xml", "word/header1.xml", &rel::of("header"), HEADER_TYPE, header.as_bytes())
        .typed_part("word/document.xml", "word/footer1.xml", &rel::of("footer"), FOOTER_TYPE, footer.as_bytes())
        .typed_part("word/document.xml", "word/footnotes.xml", &rel::of("footnotes"), FOOTNOTES_TYPE, footnotes.as_bytes())
        .typed_part("word/document.xml", "word/endnotes.xml", &rel::of("endnotes"), ENDNOTES_TYPE, endnotes.as_bytes())
        .typed_part("word/document.xml", "word/comments.xml", &rel::of("comments"), COMMENTS_TYPE, comments.as_bytes())
        .typed_part("word/document.xml", "word/people.xml", ms::PEOPLE, PEOPLE_TYPE, br#"<w15:people xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml"/>"#)
        .typed_part("word/document.xml", "word/glossary/document.xml", &rel::of("glossaryDocument"), GLOSSARY_TYPE, glossary.as_bytes())
        .typed_part("word/document.xml", "word/media/image1.png", &rel::of("image"), "image/png", b"\x89PNG\r\n\x1a\n")
        .typed_part("word/document.xml", "word/charts/chart1.xml", &rel::of("chart"), CHART_TYPE, chart.as_bytes())
        .typed_part("word/document.xml", "customXml/item1.xml", &rel::of("customXml"), "application/xml", b"<data/>")
        .typed_part("customXml/item1.xml", "customXml/itemProps1.xml", &rel::of("customXmlProps"), CUSTOM_XML_PROPS_TYPE, br#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{00000000-0000-0000-0000-000000000000}"/>"#)
        .typed_part("", "docProps/core.xml", rel::CORE_PROPERTIES, CORE_TYPE, br#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"/>"#)
        .typed_part("", "docProps/app.xml", &rel::of("extended-properties"), APP_TYPE, br#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Test</Application></Properties>"#)
        .typed_part("", "docProps/thumbnail.jpeg", "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail", "image/jpeg", b"\xff\xd8\xff")
        // A relationship to a part the package does not have names a part all the same.
        .relationship("word/document.xml", &rel::of("image"), "media/missing.png", false)
}

// Clean documents.

#[test]
fn clean_documents_are_accepted() {
    assert_accepted(&body("<w:p><w:r><w:t>Text</w:t></w:r></w:p>"));
    let rich = rich().bytes();
    scan(&rich, &Limits::DEFAULT).unwrap();
    assert_accepted(&rich);
}

#[test]
fn a_package_that_bayan_opc_writes_is_accepted() {
    // The container check agrees with bayan-opc's own writer, which BayanDocs saves documents with.
    let document = PartName::new("/word/document.xml").unwrap();
    let mut writer = PackageWriter::new();
    writer
        .add_part(
            &document,
            DOCUMENT_TYPE,
            document_xml(&complex(&["PAGE"])).into_bytes(),
        )
        .unwrap();
    writer
        .relationships_mut(&RelationshipSource::Package)
        .unwrap()
        .add(Relationship::new(
            "rId1",
            rel::of("officeDocument"),
            "word/document.xml",
            TargetMode::Internal,
        ))
        .unwrap();
    assert_accepted(&writer.finish().unwrap());
}

#[test]
fn folders_data_descriptors_and_zip64_are_accounted_for() {
    let mut entries = rich().entries();
    entries.push(ZipEntry::stored("word/media/", b""));
    for (index, entry) in entries.iter_mut().enumerate() {
        // Every second entry with a data descriptor: with and without its signature, as tools write them.
        if index % 2 == 1 {
            entry.flags |= 0x0008;
            let mut descriptor = Vec::new();
            if index % 4 == 1 {
                descriptor.extend_from_slice(&0x0807_4b50_u32.to_le_bytes());
            }
            descriptor.extend_from_slice(&entry.crc32.to_le_bytes());
            descriptor.extend_from_slice(&entry.compressed_size.to_le_bytes());
            descriptor.extend_from_slice(&entry.uncompressed_size.to_le_bytes());
            entry.descriptor = Some(descriptor);
        }
        // Office pads its local headers with an extra field of its own.
        if index % 3 == 0 {
            entry.local_extra = growth_hint(20);
        }
    }
    assert_accepted(&zip(&entries));
    // With ZIP64 end records, every byte is still accounted for, so their own reason is the only one.
    let zip64 = ZipLayout {
        zip64: true,
        ..ZipLayout::default()
    };
    assert_refused_only(&zip_with(&entries, &zip64), Rejection::Zip64EndRecords);
}

// Bytes outside the package.

#[test]
fn another_formats_header_in_front_of_a_clean_package() {
    for prefix in [
        &b"{\\rtf1\\ansi Text}\n"[..],
        b"%PDF-1.7\n",
        b"MZ\x90\x00",
        b"<html>",
    ] {
        let bytes = zip_with(
            &rich().entries(),
            &ZipLayout {
                prefix: prefix.to_vec(),
                ..ZipLayout::default()
            },
        );
        // bayan-opc finds the package from its end, so the scanner reads it.
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::BytesOutsidePackage);
    }
}

#[test]
fn a_gap_between_entries() {
    let bytes = zip_with(
        &rich().entries(),
        &ZipLayout {
            between: b"{\\rtf1 hidden}".to_vec(),
            ..ZipLayout::default()
        },
    );
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::BytesOutsidePackage);
    // A data descriptor followed by bytes that belong to nothing.
    let mut entries = rich().entries();
    let entry = entries.get_mut(1).unwrap();
    entry.flags |= 0x0008;
    let mut descriptor = entry.crc32.to_le_bytes().to_vec();
    descriptor.extend_from_slice(&entry.compressed_size.to_le_bytes());
    descriptor.extend_from_slice(&entry.uncompressed_size.to_le_bytes());
    descriptor.extend_from_slice(b"junk");
    entry.descriptor = Some(descriptor);
    let bytes = zip(&entries);
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::BytesOutsidePackage);
}

/// A local file header whose name field is `span` bytes long, so that its name runs over whatever follows it; nothing in it matches any entry.
fn fake_local_header(span: usize) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
    header.extend_from_slice(&20_u16.to_le_bytes()); // version needed
    header.extend_from_slice(&0_u16.to_le_bytes()); // flags: no data descriptor
    header.extend_from_slice(&0_u16.to_le_bytes()); // method: stored
    header.extend_from_slice(&0_u16.to_le_bytes()); // time
    header.extend_from_slice(&0x21_u16.to_le_bytes()); // date
    header.extend_from_slice(&[0; 12]); // checksum and sizes
    header.extend_from_slice(&u16::try_from(span).unwrap().to_le_bytes());
    header.extend_from_slice(&0_u16.to_le_bytes()); // extra field
    assert_eq!(header.len(), 30);
    header
}

#[test]
fn a_fake_local_header_cannot_hide_bytes() {
    // The security review of bayan-core#66: a fake local header whose name runs over hidden bytes and the real entry's local header up to its data. bayan-opc reads the real local header where the central directory says, so the scanner accepts the file.
    let entries = rich().entries();
    let first = local_header(&entries[0]).len();
    let hidden = b"{\\rtf1 bytes that belong to no entry} ".repeat(1000);
    let mut prefix = fake_local_header(hidden.len() + first);
    prefix.extend_from_slice(&hidden);
    let bytes = zip_with(
        &entries,
        &ZipLayout {
            prefix,
            ..ZipLayout::default()
        },
    );
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::BytesOutsidePackage);
    // The same between the first entry and the second.
    let second = local_header(&entries[1]).len();
    let hidden = b"hidden between entries ".repeat(1000);
    let mut between = fake_local_header(hidden.len() + second);
    between.extend_from_slice(&hidden);
    let bytes = zip_with(
        &entries,
        &ZipLayout {
            between,
            ..ZipLayout::default()
        },
    );
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::BytesOutsidePackage);
}

#[test]
fn a_local_header_offset_in_a_zip64_extra_field_is_followed() {
    // The first entry's central directory header gives its local header's offset (0) in the ZIP64 extra field, with the marker in the 32-bit field. The check refuses ZIP64 information, which no document within its limits needs, but its walk still finds every entry where bayan-opc did, so that is the only reason.
    let mut entries = rich().entries();
    let first = entries.get_mut(0).unwrap();
    first.offset = Some(u32::MAX);
    first.extra = vec![0x01, 0x00, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let bytes = zip(&entries);
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::UnacceptedExtraField);
    // An offset there that does not match where the entry is: bayan-opc refuses it.
    entries.get_mut(0).unwrap().extra = vec![0x01, 0x00, 8, 0, 7, 0, 0, 0, 0, 0, 0, 0];
    assert_refused(&zip(&entries), Rejection::PackageRefused);
}

#[test]
fn bytes_after_the_end_records() {
    let bytes = zip_with(
        &rich().entries(),
        &ZipLayout {
            trailing: b"{\\rtf1 appended}".to_vec(),
            ..ZipLayout::default()
        },
    );
    // bayan-opc already refuses them: the end record must end the file.
    assert!(scan(&bytes, &Limits::DEFAULT).is_err());
    assert_refused_only(&bytes, Rejection::PackageRefused);
}

#[test]
fn structures_that_hold_free_form_bytes() {
    let entries = rich().entries();
    let mut commented = entries.clone();
    commented.get_mut(2).unwrap().comment = b"any bytes".to_vec();
    for bytes in [
        zip_with(
            &entries,
            &ZipLayout {
                comment: b"{\\rtf1 comment}".to_vec(),
                ..ZipLayout::default()
            },
        ),
        zip(&commented),
        zip_with(
            &entries,
            &ZipLayout {
                signature: Some(b"any bytes".to_vec()),
                ..ZipLayout::default()
            },
        ),
    ] {
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::ZipFreeFormBytes);
    }
    // ZIP64 extensible data, in a ZIP64 end record, which is refused for itself too.
    let bytes = zip_with(
        &entries,
        &ZipLayout {
            zip64: true,
            zip64_data: vec![1, 0, 4, 0, 9, 9, 9, 9],
            ..ZipLayout::default()
        },
    );
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_eq!(
        reasons(&bytes),
        BTreeSet::from([Rejection::ZipFreeFormBytes, Rejection::Zip64EndRecords])
    );
}

/// A data descriptor for `entry`: the signature if `signature`, then the checksum and both sizes, each `width` bytes wide.
fn data_descriptor(entry: &ZipEntry, signature: bool, width: usize) -> Vec<u8> {
    let mut descriptor = Vec::new();
    if signature {
        descriptor.extend_from_slice(&0x0807_4b50_u32.to_le_bytes());
    }
    descriptor.extend_from_slice(&entry.crc32.to_le_bytes());
    for size in [entry.compressed_size, entry.uncompressed_size] {
        descriptor.extend_from_slice(&u64::from(size).to_le_bytes()[..width]);
    }
    descriptor
}

#[test]
fn a_data_descriptor_is_as_wide_as_its_local_header_calls_for() {
    // A data descriptor's sizes are 4 bytes wide, and 8 where the local header has ZIP64 information (APPNOTE 4.3.9 and 4.3.9.2). bayan-opc reads the other width too, as some tools write it, but a reader that follows the local header reads such a descriptor otherwise and looks for the next header elsewhere.
    for signature in [true, false] {
        // 8-byte sizes after a local header without ZIP64 information.
        let bytes = with_entry_changed(1, |entry| {
            entry.flags |= 0x0008;
            let descriptor = data_descriptor(entry, signature, 8);
            entry.descriptor = Some(descriptor);
        });
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::DescriptorWidth);
        // 4-byte sizes after a local header with ZIP64 information, which is refused for itself too.
        let bytes = with_entry_changed(1, |entry| {
            entry.flags |= 0x0008;
            entry.local_sizes = Some((u32::MAX, u32::MAX));
            entry.local_extra = zip64_field(&[0, 0]);
            let descriptor = data_descriptor(entry, signature, 4);
            entry.descriptor = Some(descriptor);
        });
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_eq!(
            reasons(&bytes),
            BTreeSet::from([Rejection::UnacceptedExtraField, Rejection::DescriptorWidth])
        );
        // The width that the local header calls for.
        let bytes = with_entry_changed(1, |entry| {
            entry.flags |= 0x0008;
            let descriptor = data_descriptor(entry, signature, 4);
            entry.descriptor = Some(descriptor);
        });
        assert_accepted(&bytes);
    }
}

#[test]
fn zip64_end_records_are_refused() {
    // The ZIP64 end-of-central-directory record and its locator, which an archive needs only for more than 65,535 entries or a central directory beyond 4 GiB (APPNOTE 4.3.14 and 4.3.15; ECMA-376 Part 2 Annex B, Table B.1: "used only when needed"): with the markers in the classic end record, and with the real values there, which bayan-opc accepts too.
    for classic_values in [false, true] {
        let bytes = zip_with(
            &rich().entries(),
            &ZipLayout {
                zip64: true,
                zip64_classic_values: classic_values,
                ..ZipLayout::default()
            },
        );
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::Zip64EndRecords);
    }
}

// ZIP extra fields.

/// An extra field with the header ID `id` and the data `data` (APPNOTE 4.5.1).
fn extra_field(id: u16, data: &[u8]) -> Vec<u8> {
    let mut field = id.to_le_bytes().to_vec();
    field.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
    field.extend_from_slice(data);
    field
}

/// Office's padding, the growth hint of ECMA-376 Part 2 §7.3.8 (ID 0xA220), as Word writes it in local headers: the signature 0xA028, the padding's length, and `padding` zero bytes. The public corpus has paddings of 20, 32, 256 and 512 bytes.
fn growth_hint(padding: u16) -> Vec<u8> {
    let mut data = 0xA028_u16.to_le_bytes().to_vec();
    data.extend_from_slice(&padding.to_le_bytes());
    data.resize(data.len() + usize::from(padding), 0);
    extra_field(0xA220, &data)
}

/// ZIP64 information (APPNOTE 4.5.3, ID 0x0001) that holds `values`, each 8 bytes wide.
fn zip64_field(values: &[u64]) -> Vec<u8> {
    let data: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    extra_field(0x0001, &data)
}

/// Where the local header of each of `entries` starts in `zip(entries)`.
fn local_offsets(entries: &[ZipEntry]) -> Vec<u64> {
    let mut at = 0_usize;
    let mut offsets = Vec::new();
    for entry in entries {
        offsets.push(u64::try_from(at).unwrap());
        at += local_header(entry).len()
            + entry.data.len()
            + entry.descriptor.as_ref().map_or(0, Vec::len);
    }
    offsets
}

/// The clean package's entries with ZIP64 information wherever `central` and `local` call for it, and with the values that bayan-opc reads: in each central directory header, the marker in the uncompressed size, the compressed size, the local header offset and the disk number where `central` says so, in that order, and their values in its ZIP64 field (the disk number 0); in each local header, if `local`, the marker in both sizes and both sizes in its ZIP64 field, uncompressed first.
fn with_zip64(central: [bool; 4], local: bool) -> Vec<ZipEntry> {
    let mut entries = rich().entries();
    for entry in &mut entries {
        let (compressed, uncompressed) = (entry.compressed_size, entry.uncompressed_size);
        entry.local_sizes = Some((compressed, uncompressed));
        if local {
            entry.local_sizes = Some((u32::MAX, u32::MAX));
            entry.local_extra = zip64_field(&[u64::from(uncompressed), u64::from(compressed)]);
        }
    }
    let offsets = local_offsets(&entries);
    for (entry, offset) in entries.iter_mut().zip(offsets) {
        let [uncompressed, compressed, at, disk] = central;
        let mut data = Vec::new();
        if uncompressed {
            data.extend_from_slice(&u64::from(entry.uncompressed_size).to_le_bytes());
            entry.uncompressed_size = u32::MAX;
        }
        if compressed {
            data.extend_from_slice(&u64::from(entry.compressed_size).to_le_bytes());
            entry.compressed_size = u32::MAX;
        }
        if at {
            data.extend_from_slice(&offset.to_le_bytes());
            entry.offset = Some(u32::MAX);
        }
        if disk {
            data.extend_from_slice(&0_u32.to_le_bytes());
            entry.disk = u16::MAX;
        }
        if !data.is_empty() {
            entry.extra = extra_field(0x0001, &data);
        }
    }
    entries
}

/// The clean package with `change` made to its entry `index` (0 is the content types stream).
fn with_entry_changed(index: usize, change: impl FnOnce(&mut ZipEntry)) -> Vec<u8> {
    let mut entries = rich().entries();
    change(entries.get_mut(index).unwrap());
    zip(&entries)
}

#[test]
fn office_padding_is_accepted() {
    // Office's padding in every local header, in the four lengths of the public corpus.
    let mut entries = rich().entries();
    for (index, entry) in entries.iter_mut().enumerate() {
        entry.local_extra = growth_hint([20, 32, 256, 512][index % 4]);
    }
    assert_accepted(&zip(&entries));
}

/// Extra fields of other kinds: the three that the public corpus has besides Office's padding (NTFS times, APPNOTE 4.5.5; Info-ZIP's extended timestamp and its Unix owner IDs), and others that tools write (a Java archive's marker, Apache Commons Compress's alignment padding, WinZip's AES encryption, and an ID nobody registered holding another format's header). bayan-opc reads none of them, and accepts them all.
fn other_kinds() -> Vec<Vec<u8>> {
    let mut ntfs = vec![0; 4];
    ntfs.extend_from_slice(&[1, 0, 24, 0]);
    ntfs.extend_from_slice(&[0x5A; 24]);
    vec![
        extra_field(0x000A, &ntfs),
        extra_field(0x5455, &[1, 0x80, 0x37, 0x5C, 0x62]),
        extra_field(0x7875, &[1, 4, 0xE8, 3, 0, 0, 4, 0xE8, 3, 0, 0]),
        extra_field(0xCAFE, &[]),
        extra_field(0xA11E, &[4, 0x80, 0, 0]),
        extra_field(0x9901, &[2, 0, b'A', b'E', 3, 8, 0]),
        extra_field(0x1234, b"{\\rtf1 hidden}"),
    ]
}

#[test]
fn extra_fields_of_other_kinds_are_refused() {
    for field in other_kinds() {
        for bytes in [
            with_entry_changed(1, |entry| entry.local_extra.clone_from(&field)),
            with_entry_changed(1, |entry| entry.extra.clone_from(&field)),
            // After Office's padding, in a local header.
            with_entry_changed(3, |entry| {
                entry.local_extra = growth_hint(20);
                entry.local_extra.extend_from_slice(&field);
            }),
        ] {
            scan(&bytes, &Limits::DEFAULT).unwrap();
            assert_refused_only(&bytes, Rejection::UnacceptedExtraField);
        }
    }
    // Office's padding where ECMA-376 Part 2 does not put it, in a central directory header, and a second one in a local header.
    for bytes in [
        with_entry_changed(1, |entry| entry.extra = growth_hint(20)),
        with_entry_changed(1, |entry| entry.local_extra = growth_hint(20).repeat(2)),
    ] {
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::UnacceptedExtraField);
    }
    // A few zero bytes after the last field, too few to form one, which bayan-opc lets pass.
    for bytes in [
        with_entry_changed(1, |entry| {
            entry.local_extra = growth_hint(20);
            entry.local_extra.push(0);
        }),
        with_entry_changed(1, |entry| entry.local_extra = vec![0; 3]),
        with_entry_changed(1, |entry| entry.extra = vec![0; 2]),
    ] {
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::UnacceptedExtraField);
    }
}

#[test]
fn office_padding_holds_nothing_but_its_signature_its_length_and_zeros() {
    let padding =
        |data: &[u8]| with_entry_changed(1, |entry| entry.local_extra = extra_field(0xA220, data));
    let mut filled = 0xA028_u16.to_le_bytes().to_vec();
    filled.extend_from_slice(&32_u16.to_le_bytes());
    let mut last = filled.clone();
    // Padding filled with a byte other than zero, as in 23 documents of the public corpus.
    filled.resize(filled.len() + 32, 0x20);
    // One byte other than zero, at the end.
    last.resize(last.len() + 31, 0);
    last.push(1);
    // Another format's header.
    let mut hidden = 0xA028_u16.to_le_bytes().to_vec();
    hidden.extend_from_slice(&14_u16.to_le_bytes());
    hidden.extend_from_slice(b"{\\rtf1 hidden}");
    // A length that is not the padding's.
    let mut length = 0xA028_u16.to_le_bytes().to_vec();
    length.extend_from_slice(&32_u16.to_le_bytes());
    length.resize(length.len() + 20, 0);
    for bytes in [
        padding(&filled),
        padding(&last),
        padding(&hidden),
        padding(&length),
        // Another signature than 0xA028, or none at all, as an earlier test wrote Office's padding.
        padding(&[0x29, 0xA0, 0, 0]),
        padding(&[0, 0, 0, 0]),
        // Too short to hold its signature and its length.
        padding(&[]),
        padding(&[0x28, 0xA0]),
    ] {
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::ExtraFieldContents);
    }
    // The signature and a length of zero, without padding, is Office's padding with none left.
    assert_accepted(&padding(&[0x28, 0xA0, 0, 0]));
}

#[test]
fn no_size_offset_or_count_within_the_limits_needs_zip64() {
    // The check refuses ZIP64 information and ZIP64 end records because no package within its limits needs them: every offset and compressed size is smaller than the package, every uncompressed size at most the entry limit, and the number of entries at most bayan-opc's limit, all below the markers 0xFFFFFFFF of the 32-bit fields and 0xFFFF of the 16-bit counts that send readers to ZIP64 (APPNOTE 4.4.8, 4.4.9, 4.4.16, 4.4.21 to 4.4.24). If a limit ever allows more, the refusal has to be decided again.
    let limits = Limits::DEFAULT;
    assert!(u64::try_from(limits.max_package_size).unwrap() < u64::from(u32::MAX));
    assert!(limits.package.max_entry_size < u64::from(u32::MAX));
    assert!(limits.package.max_entries < usize::from(u16::MAX));
}

#[test]
fn zip64_information_is_refused_wherever_it_stands() {
    let (compressed, uncompressed) = {
        let entries = rich().entries();
        let entry = &entries[1];
        (
            u64::from(entry.compressed_size),
            u64::from(entry.uncompressed_size),
        )
    };
    let offset = local_offsets(&rich().entries())[1];
    // As its headers call for it, with the entry's values, in each arrangement: every field of the central directory header and both sizes of the local header; the central directory's uncompressed size, compressed size, both sizes, offset or disk number alone; the local header's sizes alone; and with Office's padding after the local header's ZIP64 field.
    let mut packages: Vec<Vec<u8>> = [
        ([true, true, true, true], true),
        ([true, false, false, false], false),
        ([false, true, false, false], false),
        ([true, true, false, false], false),
        ([false, false, true, false], false),
        ([false, false, false, true], false),
        ([false, false, false, false], true),
    ]
    .into_iter()
    .map(|(central, local)| zip(&with_zip64(central, local)))
    .collect();
    let mut entries = with_zip64([false; 4], true);
    for entry in &mut entries {
        entry.local_extra.extend_from_slice(&growth_hint(32));
    }
    packages.push(zip(&entries));
    packages.extend([
        // Before a data descriptor, with the sizes zero (APPNOTE 4.4.4) and the descriptor's sizes 8 bytes wide.
        with_entry_changed(2, |entry| {
            entry.flags |= 0x0008;
            entry.local_sizes = Some((u32::MAX, u32::MAX));
            entry.local_extra = zip64_field(&[0, 0]);
            let mut descriptor = entry.crc32.to_le_bytes().to_vec();
            descriptor.extend_from_slice(&u64::from(entry.compressed_size).to_le_bytes());
            descriptor.extend_from_slice(&u64::from(entry.uncompressed_size).to_le_bytes());
            entry.descriptor = Some(descriptor);
        }),
        // Empty, in either header.
        with_entry_changed(1, |entry| entry.extra = zip64_field(&[])),
        with_entry_changed(1, |entry| entry.local_extra = zip64_field(&[])),
        // Where no marker calls for it: in a local header, with the entry's own sizes and with others, and in a central directory header, with the entry's values and with another offset.
        with_entry_changed(1, |entry| {
            entry.local_extra = zip64_field(&[uncompressed, compressed]);
        }),
        with_entry_changed(1, |entry| {
            entry.local_extra = zip64_field(&[uncompressed * 2, compressed * 2]);
        }),
        with_entry_changed(1, |entry| {
            entry.extra = zip64_field(&[uncompressed, compressed, offset]);
        }),
        with_entry_changed(1, |entry| {
            entry.extra = zip64_field(&[uncompressed, compressed, 0]);
        }),
        // More values than the markers call for.
        with_entry_changed(1, |entry| {
            entry.offset = Some(u32::MAX);
            entry.extra = zip64_field(&[offset, 0]);
        }),
        with_entry_changed(1, |entry| {
            entry.local_sizes = Some((u32::MAX, u32::MAX));
            entry.local_extra = zip64_field(&[uncompressed, compressed, 7]);
        }),
        // A local header with one size marked.
        with_entry_changed(1, |entry| {
            entry.local_sizes = Some((u32::MAX, u32::try_from(uncompressed).unwrap()));
            entry.local_extra = zip64_field(&[uncompressed, compressed]);
        }),
        with_entry_changed(1, |entry| {
            entry.local_sizes = Some((u32::try_from(compressed).unwrap(), u32::MAX));
            entry.local_extra = zip64_field(&[uncompressed, compressed]);
        }),
        // Before a data descriptor, one size zero and the other not.
        with_entry_changed(1, |entry| {
            entry.flags |= 0x0008;
            entry.local_sizes = Some((u32::MAX, u32::MAX));
            entry.local_extra = zip64_field(&[0, compressed]);
            let mut descriptor = entry.crc32.to_le_bytes().to_vec();
            descriptor.extend_from_slice(&compressed.to_le_bytes());
            descriptor.extend_from_slice(&uncompressed.to_le_bytes());
            entry.descriptor = Some(descriptor);
        }),
    ]);
    for bytes in packages {
        // bayan-opc accepts each of them.
        scan(&bytes, &Limits::DEFAULT).unwrap();
        assert_refused_only(&bytes, Rejection::UnacceptedExtraField);
    }
    // Where the two headers give other sizes, bayan-opc refuses the package itself.
    let bytes = with_entry_changed(1, |entry| {
        entry.local_sizes = Some((u32::MAX, u32::MAX));
        entry.local_extra = zip64_field(&[uncompressed + 1, compressed]);
    });
    assert!(scan(&bytes, &Limits::DEFAULT).is_err());
    assert_refused_only(&bytes, Rejection::PackageRefused);
}

#[test]
fn entries_that_are_not_parts_or_do_not_decompress() {
    // A letter written percent-encoded makes no part name: bayan-opc ignores the entry, so only another program would read it.
    let mut entries = rich().entries();
    let mut copy = ZipEntry::deflated("word/%64ocument.xml", document_xml("<w:p/>").as_bytes());
    copy.local_name = None;
    entries.push(copy);
    let bytes = zip(&entries);
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::EntryNotPart);
    // A picture whose checksum is wrong: nothing reads pictures, but every entry must decompress.
    let mut entries = rich().entries();
    let picture = entries
        .iter_mut()
        .find(|entry| entry.name == b"word/media/image1.png")
        .unwrap();
    picture.crc32 ^= 1;
    let bytes = zip(&entries);
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::PackageRefused);
    // A folder whose data is a compressed stream of nothing followed by other bytes.
    let mut entries = rich().entries();
    let mut folder = ZipEntry::deflated("word/media/", b"");
    folder.data.extend_from_slice(b"{\\rtf1 hidden}");
    folder.compressed_size = u32::try_from(folder.data.len()).unwrap();
    entries.push(folder);
    let bytes = zip(&entries);
    scan(&bytes, &Limits::DEFAULT).unwrap();
    assert_refused_only(&bytes, Rejection::PackageRefused);
}

// What the scanner refuses.

#[test]
fn what_the_scanner_refuses_is_refused() {
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    ole.resize(4096, 0);
    assert_refused_only(&ole, Rejection::CompoundFile);
    for (content_type, reason) in [
        (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
            Rejection::Template,
        ),
        (
            "application/vnd.ms-word.document.macroEnabled.main+xml",
            Rejection::MacroEnabled,
        ),
        (
            "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
            Rejection::Template,
        ),
        (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
            Rejection::NotWordprocessing,
        ),
    ] {
        let docx = Docx::with_main(content_type, document_xml("<w:p/>").as_bytes());
        assert_refused_only(&docx.bytes(), reason);
    }
    let doctype = br#"<?xml version="1.0"?><!DOCTYPE d [<!ENTITY x "y">]><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#;
    assert_refused_only(
        &Docx::with_main(DOCUMENT_TYPE, doctype).bytes(),
        Rejection::XmlRefused,
    );
    let small = Limits {
        max_package_size: 100,
        ..Limits::DEFAULT
    };
    assert_eq!(
        vet(&rich().bytes(), &small),
        BTreeSet::from([Rejection::TooLarge])
    );
    assert_refused_only(b"not a package at all", Rejection::PackageRefused);
}

#[test]
fn xml_parts_that_the_scanner_does_not_read_are_read_too() {
    // The glossary document and a custom XML part, which the tagger does not read, with a document type declaration.
    let doctype = br#"<!DOCTYPE d [<!ENTITY x "y">]><d/>"#;
    let docx = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "customXml/item1.xml",
        &rel::of("customXml"),
        "application/xml",
        doctype,
    );
    scan(&docx.bytes(), &Limits::DEFAULT).unwrap();
    assert_refused_only(&docx.bytes(), Rejection::XmlRefused);
}

// Macros.

#[test]
fn macros_by_relationship_or_by_content_type_and_their_bindings() {
    let vba = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/vbaProject.bin",
        ms::VBA_PROJECT,
        "application/vnd.ms-office.vbaProject",
        b"\xd0\xcf\x11\xe0",
    );
    assert_refused(&vba.bytes(), Rejection::Macros);
    // By its content type alone, with no relationship to it.
    for content_type in [
        "application/vnd.ms-office.vbaProject",
        "application/vnd.ms-word.vbaData+xml",
        "application/vnd.ms-word.keyMapCustomizations+xml",
        "application/vnd.ms-word.attachedToolbars",
    ] {
        let docx = Docx::new("<w:p/>").loose_part("word/extra.bin", content_type, b"x");
        assert_refused_only(&docx.bytes(), Rejection::Macros);
    }
    // By their relationships alone, whatever the parts' content types: key bindings and a ribbon whose controls name macros.
    for rel_type in [ms::KEY_MAP, ms::RIBBON] {
        let docx = Docx::new("<w:p/>").typed_part(
            "word/document.xml",
            "word/customizations.xml",
            rel_type,
            "application/xml",
            b"<x/>",
        );
        assert_refused_only(&docx.bytes(), Rejection::Macros);
    }
    let form_field = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="Text1"/><w:entryMacro w:val="Run"/></w:ffData></w:fldChar></w:r><w:r><w:instrText>FORMTEXT</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused_only(&body(form_field), Rejection::Macros);
    assert_refused_only(
        &body(&form_field.replace("entryMacro", "exitMacro")),
        Rejection::Macros,
    );
    assert_accepted(&body(
        &form_field.replace(r#"<w:entryMacro w:val="Run"/>"#, ""),
    ));
}

// External relationships.

#[test]
fn every_external_relationship_is_refused_wherever_it_is() {
    let settings = format!(r#"<w:settings {W}/>"#);
    let web_settings = format!(r#"<w:webSettings {W}/>"#);
    let header = format!(r#"<w:hdr {W}><w:p/></w:hdr>"#);
    let base = || {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/settings.xml",
                &rel::of("settings"),
                SETTINGS_TYPE,
                settings.as_bytes(),
            )
            .typed_part(
                "word/document.xml",
                "word/webSettings.xml",
                &rel::of("webSettings"),
                WEB_SETTINGS_TYPE,
                web_settings.as_bytes(),
            )
            .typed_part(
                "word/document.xml",
                "word/header1.xml",
                &rel::of("header"),
                HEADER_TYPE,
                header.as_bytes(),
            )
    };
    let target = "file:///C:/missing/target.docx";
    for (source, rel_type, also) in [
        ("word/document.xml", rel::of("hyperlink"), None),
        ("word/document.xml", rel::of("image"), None),
        (
            "word/document.xml",
            rel::of("oleObject"),
            Some(Rejection::EmbeddedObject),
        ),
        (
            "word/document.xml",
            rel::of("subDocument"),
            Some(Rejection::SubdocumentOrFrame),
        ),
        ("word/settings.xml", rel::of("attachedTemplate"), None),
        (
            "word/settings.xml",
            rel::of("mailMergeSource"),
            Some(Rejection::MailMerge),
        ),
        (
            "word/webSettings.xml",
            rel::of("frame"),
            Some(Rejection::SubdocumentOrFrame),
        ),
        ("word/header1.xml", rel::of("hyperlink"), None),
        ("", rel::of("hyperlink"), None),
        // The relationships part of a part that the package does not have.
        ("word/missing.xml", rel::of("hyperlink"), None),
        ("word/document.xml", "urn:example:any-type".to_owned(), None),
    ] {
        let docx = base().relationship(source, &rel_type, target, true);
        let mut expected = BTreeSet::from([Rejection::ExternalRelationship]);
        expected.extend(also);
        assert_eq!(reasons(&docx.bytes()), expected, "{source} {rel_type}");
    }
    assert_accepted(&base().bytes());
}

/// A package with a picture relationship from its main part, whose relationships part and the package's are `document` and `package`, as written.
fn with_relationships_parts(package: &str, document: &str) -> Vec<u8> {
    let entries: Vec<ZipEntry> = Docx::new("<w:p/>")
        .relationship(
            "word/document.xml",
            &rel::of("image"),
            "media/missing.png",
            false,
        )
        .entries()
        .into_iter()
        .map(|entry| match entry.name.as_slice() {
            b"_rels/.rels" => ZipEntry::deflated("_rels/.rels", package.as_bytes()),
            b"word/_rels/document.xml.rels" => {
                ZipEntry::deflated("word/_rels/document.xml.rels", document.as_bytes())
            }
            _ => entry,
        })
        .collect();
    zip(&entries)
}

#[test]
fn a_relationships_part_holds_its_relationships_only() {
    // Found in the look at every place where Markup Compatibility could change what Word reads, which the orchestrator asked for with round 3 of the review of bayan-core#66: bayan-opc reads only the relationships directly in a relationships part's root and keeps every element of another namespace there, which Markup Compatibility allows (ECMA-376 Part 2 §6.5.3.2), without reading what it holds. An external relationship in a branch of alternate content, or in an element whose content Word reads in its place, was never judged, and the check at a2b95a1 accepted both packages; written directly in the root, it is refused.
    const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    let root = |content: &str, attributes: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{NAMESPACE}"{attributes}>{content}</Relationships>"#
        )
    };
    let document = r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#;
    let picture = r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/missing.png"/>"#;
    let external = r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://example.com/x.png" TargetMode="External"/>"#;
    // As Word writes them, with a comment between: accepted; the external relationship in the root: refused for it.
    assert_accepted(&with_relationships_parts(
        &root(document, ""),
        &root(&format!("{picture}<!-- a comment -->"), ""),
    ));
    assert_refused_only(
        &with_relationships_parts(
            &root(document, ""),
            &root(&format!("{picture}{external}"), ""),
        ),
        Rejection::ExternalRelationship,
    );
    let compatibility = format!(
        r#" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:r="{NAMESPACE}" xmlns:x="urn:example:wrap" mc:Ignorable="x" mc:ProcessContent="x:wrap""#
    );
    for hidden in [
        // In a branch of alternate content: the Choice, and the Fallback.
        format!(
            r#"<mc:AlternateContent><mc:Choice Requires="r">{external}</mc:Choice><mc:Fallback>{external}</mc:Fallback></mc:AlternateContent>"#
        ),
        // In an element whose content Word reads in its place.
        format!("<x:wrap>{external}</x:wrap>"),
        // An element of an ignorable namespace, which Word removes with its content: the check does not guess which elements Word removes.
        "<x:wrap/>".to_owned(),
        // Inside a relationship.
        format!(
            r#"<Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/missing.png"><x:wrap>{external}</x:wrap></Relationship>"#
        ),
    ] {
        assert_refused_only(
            &with_relationships_parts(
                &root(document, ""),
                &root(&format!("{picture}{hidden}"), &compatibility),
            ),
            Rejection::RelationshipsMarkup,
        );
        // In the package's relationships part.
        assert_refused_only(
            &with_relationships_parts(
                &root(&format!("{document}{hidden}"), &compatibility),
                &root(picture, ""),
            ),
            Rejection::RelationshipsMarkup,
        );
    }
}

// Embedded objects and ActiveX controls.

#[test]
fn embedded_and_linked_objects() {
    for markup in [
        r#"<w:p><w:r><w:object><v:shape id="s"/><o:OLEObject Type="Embed" ProgID="Excel.Sheet.12" ShapeID="s" r:id="rId9"/></w:object></w:r></w:p>"#,
        r#"<w:p><w:r><w:pict><o:OLEObject Type="Link" ProgID="Word.Document.12"/></w:pict></w:r></w:p>"#,
        r#"<w:p><w:r><w:objectEmbed w:progId="Package"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:objectLink w:progId="Package"/></w:r></w:p>"#,
    ] {
        assert_refused_only(&body(markup), Rejection::EmbeddedObject);
    }
    // Strict's spelling of WordprocessingML.
    let strict = br#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"><w:body><w:p><w:r><w:object><w:objectEmbed w:progId="Package"/></w:object></w:r></w:p></w:body></w:document>"#;
    assert_refused_only(
        &Docx::with_main(DOCUMENT_TYPE, strict).bytes(),
        Rejection::EmbeddedObject,
    );
    // The object's part, by relationship or content type.
    let ole = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/embeddings/oleObject1.bin",
        &rel::of("oleObject"),
        "application/vnd.openxmlformats-officedocument.oleObject",
        b"\xd0\xcf\x11\xe0",
    );
    assert_refused_only(&ole.bytes(), Rejection::EmbeddedObject);
    // A chart's data workbook: an embedded package, even though the chart itself is accepted.
    let chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:chart/><c:externalData r:id="rId1"/></c:chartSpace>"#;
    let workbook = Docx::new("<w:p/>")
        .typed_part(
            "word/document.xml",
            "word/charts/chart1.xml",
            &rel::of("chart"),
            CHART_TYPE,
            chart.as_bytes(),
        )
        .typed_part(
            "word/charts/chart1.xml",
            "word/embeddings/Workbook1.xlsx",
            &rel::of("package"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            b"PK\x03\x04",
        );
    assert_refused_only(&workbook.bytes(), Rejection::EmbeddedObject);
}

#[test]
fn activex_controls() {
    assert_refused_only(
        &body(
            r#"<w:p><w:r><w:pict><v:shape id="c"/><w:control r:id="rId9" w:name="CheckBox1" w:shapeid="c"/></w:pict></w:r></w:p>"#,
        ),
        Rejection::ActiveX,
    );
    let control = Docx::new("<w:p/>")
        .typed_part(
            "word/document.xml",
            "word/activeX/activeX1.xml",
            &rel::of("control"),
            "application/vnd.ms-office.activeX+xml",
            b"<ax:ocx xmlns:ax=\"http://schemas.microsoft.com/office/2006/activeX\"/>",
        )
        .typed_part(
            "word/activeX/activeX1.xml",
            "word/activeX/activeX1.bin",
            ms::ACTIVEX_BINARY,
            "application/vnd.ms-office.activeX",
            b"\x00",
        );
    assert_refused_only(&control.bytes(), Rejection::ActiveX);
}

// Fields.

/// The story parts of a document, each with `paragraph` in it, and the part's name.
fn in_every_story(paragraph: &str) -> Vec<(&'static str, Vec<u8>)> {
    let part = |name: &str, rel_type: &str, content_type: &str, xml: String| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                name,
                rel_type,
                content_type,
                xml.as_bytes(),
            )
            .bytes()
    };
    vec![
        ("main document", body(paragraph)),
        (
            "header",
            part(
                "word/header1.xml",
                &rel::of("header"),
                HEADER_TYPE,
                format!("<w:hdr {STORY}>{paragraph}</w:hdr>"),
            ),
        ),
        (
            "footer",
            part(
                "word/footer1.xml",
                &rel::of("footer"),
                FOOTER_TYPE,
                format!("<w:ftr {STORY}>{paragraph}</w:ftr>"),
            ),
        ),
        (
            "footnotes",
            part(
                "word/footnotes.xml",
                &rel::of("footnotes"),
                FOOTNOTES_TYPE,
                format!(
                    r#"<w:footnotes {STORY}><w:footnote w:id="1">{paragraph}</w:footnote></w:footnotes>"#
                ),
            ),
        ),
        (
            "endnotes",
            part(
                "word/endnotes.xml",
                &rel::of("endnotes"),
                ENDNOTES_TYPE,
                format!(
                    r#"<w:endnotes {STORY}><w:endnote w:id="1">{paragraph}</w:endnote></w:endnotes>"#
                ),
            ),
        ),
        (
            "comments",
            part(
                "word/comments.xml",
                &rel::of("comments"),
                COMMENTS_TYPE,
                format!(
                    r#"<w:comments {STORY}><w:comment w:id="0">{paragraph}</w:comment></w:comments>"#
                ),
            ),
        ),
        (
            "glossary document",
            part(
                "word/glossary/document.xml",
                &rel::of("glossaryDocument"),
                GLOSSARY_TYPE,
                format!(
                    "<w:glossaryDocument {STORY}><w:docParts><w:docPart><w:docPartBody>{paragraph}</w:docPartBody></w:docPart></w:docParts></w:glossaryDocument>"
                ),
            ),
        ),
        (
            "text box",
            body(&format!(
                r#"<w:p><w:r><w:pict><v:shape><v:textbox><w:txbxContent>{paragraph}</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
            )),
        ),
    ]
}

#[test]
fn fields_that_fetch_or_run_something_wherever_they_are() {
    for name in ACTIVE {
        let instruction = format!("{name} \"x\" \"y\"");
        for (story, bytes) in in_every_story(&complex(&[&instruction])) {
            assert_refused_only_named(&bytes, Rejection::ActiveField(name), story);
        }
        for (story, bytes) in in_every_story(&simple(&instruction.replace('"', "&quot;"))) {
            assert_refused_only_named(&bytes, Rejection::ActiveField(name), story);
        }
    }
    // Accepted types are accepted in every story.
    for (story, bytes) in in_every_story(&complex(&["PAGE"])) {
        let found = reasons(&bytes);
        assert!(found.is_empty(), "{story}: {found:?}");
    }
}

#[track_caller]
fn assert_refused_only_named(bytes: &[u8], reason: Rejection, story: &str) {
    assert_eq!(reasons(bytes), BTreeSet::from([reason]), "{story}");
}

#[test]
fn field_types_in_any_case_and_split_over_runs() {
    assert_refused_only(
        &body(&complex(&[" dd", "EAu", "To \"x\" \"y\""])),
        Rejection::ActiveField("DDEAUTO"),
    );
    assert_refused_only(
        &body(&complex(&["  ", "\tIncludeText", " \"x\""])),
        Rejection::ActiveField("INCLUDETEXT"),
    );
    assert_refused_only(
        &body(&simple(" includePicture &quot;x&quot; \\d")),
        Rejection::ActiveField("INCLUDEPICTURE"),
    );
    // A field that never ends is classified when its part ends.
    assert_refused_only(
        &body(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>DDE x y</w:instrText></w:r></w:p>"#,
        ),
        Rejection::ActiveField("DDE"),
    );
}

#[test]
fn unknown_field_types() {
    // A bookmark's name, which Word reads as a REF field without its keyword, and names of no field at all.
    for instruction in [
        "Bookmark1",
        "NOTAFIELD x",
        "",
        "\\* MERGEFORMAT",
        "PAGE2",
        "m:userContent",
    ] {
        assert_refused_only(&body(&complex(&[instruction])), Rejection::UnknownField);
    }
}

#[test]
fn a_field_whose_type_another_field_produces() {
    // { { QUOTE "DDE" } "x" "y" }: the instruction begins with a field.
    let leading = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>QUOTE "DDE"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:instrText>DDE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText xml:space="preserve"> "x" "y"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(leading), Rejection::ComputedFieldType);
    // { DD{ QUOTE "E" } "x" "y" }: a field inside the type's first word.
    let inside = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>DD</w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>QUOTE "E"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText xml:space="preserve"> "x" "y"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(inside), Rejection::ComputedFieldType);
    // A simple field at the start of a complex field's instruction.
    let simple_first = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:fldSimple w:instr="QUOTE 68 68 69"><w:r><w:instrText>DDE</w:instrText></w:r></w:fldSimple><w:r><w:instrText xml:space="preserve"> "x" "y"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(simple_first), Rejection::ComputedFieldType);
}

#[test]
fn links_within_the_document_only() {
    assert_accepted(&body(&complex(&["HYPERLINK \\l \"_Toc1\" \\o \"tip\""])));
    assert_accepted(&body(&simple("HYPERLINK \\l &quot;_Toc1&quot;")));
    assert_refused_only(
        &body(&complex(&["HYPERLINK \"https://example.invalid/\""])),
        Rejection::OutsideLink,
    );
    assert_refused_only(
        &body(&simple("HYPERLINK &quot;\\\\\\\\server\\\\share&quot;")),
        Rejection::OutsideLink,
    );
    // A link whose target another field produces.
    let computed = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">HYPERLINK </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>REF address</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused_only(&body(computed), Rejection::OutsideLink);
}

#[test]
fn tracked_changes_cannot_hide_a_field_type() {
    // As it was: DDEAUTO, deleted; as it reads now: PAGE, inserted. Rejecting the changes would bring DDEAUTO back.
    let deleted = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:del w:id="1" w:author="A"><w:r><w:delInstrText>DDEAUTO x y</w:delInstrText></w:r></w:del><w:ins w:id="2" w:author="A"><w:r><w:instrText>PAGE</w:instrText></w:r></w:ins><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused_only(&body(deleted), Rejection::ActiveField("DDEAUTO"));
    // As it reads now: DDEAUTO, inserted before a deleted PAGE.
    let inserted = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:ins w:id="1" w:author="A"><w:r><w:instrText>DDEAUTO x y</w:instrText></w:r></w:ins><w:del w:id="2" w:author="A"><w:r><w:delInstrText>PAGE</w:delInstrText></w:r></w:del><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused_only(&body(inserted), Rejection::ActiveField("DDEAUTO"));
    // A move's source and destination count like a deletion and an insertion.
    let moved = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:moveFrom w:id="1" w:author="A"><w:r><w:delInstrText>LINK x y z</w:delInstrText></w:r></w:moveFrom><w:moveTo w:id="2" w:author="A"><w:r><w:instrText>PAGE</w:instrText></w:r></w:moveTo><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(moved), Rejection::ActiveField("LINK"));
}

#[test]
fn fields_that_one_change_inserted_and_another_deleted_are_read() {
    // The security review of bayan-core#66: text inside both an insertion and a deletion is in neither the current nor the original version, but Word keeps it and shows it with all markup.
    for (kind, name) in [
        ("DDEAUTO x y", "DDEAUTO"),
        (
            "INCLUDEPICTURE &quot;http://example.invalid/x.png&quot; \\d",
            "INCLUDEPICTURE",
        ),
    ] {
        let field = format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText xml:space="preserve">{kind}</w:delInstrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        );
        for (outer, inner) in [("ins", "del"), ("moveTo", "moveFrom"), ("ins", "moveFrom")] {
            let both = format!(
                r#"<w:p><w:{outer} w:id="1" w:author="A"><w:{inner} w:id="2" w:author="B">{field}</w:{inner}></w:{outer}></w:p>"#
            );
            assert_refused(&body(&both), Rejection::ActiveField(name));
        }
        // Deleted, then inserted around it: the same.
        let reversed = format!(
            r#"<w:p><w:del w:id="1" w:author="A"><w:ins w:id="2" w:author="B">{}</w:ins></w:del></w:p>"#,
            field.replace("delInstrText", "instrText")
        );
        assert!(!reasons(&body(&reversed)).is_empty());
        let simple = format!(
            r#"<w:p><w:ins w:id="1" w:author="A"><w:del w:id="2" w:author="B"><w:fldSimple w:instr="{kind}"/></w:del></w:ins></w:p>"#
        );
        assert_refused(&body(&simple), Rejection::ActiveField(name));
    }
    // The review of bayan-core#66: with insertions and deletions both shown, the pieces of a code can spell a type that neither version has. Inserted "DA", then "T", deleted "A ", then "E x" reads DATE with the changes accepted, TA with them rejected, and DATA with all markup.
    let pieces = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:ins w:id="1" w:author="A"><w:r><w:instrText>DA</w:instrText></w:r></w:ins><w:r><w:instrText>T</w:instrText></w:r><w:del w:id="2" w:author="A"><w:r><w:delInstrText xml:space="preserve">A </w:delInstrText></w:r></w:del><w:r><w:instrText xml:space="preserve">E x</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(pieces), Rejection::ActiveField("DATA"));
}

#[test]
fn markup_compatibility_cannot_split_or_hide_a_field() {
    // Instruction text in the branches for a field that began outside them: Word reads one branch, the check all of them.
    let split = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:instrText xml:space="preserve">PAGE </w:instrText></w:r></mc:Choice><mc:Fallback><w:r><w:instrText>DDEAUTO x y</w:instrText></w:r></mc:Fallback></mc:AlternateContent><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(split), Rejection::SplitField);
    // A field that begins in one branch and ends after it.
    let unended = r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r></mc:Choice><mc:Fallback/></mc:AlternateContent><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused_only(&body(unended), Rejection::SplitField);
    // A dangerous field in the branch Word may not take is refused all the same.
    let fallback = r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:t>x</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>INCLUDETEXT x</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></mc:Fallback></mc:AlternateContent></w:p>"#;
    assert_refused_only(&body(fallback), Rejection::ActiveField("INCLUDETEXT"));
    // A field that begins in a simple field's result and ends after it.
    let result = r#"<w:p><w:fldSimple w:instr="PAGE"><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:fldSimple><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    assert_refused(&body(result), Rejection::SplitField);
}

/// A paragraph with a complex field whose code is `code`, markup and all, ended without a result.
fn field_around(code: &str) -> String {
    format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>{code}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    )
}

/// A run with instruction text.
fn instruction(text: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve">{text}</w:instrText></w:r>"#)
}

#[test]
fn a_field_stays_within_one_story() {
    let text_box = |inside: &str| {
        format!(
            r#"<w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p>{inside}</w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#
        )
    };
    // A text box is a story of its own: for Word, the instruction text in it is no part of the field outside it, whose type would be DDE.
    let before = field_around(&format!(
        "{}{}",
        text_box(&instruction("PAGE ")),
        instruction("DDE x y")
    ));
    assert_refused(&body(&before), Rejection::UnreadableField);
    let after = field_around(&format!(
        "{}{}",
        instruction("PAGE "),
        text_box(&instruction("\\* MERGEFORMAT"))
    ));
    assert_refused_only(&body(&after), Rejection::SplitField);
    // A field that begins in one footnote and ends in the next.
    let notes = format!(
        r#"<w:footnotes {STORY}><w:footnote w:id="1"><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>{}</w:p></w:footnote><w:footnote w:id="2"><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:footnote></w:footnotes>"#,
        instruction("PAGE ")
    );
    let docx = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/footnotes.xml",
        &rel::of("footnotes"),
        FOOTNOTES_TYPE,
        notes.as_bytes(),
    );
    assert_refused_only(&docx.bytes(), Rejection::SplitField);
    // Across table cells, whose rows tracked changes can insert or delete as a whole.
    let cells = format!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>{}</w:p></w:tc><w:tc><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        instruction("PAGE ")
    );
    assert_refused_only(&body(&cells), Rejection::SplitField);
    // A whole field in a cell, a text box or a content control is fine.
    let whole = field_around(&instruction("PAGE"));
    assert_accepted(&body(&format!(
        r#"<w:tbl><w:tr><w:tc>{whole}</w:tc></w:tr></w:tbl>"#
    )));
    assert_accepted(&body(&format!(
        "<w:p>{}</w:p>",
        text_box(
            &complex(&["PAGE"])
                .replace("<w:p>", "")
                .replace("</w:p>", "")
        )
    )));
    assert_accepted(&body(&format!(
        "<w:sdt><w:sdtPr/><w:sdtContent>{whole}</w:sdtContent></w:sdt>"
    )));
}

#[test]
fn markup_that_word_may_leave_out_cannot_hold_part_of_a_field() {
    // An element of a namespace that Word may ignore, content and all: Word would read DDE as the type.
    let ignorable = format!(
        r#"<w:p xmlns:x="urn:example:extension" mc:Ignorable="x"><w:r><w:fldChar w:fldCharType="begin"/></w:r><x:wrapper>{}</x:wrapper>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        instruction("PAGE "),
        instruction("DDE x y")
    );
    assert_refused(&body(&ignorable), Rejection::UnreadableField);
    // After the type, the field's end in such an element: a run there is no paragraph's content, so its field character is refused as unreadable (it was refused as a field across the element before that rule).
    let end = format!(
        r#"<w:p xmlns:x="urn:example:extension" mc:Ignorable="x"><w:r><w:fldChar w:fldCharType="begin"/></w:r>{}<x:wrapper><w:r><w:fldChar w:fldCharType="end"/></w:r></x:wrapper></w:p>"#,
        instruction("PAGE ")
    );
    assert_refused_only(&body(&end), Rejection::UnreadableField);
    // A content control that Word may fill in with other content.
    let control = format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>{}<w:sdt><w:sdtPr/><w:sdtContent><w:r><w:fldChar w:fldCharType="end"/></w:r></w:sdtContent></w:sdt></w:p>"#,
        instruction("PAGE ")
    );
    assert_refused_only(&body(&control), Rejection::SplitField);
}

#[test]
fn a_field_type_is_written_with_instruction_text_only() {
    // Text that is not instruction text, before the type has ended: Word may read it as part of the type.
    for markup in [
        r#"<w:r><w:t xml:space="preserve">DDE </w:t></w:r>"#,
        r#"<w:r><w:instrText>DD</w:instrText><w:t>E</w:t></w:r>"#,
        r#"<w:r><w:tab/></w:r>"#,
        r#"<w:r><w:sym w:font="Arial" w:char="0044"/></w:r>"#,
        r#"<w:r><w:noBreakHyphen/></w:r>"#,
        r#"<w:hyperlink w:anchor="x"><w:r><w:instrText>DDE</w:instrText></w:r></w:hyperlink>"#,
        r#"<w:sdt><w:sdtContent><w:r><w:instrText>DDE</w:instrText></w:r></w:sdtContent></w:sdt>"#,
        "</w:p><w:p>",
    ] {
        let field = field_around(&format!("{markup}{}", instruction(" PAGE")));
        assert_refused(&body(&field), Rejection::UnreadableField);
    }
    // An element inside instruction text.
    let inside = field_around(r#"<w:r><w:instrText>PAGE<w:t>x</w:t></w:instrText></w:r>"#);
    assert_refused(&body(&inside), Rejection::UnreadableField);
    // Markup that holds no characters, and tracked changes, are fine before the type has ended, as long as every version reads the same type: PAGE with the changes accepted, rejected and shown.
    let markers = field_around(&format!(
        r#"<w:bookmarkStart w:id="0" w:name="x"/><w:proofErr w:type="spellStart"/><w:ins w:id="1" w:author="A">{}</w:ins><w:del w:id="2" w:author="A"><w:r><w:delInstrText xml:space="preserve"> </w:delInstrText></w:r></w:del><w:r><w:rPr><w:b/><w:rStyle w:val="Strong"/></w:rPr><w:lastRenderedPageBreak/><w:instrText xml:space="preserve"> PA</w:instrText></w:r><w:bookmarkEnd w:id="0"/>{}"#,
        instruction(" "),
        instruction("GE \\* MERGEFORMAT ")
    ));
    assert_accepted(&body(&markers));
    // A type that a tracked change edits reads differently with the changes shown (PAGGE), so the field is refused.
    let edited = field_around(&format!(
        r#"{}<w:ins w:id="1" w:author="A">{}</w:ins><w:del w:id="2" w:author="A"><w:r><w:delInstrText>G</w:delInstrText></w:r></w:del>{}"#,
        instruction(" PA"),
        instruction("G"),
        instruction("E ")
    ));
    assert_refused_only(&body(&edited), Rejection::UnknownField);
    // After the type has ended, other text in the code only changes the arguments of an inert field.
    assert_accepted(&body(&field_around(&format!(
        r#"{}<w:r><w:t>x</w:t><w:tab/></w:r>"#,
        instruction("PAGE ")
    ))));
    // A link's whole code counts: its address could be written there.
    let link = field_around(&format!(
        r#"{}<w:r><w:t>https://example.invalid/</w:t></w:r>"#,
        instruction("HYPERLINK \\l \"x\" ")
    ));
    assert_refused_only(&body(&link), Rejection::UnreadableField);
}

#[test]
fn instruction_text_counts_only_where_word_reads_it() {
    // The security review of bayan-core#66: instruction text that Word does not read as such would set the type the check reads (DATE) in front of the one that Word reads (DDEAUTO).
    for misplaced in [
        // Deleted instruction text outside a deletion.
        r#"<w:r><w:delInstrText xml:space="preserve">DATE </w:delInstrText></w:r>"#,
        // Instruction text inside run properties.
        r#"<w:r><w:rPr><w:instrText xml:space="preserve">DATE </w:instrText></w:rPr></w:r>"#,
        // Instruction text outside a run.
        r#"<w:instrText xml:space="preserve">DATE </w:instrText>"#,
        r#"<w:hyperlink w:anchor="x"><w:instrText xml:space="preserve">DATE </w:instrText></w:hyperlink>"#,
    ] {
        let field = field_around(&format!("{misplaced}{}", instruction("DDEAUTO x y")));
        assert_refused(&body(&field), Rejection::UnreadableField);
    }
    // Instruction text inside a deletion, which Word writes as deleted instruction text.
    let deleted = field_around(
        r#"<w:del w:id="1" w:author="A"><w:r><w:instrText>PAGE</w:instrText></w:r></w:del>"#,
    );
    assert_refused(&body(&deleted), Rejection::UnreadableField);
    // Where Word writes them, both are read.
    let deleted = r#"<w:p><w:del w:id="1" w:author="A"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText>PAGE</w:delInstrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:del></w:p>"#;
    assert_accepted(&body(deleted));
    assert_accepted(&body(&field_around(&instruction("PAGE"))));
}

#[test]
fn the_reviews_placements_of_instruction_text_are_refused() {
    // The review of bayan-core#66 (comment 8043126864), required fix 1: each put "PAGE " in front of an ordinary run with DDEAUTO, and the earlier check read the type PAGE. Its fifth case, WordprocessingML's Strict name in a Transitional part, is in `a_part_writes_each_namespace_under_one_name`.
    let ddeauto = "<w:r><w:instrText>DDEAUTO x y</w:instrText></w:r>";
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    for paragraph in [
        // (a) In run properties, in front of instruction text in the same run.
        format!(
            "<w:p>{begin}<w:r><w:rPr><w:instrText>PAGE </w:instrText></w:rPr><w:instrText>DDEAUTO x y</w:instrText></w:r>{end}</w:p>"
        ),
        // (b) Inside the field character that begins the field.
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"><w:instrText>PAGE </w:instrText></w:fldChar></w:r>{ddeauto}{end}</w:p>"#
        ),
        // (c) Directly in the paragraph.
        format!("<w:p>{begin}<w:instrText>PAGE </w:instrText>{ddeauto}{end}</w:p>"),
        // (d) Deleted instruction text outside any deletion.
        format!(
            "<w:p>{begin}<w:r><w:delInstrText>PAGE </w:delInstrText></w:r>{ddeauto}{end}</w:p>"
        ),
    ] {
        assert_refused(&body(&paragraph), Rejection::UnreadableField);
    }
    // The same field with its instruction text in runs is refused as DDEAUTO.
    assert_refused_only(
        &body(&format!("<w:p>{begin}{ddeauto}{end}</w:p>")),
        Rejection::ActiveField("DDEAUTO"),
    );
}

#[test]
fn runs_count_only_where_word_reads_them() {
    // The security re-check of bayan-core#66 (comment 8045002561), R1: a run nested where Word reads no runs put the type DATE in front of DDEAUTO, and the check at 5e27278 accepted each of these.
    const MASK: &str = r#"<w:r><w:instrText xml:space="preserve">DATE </w:instrText></w:r>"#;
    const DDE: &str = r#"<w:instrText xml:space="preserve">DDEAUTO x y</w:instrText>"#;
    let field = |runs: &str| {
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>{runs}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        )
    };
    for paragraph in [
        // In run properties.
        field(&format!("<w:r><w:rPr>{MASK}</w:rPr>{DDE}</w:r>")),
        // In another run.
        field(&format!("<w:r>{MASK}{DDE}</w:r>")),
        // Through a hyperlink in run properties.
        field(&format!(
            r#"<w:r><w:rPr><w:hyperlink w:anchor="x">{MASK}</w:hyperlink></w:rPr>{DDE}</w:r>"#
        )),
        // In the field character that begins the field.
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin">{MASK}</w:fldChar></w:r><w:r>{DDE}</w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        ),
        // In instruction text, and through tracked changes in another run.
        field(&format!(
            r#"<w:r><w:instrText>{MASK}</w:instrText>{DDE}</w:r>"#
        )),
        field(&format!(
            r#"<w:r><w:ins w:id="1" w:author="A">{MASK}</w:ins>{DDE}</w:r>"#
        )),
    ] {
        assert_refused(&body(&paragraph), Rejection::UnreadableField);
    }
    // A run nested where Word reads none is refused outside fields too.
    assert_refused_only(
        &body("<w:p><w:r><w:rPr><w:r><w:t>x</w:t></w:r></w:rPr></w:r></w:p>"),
        Rejection::UnreadableField,
    );
    // Runs behind a barrier are runs of their own: in a text box, VML or DrawingML, inside a run.
    let vml = r#"<w:p><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#;
    assert_accepted(&body(vml));
    let drawing = r#"<w:p><w:r><w:drawing><wp:anchor><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>x</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#;
    assert_accepted(&body(drawing));
    // And runs where they stand: in paragraphs, hyperlinks, smart tags, custom XML, tracked changes and content controls.
    let standing = r#"<w:p><w:r><w:t>a</w:t></w:r><w:hyperlink w:anchor="x"><w:r><w:t>b</w:t></w:r></w:hyperlink><w:smartTag w:uri="urn:x" w:element="y"><w:r><w:t>c</w:t></w:r></w:smartTag><w:customXml w:element="z"><w:r><w:t>d</w:t></w:r></w:customXml><w:ins w:id="1" w:author="A"><w:r><w:t>e</w:t></w:r></w:ins><w:sdt><w:sdtContent><w:r><w:t>f</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    assert_accepted(&body(standing));
}

#[test]
fn field_markup_counts_only_in_a_paragraphs_runs() {
    // The review of bayan-core#66 (comment 8045360118), required fix 1: a run directly in the body, between the paragraph that begins a field and the one with DDEAUTO, put the type PAGE in front of it, and the check at 0e53cd5 accepted the package. Word reads runs only as a paragraph's content.
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let page = r#"<w:r><w:instrText xml:space="preserve">PAGE </w:instrText></w:r>"#;
    let around = |stray: &str| {
        format!(
            "<w:p>{begin}</w:p>{stray}<w:p><w:r><w:instrText>DDEAUTO x y</w:instrText></w:r>{end}</w:p>"
        )
    };
    for stray in [
        page.to_owned(),
        // In elements that hold a paragraph's content, but directly in the body.
        format!(r#"<w:hyperlink w:anchor="x">{page}</w:hyperlink>"#),
        format!(r#"<w:smartTag w:uri="urn:x" w:element="y">{page}</w:smartTag>"#),
        format!(r#"<w:customXml w:element="z">{page}</w:customXml>"#),
        format!(r#"<w:bdo w:val="rtl">{page}</w:bdo>"#),
        format!(r#"<w:ins w:id="1" w:author="A">{page}</w:ins>"#),
        format!("<w:sdt><w:sdtContent>{page}</w:sdtContent></w:sdt>"),
    ] {
        assert_refused(&body(&around(&stray)), Rejection::UnreadableField);
    }
    // A run with field markup in a branch of Markup Compatibility inside another run, and one in an unknown element in a paragraph.
    let in_branch = format!(
        r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="w14">{begin}{page}{end}</mc:Choice></mc:AlternateContent></w:r></w:p>"#
    );
    assert_refused(&body(&in_branch), Rejection::UnreadableField);
    let wrapped = format!(r#"<w:p><x:wrap xmlns:x="urn:x">{begin}{page}{end}</x:wrap></w:p>"#);
    assert_refused(&body(&wrapped), Rejection::UnreadableField);
    // A field in a paragraph's content is read, whatever holds its runs.
    for content in [
        format!("{begin}{page}{end}"),
        format!(r#"<w:hyperlink w:anchor="x">{begin}{page}{end}</w:hyperlink>"#),
        format!(r#"<w:smartTag w:uri="urn:x" w:element="y">{begin}{page}{end}</w:smartTag>"#),
        format!(r#"<w:customXml w:element="z">{begin}{page}{end}</w:customXml>"#),
        format!(r#"<w:dir w:val="rtl">{begin}{page}{end}</w:dir>"#),
        format!(r#"<w:ins w:id="1" w:author="A">{begin}{page}{end}</w:ins>"#),
        format!("<w:sdt><w:sdtContent>{begin}{page}{end}</w:sdtContent></w:sdt>"),
        format!(r#"<w:fldSimple w:instr="PAGE">{begin}{page}{end}</w:fldSimple>"#),
        format!(
            r#"<mc:AlternateContent><mc:Choice Requires="w14">{begin}{page}{end}</mc:Choice></mc:AlternateContent>"#
        ),
    ] {
        assert_accepted(&body(&format!("<w:p>{content}</w:p>")));
    }
    // A run outside any paragraph that holds no field markup is left to Word.
    assert_accepted(&body("<w:p/><w:r><w:t>x</w:t></w:r><w:p/>"));
}

#[test]
fn the_reviews_stray_runs_are_refused() {
    // The review of bayan-core#66 at 0e53cd5 (its CHANGES message after comment 8045360118): each of these puts PAGE, in a run that is no paragraph's content, in front of DDEAUTO, and the check at 0e53cd5 accepted all four. In (d) a paragraph outside the text box is open, so the rule looks at the elements between the run and its nearest paragraph.
    const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    const PAGE: &str = r#"<w:r><w:instrText xml:space="preserve">PAGE </w:instrText></w:r>"#;
    const DANGER: &str =
        r#"<w:r><w:instrText xml:space="preserve">DDEAUTO x y</w:instrText></w:r>"#;
    let stray = format!("<w:p>{BEGIN}</w:p>{PAGE}<w:p>{DANGER}{END}</w:p>");
    for body_xml in [
        // (a) Directly in the body.
        stray.clone(),
        // (b) Directly in a table cell.
        format!("<w:tbl><w:tr><w:tc>{stray}</w:tc></w:tr></w:tbl>"),
        // (c) Directly in a block-level content control.
        format!("<w:sdt><w:sdtContent>{stray}</w:sdtContent></w:sdt>"),
        // (d) Directly in a text box.
        format!(
            r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox><w:txbxContent>{stray}</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
        ),
    ] {
        assert_refused(&body(&body_xml), Rejection::UnreadableField);
    }
}

#[test]
fn a_content_control_and_alternate_content_hold_a_paragraphs_content_only_in_their_content() {
    // The review of bayan-core#66 at a2b95a1 (comment 8046853653), its optional point, which the orchestrator confirmed: a content control's children are its properties, its end properties and its content (ECMA-376 Part 1 §17.5.2), and alternate content's are its branches (Part 3), but the check passed over both wherever a run stood under them, and accepted (j), (k) and (l) at a2b95a1.
    const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    const PAGE: &str = r#"<w:r><w:instrText xml:space="preserve">PAGE </w:instrText></w:r>"#;
    const DANGER: &str =
        r#"<w:r><w:instrText xml:space="preserve">DDEAUTO x y</w:instrText></w:r>"#;
    for paragraph in [
        // (j) Directly in an inline content control, outside its content.
        format!(
            "<w:p><w:sdt><w:sdtPr/>{BEGIN}{PAGE}{DANGER}{END}<w:sdtContent><w:r><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p>"
        ),
        // (k) In hyperlinks and a run directly in it.
        format!(
            r#"<w:p><w:sdt><w:sdtPr/><w:hyperlink w:anchor="a">{BEGIN}</w:hyperlink>{PAGE}<w:hyperlink w:anchor="a">{DANGER}{END}</w:hyperlink><w:sdtContent/></w:sdt></w:p>"#
        ),
        // (l) Directly in alternate content, outside its branches.
        format!("<w:p><mc:AlternateContent>{BEGIN}{PAGE}{END}</mc:AlternateContent></w:p>"),
        // And the other halves of these pairs on their own: a control's content outside a control, and a branch outside alternate content.
        format!("<w:p><w:sdtContent>{BEGIN}{PAGE}{END}</w:sdtContent></w:p>"),
        format!(r#"<w:p><mc:Choice Requires="w14">{BEGIN}{PAGE}{END}</mc:Choice></w:p>"#),
    ] {
        assert_refused(&body(&paragraph), Rejection::UnreadableField);
    }
    // Through their content they hold a paragraph's content: an inline control's content, the branches of alternate content in a paragraph, a block-level control's paragraph, and one in the other or in a hyperlink.
    for content in [
        format!(
            "<w:p><w:sdt><w:sdtPr/><w:sdtContent>{BEGIN}{PAGE}{END}</w:sdtContent></w:sdt></w:p>"
        ),
        format!(
            r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14">{BEGIN}{PAGE}{END}</mc:Choice><mc:Fallback>{BEGIN}{PAGE}{END}</mc:Fallback></mc:AlternateContent></w:p>"#
        ),
        format!(
            "<w:sdt><w:sdtPr/><w:sdtContent><w:p>{BEGIN}{PAGE}{END}</w:p></w:sdtContent></w:sdt>"
        ),
        format!(
            r#"<w:p><w:sdt><w:sdtContent><mc:AlternateContent><mc:Choice Requires="w14">{BEGIN}{PAGE}{END}</mc:Choice></mc:AlternateContent></w:sdtContent></w:sdt></w:p>"#
        ),
        format!(
            r#"<w:p><w:hyperlink w:anchor="a"><w:sdt><w:sdtContent>{BEGIN}{PAGE}{END}</w:sdtContent></w:sdt></w:hyperlink></w:p>"#
        ),
    ] {
        assert_accepted(&body(&content));
    }
}

#[test]
fn a_tracked_change_counts_only_in_a_paragraphs_content() {
    // Found in the look through the check after the review of bayan-core#66 at 0e53cd5: a deletion directly in the body, around a paragraph, made the check read every run in it as deleted. With PRINT inserted and DATE deleted inside it, the check read DATE (accepted) and PRINTDATE (accepted) and accepted the package, while a Word that does not take the misplaced deletion for one reads PRINT, which sends commands to the printer.
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let paragraph = format!(
        r#"<w:p>{begin}<w:ins w:id="1" w:author="A"><w:r><w:delInstrText>PRINT</w:delInstrText></w:r></w:ins><w:del w:id="2" w:author="A"><w:r><w:delInstrText>DATE</w:delInstrText></w:r></w:del><w:r><w:delInstrText xml:space="preserve"> x</w:delInstrText></w:r>{end}</w:p>"#
    );
    for change in ["del", "ins", "moveFrom", "moveTo"] {
        let around = format!(r#"<w:{change} w:id="9" w:author="X">{paragraph}</w:{change}>"#);
        assert_refused(&body(&around), Rejection::UnreadableField);
    }
    // A table in such a deletion, and a field in the cell's paragraph.
    let table = format!(
        r#"<w:del w:id="9" w:author="X"><w:tbl><w:tr><w:tc><w:p>{begin}<w:r><w:delInstrText>PAGE</w:delInstrText></w:r>{end}</w:p></w:tc></w:tr></w:tbl></w:del>"#
    );
    assert_refused(&body(&table), Rejection::UnreadableField);
    // Tracked changes in a paragraph's content are read as before, also around a text box with a field of its own, and the empty markers of changes in properties do not matter.
    let inside = format!(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="3" w:author="A"/></w:rPr></w:pPr>{begin}<w:r><w:instrText>PAGE</w:instrText></w:r><w:ins w:id="1" w:author="A"><w:r><w:instrText xml:space="preserve"> \* MERGEFORMAT</w:instrText></w:r></w:ins><w:del w:id="2" w:author="A"><w:r><w:delInstrText xml:space="preserve"> \* ARABIC</w:delInstrText></w:r></w:del>{end}</w:p>"#
    );
    assert_accepted(&body(&inside));
    let text_box = format!(
        r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p>{begin}<w:r><w:instrText>PAGE</w:instrText></w:r>{end}</w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:ins></w:p>"#
    );
    assert_accepted(&body(&text_box));
}

#[test]
fn field_characters_count_only_where_word_reads_them() {
    // The review of bayan-core#66: field characters count only where Word reads them, as instruction text does. Misplaced, one could end a field, for the check, before the type that Word reads (DDEAUTO); the earlier check refused these only as fields of no known type.
    for misplaced in [
        // Outside a run.
        r#"<w:fldChar w:fldCharType="end"/>"#,
        // Inside run properties.
        r#"<w:r><w:rPr><w:fldChar w:fldCharType="end"/></w:rPr></w:r>"#,
        // Inside a hyperlink, outside its runs.
        r#"<w:hyperlink w:anchor="x"><w:fldChar w:fldCharType="end"/></w:hyperlink>"#,
    ] {
        let field = field_around(&format!("{misplaced}{}", instruction("DDEAUTO x y")));
        assert_refused(&body(&field), Rejection::UnreadableField);
    }
    // A field begun outside a run.
    let begun = format!(
        r#"<w:p><w:fldChar w:fldCharType="begin"/>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        instruction("PAGE")
    );
    assert_refused(&body(&begun), Rejection::UnreadableField);
    // Instruction text inside a field character.
    let inside = field_around(&format!(
        r#"<w:r><w:fldChar w:fldCharType="separate"><w:instrText xml:space="preserve">PAGE </w:instrText></w:fldChar></w:r>{}"#,
        instruction("DDEAUTO x y")
    ));
    assert_refused(&body(&inside), Rejection::UnreadableField);
    // In runs, also inside a hyperlink or a tracked change, they are read.
    let linked = r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:hyperlink></w:p>"#;
    assert_accepted(&body(linked));
    let inserted = r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:ins></w:p>"#;
    assert_accepted(&body(inserted));
}

#[test]
fn a_part_writes_each_namespace_under_one_name() {
    // The review of bayan-core#66: instruction text under WordprocessingML's Strict name, in a part that writes it under its Transitional name, would set the type that the check reads (PAGE) in front of the one that Word may read (DDEAUTO).
    const STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let strict_run = format!(
        r#"<s:r xmlns:s="{STRICT}"><s:instrText xml:space="preserve">PAGE </s:instrText></s:r>"#
    );
    let field = field_around(&format!("{strict_run}{}", instruction("DDEAUTO x y")));
    assert_refused(&body(&field), Rejection::MixedSpellings);
    // Also with the Strict name's prefix declared ignorable.
    let ignorable = format!(
        r#"<w:p xmlns:s="{STRICT}" mc:Ignorable="s"><w:r><w:fldChar w:fldCharType="begin"/></w:r><s:r><s:instrText xml:space="preserve">PAGE </s:instrText></s:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        instruction("DDEAUTO x y")
    );
    assert_refused(&body(&ignorable), Rejection::MixedSpellings);
    // An attribute under the other name.
    let attribute = format!(
        r#"<w:p><w:r><w:fldChar xmlns:s="{STRICT}" s:fldCharType="begin"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        instruction("PAGE")
    );
    assert_refused_only(&body(&attribute), Rejection::MixedSpellings);
    // The relationships' namespace too.
    let linked = r#"<w:p><w:hyperlink r:id="rId9"/><w:hyperlink xmlns:sr="http://purl.oclc.org/ooxml/officeDocument/relationships" sr:id="rId9"/></w:p>"#;
    assert!(reasons(&body(linked)).contains(&Rejection::MixedSpellings));
    // A part written under the Strict names only is read like any other.
    let strict = format!(
        r#"<w:document xmlns:w="{STRICT}"><w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:body></w:document>"#
    );
    assert_accepted(&Docx::with_main(DOCUMENT_TYPE, strict.as_bytes()).bytes());
    let active = strict.replace("PAGE", "DDEAUTO x y");
    assert_refused_only(
        &Docx::with_main(DOCUMENT_TYPE, active.as_bytes()).bytes(),
        Rejection::ActiveField("DDEAUTO"),
    );
}

#[test]
fn a_content_control_has_one_block_of_properties() {
    // The review of bayan-core#66 (comment 8045360118), required fix 2: with its properties in two blocks, a binding in one and the picture in the other, a picture control escaped the rule for bound controls, and the check at 0e53cd5 accepted both packages.
    let binding = r#"<w:dataBinding w:xpath="/root[1]/pic[1]" w:storeItemID="{00000000-0000-0000-0000-000000000000}"/>"#;
    let two = format!(
        "<w:sdt><w:sdtPr>{binding}</w:sdtPr><w:sdtPr><w:picture/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"
    );
    assert_refused_only(&body(&two), Rejection::ControlBlocks);
    let branch = format!(
        r#"<w:sdt><w:sdtPr><w:picture/></w:sdtPr><mc:AlternateContent><mc:Choice Requires="w14"><w:sdtPr>{binding}</w:sdtPr></mc:Choice><mc:Fallback/></mc:AlternateContent><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#
    );
    assert_refused_only(&body(&branch), Rejection::ControlBlocks);
    // One block in each branch: the check does not guess which one Word takes.
    let alternatives = r#"<w:sdt><mc:AlternateContent><mc:Choice Requires="w14"><w:sdtPr><w:text/></w:sdtPr></mc:Choice><mc:Fallback><w:sdtPr><w:text/></w:sdtPr></mc:Fallback></mc:AlternateContent><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    assert_refused_only(&body(alternatives), Rejection::ControlBlocks);
    // One block each, also for controls nested in one another's content, and a block in a branch alone.
    let nested = r#"<w:sdt><w:sdtPr><w:alias w:val="a"/></w:sdtPr><w:sdtContent><w:p><w:sdt><w:sdtPr><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p></w:sdtContent></w:sdt>"#;
    assert_accepted(&body(nested));
    let alone = r#"<w:sdt><mc:AlternateContent><mc:Choice Requires="w14"><w:sdtPr><w:text/></w:sdtPr></mc:Choice></mc:AlternateContent><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    assert_accepted(&body(alone));
    // The security re-check of bayan-core#66 (comment 8046716187), R3: a block counts for the content control that is its nearest WordprocessingML ancestor, whatever elements outside WordprocessingML stand between. Word removes an element of an ignorable namespace that it does not know, content and all, and keeps one of a namespace that it knows as itself, so the check counts at least the blocks that Word reads.
    for wrapper in ["x:wrap", "w14:wrap"] {
        let wrapped = format!(
            r#"<w:sdt xmlns:x="urn:example:wrap" mc:Ignorable="x"><w:sdtPr>{binding}</w:sdtPr><{wrapper}><w:sdtPr><w:picture/></w:sdtPr></{wrapper}><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#
        );
        assert_refused_only(&body(&wrapped), Rejection::ControlBlocks);
        let alone = format!(
            r#"<w:sdt xmlns:x="urn:example:wrap" mc:Ignorable="x"><{wrapper}><w:sdtPr><w:text/></w:sdtPr></{wrapper}><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#
        );
        assert_accepted(&body(&alone));
    }
    // A block whose nearest WordprocessingML ancestor is not a content control belongs to none, which the specification does not provide for: directly in the body, in a paragraph (also behind an element outside WordprocessingML), in a control's content and in another block.
    for misplaced in [
        "<w:sdtPr><w:text/></w:sdtPr><w:p/>",
        "<w:p><w:sdtPr><w:text/></w:sdtPr></w:p>",
        r#"<w:p><x:wrap xmlns:x="urn:example:wrap"><w:sdtPr><w:text/></w:sdtPr></x:wrap></w:p>"#,
        "<w:sdt><w:sdtContent><w:sdtPr><w:text/></w:sdtPr><w:p/></w:sdtContent></w:sdt>",
        "<w:sdt><w:sdtPr><w:sdtPr><w:text/></w:sdtPr></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>",
    ] {
        assert_refused_only(&body(misplaced), Rejection::ControlBlocks);
    }
}

#[test]
fn word_reads_no_elements_content_in_its_place() {
    // The security re-check of bayan-core#66 (comment 8046716187), R3: Word removes an element that `mc:ProcessContent` names and reads its content in its place, so a block of properties in such a wrapper is a second block of the control around it, which the check at a2b95a1 counted for no control: it accepted both packages. A part may not ask for that at all, and the wrapped block counts for its control too.
    let process = r#" xmlns:x="urn:example:wrap" mc:Ignorable="x" mc:ProcessContent="x:wrap""#;
    let binding = r#"<w:dataBinding w:xpath="/root/picture" w:storeItemID="{00000000-0000-0000-0000-000000000001}"/>"#;
    let content = "<w:sdtContent><w:p><w:r><w:t>x</w:t></w:r></w:p></w:sdtContent>";
    for (first, second) in [(binding, "<w:picture/>"), ("<w:picture/>", binding)] {
        let control = format!(
            "<w:sdt{process}><w:sdtPr>{first}</w:sdtPr><x:wrap><w:sdtPr>{second}</w:sdtPr></x:wrap>{content}</w:sdt>"
        );
        assert_eq!(
            reasons(&body(&control)),
            BTreeSet::from([Rejection::ProcessContent, Rejection::ControlBlocks])
        );
    }
    // The review of bayan-core#66 at a2b95a1 (comment 8046853653) found the same gap on its own, with these three packages, (g), (h) and (i), each accepted there: the picture block and a binding block in such a wrapper, the same the other way round, and the wrapper in a branch of alternate content.
    let wrap = r#"xmlns:x="urn:example:x" mc:Ignorable="x" mc:ProcessContent="x:wrap""#;
    let binding = r#"<w:dataBinding w:xpath="/root[1]/pic[1]" w:storeItemID="{00000000-0000-0000-0000-000000000000}"/>"#;
    for control in [
        format!(
            "<w:sdt {wrap}><w:sdtPr><w:picture/></w:sdtPr><x:wrap><w:sdtPr>{binding}</w:sdtPr></x:wrap><w:sdtContent><w:p/></w:sdtContent></w:sdt>"
        ),
        format!(
            "<w:sdt {wrap}><w:sdtPr>{binding}</w:sdtPr><x:wrap><w:sdtPr><w:picture/></w:sdtPr></x:wrap><w:sdtContent><w:p/></w:sdtContent></w:sdt>"
        ),
        format!(
            r#"<w:sdt {wrap}><w:sdtPr><w:picture/></w:sdtPr><mc:AlternateContent><mc:Choice Requires="w14"><x:wrap><w:sdtPr>{binding}</w:sdtPr></x:wrap></mc:Choice></mc:AlternateContent><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#
        ),
    ] {
        assert_eq!(
            reasons(&body(&control)),
            BTreeSet::from([Rejection::ProcessContent, Rejection::ControlBlocks]),
            "{control}"
        );
    }
    // Wherever it is: on any element, under any prefix of the Markup Compatibility namespace, in any part, and whatever it names.
    assert_refused_only(
        &body(&format!("<w:p{process}><w:r><w:t>x</w:t></w:r></w:p>")),
        Rejection::ProcessContent,
    );
    let prefixed = r#"<w:p xmlns:x="urn:example:wrap" xmlns:compat="http://schemas.openxmlformats.org/markup-compatibility/2006" compat:Ignorable="x" compat:ProcessContent="x:*"><x:wrap><w:r><w:t>x</w:t></w:r></x:wrap></w:p>"#;
    assert_refused_only(&body(prefixed), Rejection::ProcessContent);
    let header = format!(
        "<w:hdr {STORY}{process}><w:p><x:wrap><w:r><w:t>x</w:t></w:r></x:wrap></w:p></w:hdr>"
    );
    assert_refused_only(
        &Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/header1.xml",
                &rel::of("header"),
                HEADER_TYPE,
                header.as_bytes(),
            )
            .bytes(),
        Rejection::ProcessContent,
    );
    // An attribute of that name in another namespace, or in none, is not Markup Compatibility.
    assert_accepted(&body(
        r#"<w:p xmlns:x="urn:example:wrap" x:ProcessContent="x:wrap" ProcessContent="x:wrap"><w:r><w:t>x</w:t></w:r></w:p>"#,
    ));
}

#[test]
fn the_rules_read_an_element_where_word_reads_it_through_markup_compatibility() {
    // Asked for with the third finding from Markup Compatibility in a row (the orchestrator's CHANGES LAB-002, round 3): each rule that looks at an element's surroundings, with the element that decides it behind each thing that Markup Compatibility removes or replaces before Word reads the markup. A branch, an `mc:Choice` or an `mc:Fallback`, is read in place, as Word reads the branch that it takes, and must hold whole fields. An element outside WordprocessingML, of an ignorable namespace that Word removes with its content or of a namespace that Word does not know, is no paragraph's content, holds no part of a field and does not hide a block of properties from its control; one whose content Word reads in its place (`mc:ProcessContent`) is refused on its own, and read like the others.
    const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    const PAGE: &str = r#"<w:r><w:instrText xml:space="preserve">PAGE </w:instrText></w:r>"#;
    const MASK: &str = r#"<w:r><w:instrText xml:space="preserve">DATE </w:instrText></w:r>"#;
    const DDE: &str = r#"<w:instrText xml:space="preserve">DDEAUTO x y</w:instrText>"#;
    const BINDING: &str = r#"<w:dataBinding w:xpath="/root/picture" w:storeItemID="{00000000-0000-0000-0000-000000000001}"/>"#;
    const CONTENT: &str = "<w:sdtContent><w:p/></w:sdtContent>";
    // Each wrapper, and whether it is a branch.
    let wrappers = [
        (
            r#"<mc:AlternateContent><mc:Choice Requires="w14">"#,
            "</mc:Choice></mc:AlternateContent>",
            true,
        ),
        (
            r#"<mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback>"#,
            "</mc:Fallback></mc:AlternateContent>",
            true,
        ),
        (
            r#"<x:wrap xmlns:x="urn:example:wrap" mc:Ignorable="x">"#,
            "</x:wrap>",
            false,
        ),
        (r#"<x:wrap xmlns:x="urn:example:wrap">"#, "</x:wrap>", false),
        (
            r#"<x:wrap xmlns:x="urn:example:wrap" mc:Ignorable="x" mc:ProcessContent="x:wrap">"#,
            "</x:wrap>",
            false,
        ),
    ];
    for (open, close, branch) in wrappers {
        let wrap = |inner: &str| format!("{open}{inner}{close}");
        // Each package, with the reason it is refused for when the wrapper is a branch (none: accepted) and when it is not.
        let cases = [
            // The content control that a block of properties belongs to.
            (
                format!(
                    "<w:sdt><w:sdtPr>{BINDING}</w:sdtPr>{}{CONTENT}</w:sdt>",
                    wrap("<w:sdtPr><w:picture/></w:sdtPr>")
                ),
                Some(Rejection::ControlBlocks),
                Rejection::ControlBlocks,
            ),
            (
                format!("<w:p>{}</w:p>", wrap("<w:sdtPr><w:text/></w:sdtPr>")),
                Some(Rejection::ControlBlocks),
                Rejection::ControlBlocks,
            ),
            // What stands beside a binding in a block of properties.
            (
                format!(
                    "<w:sdt><w:sdtPr>{}<w:picture/></w:sdtPr>{CONTENT}</w:sdt>",
                    wrap(BINDING)
                ),
                Some(Rejection::BoundContent),
                Rejection::BoundContent,
            ),
            // Whether a run, or a tracked change around runs, is part of a paragraph's content.
            (
                format!("<w:p>{}</w:p>", wrap(&format!("{BEGIN}{PAGE}{END}"))),
                None,
                Rejection::UnreadableField,
            ),
            (
                format!(
                    r#"<w:p>{}</w:p>"#,
                    wrap(&format!(
                        r#"<w:ins w:id="1" w:author="A">{BEGIN}{PAGE}{END}</w:ins>"#
                    ))
                ),
                None,
                Rejection::UnreadableField,
            ),
            (
                wrap(&format!(
                    r#"<w:del w:id="9" w:author="X"><w:p>{BEGIN}<w:r><w:delInstrText>PAGE</w:delInstrText></w:r>{END}</w:p></w:del>"#
                )),
                Some(Rejection::UnreadableField),
                Rejection::UnreadableField,
            ),
            // A run that would put DATE in front of DDEAUTO, in the paragraph and inside another run.
            (
                format!("<w:p>{BEGIN}{}<w:r>{DDE}</w:r>{END}</w:p>", wrap(MASK)),
                Some(Rejection::UnreadableField),
                Rejection::UnreadableField,
            ),
            (
                format!("<w:p>{BEGIN}<w:r>{}{DDE}</w:r>{END}</w:p>", wrap(MASK)),
                Some(Rejection::UnreadableField),
                Rejection::UnreadableField,
            ),
            // Field characters and instruction text as a run's content.
            (
                format!(
                    "<w:p><w:r>{}</w:r>{PAGE}{END}</w:p>",
                    wrap(r#"<w:fldChar w:fldCharType="begin"/>"#)
                ),
                Some(Rejection::UnreadableField),
                Rejection::UnreadableField,
            ),
            (
                format!(
                    "<w:p>{BEGIN}<w:r>{}</w:r>{END}</w:p>",
                    wrap("<w:instrText>PAGE</w:instrText>")
                ),
                Some(Rejection::UnreadableField),
                Rejection::UnreadableField,
            ),
            // A field that runs into the element.
            (
                format!("<w:p>{BEGIN}{PAGE}{}</w:p>", wrap(END)),
                Some(Rejection::SplitField),
                Rejection::UnreadableField,
            ),
        ];
        for (paragraph, in_branch, elsewhere) in cases {
            let found = reasons(&body(&paragraph));
            match if branch { in_branch } else { Some(elsewhere) } {
                None => assert!(found.is_empty(), "{paragraph}: refused: {found:?}"),
                Some(reason) => assert!(
                    found.contains(&reason),
                    "{paragraph}: {reason:?} expected, found {found:?}"
                ),
            }
            assert_eq!(
                found.contains(&Rejection::ProcessContent),
                open.contains("ProcessContent"),
                "{paragraph}: {found:?}"
            );
        }
    }
}

#[test]
fn content_that_word_fills_in_from_custom_xml_data() {
    // Word 2013's data binding fills a rich text content control with a whole document kept, escaped, in a custom XML part.
    let rich = r#"<w:sdt><w:sdtPr><w15:dataBinding xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w:xpath="/root[1]/content[1]" w:storeItemID="{00000000-0000-0000-0000-000000000000}"/><w:richText/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    assert_refused_only(&body(rich), Rejection::DataBinding);
    // The older data binding gives the content of every kind of control. The review of bayan-core#66: on a picture control, the picture comes from the custom XML data, where the check cannot see its format.
    let picture = r#"<w:sdt><w:sdtPr><w:dataBinding w:xpath="/root[1]/pic[1]" w:storeItemID="{00000000-0000-0000-0000-000000000000}"/><w:picture/></w:sdtPr><w:sdtContent><w:p/></w:sdtContent></w:sdt>"#;
    assert_refused_only(&body(picture), Rejection::BoundContent);
    let control = |properties: &str| {
        format!(
            r#"<w:sdt><w:sdtPr>{properties}</w:sdtPr><w:sdtContent><w:p><w:r><w:t>x</w:t></w:r></w:p></w:sdtContent></w:sdt>"#
        )
    };
    let binding = r#"<w:dataBinding w:xpath="/root[1]/item[1]" w:storeItemID="{00000000-0000-0000-0000-000000000000}"/>"#;
    for kind in [
        "<w:picture/>",
        "<w:equation/>",
        "<w:citation/>",
        "<w:bibliography/>",
        "<w:group/>",
        r#"<w14:entityPicker xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"/>"#,
        "<w:unknown/>",
    ] {
        assert_refused_only(
            &body(&control(&format!("{binding}{kind}"))),
            Rejection::BoundContent,
        );
        // In any order.
        assert_refused_only(
            &body(&control(&format!("{kind}{binding}"))),
            Rejection::BoundContent,
        );
        // Without data binding, they are filled in by the document itself.
        assert_accepted(&body(&control(kind)));
    }
    // The kinds that Word fills in with plain text, or a check box's state, are accepted with it.
    for kind in [
        "<w:text/>",
        "<w:date/>",
        "<w:comboBox/>",
        "<w:dropDownList/>",
        "<w:richText/>",
        "",
        r#"<w:docPartObj><w:docPartGallery w:val="Cover Pages"/></w:docPartObj>"#,
        r#"<w14:checkbox xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"/>"#,
    ] {
        let properties = format!(
            r#"<w:rPr><w:b/></w:rPr><w:alias w:val="Title"/><w:tag w:val="t"/><w:id w:val="1"/><w:placeholder><w:docPart w:val="x"/></w:placeholder><w:showingPlcHdr/>{binding}{kind}<w15:color xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" w:val="FF0000"/>"#
        );
        assert_accepted(&body(&control(&properties)));
    }
    // The security re-check of bayan-core#66 (comment 8045002561), R2: Word applies Markup Compatibility before it reads the properties, so a binding behind it binds the control too, and the check at 5e27278 accepted each of these.
    let wrapped = r#"<w:dataBinding w:xpath="/root/picture" w:storeItemID="{00000000-0000-0000-0000-000000000001}"/>"#;
    let wrapping = |attributes: &str, children: &str| {
        format!(
            r#"<w:sdt><w:sdtPr{attributes}>{children}</w:sdtPr><w:sdtContent><w:p><w:r><w:t>x</w:t></w:r></w:p></w:sdtContent></w:sdt>"#
        )
    };
    let process = r#" xmlns:x="urn:example:wrap" mc:Ignorable="x" mc:ProcessContent="x:wrap""#;
    for paragraph in [
        // The binding in a Choice, the picture beside it.
        wrapping(
            "",
            &format!(
                r#"<mc:AlternateContent><mc:Choice Requires="w14">{wrapped}</mc:Choice></mc:AlternateContent><w:picture/>"#
            ),
        ),
        // The binding and the picture in a Choice.
        wrapping(
            "",
            &format!(
                r#"<mc:AlternateContent><mc:Choice Requires="w14">{wrapped}<w:picture/></mc:Choice></mc:AlternateContent>"#
            ),
        ),
        // The binding in an ignorable element whose content Word processes.
        wrapping(process, &format!("<x:wrap>{wrapped}</x:wrap><w:picture/>")),
        // In a Fallback, beside a kind filled with plain text: any wrapper is refused with a binding.
        wrapping(
            "",
            &format!(
                r#"<mc:AlternateContent><mc:Choice Requires="w14"><w:text/></mc:Choice><mc:Fallback>{wrapped}</mc:Fallback></mc:AlternateContent><w:text/>"#
            ),
        ),
    ] {
        assert_refused(&body(&paragraph), Rejection::BoundContent);
    }
    // Both as direct children: refused, as before.
    assert_refused_only(
        &body(&wrapping("", &format!("{wrapped}<w:picture/>"))),
        Rejection::BoundContent,
    );
    // A bound control's properties are its own: a picture control inside its content is judged by its own properties.
    let nested = format!(
        r#"<w:sdt><w:sdtPr>{binding}<w:text/></w:sdtPr><w:sdtContent><w:p><w:sdt><w:sdtPr><w:picture/></w:sdtPr><w:sdtContent><w:r><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p></w:sdtContent></w:sdt>"#
    );
    assert_accepted(&body(&nested));
    let inner = format!(
        r#"<w:sdt><w:sdtPr><w:text/></w:sdtPr><w:sdtContent><w:p><w:sdt><w:sdtPr>{binding}<w:picture/></w:sdtPr><w:sdtContent><w:r><w:t>x</w:t></w:r></w:sdtContent></w:sdt></w:p></w:sdtContent></w:sdt>"#
    );
    assert_refused_only(&body(&inner), Rejection::BoundContent);
}

#[test]
fn fields_the_check_cannot_read() {
    for markup in [
        r#"<w:p><w:r><w:fldChar w:fldCharType="Begin"/></w:r><w:r><w:instrText>DDE x y</w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:fldChar/></w:r></w:p>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin" fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:fldSimple><w:r><w:t>x</w:t></w:r></w:fldSimple></w:p>"#,
    ] {
        assert_refused(&body(markup), Rejection::UnreadableField);
    }
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">IF </w:instrText></w:r>"#;
    let deep = format!("<w:p>{}</w:p>", begin.repeat(100));
    assert_refused(&body(&deep), Rejection::UnreadableField);
    // An unqualified fldCharType, which some programs write, is read like the qualified one.
    assert_refused_only(
        &body(
            r#"<w:p><w:r><w:fldChar fldCharType="begin"/></w:r><w:r><w:instrText>DDE x y</w:instrText></w:r><w:r><w:fldChar fldCharType="end"/></w:r></w:p>"#,
        ),
        Rejection::ActiveField("DDE"),
    );
}

// altChunk, fonts, signatures.

#[test]
fn alt_chunks() {
    let docx = Docx::new(r#"<w:altChunk r:id="rId9"/>"#).typed_part(
        "word/document.xml",
        "word/afchunk.htm",
        &rel::of("aFChunk"),
        "text/html",
        b"<html><body>x</body></html>",
    );
    assert_refused_only(&docx.bytes(), Rejection::AltChunk);
    assert_refused_only(&body(r#"<w:altChunk r:id="rId9"/>"#), Rejection::AltChunk);
}

#[test]
fn embedded_fonts_and_the_setting_that_embeds_them() {
    let fonts = |font: &str| {
        format!(r#"<w:fonts {STORY}><w:font w:name="Calibri">{font}</w:font></w:fonts>"#)
    };
    for element in [
        "embedRegular",
        "embedBold",
        "embedItalic",
        "embedBoldItalic",
    ] {
        let table = fonts(&format!(
            r#"<w:{element} r:id="rId1" w:fontKey="{{00000000-0000-0000-0000-000000000000}}"/>"#
        ));
        let docx = Docx::new("<w:p/>").typed_part(
            "word/document.xml",
            "word/fontTable.xml",
            &rel::of("fontTable"),
            FONT_TABLE_TYPE,
            table.as_bytes(),
        );
        assert_refused_only(&docx.bytes(), Rejection::EmbeddedFonts);
    }
    let font = Docx::new("<w:p/>")
        .typed_part(
            "word/document.xml",
            "word/fontTable.xml",
            &rel::of("fontTable"),
            FONT_TABLE_TYPE,
            fonts("").as_bytes(),
        )
        .typed_part(
            "word/fontTable.xml",
            "word/fonts/font1.odttf",
            &rel::of("font"),
            "application/vnd.openxmlformats-officedocument.obfuscatedFont",
            b"\x00\x01",
        );
    assert_refused_only(&font.bytes(), Rejection::EmbeddedFonts);
    let settings = |setting: &str| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/settings.xml",
                &rel::of("settings"),
                SETTINGS_TYPE,
                format!("<w:settings {W}>{setting}</w:settings>").as_bytes(),
            )
            .bytes()
    };
    for on in [
        "<w:embedTrueTypeFonts/>",
        r#"<w:embedTrueTypeFonts w:val="1"/>"#,
        r#"<w:embedTrueTypeFonts w:val="true"/>"#,
        r#"<w:embedTrueTypeFonts w:val="on"/>"#,
        // A value written without the prefix leaves open which one Word reads.
        r#"<w:embedTrueTypeFonts w:val="0" val="1"/>"#,
        r#"<w:embedTrueTypeFonts val="0"/>"#,
    ] {
        assert_refused_only(&settings(on), Rejection::EmbeddedFonts);
    }
    for off in [
        r#"<w:embedTrueTypeFonts w:val="0"/>"#,
        r#"<w:embedTrueTypeFonts w:val="false"/>"#,
        r#"<w:embedTrueTypeFonts w:val="off"/>"#,
    ] {
        assert_accepted(&settings(off));
    }
}

#[test]
fn digital_signatures_and_signature_lines() {
    let signed = Docx::new("<w:p/>")
        .typed_part("", "_xmlsignatures/origin.sigs", "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin", "application/vnd.openxmlformats-package.digital-signature-origin", b"")
        .typed_part("_xmlsignatures/origin.sigs", "_xmlsignatures/sig1.xml", "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/signature", "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml", b"<Signature xmlns=\"http://www.w3.org/2000/09/xmldsig#\"/>");
    assert_refused_only(&signed.bytes(), Rejection::DigitalSignature);
    assert_refused_only(
        &body(
            r#"<w:p><w:r><w:pict><v:shape><o:signatureline v:ext="edit" id="{00000000-0000-0000-0000-000000000000}" provid="{00000000-0000-0000-0000-000000000000}" issignatureline="t"/></v:shape></w:pict></w:r></w:p>"#,
        ),
        Rejection::DigitalSignature,
    );
}

// Other parts, relationships and markup.

/// The first bytes of a PNG and of a JPEG picture: the check reads no further.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0";

#[test]
fn a_part_is_judged_by_what_word_reads_not_by_its_label() {
    // The security review of bayan-core#66: a header holding a DDEAUTO field, related to the document as a header but declared as a PNG picture, which the check would not read.
    let header = format!(r#"<w:hdr {STORY}>{}</w:hdr>"#, complex(&["DDEAUTO x y"]));
    let with_header = |content_type: &str| {
        Docx::new(r#"<w:p/><w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr>"#)
            .typed_part(
                "word/document.xml",
                "word/header1.xml",
                &rel::of("header"),
                content_type,
                header.as_bytes(),
            )
            .bytes()
    };
    let disguised = with_header("image/png");
    scan(&disguised, &Limits::DEFAULT).unwrap();
    assert_eq!(
        reasons(&disguised),
        BTreeSet::from([Rejection::NotAPicture, Rejection::UnreadTarget])
    );
    // Declared as a header, it is read, and its field is refused.
    assert_refused(&with_header(HEADER_TYPE), Rejection::ActiveField("DDEAUTO"));
    // A picture part whose bytes do not begin like its declared format, whatever relationship leads to it, or none: XML, SVG markup, nothing, a ZIP archive.
    let picture = |bytes: &[u8]| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/media/image1.png",
                &rel::of("image"),
                "image/png",
                bytes,
            )
            .bytes()
    };
    for bytes in [
        &b"<w:hdr/>"[..],
        b"\xef\xbb\xbf<?xml version=\"1.0\"?><x/>",
        b"",
        b"PK\x03\x04",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"http://example.invalid/x.png\"/></svg>",
    ] {
        assert_refused_only(&picture(bytes), Rejection::NotAPicture);
    }
    let loose = Docx::new("<w:p/>").loose_part("word/media/loose.png", "image/png", b"<x/>");
    assert_refused_only(&loose.bytes(), Rejection::NotAPicture);
    // A picture must begin like the format that its content type declares (the review of bayan-core#66): a JPEG declared as a PNG is refused too.
    assert_refused_only(&picture(JPEG), Rejection::NotAPicture);
    assert_accepted(&picture(PNG));
    // A picture relationship must lead to a picture (the review of bayan-core#66): not to a part that the check reads as XML, such as SVG markup in an `application/xml` part, whatever the kind of picture relationship.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="http://example.invalid/x.png"/></svg>"#;
    for (source, rel_type) in [
        ("word/document.xml", rel::of("image")),
        (
            "word/document.xml",
            "http://schemas.microsoft.com/office/2007/relationships/hdphoto".to_owned(),
        ),
        (
            "",
            "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"
                .to_owned(),
        ),
        (
            "word/document.xml",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/image".to_owned(),
        ),
    ] {
        let to_xml = Docx::new("<w:p/>").typed_part(
            source,
            "word/media/image1.svg",
            &rel_type,
            "application/xml",
            svg,
        );
        assert_refused_only(&to_xml.bytes(), Rejection::PictureTarget);
    }
    let to_header = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/header1.xml",
        &rel::of("image"),
        HEADER_TYPE,
        format!(r#"<w:hdr {STORY}><w:p/></w:hdr>"#).as_bytes(),
    );
    assert_refused_only(&to_header.bytes(), Rejection::PictureTarget);
    // A relationship of a kind that Word reads as XML must lead to a part that the check reads: not to a picture, nor to a part that is not there.
    let data_to_picture = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/media/image1.png",
        &rel::of("customXml"),
        "image/png",
        PNG,
    );
    assert_refused_only(&data_to_picture.bytes(), Rejection::UnreadTarget);
    // A header that is a picture: the scanner, which follows the relationship, already refuses it.
    let header_to_picture = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/media/image1.png",
        &rel::of("header"),
        "image/png",
        PNG,
    );
    assert_refused_only(&header_to_picture.bytes(), Rejection::XmlRefused);
    for rel_type in [
        rel::of("styles"),
        rel::of("header"),
        rel::of("customXml"),
        ms::PEOPLE.to_owned(),
    ] {
        let missing =
            Docx::new("<w:p/>").relationship("word/document.xml", &rel_type, "missing.xml", false);
        assert_refused_only(&missing.bytes(), Rejection::UnreadTarget);
    }
    // A picture's relationship to a part that is not there is harmless: Word finds nothing.
    let missing = Docx::new("<w:p/>").relationship(
        "word/document.xml",
        &rel::of("image"),
        "media/missing.png",
        false,
    );
    assert_accepted(&missing.bytes());
}

#[test]
fn parts_of_kinds_the_check_does_not_accept() {
    // Parts that no relationship leads to, so that only their kind is judged.
    let part = |content_type: &str| {
        Docx::new("<w:p/>")
            .loose_part("word/media/item.bin", content_type, PNG)
            .bytes()
    };
    assert_refused_only(&part("image/svg+xml"), Rejection::SvgPicture);
    assert_refused_only(&part("IMAGE/SVG+XML"), Rejection::SvgPicture);
    assert_refused_only(&part("application/x-unknown"), Rejection::UnacceptedPart);
    assert_refused_only(&part("text/xml"), Rejection::UnacceptedPart);
    assert_refused_only(&part("image/png; charset=x"), Rejection::UnacceptedPart);
    assert_refused_only(&part("model/gltf-binary"), Rejection::UnacceptedPart);
    assert_accepted(&part("image/png"));
    assert_accepted(&part("IMAGE/PNG"));
    // An image relationship to such a part leads to no picture either.
    let related = |content_type: &str| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/media/item.bin",
                &rel::of("image"),
                content_type,
                PNG,
            )
            .bytes()
    };
    assert_eq!(
        reasons(&related("application/x-unknown")),
        BTreeSet::from([Rejection::UnacceptedPart, Rejection::PictureTarget])
    );
    assert_refused_only(&related("image/x-unknown"), Rejection::UnacceptedPart);
    assert_refused_only(&related("image/svg+xml"), Rejection::SvgPicture);
    assert_accepted(&related("image/png"));
}

/// The first bytes of an EMF picture: the header record, with " EMF" at offset 40.
fn emf() -> Vec<u8> {
    let mut bytes = vec![1, 0, 0, 0];
    bytes.resize(40, 0);
    bytes.extend_from_slice(b" EMF");
    bytes.resize(108, 0);
    bytes
}

#[test]
fn bmp_and_tiff_pictures_are_refused() {
    // The review of bayan-core#66: no approved document uses BMP or TIFF, and fewer formats leave fewer of Word's decoders within a crafted picture's reach.
    let picture = |content_type: &str, bytes: &[u8]| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/media/image1.bin",
                &rel::of("image"),
                content_type,
                bytes,
            )
            .bytes()
    };
    for (content_type, bytes) in [
        ("image/bmp", &b"BM\x00\x00\x00\x00"[..]),
        ("image/tiff", b"II*\x00\x08\x00"),
        ("image/tiff", b"MM\x00*\x00\x08"),
    ] {
        assert_refused_only(&picture(content_type, bytes), Rejection::UnacceptedPart);
        // Under an accepted picture's content type, they are no picture of the declared format.
        assert_refused_only(&picture("image/png", bytes), Rejection::NotAPicture);
    }
    // GIF and JPEG XR are accepted, each by its own signature.
    assert_accepted(&picture("image/gif", b"GIF89a\x01\x00"));
    assert_accepted(&picture("image/vnd.ms-photo", b"II\xBC\x01\x08\x00"));
}

#[test]
fn metafiles_are_refused_whatever_they_are_called() {
    // The security review of bayan-core#66: EMF and WMF records can name files outside the document, and the check does not read them.
    let picture = |content_type: &str, bytes: &[u8]| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/media/image1.emf",
                &rel::of("image"),
                content_type,
                bytes,
            )
            .bytes()
    };
    assert_refused_only(&picture("image/x-emf", &emf()), Rejection::Metafile);
    assert_refused_only(&picture("IMAGE/X-EMF", &emf()), Rejection::Metafile);
    assert_refused_only(
        &picture("image/x-wmf", b"\xD7\xCD\xC6\x9A\x00\x00"),
        Rejection::Metafile,
    );
    // Under a raster format's content type, a metafile is no picture the check accepts.
    assert_refused_only(&picture("image/png", &emf()), Rejection::NotAPicture);
    assert_refused_only(
        &picture("image/jpeg", b"\x01\x00\x09\x00\x00\x03"),
        Rejection::NotAPicture,
    );
    // A thumbnail too.
    let thumbnail = Docx::new("<w:p/>").typed_part(
        "",
        "docProps/thumbnail.emf",
        "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail",
        "image/x-emf",
        &emf(),
    );
    assert_refused_only(&thumbnail.bytes(), Rejection::Metafile);
    let add_in = Docx::new("<w:p/>").typed_part("", "word/webextensions/webextension1.xml", ms::WEB_EXTENSION, "application/vnd.ms-office.webextension+xml", b"<we:webextension xmlns:we=\"http://schemas.microsoft.com/office/webextensions/webextension/2010/11\"/>");
    assert_refused_only(&add_in.bytes(), Rejection::WebExtension);
    let printer = Docx::new("<w:p/>").typed_part(
        "word/document.xml",
        "word/printerSettings/printerSettings1.bin",
        &rel::of("printerSettings"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.printerSettings",
        b"\x00",
    );
    assert_refused_only(&printer.bytes(), Rejection::PrinterSettings);
    // A part without a content type.
    let mut entries = Docx::new("<w:p/>").entries();
    entries.push(ZipEntry::stored("word/untyped", b"x"));
    assert_refused_only(&zip(&entries), Rejection::UnacceptedPart);
}

#[test]
fn relationships_the_check_does_not_accept() {
    let docx = |rel_type: &str, target: &str| {
        Docx::new("<w:p/>")
            .relationship("word/document.xml", rel_type, target, false)
            .bytes()
    };
    assert_refused_only(
        &docx("urn:example:unknown", "document.xml"),
        Rejection::UnacceptedRelationship,
    );
    // Relationship types are compared exactly, as the Open Packaging Conventions say.
    let styles = rel::of("styles");
    assert_refused_only(
        &docx(&styles.to_ascii_lowercase(), "document.xml"),
        Rejection::UnacceptedRelationship,
    );
    assert_accepted(&docx(&styles, "document.xml"));
    // A hyperlink to a part of the package is no inert kind of relationship either.
    assert_refused_only(
        &docx(&rel::of("hyperlink"), "document.xml"),
        Rejection::UnacceptedRelationship,
    );
    // An internal target that is not a part name.
    for target in ["//server/share/x.png", "C:x.png", "media\\x.png"] {
        assert_refused_only(
            &docx(&rel::of("image"), target),
            Rejection::UnresolvableTarget,
        );
    }
    // A part name the package lacks is harmless: Word finds nothing there.
    assert_accepted(&docx(&rel::of("image"), "media/missing.png"));
}

#[test]
fn markup_that_loads_runs_or_links() {
    let settings = |markup: &str| {
        Docx::new("<w:p/>")
            .typed_part(
                "word/document.xml",
                "word/settings.xml",
                &rel::of("settings"),
                SETTINGS_TYPE,
                format!("<w:settings {STORY}>{markup}</w:settings>").as_bytes(),
            )
            .bytes()
    };
    assert_refused_only(
        &settings(
            r#"<w:mailMerge><w:mainDocumentType w:val="formLetters"/><w:query w:val="SELECT * FROM x"/></w:mailMerge>"#,
        ),
        Rejection::MailMerge,
    );
    assert_refused_only(
        &settings(
            r#"<sl:schemaLibrary xmlns:sl="http://schemas.openxmlformats.org/schemaLibrary/2006/main"><sl:schema sl:uri="urn:x" sl:schemaLocation="x.xsd"/></sl:schemaLibrary>"#,
        ),
        Rejection::SchemaLibrary,
    );
    // An attached template and a transform for saving, whatever relationship their r:id names (here none).
    assert_refused_only(
        &settings(r#"<w:attachedTemplate r:id="rId9"/>"#),
        Rejection::AttachedTemplate,
    );
    assert_refused_only(
        &settings(r#"<w:saveThroughXslt r:id="rId9" w:solutionID="x"/>"#),
        Rejection::AttachedTemplate,
    );
    let web_settings = Docx::new("<w:p/>").typed_part("word/document.xml", "word/webSettings.xml", &rel::of("webSettings"), WEB_SETTINGS_TYPE, format!(r#"<w:webSettings {STORY}><w:frameset><w:frame><w:sourceFileName r:id="rId1"/></w:frame></w:frameset></w:webSettings>"#).as_bytes());
    assert_refused_only(&web_settings.bytes(), Rejection::SubdocumentOrFrame);
    assert_refused_only(
        &body(r#"<w:p><w:subDoc r:id="rId9"/></w:p>"#),
        Rejection::SubdocumentOrFrame,
    );
    assert_refused_only(
        &body(
            r#"<w:p><w:r><w:drawing><a:videoFile xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><wp15:webVideoPr xmlns:wp15="http://schemas.microsoft.com/office/word/2012/wordprocessingDrawing" embeddedHtml="x"/></a:videoFile></w:drawing></w:r></w:p>"#,
        ),
        Rejection::OnlineVideo,
    );
    for link in [
        r#"<v:shape href="https://example.invalid/"/>"#,
        r#"<v:imagedata src="https://example.invalid/x.png"/>"#,
        r#"<v:shape o:href="file:///C:/x.png"/>"#,
        r#"<a:hlinkClick xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" r:id="" action="ppaction://macro?name=Run"/>"#,
    ] {
        assert_refused_only(
            &body(&format!("<w:p><w:r><w:pict>{link}</w:pict></w:r></w:p>")),
            Rejection::OutsideLink,
        );
    }
    assert_accepted(&body(
        r#"<w:p><w:r><w:pict><v:shape href=""/></w:pict></w:r></w:p>"#,
    ));
}

#[test]
fn every_branch_and_every_unknown_element_is_read() {
    // Inside an element of a namespace the check does not know, which Markup Compatibility can make Word process.
    let unknown = r#"<w:p><x:wrapper xmlns:x="urn:example:extension"><w:r><w:object><o:OLEObject/></w:object></w:r></x:wrapper></w:p>"#;
    assert_refused_only(&body(unknown), Rejection::EmbeddedObject);
    let branch = r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:t>x</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:object><o:OLEObject/></w:object></w:r></mc:Fallback></mc:AlternateContent></w:p>"#;
    assert_refused_only(&body(branch), Rejection::EmbeddedObject);
}

// The policy.

fn document(tier: Tier, places: &[(&str, &str)]) -> Document {
    Document {
        sha256: Sha256::of(b"document"),
        size: 8,
        tier,
        license: "MIT".to_owned(),
        provenance: places
            .iter()
            .map(|(source, path)| Provenance {
                source: (*source).to_owned(),
                path: Some((*path).to_owned()),
            })
            .collect(),
        scan: None,
        page_count: None,
        ground_truth: GroundTruth::default(),
        notes: None,
    }
}

#[test]
fn the_policy_keeps_samples_and_private_documents_out() {
    let samples =
        Samples::parse("source\tpattern\twhy\nalpha\ttests/samples/*\tfuzzer findings\n").unwrap();
    let check = |tier, places: &[(&str, &str)]| policy(&document(tier, places), &samples);
    assert!(check(Tier::T1, &[("alpha", "tests/a.docx")]).is_empty());
    for path in [
        "tests/CRASH-1.docx",
        "fuzzing/a.docx",
        "tests/Crashes.docx",
        "a/FuZz/b.docx",
    ] {
        assert_eq!(
            check(Tier::T1, &[("alpha", path)]),
            BTreeSet::from([Rejection::CrashOrFuzzPath]),
            "{path}"
        );
    }
    // In any place where the document was found.
    assert_eq!(
        check(
            Tier::T1,
            &[("alpha", "tests/a.docx"), ("beta", "other/crash/a.docx")]
        ),
        BTreeSet::from([Rejection::CrashOrFuzzPath])
    );
    assert_eq!(
        check(Tier::T1, &[("alpha", "tests/samples/x.docx")]),
        BTreeSet::from([Rejection::SamplePath])
    );
    assert_eq!(
        check(Tier::T1, &[("alpha", "TESTS/Samples/x.docx")]),
        BTreeSet::from([Rejection::SamplePath])
    );
    // A pattern applies to its own source only.
    assert!(check(Tier::T1, &[("beta", "tests/samples/x.docx")]).is_empty());
    assert_eq!(
        check(Tier::T2, &[]),
        BTreeSet::from([Rejection::PrivateTier])
    );
    assert!(check(Tier::T0, &[]).is_empty());
    assert!(check(Tier::T3, &[("alpha", "tests/hard.docx")]).is_empty());
}

// No input makes the check panic.

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2_048)) {
        let _ = vet(&bytes, &Limits::DEFAULT);
    }

    #[test]
    fn damaged_packages_never_panic(
        changes in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 1..16),
        cut in any::<proptest::sample::Index>(),
        truncate in any::<bool>(),
    ) {
        let mut bytes = rich().bytes();
        for (at, value) in changes {
            let index = at.index(bytes.len());
            if let Some(byte) = bytes.get_mut(index) {
                *byte = value;
            }
        }
        if truncate {
            bytes.truncate(cut.index(bytes.len()));
        }
        let _ = vet(&bytes, &Limits::DEFAULT);
    }

    #[test]
    fn damaged_fields_never_panic(
        changes in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 1..16),
    ) {
        let mut xml = document_xml(&format!(
            "{}{}<w:p><w:fldSimple w:instr=\"HYPERLINK \\l x\"/></w:p>",
            complex(&["IF ", "1 = 1"]),
            r#"<w:p><mc:AlternateContent><mc:Choice Requires="w14"><w:ins><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:ins></mc:Choice><mc:Fallback/></mc:AlternateContent></w:p>"#,
        )).into_bytes();
        for (at, value) in changes {
            let index = at.index(xml.len());
            if let Some(byte) = xml.get_mut(index) {
                *byte = value;
            }
        }
        let _ = vet(&Docx::with_main(DOCUMENT_TYPE, &xml).bytes(), &Limits::DEFAULT);
    }
}
