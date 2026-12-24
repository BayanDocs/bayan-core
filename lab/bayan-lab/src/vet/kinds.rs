//! The kinds of parts and relationships that the safety check accepts: an allowlist of content types and relationship types that it knows to be inert, and the reasons for the kinds it refuses.
//!
//! A content type is compared without regard to the case of ASCII letters, as ECMA-376 Part 2 §10.1.2.2 compares media types, and must match an entry exactly otherwise (a parameter such as `; charset=…` makes it unknown). A relationship type is compared exactly, as Part 2 §6.5.3 says: "the two URIs are treated as strings and considered identical if and only if the strings have the same sequence of characters". Whatever is not listed is refused, with the reason of its known kind where it has one ("a part of a kind that the check does not know to be inert" otherwise).
//!
//! The lists hold what a `.docx` document is made of: the WordprocessingML parts of ECMA-376 Part 1 §11 and §15 and of Word's own extensions ([MS-DOCX]), in their Transitional and Strict spellings; DrawingML charts, SmartArt and their Microsoft extensions; themes; custom XML data; the document properties; and pictures in GIF, JPEG, PNG and JPEG XR, each of which must begin with its format's signature. SVG pictures and metafiles (EMF and WMF) are refused: SVG can refer to resources outside the document, metafile records can name files outside it, and the check does not read pictures. BMP and TIFF, which Word reads too, are refused as unknown kinds: no approved document uses them, and fewer formats leave fewer of Word's decoders within a crafted picture's reach (residual risk 1 of ADR-0031).

use super::Rejection;

/// The content type of relationships parts (ECMA-376 Part 2 §10.1.2.2), in lower case.
pub const RELATIONSHIPS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-package.relationships+xml";

/// What the check does with a part, by its content type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// An inert XML part, which the check reads with bayan-xml.
    Xml,
    /// An inert picture, which the check does not decode, with the signatures with which a picture of its format begins.
    Picture(&'static [&'static [u8]]),
    /// A part the check refuses, for this reason.
    Refused(Rejection),
    /// A content type the check does not know.
    Unknown,
}

impl PartKind {
    /// The reason to refuse such a part, if there is one.
    #[must_use]
    pub const fn reason(self) -> Option<Rejection> {
        match self {
            Self::Xml | Self::Picture(_) => None,
            Self::Refused(reason) => Some(reason),
            Self::Unknown => Some(Rejection::UnacceptedPart),
        }
    }

    /// Whether `bytes` begin like a part of this kind that the check does not read: like a picture of its format, with one of the format's signatures. None of the signatures can begin an XML document, which starts with `<`, white space or a byte order mark, so no reader can take such a part for XML, and a picture of one format under another's content type, or a metafile under any, is refused too.
    #[must_use]
    pub fn begins(self, bytes: &[u8]) -> bool {
        match self {
            Self::Picture(signatures) => signatures
                .iter()
                .any(|signature| bytes.starts_with(signature)),
            Self::Xml | Self::Refused(_) | Self::Unknown => false,
        }
    }

    /// Whether the check reads the part's XML.
    #[must_use]
    pub const fn is_xml(self) -> bool {
        matches!(self, Self::Xml)
    }
}

/// The XML parts the check accepts, by content type, in lower case and sorted.
const XML: [&str; 34] = [
    "application/vnd.ms-office.chartcolorstyle+xml",
    "application/vnd.ms-office.chartex+xml",
    "application/vnd.ms-office.chartstyle+xml",
    "application/vnd.ms-office.drawingml.diagramdrawing+xml",
    "application/vnd.ms-word.styleswitheffects+xml",
    "application/vnd.openxmlformats-officedocument.custom-properties+xml",
    "application/vnd.openxmlformats-officedocument.customxmlproperties+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.chartshapes+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.diagramcolors+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.diagramdata+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.diagramlayout+xml",
    "application/vnd.openxmlformats-officedocument.drawingml.diagramstyle+xml",
    "application/vnd.openxmlformats-officedocument.extended-properties+xml",
    "application/vnd.openxmlformats-officedocument.theme+xml",
    "application/vnd.openxmlformats-officedocument.themeoverride+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsextended+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsextensible+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsids+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.glossary+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.fonttable+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.people+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.websettings+xml",
    "application/vnd.openxmlformats-package.core-properties+xml",
    // Custom XML data (data binding, bibliography sources and the like), which Word keeps as data.
    "application/xml",
];

/// The pictures the check accepts, by content type, in lower case and sorted, with the signatures with which a picture of the format begins: the raster formats that Word writes and that the documents use. The check does not decode them; a flaw in Word's decoders is residual risk 1 of ADR-0031. Metafiles (EMF and WMF) are refused: their records can name files outside the document, such as colour profiles that Windows' graphics layer may open, and the check does not read them. BMP and TIFF are not listed: no approved document uses them.
const PICTURES: [(&str, &[&[u8]]); 4] = [
    ("image/gif", &[b"GIF87a", b"GIF89a"]),
    ("image/jpeg", &[b"\xFF\xD8\xFF"]),
    ("image/png", &[b"\x89PNG\r\n\x1a\n"]),
    // JPEG XR (HD Photo, ITU-T T.832 Annex A): "II", 0xBC and the version.
    ("image/vnd.ms-photo", &[b"II\xBC\x00", b"II\xBC\x01"]),
];

/// Content types the check refuses for a known reason, in lower case and sorted.
const REFUSED_PARTS: [(&str, Rejection); 45] = [
    ("application/font-sfnt", Rejection::EmbeddedFonts),
    ("application/msword", Rejection::EmbeddedObject),
    ("application/pdf", Rejection::EmbeddedObject),
    ("application/rtf", Rejection::AltChunk),
    ("application/vnd.ms-excel", Rejection::EmbeddedObject),
    (
        "application/vnd.ms-excel.sheet.binary.macroenabled.12",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.ms-excel.sheet.macroenabled.12",
        Rejection::EmbeddedObject,
    ),
    ("application/vnd.ms-office.activex", Rejection::ActiveX),
    ("application/vnd.ms-office.activex+xml", Rejection::ActiveX),
    ("application/vnd.ms-office.vbaproject", Rejection::Macros),
    (
        "application/vnd.ms-office.webextension+xml",
        Rejection::WebExtension,
    ),
    (
        "application/vnd.ms-office.webextensiontaskpanes+xml",
        Rejection::WebExtension,
    ),
    ("application/vnd.ms-opentype", Rejection::EmbeddedFonts),
    ("application/vnd.ms-powerpoint", Rejection::EmbeddedObject),
    (
        "application/vnd.ms-powerpoint.presentation.macroenabled.12",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.ms-word.attachedtoolbars",
        Rejection::Macros,
    ),
    (
        "application/vnd.ms-word.document.macroenabled.12",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.ms-word.keymapcustomizations+xml",
        Rejection::Macros,
    ),
    ("application/vnd.ms-word.vbadata+xml", Rejection::Macros),
    (
        "application/vnd.oasis.opendocument.spreadsheet",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.oasis.opendocument.text",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.obfuscatedfont",
        Rejection::EmbeddedFonts,
    ),
    (
        "application/vnd.openxmlformats-officedocument.oleobject",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Rejection::EmbeddedObject,
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.mailmergerecipientdata+xml",
        Rejection::MailMerge,
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.printersettings",
        Rejection::PrinterSettings,
    ),
    (
        "application/vnd.openxmlformats-package.digital-signature-certificate",
        Rejection::DigitalSignature,
    ),
    (
        "application/vnd.openxmlformats-package.digital-signature-origin",
        Rejection::DigitalSignature,
    ),
    (
        "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml",
        Rejection::DigitalSignature,
    ),
    ("application/x-font-otf", Rejection::EmbeddedFonts),
    ("application/x-font-ttf", Rejection::EmbeddedFonts),
    ("application/x-fontdata", Rejection::EmbeddedFonts),
    ("application/xhtml+xml", Rejection::AltChunk),
    ("font/otf", Rejection::EmbeddedFonts),
    ("font/sfnt", Rejection::EmbeddedFonts),
    ("font/ttf", Rejection::EmbeddedFonts),
    ("image/svg+xml", Rejection::SvgPicture),
    ("image/x-emf", Rejection::Metafile),
    ("image/x-wmf", Rejection::Metafile),
    ("message/rfc822", Rejection::EmbeddedObject),
    ("text/html", Rejection::AltChunk),
    ("text/rtf", Rejection::AltChunk),
];

/// What the check does with a part whose content type is `content_type`, in lower case.
#[must_use]
pub fn part(content_type: &str) -> PartKind {
    if XML.binary_search(&content_type).is_ok() {
        PartKind::Xml
    } else if let Ok(index) = PICTURES.binary_search_by(|(known, _)| known.cmp(&content_type)) {
        PICTURES
            .get(index)
            .map_or(PartKind::Unknown, |&(_, signatures)| {
                PartKind::Picture(signatures)
            })
    } else if let Ok(index) = REFUSED_PARTS.binary_search_by(|(known, _)| known.cmp(&content_type))
    {
        REFUSED_PARTS
            .get(index)
            .map_or(PartKind::Unknown, |&(_, reason)| PartKind::Refused(reason))
    } else {
        PartKind::Unknown
    }
}

/// What the check does with a relationship, by its type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationshipKind {
    /// An inert relationship to a part that Word reads as XML: its target must be a part that the check reads.
    Xml,
    /// An inert relationship to a picture: `image`, `hdphoto` or the thumbnail.
    Picture,
    /// A relationship the check refuses, for this reason, whatever its target.
    Refused(Rejection),
    /// A relationship that a valid document has only to targets outside the package: a hyperlink or an attached template. Its target mode decides the reason.
    OutsideOnly,
    /// A relationship type the check does not know.
    Unknown,
}

impl RelationshipKind {
    /// The reason to refuse such a relationship when its target is a part of the package.
    #[must_use]
    pub const fn reason(self) -> Option<Rejection> {
        match self {
            Self::Xml | Self::Picture => None,
            Self::Refused(reason) => Some(reason),
            Self::OutsideOnly | Self::Unknown => Some(Rejection::UnacceptedRelationship),
        }
    }

    /// The reason to give besides [`Rejection::ExternalRelationship`] when the target is outside the package: the kind of a refused type, such as a linked OLE object; none for other types.
    #[must_use]
    pub const fn external_reason(self) -> Option<Rejection> {
        match self {
            Self::Refused(reason) => Some(reason),
            Self::Xml | Self::Picture | Self::OutsideOnly | Self::Unknown => None,
        }
    }
}

/// The Transitional spelling of the relationship types of ECMA-376 Part 1 (Annex A of Part 4 for Transitional).
const TRANSITIONAL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
/// The Strict spelling of the same relationship types (ISO/IEC 29500-1 Strict).
const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/";

/// The relationship types the check accepts, by their name after [`TRANSITIONAL`] or [`STRICT`], sorted.
const ACCEPTED_OFFICE: [&str; 24] = [
    "chart",
    "chartUserShapes",
    "comments",
    "customXml",
    "customXmlProps",
    "diagramColors",
    "diagramData",
    "diagramLayout",
    "diagramQuickStyle",
    "endnotes",
    "fontTable",
    "footer",
    "footnotes",
    "glossaryDocument",
    "header",
    "image",
    "metadata/core-properties",
    "numbering",
    "officeDocument",
    "settings",
    "styles",
    "theme",
    "themeOverride",
    "webSettings",
];

/// The accepted relationship types whose names differ between the spellings: the document properties, `extended-properties` after [`TRANSITIONAL`] but `extendedProperties` after [`STRICT`] (and the same for custom properties), and the thumbnail, which only Strict names after [`STRICT`].
const ACCEPTED_SPELLINGS: [(&str, &str); 5] = [
    (TRANSITIONAL, "custom-properties"),
    (TRANSITIONAL, "extended-properties"),
    (STRICT, "customProperties"),
    (STRICT, "extendedProperties"),
    (STRICT, "metadata/thumbnail"),
];

/// Further accepted relationship types, written out in full and sorted: the package's own (core properties and thumbnail, ECMA-376 Part 2 Annex E) and Word's extensions ([MS-DOCX], [MS-ODRAWXML]).
const ACCEPTED_FULL: [&str; 12] = [
    "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing",
    "http://schemas.microsoft.com/office/2007/relationships/hdphoto",
    "http://schemas.microsoft.com/office/2007/relationships/stylesWithEffects",
    "http://schemas.microsoft.com/office/2011/relationships/chartColorStyle",
    "http://schemas.microsoft.com/office/2011/relationships/chartStyle",
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
    "http://schemas.microsoft.com/office/2011/relationships/people",
    "http://schemas.microsoft.com/office/2014/relationships/chartEx",
    "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds",
    "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible",
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail",
];

/// Refused relationship types, by their name after [`TRANSITIONAL`] or [`STRICT`], sorted, with their reasons.
const REFUSED_OFFICE: [(&str, Rejection); 13] = [
    ("aFChunk", Rejection::AltChunk),
    ("control", Rejection::ActiveX),
    ("font", Rejection::EmbeddedFonts),
    ("frame", Rejection::SubdocumentOrFrame),
    ("mailMergeHeaderSource", Rejection::MailMerge),
    ("mailMergeRecipientData", Rejection::MailMerge),
    ("mailMergeSource", Rejection::MailMerge),
    ("oleObject", Rejection::EmbeddedObject),
    ("package", Rejection::EmbeddedObject),
    ("printerSettings", Rejection::PrinterSettings),
    ("recipientData", Rejection::MailMerge),
    ("subDocument", Rejection::SubdocumentOrFrame),
    ("video", Rejection::OnlineVideo),
];

/// Further refused relationship types, written out in full and sorted, with their reasons.
const REFUSED_FULL: [(&str, Rejection); 12] = [
    (
        "http://schemas.microsoft.com/office/2006/relationships/activeXControlBinary",
        Rejection::ActiveX,
    ),
    (
        "http://schemas.microsoft.com/office/2006/relationships/attachedToolbars",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2006/relationships/keyMapCustomizations",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2006/relationships/ui/extensibility",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2006/relationships/vbaProject",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2006/relationships/wordVbaData",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2007/relationships/ui/extensibility",
        Rejection::Macros,
    ),
    (
        "http://schemas.microsoft.com/office/2011/relationships/webextension",
        Rejection::WebExtension,
    ),
    (
        "http://schemas.microsoft.com/office/2011/relationships/webextensiontaskpanes",
        Rejection::WebExtension,
    ),
    (
        "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/certificate",
        Rejection::DigitalSignature,
    ),
    (
        "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin",
        Rejection::DigitalSignature,
    ),
    (
        "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/signature",
        Rejection::DigitalSignature,
    ),
];

/// Relationship types that valid documents have only to targets outside the package, by their name after [`TRANSITIONAL`] or [`STRICT`].
const OUTSIDE_ONLY: [&str; 2] = ["attachedTemplate", "hyperlink"];

/// The accepted relationship types that lead to pictures, written out in full and sorted; every other accepted type leads to a part that Word reads as XML.
const PICTURE_TYPES: [&str; 5] = [
    "http://purl.oclc.org/ooxml/officeDocument/relationships/image",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/metadata/thumbnail",
    "http://schemas.microsoft.com/office/2007/relationships/hdphoto",
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail",
];

/// An accepted relationship type: to a picture, or to a part that Word reads as XML.
fn accepted(relationship_type: &str) -> RelationshipKind {
    if PICTURE_TYPES.binary_search(&relationship_type).is_ok() {
        RelationshipKind::Picture
    } else {
        RelationshipKind::Xml
    }
}

/// What the check does with a relationship of type `relationship_type`, compared exactly.
#[must_use]
pub fn relationship(relationship_type: &str) -> RelationshipKind {
    let office = relationship_type
        .strip_prefix(TRANSITIONAL)
        .or_else(|| relationship_type.strip_prefix(STRICT));
    if let Some(name) = office {
        if ACCEPTED_OFFICE.binary_search(&name).is_ok() {
            return accepted(relationship_type);
        }
        if let Ok(index) = REFUSED_OFFICE.binary_search_by(|(known, _)| known.cmp(&name))
            && let Some(&(_, reason)) = REFUSED_OFFICE.get(index)
        {
            return RelationshipKind::Refused(reason);
        }
        if OUTSIDE_ONLY.contains(&name) {
            return RelationshipKind::OutsideOnly;
        }
    }
    if ACCEPTED_SPELLINGS
        .iter()
        .any(|(prefix, name)| relationship_type.strip_prefix(prefix) == Some(name))
        || ACCEPTED_FULL.binary_search(&relationship_type).is_ok()
    {
        return accepted(relationship_type);
    }
    if let Ok(index) = REFUSED_FULL.binary_search_by(|(known, _)| known.cmp(&relationship_type))
        && let Some(&(_, reason)) = REFUSED_FULL.get(index)
    {
        return RelationshipKind::Refused(reason);
    }
    RelationshipKind::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_are_sorted_and_unique() {
        assert!(XML.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(PICTURES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(REFUSED_PARTS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(ACCEPTED_OFFICE.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(ACCEPTED_FULL.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(REFUSED_OFFICE.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(REFUSED_FULL.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(PICTURE_TYPES.windows(2).all(|pair| pair[0] < pair[1]));
        for picture in PICTURE_TYPES {
            assert_eq!(
                relationship(picture),
                RelationshipKind::Picture,
                "{picture}"
            );
        }
        assert!(
            XML.iter()
                .chain(PICTURES.iter().map(|(entry, _)| entry))
                .all(|entry| entry.to_ascii_lowercase() == *entry)
        );
        assert!(
            REFUSED_PARTS
                .iter()
                .all(|(entry, _)| entry.to_ascii_lowercase() == *entry)
        );
    }

    #[test]
    fn no_content_type_is_both_accepted_and_refused() {
        for (refused, _) in REFUSED_PARTS {
            assert!(part(refused).reason().is_some(), "{refused}");
            assert!(
                !XML.contains(&refused) && PICTURES.iter().all(|(picture, _)| *picture != refused)
            );
        }
        assert_eq!(
            part("image/svg+xml"),
            PartKind::Refused(Rejection::SvgPicture)
        );
        assert!(matches!(part("image/png"), PartKind::Picture(_)));
        // BMP and TIFF are no longer accepted.
        assert_eq!(part("image/bmp"), PartKind::Unknown);
        assert_eq!(part("image/tiff"), PartKind::Unknown);
        assert_eq!(part("application/x-unknown"), PartKind::Unknown);
        assert_eq!(part("text/xml"), PartKind::Unknown);
    }

    #[test]
    fn pictures_begin_with_their_declared_formats_signature() {
        let png = &b"\x89PNG\r\n\x1a\n\x00"[..];
        let jpeg = &b"\xFF\xD8\xFF\xE0"[..];
        for (content_type, picture) in [
            ("image/png", png),
            ("image/jpeg", jpeg),
            ("image/gif", b"GIF89a"),
            ("image/gif", b"GIF87a"),
            ("image/vnd.ms-photo", b"II\xBC\x01"),
        ] {
            assert!(part(content_type).begins(picture), "{content_type}");
        }
        // A picture of another format, even an accepted one, under a picture's content type.
        assert!(!part("image/png").begins(jpeg));
        assert!(!part("image/jpeg").begins(png));
        for (content_type, _) in PICTURES {
            // BMP and TIFF, which the check no longer accepts.
            for other in [&b"BM\x00\x00"[..], b"II*\x00", b"MM\x00*"] {
                assert!(
                    !part(content_type).begins(other),
                    "{content_type} {other:?}"
                );
            }
            // Metafiles, whatever content type they are given.
            let mut emf = vec![1, 0, 0, 0];
            emf.resize(40, 0);
            emf.extend_from_slice(b" EMF");
            for metafile in [&emf[..], b"\xD7\xCD\xC6\x9A", b"\x01\x00\x09\x00\x00\x03"] {
                assert!(
                    !part(content_type).begins(metafile),
                    "{content_type} {metafile:?}"
                );
            }
            // Nothing that could be XML, and nothing cut short.
            for other in [
                &b"<w:hdr/>"[..],
                b"\xEF\xBB\xBF<?xml",
                b"\xFF\xFE<\x00",
                b" <x/>",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
                b"\x89PN",
                b"",
            ] {
                assert!(
                    !part(content_type).begins(other),
                    "{content_type} {other:?}"
                );
            }
        }
        // Only pictures are judged by their first bytes.
        assert!(!part("application/xml").begins(b"<x/>"));
        assert!(!part("image/svg+xml").begins(b"<svg/>"));
    }

    #[test]
    fn relationship_types_are_compared_exactly() {
        let styles = format!("{TRANSITIONAL}styles");
        assert_eq!(relationship(&styles), RelationshipKind::Xml);
        assert_eq!(
            relationship(&format!("{STRICT}styles")),
            RelationshipKind::Xml
        );
        assert_eq!(
            relationship(&styles.to_ascii_lowercase()),
            RelationshipKind::Unknown
        );
        assert_eq!(
            relationship(&format!(" {styles}")),
            RelationshipKind::Unknown
        );
        assert_eq!(
            relationship(&format!("{styles} ")),
            RelationshipKind::Unknown
        );
        assert_eq!(
            relationship(&format!("{TRANSITIONAL}oleObject")),
            RelationshipKind::Refused(Rejection::EmbeddedObject)
        );
        assert_eq!(
            relationship(&format!("{STRICT}hyperlink")),
            RelationshipKind::OutsideOnly
        );
        assert_eq!(
            relationship(&format!("{TRANSITIONAL}extended-properties")),
            RelationshipKind::Xml
        );
        assert_eq!(
            relationship(&format!("{TRANSITIONAL}extendedProperties")),
            RelationshipKind::Unknown
        );
        assert_eq!(
            relationship(&format!("{STRICT}extendedProperties")),
            RelationshipKind::Xml
        );
        assert_eq!(
            relationship(&format!("{TRANSITIONAL}image")),
            RelationshipKind::Picture
        );
        for (name, _) in REFUSED_OFFICE {
            assert!(!ACCEPTED_OFFICE.contains(&name), "{name}");
        }
    }
}
