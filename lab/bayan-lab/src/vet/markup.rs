//! The safety check's rules for the XML of a part: the elements and attributes that embed, link, load or run something, and the fields ([`super::fields`]).
//!
//! Every XML part of the package is read with bayan-xml and every element is looked at, in every branch of Markup Compatibility and inside elements of namespaces the check does not know: unlike the tagger, which takes the branch that Word would take and skips unknown extensions, the check cannot know which branch Word takes or which elements Word removes, so it refuses whatever any of them holds. Markup Compatibility can also make Word read the content of an element in the element's place, as its parent's content (`mc:ProcessContent`, ECMA-376 Part 3 §7.3 and §9.2), which would let the rules that look at an element's surroundings read it otherwise than Word, so a part that asks for it is refused. Every element that the check reads therefore stands, for Word, where the check reads it, inside a branch that Word reads in place of its `mc:AlternateContent` if it takes that branch, or inside an element outside WordprocessingML, which Word reads as itself, removes with all its content or refuses. The rules that look at an element's surroundings read a branch in place, as Word reads the branch it takes, and an element outside WordprocessingML as an element of its own: a run in one is no paragraph's content, a field may not cross either, and a block of content control properties belongs to its nearest WordprocessingML ancestor, whatever stands between. Relationships parts, whose relationships bayan-opc reads, are read too, by [`RelationshipsPart`], for what bayan-opc does not read: any element but their relationships. Elements are recognized by their namespace, in its Transitional or Strict spelling ([`crate::scan::vocabulary`]), and their local name, which XML compares exactly. A part must write each namespace that has both under one of them only ([`SPELLINGS`]): Word may read only the name that the part's conformance class uses, so that markup under the other, such as instruction text, would be markup that the check reads and Word does not.
//!
//! The elements the check refuses, wherever they are:
//!
//! - embedded and linked objects: `w:object` (Transitional), `w:objectEmbed` and `w:objectLink` (Strict), and VML's `o:OLEObject`;
//! - ActiveX controls: `w:control`;
//! - `w:altChunk`, content that Word converts from another format;
//! - `w:subDoc`, a subdocument of a master document, and `w:frameset`, the frames of a frame set, which load other files;
//! - `w:attachedTemplate`, the template attached to the document, and `w:saveThroughXslt`, an XSL transform that Word applies when it saves, both files outside the document, whatever relationship their `r:id` names;
//! - `w:mailMerge`, mail-merge settings, whose data source and query Word opens and runs;
//! - macro bindings of legacy form fields: `w:entryMacro` and `w:exitMacro`;
//! - embedded fonts in the font table (`w:embedRegular`, `w:embedBold`, `w:embedItalic`, `w:embedBoldItalic`), and the setting `w:embedTrueTypeFonts` switched on (or with a `val` written without the prefix, which leaves open which value Word reads), which would make Word embed the fonts it used, Microsoft's included, in the re-saved copy;
//! - `sl:schemaLibrary`, which names schema and manifest files that Word may load;
//! - VML signature lines (`o:signatureline`), which name a signature provider;
//! - online videos (`wp15:webVideoPr`), which embed a web page;
//! - content that Word fills in from custom XML data when it opens the document, where the check cannot see it: Word 2013's data binding (`w15:dataBinding`), with which Word fills a rich text content control from an escaped, flattened WordprocessingML document stored in a custom XML part ([MS-DOCX] §2.5.1.6), and the older `w:dataBinding` on a content control of any kind but those that Word fills in with plain text or a check box's state ([`BOUND`]), such as a picture control, whose picture the bound data gives (ECMA-376 Part 1 §17.5.2.6);
//!
//! and the attributes that link to an address outside the document without a relationship: `href` and `src` on VML elements and `o:href` and `o:althref`, and a non-empty `action` on DrawingML's hyperlinks (`a:hlinkClick`, `a:hlinkHover`, `a:hlinkMouseOver`); and `mc:ProcessContent` (above).
//!
//! A content control has one block of properties: a second one, also in a branch or behind another element outside WordprocessingML, and a block whose nearest WordprocessingML ancestor is not a content control, are refused, so that a binding in one block cannot stand apart from the kind of control in another.
//!
//! For the fields ([`super::fields`]), every element is a barrier except those through which a field may run because Word reads their content in place, in the same story: the part roots, the body, paragraphs, runs, tracked changes, hyperlinks, smart tags, custom XML markup and bidirectional embeddings ([`THROUGH`]). Instruction text and field characters count only where Word reads them, as a run's content, `w:instrText` outside deletions and `w:delInstrText` inside one, and a run only where runs stand, as a paragraph's content ([`PARAGRAPH_CONTENT`], content controls through their content and alternate content through its branches) and not in run properties, field characters, instruction text or another run unless a barrier such as a text box stands between; anywhere else they are refused. Elements inside instruction text are refused, and so is every element but those of [`IN_TYPE`] where a field's type is still being read.
//!
//! [MS-DOCX]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-docx/
//! [MS-OI29500]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/

use std::collections::BTreeSet;

use super::Rejection;
use super::fields::{Fields, Instruction, Visibility};
use crate::scan::events::{Handler, Name, Start, Text, Value};
use crate::scan::vocabulary::{Ns, namespace};

/// The namespace of Word 2012's drawing extensions (`wp15`), which the tagger's vocabulary does not list.
const WP15: &str = "http://schemas.microsoft.com/office/word/2012/wordprocessingDrawing";

/// The namespaces that ISO/IEC 29500 names twice, by their Transitional and their Strict name, both of which the check reads as one vocabulary ([`namespace`]); the most frequent first, because every element's and attribute's namespace is looked up here. A part must write each of them under one name only.
pub const SPELLINGS: [(&str, &str); 15] = [
    (
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
        "http://purl.oclc.org/ooxml/wordprocessingml/main",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
        "http://purl.oclc.org/ooxml/officeDocument/relationships",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/main",
        "http://purl.oclc.org/ooxml/drawingml/main",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
        "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/picture",
        "http://purl.oclc.org/ooxml/drawingml/picture",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
        "http://purl.oclc.org/ooxml/officeDocument/math",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/chart",
        "http://purl.oclc.org/ooxml/drawingml/chart",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/chartDrawing",
        "http://purl.oclc.org/ooxml/drawingml/chartDrawing",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/diagram",
        "http://purl.oclc.org/ooxml/drawingml/diagram",
    ),
    (
        "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas",
        "http://purl.oclc.org/ooxml/drawingml/lockedCanvas",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
        "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties",
        "http://purl.oclc.org/ooxml/officeDocument/customProperties",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes",
        "http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes",
    ),
    (
        "http://schemas.openxmlformats.org/officeDocument/2006/customXml",
        "http://purl.oclc.org/ooxml/officeDocument/customXml",
    ),
    (
        "http://schemas.openxmlformats.org/schemaLibrary/2006/main",
        "http://purl.oclc.org/ooxml/schemaLibrary/main",
    ),
];

/// The VML namespaces whose elements can carry `href` or `src`: VML itself, its Office, Word, Excel and PowerPoint extensions.
const VML_NAMESPACES: [&str; 5] = [
    "urn:schemas-microsoft-com:vml",
    "urn:schemas-microsoft-com:office:office",
    "urn:schemas-microsoft-com:office:word",
    "urn:schemas-microsoft-com:office:excel",
    "urn:schemas-microsoft-com:office:powerpoint",
];

/// The WordprocessingML elements, besides those that make up fields and tracked changes, through which a field may run, sorted: Word reads their content in place, in the same story. Every other element is a barrier ([`Fields::open_barrier`]).
pub const THROUGH: [&str; 17] = [
    "bdo",
    "body",
    "comments",
    "customXml",
    "dir",
    "docPart",
    "docParts",
    "document",
    "endnotes",
    "footnotes",
    "ftr",
    "glossaryDocument",
    "hdr",
    "hyperlink",
    "p",
    "r",
    "smartTag",
];

/// The WordprocessingML elements allowed in a field's code before its type has ended, and in the whole code of a `HYPERLINK` field, sorted: runs, their properties, instruction text, field characters, tracked changes, and markers that hold no characters. The content of run properties and field characters is not looked at.
pub const IN_TYPE: [&str; 21] = [
    "bookmarkEnd",
    "bookmarkStart",
    "commentRangeEnd",
    "commentRangeStart",
    "del",
    "delInstrText",
    "fldChar",
    "ins",
    "instrText",
    "lastRenderedPageBreak",
    "moveFrom",
    "moveFromRangeEnd",
    "moveFromRangeStart",
    "moveTo",
    "moveToRangeEnd",
    "moveToRangeStart",
    "permEnd",
    "permStart",
    "proofErr",
    "r",
    "rPr",
];

/// The children of a content control's properties (`w:sdtPr`) that may stand beside the older data binding (`w:dataBinding`), sorted: the properties that the bound data does not change, and the kinds of control that Word fills in with plain text from it (ECMA-376 Part 1 §17.5.2.6). Word fills in a rich text control, which is what a control of no stated kind is, and a building-block gallery with plain text too ([MS-OI29500] §2.1.193 a). Beside them, Word 2010's check box (`w14:checkbox`), whose state the data gives, Word 2013's colour and appearance (`w15:color`, `w15:appearance`) and the checksum of the bound data (`w16sdtdh:storeItemChecksum`) may stand. Every other kind, such as a picture, an equation or a citation, takes content from the data that the check does not see.
pub const BOUND: [&str; 18] = [
    "alias",
    "comboBox",
    "dataBinding",
    "date",
    "docPartList",
    "docPartObj",
    "dropDownList",
    "id",
    "label",
    "lock",
    "placeholder",
    "rPr",
    "richText",
    "showingPlcHdr",
    "tabIndex",
    "tag",
    "temporary",
    "text",
];

/// The WordprocessingML elements that hold a paragraph's content as themselves, sorted: hyperlinks, smart tags, custom XML, simple fields, tracked insertions, deletions and moves, and bidirectional elements. A run counts as a paragraph's content when only these, content controls through their content (a `w:sdtContent` directly in its `w:sdt`) and alternate content through its branches (an `mc:Choice` or `mc:Fallback` directly in its `mc:AlternateContent`) stand between it and its paragraph (ECMA-376 Part 1 §17.3: runs are a paragraph's content; §17.5.2: a content control's children are its properties, its end properties and its content). Ruby stands inside a run, so a run in its text is no paragraph's content: field markup there is refused.
pub const PARAGRAPH_CONTENT: [&str; 10] = [
    "bdo",
    "customXml",
    "del",
    "dir",
    "fldSimple",
    "hyperlink",
    "ins",
    "moveFrom",
    "moveTo",
    "smartTag",
];

/// Where an open element stands, for the rules that need an element's context: whether a run is part of a paragraph's content, and which content control a block of properties belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A paragraph (`w:p`).
    Paragraph,
    /// A content control (`w:sdt`), which holds a paragraph's content only in its content.
    Control,
    /// A content control's content (`w:sdtContent`).
    ControlContent,
    /// An element that holds a paragraph's content ([`PARAGRAPH_CONTENT`]).
    Content,
    /// Alternate content (`mc:AlternateContent`), which Word replaces with the content of the branch it takes before it reads the markup.
    Alternatives,
    /// A branch of alternate content (`mc:Choice`, `mc:Fallback`).
    Branch,
    /// Any other WordprocessingML element.
    Other,
    /// Any other element outside WordprocessingML: Word reads it as itself if it knows its namespace, removes it with all its content if the namespace is ignorable and unknown to it, and otherwise refuses the document, but never reads its content in its place, because the check refuses `mc:ProcessContent`.
    Foreign,
}

/// Where an element stands ([`Place`]), by its vocabulary and local name.
fn place(ns: Option<Ns>, local: &str) -> Place {
    match (ns, local) {
        (Some(Ns::W), "p") => Place::Paragraph,
        (Some(Ns::W), "sdt") => Place::Control,
        (Some(Ns::W), "sdtContent") => Place::ControlContent,
        (Some(Ns::W), local) if PARAGRAPH_CONTENT.binary_search(&local).is_ok() => Place::Content,
        (Some(Ns::W), _) => Place::Other,
        (Some(Ns::Mc), "AlternateContent") => Place::Alternatives,
        (Some(Ns::Mc), "Choice" | "Fallback") => Place::Branch,
        _ => Place::Foreign,
    }
}

/// The properties of a content control (`w:sdtPr`) being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Control {
    /// How many elements enclose the properties ([`Markup::frames`] when they began).
    depth: usize,
    /// Whether Word fills the control in from custom XML data: a `w:dataBinding` anywhere within the properties, in every branch of Markup Compatibility and every wrapper.
    bound: bool,
    /// Whether the properties hold anything that may not stand beside data binding ([`BOUND`]).
    more: bool,
}

/// What an open element means for the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// An element through which fields run ([`THROUGH`]).
    Plain,
    /// A run (`w:r`) that is part of a paragraph's content, the only element whose instruction text and field characters Word reads.
    Run,
    /// A run outside any paragraph's content, such as one directly in the body: Word reads runs only as a paragraph's content (ECMA-376 Part 1 §17.3), so instruction text and field characters in it are refused.
    StrayRun,
    /// An element that holds no characters (`w:rPr`, `w:fldChar`): its content is not checked against [`IN_TYPE`].
    Quiet,
    /// A tracked insertion or a move's destination (`w:ins`, `w:moveTo`).
    Inserted,
    /// A tracked deletion or a move's source (`w:del`, `w:moveFrom`).
    Deleted,
    /// Any other element: a barrier for fields.
    Barrier,
    /// A simple field (`w:fldSimple`), whose result is a barrier of its own.
    Simple,
    /// Field instruction text (`w:instrText`, `w:delInstrText`), and the views that see it.
    Instruction(Visibility),
}

/// The safety check's handler for one XML part: give it to [`crate::scan::events::read`], then call [`Markup::finish`].
pub struct Markup<'r> {
    reasons: &'r mut BTreeSet<Rejection>,
    fields: Fields,
    frames: Vec<Frame>,
    /// Open tracked insertions and moves' destinations.
    inserted: usize,
    /// Open tracked deletions and moves' sources.
    deleted: usize,
    /// Open elements that hold no characters ([`Frame::Quiet`]).
    quiet: usize,
    /// For each namespace of [`SPELLINGS`], the names under which the part has written it so far: 1 for the Transitional name, 2 for the Strict one.
    spellings: [u8; SPELLINGS.len()],
    /// The content control properties being read, innermost last.
    controls: Vec<Control>,
    /// Where each open element stands, outermost first, alongside [`Markup::frames`].
    places: Vec<Place>,
    /// For each open content control (`w:sdt`), innermost last, how many blocks of properties it has had.
    blocks: Vec<u8>,
    /// For each open tracked change (`w:ins`, `w:del`, `w:moveTo`, `w:moveFrom`), innermost last, whether it stands outside a paragraph's content.
    changes: Vec<bool>,
    /// How many of the open tracked changes stand outside a paragraph's content ([`Markup::changes`]).
    misplaced: usize,
}

impl<'r> Markup<'r> {
    /// A handler that adds the reasons it finds to `reasons`.
    pub fn new(reasons: &'r mut BTreeSet<Rejection>) -> Self {
        Self {
            reasons,
            fields: Fields::default(),
            frames: Vec::new(),
            inserted: 0,
            deleted: 0,
            quiet: 0,
            spellings: [0; SPELLINGS.len()],
            controls: Vec::new(),
            places: Vec::new(),
            blocks: Vec::new(),
            changes: Vec::new(),
            misplaced: 0,
        }
    }

    /// The part has ended (or could not be read further): classifies the fields that are still open.
    pub fn finish(mut self) {
        while let Some(control) = self.controls.pop() {
            self.judge(control);
        }
        self.fields.finish(self.reasons);
    }

    /// Notes an element within content control properties: a data binding at any depth binds every control whose properties enclose it, and a child of the innermost properties that may not stand beside data binding counts as more.
    fn control_property(&mut self, depth: usize, ns: Option<Ns>, local: &str) {
        // Word applies Markup Compatibility before it reads the properties, so a binding in a branch of alternate content or in an element whose content Word processes (`mc:ProcessContent`, which is refused on its own too) binds the control as a direct child does. Such a wrapper is a child outside BOUND, so a wrapped binding is refused.
        if ns == Some(Ns::W) && local == "dataBinding" {
            for control in &mut self.controls {
                control.bound = true;
            }
        }
        let Some(control) = self.controls.last_mut() else {
            return;
        };
        if control.depth.saturating_add(1) != depth {
            return;
        }
        match (ns, local) {
            (Some(Ns::W), local) if BOUND.binary_search(&local).is_ok() => {}
            (Some(Ns::W14), "checkbox")
            | (Some(Ns::W15), "color" | "appearance")
            | (Some(Ns::W16), "storeItemChecksum") => {}
            _ => control.more = true,
        }
    }

    /// A block of properties (`w:sdtPr`) starts. It belongs to the content control that is its nearest WordprocessingML ancestor, whatever branches of Markup Compatibility and other elements outside WordprocessingML stand between: Word reads a branch's content in its place and removes or keeps the others, so the check counts at least the blocks that Word reads (it refuses `mc:ProcessContent`, the one way to make Word read an element's content in its place, on its own). A content control has one block of properties (ECMA-376 Part 1 §17.5.2), and the specification does not say how a consumer reads two, or one outside a content control, so both are refused: a binding in one block and the kind of control in another cannot escape [`Markup::judge`].
    fn properties_block(&mut self) {
        let owner =
            self.places.iter().rev().find(|place| {
                !matches!(place, Place::Alternatives | Place::Branch | Place::Foreign)
            });
        if owner == Some(&Place::Control)
            && let Some(blocks) = self.blocks.last_mut()
        {
            *blocks = blocks.saturating_add(1);
            if *blocks > 1 {
                self.refuse(Rejection::ControlBlocks);
            }
        } else {
            self.refuse(Rejection::ControlBlocks);
        }
    }

    /// A content control's properties have ended: one that Word fills in from custom XML data with more than plain text is refused.
    fn judge(&mut self, control: Control) {
        if control.bound && control.more {
            self.refuse(Rejection::BoundContent);
        }
    }

    /// The views that see an element here.
    fn visibility(&self) -> Visibility {
        Visibility {
            current: self.deleted == 0,
            original: self.inserted == 0,
        }
    }

    fn refuse(&mut self, reason: Rejection) {
        self.reasons.insert(reason);
    }

    /// Notes the name under which the part writes a namespace of [`SPELLINGS`], and refuses the part once it has written one under both: the check reads them as one vocabulary, and Word may read only the one that the part's conformance class uses, so that markup under the other name, such as instruction text, would be markup that the check reads and Word does not.
    fn spelling(&mut self, uri: &str) {
        let found = SPELLINGS
            .iter()
            .enumerate()
            .find_map(|(index, (transitional, strict))| {
                if uri == *transitional {
                    Some((index, 1))
                } else if uri == *strict {
                    Some((index, 2))
                } else {
                    None
                }
            });
        if let Some((index, name)) = found
            && let Some(written) = self.spellings.get_mut(index)
        {
            *written |= name;
            if *written == 3 {
                self.refuse(Rejection::MixedSpellings);
            }
        }
    }

    /// The elements the check refuses wherever they are.
    fn element(&mut self, start: &Start<'_, '_>, uri: &str, ns: Option<Ns>, local: &str) {
        let reason = match (ns, local) {
            (Some(Ns::W), "object" | "objectEmbed" | "objectLink") | (Some(Ns::O), "OLEObject") => {
                Some(Rejection::EmbeddedObject)
            }
            (Some(Ns::W), "control") => Some(Rejection::ActiveX),
            (Some(Ns::W), "altChunk") => Some(Rejection::AltChunk),
            (Some(Ns::W), "subDoc" | "frameset") => Some(Rejection::SubdocumentOrFrame),
            (Some(Ns::W), "attachedTemplate" | "saveThroughXslt") => {
                Some(Rejection::AttachedTemplate)
            }
            (Some(Ns::W), "mailMerge") => Some(Rejection::MailMerge),
            (Some(Ns::W), "entryMacro" | "exitMacro") => Some(Rejection::Macros),
            (Some(Ns::W), "embedRegular" | "embedBold" | "embedItalic" | "embedBoldItalic") => {
                Some(Rejection::EmbeddedFonts)
            }
            // A `val` written without the prefix, alone or beside `w:val`, leaves open which value Word reads, so it counts as on.
            (Some(Ns::W), "embedTrueTypeFonts")
                if is_on(w_value(start)) || start.attribute("", "val").is_some() =>
            {
                Some(Rejection::EmbeddedFonts)
            }
            (Some(Ns::SchemaLibrary), "schemaLibrary") => Some(Rejection::SchemaLibrary),
            (Some(Ns::O), "signatureline") => Some(Rejection::DigitalSignature),
            (Some(Ns::A), "hlinkClick" | "hlinkHover" | "hlinkMouseOver")
                if start
                    .attribute("", "action")
                    .is_some_and(|action| !action.decoded().trim().is_empty()) =>
            {
                Some(Rejection::OutsideLink)
            }
            (Some(Ns::W15), "dataBinding") => Some(Rejection::DataBinding),
            _ if uri == WP15 && local == "webVideoPr" => Some(Rejection::OnlineVideo),
            _ => None,
        };
        if let Some(reason) = reason {
            self.refuse(reason);
        }
        if VML_NAMESPACES.contains(&uri) {
            let links = start.attributes().any(|(name, value)| {
                let linking = match name.namespace {
                    "" => matches!(name.local, "href" | "src"),
                    "urn:schemas-microsoft-com:office:office" => {
                        matches!(name.local, "href" | "althref")
                    }
                    _ => false,
                };
                linking && !value.decoded().trim().is_empty()
            });
            if links {
                self.refuse(Rejection::OutsideLink);
            }
        }
    }

    /// Where a field's type is still being read, anything but the elements of [`IN_TYPE`] is refused; inside instruction text, any element.
    fn field_code(&mut self, ns: Option<Ns>, local: &str) {
        if let Some(Frame::Instruction(_)) = self.frames.last() {
            self.refuse(Rejection::UnreadableField);
        }
        let allowed = ns == Some(Ns::W) && IN_TYPE.binary_search(&local).is_ok();
        if self.quiet == 0 && !allowed && self.fields.in_type(self.visibility()) {
            self.refuse(Rejection::UnreadableField);
        }
    }

    /// Whether an element here stands inside a run, run properties, a field character or instruction text with no barrier between: the nearest of these and the barriers among the open elements is not a barrier.
    fn inside_run(&self) -> bool {
        self.frames
            .iter()
            .rev()
            .find(|frame| {
                matches!(
                    frame,
                    Frame::Run
                        | Frame::StrayRun
                        | Frame::Quiet
                        | Frame::Instruction(_)
                        | Frame::Barrier
                )
            })
            .is_some_and(|frame| *frame != Frame::Barrier)
    }

    /// Whether a run or a tracked change here is part of a paragraph's content: it stands in a paragraph, in an element that holds a paragraph's content ([`PARAGRAPH_CONTENT`]), in a content control's content or in a branch of alternate content, and so does each of these up to the paragraph, a content control's content directly in its content control and a branch directly in its alternate content (ECMA-376 Part 1 §17.3 and §17.5.2: a content control's children are its properties, its end properties and its content); and no tracked change that itself stands outside a paragraph's content encloses it, such as a deletion directly in the body around a paragraph or a table, which Word may not read as a deletion while the check would.
    fn in_paragraph(&self) -> bool {
        if self.misplaced != 0 {
            return false;
        }
        // The element on the way up, starting with the run or the change itself, which must stand where a paragraph's content does.
        let mut inner = Place::Content;
        for place in self.places.iter().rev() {
            let holds = match inner {
                Place::ControlContent => *place == Place::Control,
                Place::Branch => *place == Place::Alternatives,
                _ => matches!(
                    place,
                    Place::Paragraph | Place::Content | Place::ControlContent | Place::Branch
                ),
            };
            if !holds {
                return false;
            }
            if *place == Place::Paragraph {
                return true;
            }
            inner = *place;
        }
        false
    }

    /// A tracked change starts: one that is not part of a paragraph's content is misplaced ([`Markup::in_paragraph`]). The empty markers of changes in run, paragraph and table properties are misplaced too, which does not matter, because they hold no runs.
    fn tracked_change(&mut self) {
        let misplaced = !self.in_paragraph();
        self.changes.push(misplaced);
        if misplaced {
            self.misplaced = self.misplaced.saturating_add(1);
        }
    }

    /// A tracked change has ended.
    fn end_change(&mut self) {
        if self.changes.pop() == Some(true) {
            self.misplaced = self.misplaced.saturating_sub(1);
        }
    }

    /// A WordprocessingML element: how it changes the way fields are followed.
    fn field_element(&mut self, start: &Start<'_, '_>, local: &str) -> Frame {
        match local {
            "ins" | "moveTo" => {
                self.tracked_change();
                self.inserted += 1;
                Frame::Inserted
            }
            "del" | "moveFrom" => {
                self.tracked_change();
                self.deleted += 1;
                Frame::Deleted
            }
            "fldChar" => {
                // Word reads field characters only as a run's content (ECMA-376 Part 1 §17.16.18). Anywhere else, such as outside a run or in run properties, the check would begin or end a field that Word does not, or the reverse.
                if self.frames.last() != Some(&Frame::Run) {
                    self.refuse(Rejection::UnreadableField);
                    return Frame::Quiet;
                }
                let visibility = self.visibility();
                match field_attribute(start, "fldCharType") {
                    Ok(Some(kind)) => match kind.decoded().trim() {
                        "begin" => self.fields.begin(visibility, self.reasons),
                        "separate" => self.fields.separate(visibility, self.reasons),
                        "end" => self.fields.end(visibility, self.reasons),
                        _ => self.refuse(Rejection::UnreadableField),
                    },
                    Ok(None) | Err(()) => self.refuse(Rejection::UnreadableField),
                }
                Frame::Quiet
            }
            "fldSimple" => {
                let visibility = self.visibility();
                let instruction = match field_attribute(start, "instr") {
                    Ok(Some(instruction)) => Instruction::of(&instruction.decoded()),
                    Ok(None) | Err(()) => {
                        self.refuse(Rejection::UnreadableField);
                        Instruction::default()
                    }
                };
                self.fields
                    .begin_simple(visibility, &instruction, self.reasons);
                Frame::Simple
            }
            "instrText" | "delInstrText" => {
                // Word reads instruction text only as a run's content: `w:instrText` outside deletions and `w:delInstrText` inside one (ECMA-376 Part 1 §17.16.23 and §17.16.13). Anywhere else, such as in run properties, it would be text that the check reads and Word does not, or the reverse.
                let in_run = self.frames.last() == Some(&Frame::Run);
                if in_run && (local == "delInstrText") == (self.deleted > 0) {
                    Frame::Instruction(self.visibility())
                } else {
                    self.refuse(Rejection::UnreadableField);
                    Frame::Quiet
                }
            }
            "r" => {
                // Word reads runs only where runs stand, never in run properties, field characters, instruction text or another run (ECMA-376 Part 1 §17.3.2 and §17.3.3: neither a run's content nor its properties include runs), however deep: a run there would hold instruction text that the check reads and Word does not. A run behind a barrier, such as in a text box, is a run of its own.
                if self.inside_run() {
                    self.refuse(Rejection::UnreadableField);
                    return Frame::Quiet;
                }
                // Word reads runs only as a paragraph's content; one anywhere else, such as directly in the body between two paragraphs, would hold field markup that the check reads and Word does not.
                if self.in_paragraph() {
                    Frame::Run
                } else {
                    Frame::StrayRun
                }
            }
            "rPr" => Frame::Quiet,
            _ if THROUGH.binary_search(&local).is_ok() => Frame::Plain,
            _ => {
                self.fields.open_barrier();
                Frame::Barrier
            }
        }
    }
}

/// The value of a WordprocessingML attribute that decides how fields are read, written with the `w` prefix (in either spelling of the namespace) or, as some programs write it, without one; an error if both are given, because it is not clear which one Word takes.
fn field_attribute<'s>(start: &Start<'_, 's>, local: &str) -> Result<Option<Value<'s>>, ()> {
    let qualified = start.attributes().find(|(name, _)| {
        name.local == local && namespace(name.namespace).is_some_and(|(ns, _)| ns == Ns::W)
    });
    let unqualified = start.attribute("", local);
    match (qualified, unqualified) {
        (Some(_), Some(_)) => Err(()),
        (Some((_, value)), None) => Ok(Some(value)),
        (None, unqualified) => Ok(unqualified),
    }
}

/// The `w:val` of an on/off setting.
fn w_value<'s>(start: &Start<'_, 's>) -> Option<Value<'s>> {
    start
        .attributes()
        .find(|(name, _)| {
            name.local == "val" && namespace(name.namespace).is_some_and(|(ns, _)| ns == Ns::W)
        })
        .map(|(_, value)| value)
}

/// Whether an on/off value is on; an absent value means on (ECMA-376 Part 1 §17.17.4).
fn is_on(value: Option<Value<'_>>) -> bool {
    value.is_none_or(|value| !matches!(value.decoded().trim(), "0" | "false" | "off"))
}

impl Handler for Markup<'_> {
    fn start(&mut self, start: &Start<'_, '_>) {
        let name = start.name();
        self.spelling(name.namespace);
        for (attribute, _) in start.attributes() {
            self.spelling(attribute.namespace);
            // With `mc:ProcessContent`, Word removes the elements it names and reads their content in their place, as their parent's content (ECMA-376 Part 3 §7.3 and §9.2), while the check reads it inside them: the rules that look at an element's surroundings, such as which content control a block of properties belongs to or whether a run is part of a paragraph's content, would read it otherwise than Word.
            if attribute.local == "ProcessContent"
                && namespace(attribute.namespace).is_some_and(|(ns, _)| ns == Ns::Mc)
            {
                self.refuse(Rejection::ProcessContent);
            }
        }
        let ns = namespace(name.namespace).map(|(ns, _)| ns);
        let depth = self.frames.len();
        self.control_property(depth, ns, name.local);
        if ns == Some(Ns::W) && name.local == "sdtPr" {
            self.properties_block();
            self.controls.push(Control {
                depth,
                bound: false,
                more: false,
            });
        }
        self.field_code(ns, name.local);
        self.element(start, name.namespace, ns, name.local);
        let frame = if ns == Some(Ns::W) {
            self.field_element(start, name.local)
        } else {
            // Branches of Markup Compatibility, and every element that Word may ignore or that holds a story of its own (a DrawingML or VML text box).
            self.fields.open_barrier();
            Frame::Barrier
        };
        if frame == Frame::Quiet {
            self.quiet += 1;
        }
        self.frames.push(frame);
        let place = place(ns, name.local);
        if place == Place::Control {
            self.blocks.push(0);
        }
        self.places.push(place);
    }

    fn end(&mut self, _name: Name<'_>) {
        match self.frames.pop() {
            Some(Frame::Inserted) => {
                self.inserted = self.inserted.saturating_sub(1);
                self.end_change();
            }
            Some(Frame::Deleted) => {
                self.deleted = self.deleted.saturating_sub(1);
                self.end_change();
            }
            Some(Frame::Quiet) => self.quiet = self.quiet.saturating_sub(1),
            Some(Frame::Barrier) => self.fields.close_barrier(self.reasons),
            Some(Frame::Simple) => self.fields.end_simple(self.reasons),
            Some(Frame::Plain | Frame::Run | Frame::StrayRun | Frame::Instruction(_)) | None => {}
        }
        if self.places.pop() == Some(Place::Control) {
            self.blocks.pop();
        }
        let depth = self.frames.len();
        if let Some(control) = self.controls.pop_if(|control| control.depth == depth) {
            self.judge(control);
        }
    }

    fn text(&mut self, text: Text<'_>) {
        if let Some(Frame::Instruction(visibility)) = self.frames.last() {
            let visibility = *visibility;
            self.fields
                .instruction_text(visibility, &text.decoded(), self.reasons);
        }
    }
}

/// The safety check's handler for a relationships part, whose relationships bayan-opc reads: give it to [`crate::scan::events::read`], then ask [`RelationshipsPart::holds_more`].
///
/// bayan-opc reads the `Relationship` elements that stand directly in the root, and keeps every element of another namespace there as an extension, which Markup Compatibility allows in a relationships part (ECMA-376 Part 2 §6.5.3.2), without reading what it holds. Word applies Markup Compatibility first, so it may find relationships in a branch of alternate content or in an element whose content it reads in its place, which the check would never judge: a relationships part with any element but its root and the relationships directly in it is refused, and so is a relationship that holds an element.
#[derive(Debug, Default)]
pub struct RelationshipsPart {
    /// How many elements are open.
    depth: usize,
    /// Whether the part has an element but its root and the relationships directly in it.
    more: bool,
}

impl RelationshipsPart {
    /// Whether the part holds an element but its root, `Relationships`, and the `Relationship` elements directly in it, which hold none.
    #[must_use]
    pub fn holds_more(&self) -> bool {
        self.more
    }
}

impl Handler for RelationshipsPart {
    fn start(&mut self, start: &Start<'_, '_>) {
        let name = start.name();
        let expected = match self.depth {
            0 => Some("Relationships"),
            1 => Some("Relationship"),
            _ => None,
        };
        if name.namespace != bayan_opc::relationships::NAMESPACE || Some(name.local) != expected {
            self.more = true;
        }
        self.depth = self.depth.saturating_add(1);
    }

    fn end(&mut self, _name: Name<'_>) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn text(&mut self, _text: Text<'_>) {}
}
