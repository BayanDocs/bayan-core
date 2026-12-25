//! The document safety check (work package LAB-002): which documents Microsoft Word may open on the Fidelity Lab's reference machine.
//!
//! Word opens only vetted documents there ([ADR-0031] Decision 2): T0 probes, T1 documents that pass this check, and files that BayanDocs saves for round-trip checks, each on the **approved list** that CI produces with this check. [`vet`] judges one document's bytes, [`policy`] the places where it was found, and [`command`] runs both over a corpus manifest and writes the approved list and the rejection report ([`lists`]). `lab/corpus/vetting.md` describes every rule in plain words.
//!
//! The check is built on bayan-lab's scanner and reads documents exactly as strictly ([`scan`]): it first runs the scanner, with the same [`Limits`], and refuses whatever the scanner refuses; it then opens the package with bayan-opc and reads its XML with bayan-xml, the engine's own readers, within the same limits, never with a weaker reader. It is an **allowlist**: a part, a relationship, a content type or a field that it does not know to be inert is refused, so that a kind of active content that nobody listed cannot slip through. Where it finds something to refuse, it carries on and collects every reason, so that the rejection report says everything that keeps a document out; a document is accepted only when it has no reason at all.
//!
//! What it refuses, by rule (each reason is one [`Rejection`], from a fixed list of messages that never quote a document):
//!
//! - **Bytes outside the package** ([`container`]): the first local file header must be at offset 0, the entries must follow one another without a gap up to the central directory, the central directory must run without a gap up to the end records, and the end records must end the file. ZIP comments, a central directory signature and ZIP64 extensible data, which hold any bytes and which no `.docx` needs, are refused too, and so are ZIP64 end records, which no package within the check's limits needs, and data descriptors whose sizes are not as wide as their local headers call for.
//! - **ZIP extra fields** ([`extra_fields`]): in local and central directory headers alike, only Office's padding, in a local header and holding exactly what its specification gives; every other kind of extra field, ZIP64 information included, which no document within the check's limits needs, and bytes that form no field, are refused.
//! - **What the scanner refuses**: a file larger than the limit, an OLE compound file, a package that bayan-opc refuses, a template, a macro-enabled document, a main part that is not WordprocessingML, a part that bayan-xml refuses.
//! - **Parts and relationships** ([`kinds`]): every ZIP entry must be a part (or the content types stream, or a folder), every part must have a content type that the check knows to be inert, and every relationship, in every relationships part, must be internal, of a type that the check knows to be inert, and must name a part; a relationships part may hold nothing but its relationships, because bayan-opc does not read what an extension there holds, and Word, which applies Markup Compatibility first, may find relationships in one. Because Word finds parts by their relationships, not by their content types, a part that the check does not read must begin like a picture of the format that its content type declares, a relationship of a kind that Word reads as XML must lead to a part that the check reads, and a picture relationship must lead to a picture. Macros and VBA, embedded and linked objects, ActiveX controls, altChunk, embedded fonts, digital signatures, add-ins, printer settings, mail-merge data, subdocuments and frames, SVG pictures, metafiles (EMF and WMF), BMP and TIFF pictures and every unknown kind fall here.
//! - **Markup** ([`markup`]): every XML part is read, and elements that embed or link objects, controls, altChunk, subdocuments, frames, attached templates, transforms for saving, mail-merge settings, schema libraries, macro bindings, embedded fonts, signature lines, online videos, content that Word fills in from custom XML data with more than plain text, content controls with more than one block of properties and blocks of properties outside a content control are refused, as are links to outside addresses written in VML or DrawingML, parts that write a namespace under both its Transitional and its Strict name, and parts that make Word read an element's content in its place (`mc:ProcessContent`).
//! - **Fields** ([`fields`]): every field, simple or complex, in every part, in the current and the original version of its tracked changes and with every change shown, and in every branch of Markup Compatibility, is classified by its type, compared without regard to case; fields that fetch or run something, fields of types the check does not recognize, fields whose type another field produces, links to outside addresses, fields that run across a story or across markup that Word may leave out, fields whose type is written with anything but instruction text, and instruction text, field characters or runs anywhere but where Word reads them (instruction text and field characters as the content of a run that is part of a paragraph's content, runs nowhere inside run properties, field characters, instruction text or another run unless a barrier stands between) are refused.
//! - **Policy** ([`policy`]): documents found at a path that contains "crash" or "fuzz", in any letter case, documents found where a source's test suite keeps exploit, crash or fuzzer samples, and private (T2) documents, even when their content passes every rule.
//!
//! [ADR-0031]: https://github.com/BayanDocs/docs/blob/HEAD/adr/0031-agent-operated-reference-machine.md

pub mod command;
pub mod container;
pub mod extra_fields;
pub mod fields;
pub mod kinds;
pub mod lists;
pub mod markup;
pub mod policy;

use std::collections::BTreeSet;
use std::fmt;

use bayan_opc::{PackageError, PartName, Target, TargetMode};

use crate::scan::events;
use crate::scan::{self, Limits, ScanError};

/// The first bytes of an OLE compound file: an encrypted `.docx` or a binary `.doc`.
const OLE_SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Why the check rejects a document: one of a fixed list of reasons, whose messages never quote the document.
///
/// The order of the variants is the order of the rejection report's lines for one document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rejection {
    /// A private (T2) document: T2 is never processed on the reference machine.
    PrivateTier,
    /// Found at a path that contains "crash" or "fuzz", in any letter case.
    CrashOrFuzzPath,
    /// Found where a source's test suite keeps exploit, crash or fuzzer samples.
    SamplePath,
    /// Larger than the scanner's limit.
    TooLarge,
    /// An OLE compound file: an encrypted document or a binary `.doc`.
    CompoundFile,
    /// bayan-opc refuses the package, or one of its entries does not decompress to its size and checksum.
    PackageRefused,
    /// A part every package needs is missing.
    MissingPart,
    /// A template (`.dotx`, `.dotm`).
    Template,
    /// A macro-enabled document (`.docm`).
    MacroEnabled,
    /// The main part is not WordprocessingML.
    NotWordprocessing,
    /// bayan-xml refuses an XML part.
    XmlRefused,
    /// More parts to read than the limit.
    TooManyParts,
    /// Bytes outside the ZIP package: before the first entry, between entries or after the end records.
    BytesOutsidePackage,
    /// A ZIP comment, a central directory signature or ZIP64 extensible data.
    ZipFreeFormBytes,
    /// ZIP64 end records: the ZIP64 end-of-central-directory record and its locator.
    Zip64EndRecords,
    /// In a local or central directory header, a ZIP extra field other than Office's padding in a local header, ZIP64 information included, or bytes in an extra field that form no field.
    UnacceptedExtraField,
    /// Office's padding with other contents than its specification allows.
    ExtraFieldContents,
    /// A data descriptor whose sizes are not as wide as its local header calls for: 8 bytes after ZIP64 information, 4 bytes otherwise.
    DescriptorWidth,
    /// A ZIP entry that is not a part of the package.
    EntryNotPart,
    /// A part of a kind the check does not know to be inert.
    UnacceptedPart,
    /// A part that the check does not read, a picture by its content type, whose bytes do not begin like a picture of the declared format.
    NotAPicture,
    /// A relationship of a type the check does not know to be inert.
    UnacceptedRelationship,
    /// A relationship to a target outside the package (`TargetMode="External"`).
    ExternalRelationship,
    /// An internal relationship whose target is not a part name.
    UnresolvableTarget,
    /// A relationship of a kind that Word reads as XML whose target is not an XML part that the check reads.
    UnreadTarget,
    /// A picture relationship (an image, a photo or a thumbnail) whose target is a part that is not a picture.
    PictureTarget,
    /// A relationships part with an element but its relationships, such as a branch of Markup Compatibility, in which Word may find relationships that the check does not read.
    RelationshipsMarkup,
    /// An XML part that writes a namespace under both its Transitional and its Strict name, which the check reads as one vocabulary and Word may not.
    MixedSpellings,
    /// An XML part that uses Markup Compatibility's `mc:ProcessContent`, with which Word reads the content of the elements it names in their place, as their parent's content, where the check reads it inside them.
    ProcessContent,
    /// Macros: a VBA project or its data, or customizations that bind keys, toolbars, ribbon controls or form fields to macros.
    Macros,
    /// An embedded or linked OLE object, or an embedded package.
    EmbeddedObject,
    /// An ActiveX control.
    ActiveX,
    /// An altChunk.
    AltChunk,
    /// A content control that Word fills in, when it opens the document, from custom XML data that can hold a whole document (Word 2013's data binding).
    DataBinding,
    /// A content control of a kind that Word fills in, when it opens the document, from custom XML data with more than plain text, such as a picture control, whose picture the data gives where no rule sees it.
    BoundContent,
    /// A content control with more than one block of properties, also through branches of Markup Compatibility and elements outside WordprocessingML, or a block of properties outside a content control: the specification does not say how a consumer reads them.
    ControlBlocks,
    /// Embedded fonts, or the setting that makes Word embed fonts.
    EmbeddedFonts,
    /// A digital signature or a signature line.
    DigitalSignature,
    /// An SVG picture.
    SvgPicture,
    /// An EMF or WMF picture, whose records can name files outside the document.
    Metafile,
    /// An Office add-in.
    WebExtension,
    /// Printer settings.
    PrinterSettings,
    /// Mail-merge settings or recipient data.
    MailMerge,
    /// A subdocument or a frame set.
    SubdocumentOrFrame,
    /// An attached template or an XSL transform for saving.
    AttachedTemplate,
    /// An XML schema library.
    SchemaLibrary,
    /// An online video.
    OnlineVideo,
    /// A link to an address outside the document, outside relationships: a `HYPERLINK` field, a VML `href` or `src`, or a DrawingML hyperlink action.
    OutsideLink,
    /// A field that fetches content from outside the document or runs something; the field's type, from the check's own list.
    ActiveField(&'static str),
    /// A field whose type the check does not recognize.
    UnknownField,
    /// A field whose type another field produces.
    ComputedFieldType,
    /// A field that runs across a story (a text box, a footnote, a comment), a branch of Markup Compatibility, a simple field's result or other markup that Word may leave out or replace.
    SplitField,
    /// A field whose markup the check cannot read: a field character of no known kind, a simple field without an instruction, an element inside instruction text, anything but instruction text where the field's type is written, or fields nested deeper than the limit.
    UnreadableField,
}

impl Rejection {
    /// Every reason, in the order of [`Rejection`]: [`Rejection::ActiveField`] once for each type of [`fields::ACTIVE`].
    #[must_use]
    pub fn all() -> Vec<Self> {
        let mut all = vec![
            Self::PrivateTier,
            Self::CrashOrFuzzPath,
            Self::SamplePath,
            Self::TooLarge,
            Self::CompoundFile,
            Self::PackageRefused,
            Self::MissingPart,
            Self::Template,
            Self::MacroEnabled,
            Self::NotWordprocessing,
            Self::XmlRefused,
            Self::TooManyParts,
            Self::BytesOutsidePackage,
            Self::ZipFreeFormBytes,
            Self::Zip64EndRecords,
            Self::UnacceptedExtraField,
            Self::ExtraFieldContents,
            Self::DescriptorWidth,
            Self::EntryNotPart,
            Self::UnacceptedPart,
            Self::NotAPicture,
            Self::UnacceptedRelationship,
            Self::ExternalRelationship,
            Self::UnresolvableTarget,
            Self::UnreadTarget,
            Self::PictureTarget,
            Self::RelationshipsMarkup,
            Self::MixedSpellings,
            Self::ProcessContent,
            Self::Macros,
            Self::EmbeddedObject,
            Self::ActiveX,
            Self::AltChunk,
            Self::DataBinding,
            Self::BoundContent,
            Self::ControlBlocks,
            Self::EmbeddedFonts,
            Self::DigitalSignature,
            Self::SvgPicture,
            Self::Metafile,
            Self::WebExtension,
            Self::PrinterSettings,
            Self::MailMerge,
            Self::SubdocumentOrFrame,
            Self::AttachedTemplate,
            Self::SchemaLibrary,
            Self::OnlineVideo,
            Self::OutsideLink,
        ];
        all.extend(fields::ACTIVE.iter().map(|name| Self::ActiveField(name)));
        all.extend([
            Self::UnknownField,
            Self::ComputedFieldType,
            Self::SplitField,
            Self::UnreadableField,
        ]);
        all
    }

    /// The reason's message, as the rejection report writes it.
    #[must_use]
    pub fn message(self) -> String {
        match self {
            Self::ActiveField(name) => {
                format!(
                    "a field that fetches content from outside the document or runs something: {name}"
                )
            }
            other => other.fixed_message().to_owned(),
        }
    }

    fn fixed_message(self) -> &'static str {
        match self {
            Self::PrivateTier => "a private (T2) document, which the reference machine never opens",
            Self::CrashOrFuzzPath => "found at a path that contains \"crash\" or \"fuzz\"",
            Self::SamplePath => {
                "found where its source's test suite keeps exploit, crash or fuzzer samples"
            }
            Self::TooLarge => "larger than the scanner's limit",
            Self::CompoundFile => {
                "an OLE compound file (an encrypted document or a binary .doc), not a .docx package"
            }
            Self::PackageRefused => {
                "bayan-opc refuses the package, or one of its entries does not decompress to its size and checksum"
            }
            Self::MissingPart => "a part that every package needs is missing",
            Self::Template => "a template, not a document",
            Self::MacroEnabled => "a macro-enabled document",
            Self::NotWordprocessing => "the main part is not WordprocessingML",
            Self::XmlRefused => "bayan-xml refuses one of its XML parts",
            Self::TooManyParts => "more parts to read than the scanner's limit",
            Self::BytesOutsidePackage => {
                "bytes outside the ZIP package: before the first entry, between entries or after the end records"
            }
            Self::ZipFreeFormBytes => {
                "a ZIP comment, a central directory signature or ZIP64 extensible data: bytes that a .docx never needs"
            }
            Self::Zip64EndRecords => {
                "ZIP64 end records, which an archive needs only for more entries or a larger central directory than any document within the check's limits has"
            }
            Self::UnacceptedExtraField => {
                "a ZIP extra field other than Office's padding in a local header, such as ZIP64 information, which no document within the check's limits needs, or bytes in an extra field that form no field"
            }
            Self::ExtraFieldContents => {
                "Office's padding (a ZIP extra field) with other contents than its specification allows: bytes besides its signature, its length and zeros"
            }
            Self::DescriptorWidth => {
                "a data descriptor whose sizes are not as wide as its local header calls for (8 bytes after ZIP64 information, 4 bytes otherwise), which a reader that follows the local header reads otherwise"
            }
            Self::EntryNotPart => "a ZIP entry that is not a part of the package",
            Self::UnacceptedPart => "a part of a kind that the check does not know to be inert",
            Self::NotAPicture => {
                "a part that the check does not read whose bytes do not begin like a picture of the format that its content type declares"
            }
            Self::UnacceptedRelationship => {
                "a relationship of a type that the check does not know to be inert"
            }
            Self::ExternalRelationship => {
                "a relationship to a target outside the package (TargetMode=\"External\")"
            }
            Self::UnresolvableTarget => "an internal relationship whose target is not a part name",
            Self::UnreadTarget => {
                "a relationship of a kind that Word reads as XML whose target is not an XML part that the check reads"
            }
            Self::PictureTarget => {
                "a picture relationship (an image, a photo or a thumbnail) whose target is a part that is not a picture"
            }
            Self::RelationshipsMarkup => {
                "a relationships part with markup besides its relationships, such as Markup Compatibility, in which Word may find relationships that the check does not read"
            }
            Self::MixedSpellings => {
                "an XML part that writes a namespace under both its Transitional and its Strict name, which the check reads as one and Word may not"
            }
            Self::ProcessContent => {
                "an XML part that makes Word read some elements' content in their place (Markup Compatibility's mc:ProcessContent), where the check reads it inside them"
            }
            Self::Macros => {
                "macros: a VBA project or its data, or customizations that bind keys, toolbars, ribbon controls or form fields to macros"
            }
            Self::EmbeddedObject => {
                "an embedded or linked OLE object, or an embedded package (a chart's data workbook included)"
            }
            Self::ActiveX => "an ActiveX control",
            Self::AltChunk => {
                "an altChunk: content that Word converts from another format when it opens the document"
            }
            Self::DataBinding => {
                "a content control that Word fills in from custom XML data when it opens the document, data that can hold a whole document (Word 2013's data binding)"
            }
            Self::BoundContent => {
                "a content control of a kind that Word fills in from custom XML data with more than plain text when it opens the document, such as a picture control"
            }
            Self::ControlBlocks => {
                "a content control with more than one block of properties, or a block of properties outside a content control, which the specification does not say how to read"
            }
            Self::EmbeddedFonts => {
                "embedded fonts, or the setting that makes Word embed fonts when it saves"
            }
            Self::DigitalSignature => "a digital signature or a signature line",
            Self::SvgPicture => "an SVG picture, which can refer to resources outside the document",
            Self::Metafile => {
                "an EMF or WMF picture, whose records can name files outside the document"
            }
            Self::WebExtension => "an Office add-in (a web extension or a task pane)",
            Self::PrinterSettings => {
                "printer settings: binary data that Word hands to the printer driver"
            }
            Self::MailMerge => {
                "mail-merge settings or recipient data: a data source and a query that Word runs"
            }
            Self::SubdocumentOrFrame => "a subdocument or a frame set, which loads other files",
            Self::AttachedTemplate => {
                "an attached template or an XSL transform for saving: files outside the document that Word may load"
            }
            Self::SchemaLibrary => "an XML schema library, which names files that Word may load",
            Self::OnlineVideo => "an online video",
            Self::OutsideLink => {
                "a link to an address outside the document: a HYPERLINK field, a VML href or src, or a DrawingML hyperlink action"
            }
            Self::UnknownField => "a field whose type the check does not recognize",
            Self::ComputedFieldType => "a field whose type another field produces",
            Self::SplitField => {
                "a field that runs across a story, alternative content (Markup Compatibility), a simple field's result or other markup that Word may leave out or replace"
            }
            Self::UnreadableField => {
                "a field whose markup the check cannot read, or fields nested deeper than the limit"
            }
            Self::ActiveField(_) => {
                "a field that fetches content from outside the document or runs something"
            }
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

/// Checks the document in `bytes` within `limits`, the scanner's: the reasons to reject it, none if it is accepted.
///
/// It never fetches or runs anything a document refers to, and reads at most [`Limits::max_parts`] parts besides the metadata that bayan-opc reads when it opens the package, each within [`Limits::xml`]; of that metadata, it reads the relationships parts again, for what bayan-opc does not read in them.
#[must_use]
pub fn vet(bytes: &[u8], limits: &Limits) -> BTreeSet<Rejection> {
    let mut reasons = BTreeSet::new();
    if bytes.len() > limits.max_package_size {
        reasons.insert(Rejection::TooLarge);
        return reasons;
    }
    if bytes.starts_with(&OLE_SIGNATURE) {
        reasons.insert(Rejection::CompoundFile);
        return reasons;
    }
    // Never a weaker reader than the scanner: what it refuses is refused.
    if let Err(error) = scan::scan(bytes, limits) {
        reasons.insert(scanner_refusal(&error));
        return reasons;
    }
    let package = match bayan_opc::Package::open(bytes, &limits.package) {
        Ok(package) => package,
        Err(_) => {
            reasons.insert(Rejection::PackageRefused);
            return reasons;
        }
    };
    container::check(bytes, package.zip(), &mut reasons);
    entries(&package, &mut reasons);
    relationships(&package, &mut reasons);
    parts(&package, limits, &mut reasons);
    reasons
}

/// The reason for a document that the scanner refuses.
fn scanner_refusal(error: &ScanError) -> Rejection {
    match error {
        ScanError::TooLarge => Rejection::TooLarge,
        ScanError::OleCompoundFile => Rejection::CompoundFile,
        ScanError::Package(_) => Rejection::PackageRefused,
        ScanError::MissingPart(_) => Rejection::MissingPart,
        ScanError::NotADocument(what) if what.contains("macro-enabled document") => {
            Rejection::MacroEnabled
        }
        ScanError::NotADocument(what) if what.contains("template") => Rejection::Template,
        ScanError::NotADocument(_) => Rejection::NotWordprocessing,
        ScanError::Part { .. } => Rejection::XmlRefused,
        ScanError::TooManyParts => Rejection::TooManyParts,
    }
}

/// Every ZIP entry must be a folder, the content types stream or a part: an entry whose name is not a part name is ignored by bayan-opc (ECMA-376 Part 2 §7.2.5.5), so the check would never read it, while another program might. Every entry, folders included, must also decompress to its declared size and checksum, which bayan-opc checks only for the entries that are read: so a folder's data is empty, and no entry's data holds bytes that its decompression leaves over.
fn entries(package: &bayan_opc::Package<'_>, reasons: &mut BTreeSet<Rejection>) {
    let zip = package.zip();
    for (index, entry) in zip.entries().iter().enumerate() {
        if zip.verify(index).is_err() {
            reasons.insert(Rejection::PackageRefused);
        }
        if entry.is_folder() {
            continue;
        }
        let name = entry.name();
        let known = name.eq_ignore_ascii_case("[Content_Types].xml")
            || PartName::from_zip_name(name).is_ok_and(|part| package.contains(&part));
        if !known {
            reasons.insert(Rejection::EntryNotPart);
        }
    }
}

/// Every relationship of every relationships part, those of parts that do not exist included: internal, of an accepted type, with a target that is a part name.
fn relationships(package: &bayan_opc::Package<'_>, reasons: &mut BTreeSet<Rejection>) {
    for part in package.parts() {
        let Some(source) = part.relationships_source() else {
            continue;
        };
        let Ok(source) = source else {
            // bayan-opc refuses a relationships part whose name names no source when it opens the package, so this does not happen.
            reasons.insert(Rejection::PackageRefused);
            continue;
        };
        let Some(relationships) = package.relationships(&source) else {
            continue;
        };
        for relationship in relationships.iter() {
            let kind = kinds::relationship(relationship.relationship_type());
            if relationship.target_mode() == TargetMode::External {
                reasons.insert(Rejection::ExternalRelationship);
                if let Some(reason) = kind.external_reason() {
                    reasons.insert(reason);
                }
                continue;
            }
            if let Some(reason) = kind.reason() {
                reasons.insert(reason);
            }
            // A target that names no part at all, such as a path to another computer, is not one the check can follow. Word reads the target of every accepted kind but pictures as XML, so it must be a part that the check reads. A picture's target must be a picture, which the rules for parts then judge by its content type and its bytes, so that no part that the check reads as XML, such as SVG markup in an `application/xml` part, reaches Word as a picture; a picture's target that names a part the package does not have is harmless (Word finds nothing there).
            match relationship.resolve(&source) {
                Ok(Target::Part(target)) => {
                    if kind == kinds::RelationshipKind::Xml && !reads_as_xml(package, &target) {
                        reasons.insert(Rejection::UnreadTarget);
                    }
                    if kind == kinds::RelationshipKind::Picture
                        && !leads_to_picture(package, &target)
                    {
                        reasons.insert(Rejection::PictureTarget);
                    }
                }
                Ok(Target::External(_)) | Err(_) => {
                    reasons.insert(Rejection::UnresolvableTarget);
                }
            }
        }
    }
}

/// Whether a picture relationship to `name` leads to a picture or to nothing: to no part of the package, or to a part whose content type is a picture's (`image/…`, whatever the format), which the rules for parts judge.
fn leads_to_picture(package: &bayan_opc::Package<'_>, name: &PartName) -> bool {
    !package.contains(name)
        || (!name.is_relationships_part()
            && package.content_type(name).is_some_and(|content_type| {
                content_type
                    .get(..6)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("image/"))
            }))
}

/// Whether the package has the part `name` and the check reads it as XML, by its content type.
fn reads_as_xml(package: &bayan_opc::Package<'_>, name: &PartName) -> bool {
    package.contains(name)
        && !name.is_relationships_part()
        && package
            .content_type(name)
            .map(str::to_ascii_lowercase)
            .is_some_and(|content_type| kinds::part(&content_type).is_xml())
}

/// The reason for a part that cannot be read.
fn unreadable(error: &bayan_opc::Error) -> Rejection {
    match error {
        bayan_opc::Error::Package(PackageError::PartNotFound) => Rejection::MissingPart,
        _ => Rejection::PackageRefused,
    }
}

/// Every part: a content type the check accepts; for XML parts, markup and fields the check accepts; for every other part, the bytes of a picture.
fn parts(package: &bayan_opc::Package<'_>, limits: &Limits, reasons: &mut BTreeSet<Rejection>) {
    let mut reads = 0_usize;
    for part in package.parts() {
        let content_type = package.content_type(part).map(str::to_ascii_lowercase);
        if part.is_relationships_part() {
            if content_type.as_deref() != Some(kinds::RELATIONSHIPS_CONTENT_TYPE) {
                reasons.insert(Rejection::UnacceptedPart);
            }
            // bayan-opc has read its relationships, and kept unread what it holds besides them ([`markup::RelationshipsPart`]).
            match package.read_part(part) {
                Ok(bytes) => {
                    let mut handler = markup::RelationshipsPart::default();
                    if events::read(&bytes, &limits.xml, &mut handler).is_err() {
                        reasons.insert(Rejection::XmlRefused);
                    }
                    if handler.holds_more() {
                        reasons.insert(Rejection::RelationshipsMarkup);
                    }
                }
                Err(error) => {
                    reasons.insert(unreadable(&error));
                }
            }
            continue;
        }
        let kind = content_type
            .as_deref()
            .map_or(kinds::PartKind::Unknown, kinds::part);
        if let Some(reason) = kind.reason() {
            reasons.insert(reason);
            continue;
        }
        if !kind.is_xml() {
            // Word finds a part by the relationship that leads to it, so a part that the check does not read must be one that no reader could take for XML: a picture whose bytes begin like the format that its content type declares.
            match package.read_part(part) {
                Ok(bytes) if kind.begins(&bytes) => {}
                Ok(_) => {
                    reasons.insert(Rejection::NotAPicture);
                }
                Err(error) => {
                    reasons.insert(unreadable(&error));
                }
            }
            continue;
        }
        reads += 1;
        if reads > limits.max_parts {
            reasons.insert(Rejection::TooManyParts);
            return;
        }
        let bytes = match package.read_part(part) {
            Ok(bytes) => bytes,
            Err(error) => {
                reasons.insert(unreadable(&error));
                continue;
            }
        };
        let mut handler = markup::Markup::new(reasons);
        let read = events::read(&bytes, &limits.xml, &mut handler);
        handler.finish();
        if read.is_err() {
            reasons.insert(Rejection::XmlRefused);
        }
    }
}

#[cfg(test)]
mod tests;
