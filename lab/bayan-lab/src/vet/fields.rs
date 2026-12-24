//! Fields: which field types the safety check accepts, and how it follows the fields of a part to classify every one of them.
//!
//! A field is an instruction that Word evaluates to produce a result: the page number for `PAGE`, the text of another file for `INCLUDETEXT`. It is written either as a simple field, `w:fldSimple` with the instruction in its `w:instr` attribute, or as a complex field, a sequence of runs: `w:fldChar` of type `begin`, the instruction in `w:instrText` elements (split over any number of runs), optionally `w:fldChar` of type `separate` and the result, and `w:fldChar` of type `end` (ECMA-376 Part 1 §17.16.2). Fields nest: the instruction of a field can contain other fields.
//!
//! **The field type** is the instruction's first word, compared without regard to case (§17.16.1), or `=` for a formula. The check accepts a field only if its type is one of [`ACCEPTED`], the types that ECMA-376 Part 1 §17.16.5 and Part 4 §14.10.4 define and the further ones that Word uses ([MS-OI29500] §2.1.453 and §3.1.3.2, [MS-DOC] §2.9.90), less those that fetch content from outside the document or run something ([`ACTIVE`]). Any other type is refused, the bookmark names that Word reads as a `REF` field without its keyword included (§17.16.5.51), and so is a field without a type. A field whose type another field produces is refused too: Word evaluates a field at the start of an instruction and uses its result as the type ([MS-OI29500] §2.1.453 a: "Unless the instruction begins with a field…"), which is a known way to hide `DDE` behind a `QUOTE` field that spells it out, and the check refuses a nested field anywhere before the type's first word has ended.
//!
//! **Links.** A `HYPERLINK` field is accepted only if it links to a place in the document (`\l`): an address outside it, a switch the check does not know, or a target that another field produces is a link to an address outside the document, which the check refuses as it refuses external relationships.
//!
//! **Where fields are followed.** In every XML part, in document order, through three views at once: the document as it reads with its tracked changes accepted (insertions in, deletions out), as it read before them (deletions in, insertions out), and with every change shown, as Word shows it with all markup (insertions and deletions in), so that neither accepting nor rejecting the changes, nor showing them, can turn a benign instruction into a dangerous one. The third view also has what one change inserted and another then deleted, which neither of the other two has. A field must begin and end in one story (§17.16.18), and in a stretch of markup that Word reads exactly as the check does: each barrier ([`Fields::open_barrier`]), such as a text box, a footnote, a branch of Markup Compatibility (Word reads one branch, the check all of them) or an element that Word may ignore, and each simple field's result, must hold whole fields; a field that begins outside one and continues inside it, or the reverse, is refused.
//!
//! **What a field's type is made of.** Only `w:instrText` is instruction text to the check. Until the type's first word has ended, and in the whole code of a `HYPERLINK` field, the check allows nothing else that could hold characters: text that is not instruction text (`w:t`), tabs, symbols, drawings, a new paragraph, a content control or any other element would be read by Word in a way that the specification does not settle, so the field is refused as one the check cannot read. Markup that holds no characters, such as run properties, bookmarks and tracked changes, is allowed there.

use std::collections::BTreeSet;

use super::Rejection;

/// The field types the check accepts, in upper case and sorted. Their instructions only compute a result from the document, its properties, the machine's date and user, or what Word itself holds (building blocks, the templates on the machine), or they hold data for programs that are not run (`ADDIN`, `PRIVATE`). `HYPERLINK` is accepted only for links within the document ([`ACCEPTED`] is checked after the link's own rules).
pub const ACCEPTED: [&str; 78] = [
    "ADDIN",
    "ADDRESSBLOCK",
    "ADVANCE",
    "ASK",
    "AUTHOR",
    "AUTONUM",
    "AUTONUMLGL",
    "AUTONUMOUT",
    "AUTOTEXT",
    "AUTOTEXTLIST",
    "BARCODE",
    "BIBLIOGRAPHY",
    "BIDIOUTLINE",
    "CITATION",
    "COMMENTS",
    "COMPARE",
    "CREATEDATE",
    "DATE",
    "DISPLAYBARCODE",
    "DOCPROPERTY",
    "DOCVARIABLE",
    "EDITTIME",
    "EQ",
    "FILENAME",
    "FILESIZE",
    "FILLIN",
    "FORMCHECKBOX",
    "FORMDROPDOWN",
    "FORMTEXT",
    "FTNREF",
    "GLOSSARY",
    "GOTOBUTTON",
    "GREETINGLINE",
    "HYPERLINK",
    "IF",
    "INDEX",
    "INFO",
    "KEYWORDS",
    "LASTSAVEDBY",
    "LISTNUM",
    "MERGEBARCODE",
    "MERGEFIELD",
    "MERGEREC",
    "MERGESEQ",
    "NEXT",
    "NEXTIF",
    "NOTEREF",
    "NUMCHARS",
    "NUMPAGES",
    "NUMWORDS",
    "PAGE",
    "PAGEREF",
    "PRINTDATE",
    "PRIVATE",
    "QUOTE",
    "REF",
    "REVNUM",
    "SAVEDATE",
    "SECTION",
    "SECTIONPAGES",
    "SEQ",
    "SET",
    "SHAPE",
    "SKIPIF",
    "STYLEREF",
    "SUBJECT",
    "SYMBOL",
    "TA",
    "TC",
    "TEMPLATE",
    "TIME",
    "TITLE",
    "TOA",
    "TOC",
    "USERADDRESS",
    "USERINITIALS",
    "USERNAME",
    "XE",
];

/// The field types the check refuses because they fetch content from outside the document or run something, in upper case and sorted.
///
/// - Fetch: `INCLUDETEXT`, `INCLUDEPICTURE` and their older names `INCLUDE` and `IMPORT` read other files; `LINK` and `DDE` link to other programs' data, and `DDEAUTO` updates such a link when the document opens, running a command in another program; `DATABASE` queries a data source, `DATA` names mail-merge data files, `RD` reads another document's entries for a table of contents or an index, and `SUBSCRIBER` links to an edition file.
/// - Run or embed active content: `MACROBUTTON` runs a macro or a Word command, `PRINT` sends commands to the printer, `EMBED` holds an embedded OLE object, `CONTROL` an ActiveX control and `HTMLCONTROL` an HTML control.
pub const ACTIVE: [&str; 16] = [
    "CONTROL",
    "DATA",
    "DATABASE",
    "DDE",
    "DDEAUTO",
    "EMBED",
    "HTMLCONTROL",
    "IMPORT",
    "INCLUDE",
    "INCLUDEPICTURE",
    "INCLUDETEXT",
    "LINK",
    "MACROBUTTON",
    "PRINT",
    "RD",
    "SUBSCRIBER",
];

/// The longest field instruction kept, in bytes, after the white space before it. The type needs its first word only; a `HYPERLINK` field longer than this is refused, because its whole instruction cannot be checked.
pub const MAX_INSTRUCTION: usize = 4096;

/// The most fields nested in one another that the check follows; deeper nesting is refused.
pub const MAX_DEPTH: usize = 64;

/// A field instruction, as far as it has been read.
#[derive(Debug, Clone, Default)]
pub struct Instruction {
    /// The instruction from its first character that is not white space, at most [`MAX_INSTRUCTION`] bytes.
    text: String,
    /// Whether the instruction was longer than [`MAX_INSTRUCTION`].
    truncated: bool,
}

impl Instruction {
    /// An instruction with the text `text`, such as a simple field's `w:instr`.
    #[must_use]
    pub fn of(text: &str) -> Self {
        let mut instruction = Self::default();
        instruction.push(text);
        instruction
    }

    /// Appends text, skipping the white space before the first character.
    pub fn push(&mut self, text: &str) {
        let text = if self.text.is_empty() {
            text.trim_start()
        } else {
            text
        };
        let room = MAX_INSTRUCTION.saturating_sub(self.text.len());
        if text.len() > room {
            self.truncated = true;
        }
        let end = (0..=room.min(text.len()))
            .rev()
            .find(|&index| text.is_char_boundary(index))
            .unwrap_or(0);
        self.text.push_str(text.get(..end).unwrap_or_default());
    }

    /// The end of the type's first word in [`Instruction::text`]: at white space or a backslash (a switch), or at the end for a type that has not ended yet.
    fn type_end(&self) -> usize {
        self.text
            .find(|character: char| character.is_whitespace() || character == '\\')
            .unwrap_or(self.text.len())
    }

    /// Whether the type's first word has ended, so that a field nested after it cannot change it: the instruction is a formula, or its first word is followed by white space or a switch.
    #[must_use]
    pub fn type_has_ended(&self) -> bool {
        self.text.starts_with('=') || (!self.text.is_empty() && self.type_end() < self.text.len())
    }

    /// The type's first word in upper case, if it consists of ASCII letters only and has ended (or the instruction ended).
    fn type_word(&self) -> Option<String> {
        let word = self.text.get(..self.type_end())?;
        if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return None;
        }
        // A type cut off by the limit is not known.
        if self.truncated && self.type_end() == self.text.len() {
            return None;
        }
        Some(word.to_ascii_uppercase())
    }

    /// Whether the field is a `HYPERLINK` field.
    #[must_use]
    pub fn is_link(&self) -> bool {
        self.type_has_ended() && self.type_word().as_deref() == Some("HYPERLINK")
    }

    /// Why the check refuses the field, if it does.
    #[must_use]
    pub fn classify(&self) -> Option<Rejection> {
        if self.text.starts_with('=') {
            return None;
        }
        let Some(word) = self.type_word() else {
            return Some(Rejection::UnknownField);
        };
        if let Some(name) = ACTIVE.iter().find(|name| **name == word) {
            return Some(Rejection::ActiveField(name));
        }
        if word == "HYPERLINK" {
            let rest = self.text.get(self.type_end()..).unwrap_or_default();
            return (self.truncated || !links_within_the_document(rest))
                .then_some(Rejection::OutsideLink);
        }
        if ACCEPTED.contains(&word.as_str()) {
            None
        } else {
            Some(Rejection::UnknownField)
        }
    }
}

/// Whether the rest of a `HYPERLINK` instruction, after its type, has only the switches of a link within the document and no address: `\l` (a bookmark), `\o` (a tooltip) and `\t` (a target frame) each with their argument, `\m` and `\n` without one (§17.16.5.25), and the formatting switches `\*`, `\#` and `\@` with theirs. A switch's letter must be followed by white space, a quotation mark or the end; an argument is a quoted text, in which `\"` and `\\` stand for `"` and `\`, or a word without white space or quotation marks. Anything else, an address above all, is refused.
fn links_within_the_document(rest: &str) -> bool {
    let mut characters = rest.chars().peekable();
    loop {
        while characters
            .next_if(|character| character.is_whitespace())
            .is_some()
        {}
        let Some(character) = characters.next() else {
            return true;
        };
        if character != '\\' {
            // An argument that belongs to no switch: the address.
            return false;
        }
        let Some(switch) = characters.next() else {
            return false;
        };
        if characters
            .peek()
            .is_some_and(|next| !next.is_whitespace() && *next != '"')
        {
            return false;
        }
        let takes_argument = match switch.to_ascii_lowercase() {
            'l' | 'o' | 't' | '*' | '#' | '@' => true,
            'm' | 'n' => false,
            _ => return false,
        };
        if takes_argument && !argument(&mut characters) {
            return false;
        }
    }
}

/// Skips one switch argument: a quoted text or a word; false if it is malformed. A missing argument at the end of the instruction is accepted, as Word accepts `HYPERLINK \l` with nothing after it.
fn argument(characters: &mut core::iter::Peekable<core::str::Chars<'_>>) -> bool {
    while characters
        .next_if(|character| character.is_whitespace())
        .is_some()
    {}
    match characters.peek() {
        None => true,
        Some('"') => {
            characters.next();
            loop {
                match characters.next() {
                    None => return false,
                    Some('"') => return true,
                    Some('\\') => {
                        if characters.next().is_none() {
                            return false;
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        Some(_) => {
            while let Some(character) = characters.next_if(|character| !character.is_whitespace()) {
                if character == '"' {
                    return false;
                }
            }
            true
        }
    }
}

/// One field that is being followed.
#[derive(Debug)]
struct Field {
    instruction: Instruction,
    /// Whether its instruction is still being read (before `separate` or `end`).
    reading: bool,
    /// Whether it is a simple field, whose instruction was complete from the start.
    simple: bool,
}

/// The fields of one view of a part.
#[derive(Debug, Default)]
struct View {
    /// The open fields, the innermost last.
    stack: Vec<Field>,
    /// For each open barrier (see [`Fields::open_barrier`]) and each open simple field's result, the number of open fields when it began: fields above it began inside it.
    barriers: Vec<usize>,
    /// Set when the fields nest deeper than [`MAX_DEPTH`]: the document is refused, and this view is no longer followed.
    abandoned: bool,
}

impl View {
    /// The number of open fields that began outside the innermost barrier or simple field's result.
    fn floor(&self) -> usize {
        self.barriers.last().copied().unwrap_or(0)
    }

    /// Whether the innermost field began inside the innermost barrier and its code is being read, before its type has ended or, for a `HYPERLINK` field, up to the end of its code.
    fn in_type(&self) -> bool {
        !self.abandoned
            && self.stack.len() > self.floor()
            && self.stack.last().is_some_and(|field| {
                field.reading
                    && (!field.instruction.type_has_ended() || field.instruction.is_link())
            })
    }

    /// A field that is about to begin inside the instruction of the innermost open field: it must not produce that field's type or a link's target.
    fn check_nesting(&self, reasons: &mut BTreeSet<Rejection>) {
        if let Some(outer) = self.stack.last()
            && outer.reading
        {
            if !outer.instruction.type_has_ended() {
                reasons.insert(Rejection::ComputedFieldType);
            } else if outer.instruction.is_link() {
                reasons.insert(Rejection::OutsideLink);
            }
        }
    }

    fn push(&mut self, field: Field, reasons: &mut BTreeSet<Rejection>) -> bool {
        if self.stack.len() >= MAX_DEPTH {
            reasons.insert(Rejection::UnreadableField);
            self.abandoned = true;
            return false;
        }
        self.stack.push(field);
        true
    }

    fn begin(&mut self, reasons: &mut BTreeSet<Rejection>) {
        if self.abandoned {
            return;
        }
        self.check_nesting(reasons);
        self.push(
            Field {
                instruction: Instruction::default(),
                reading: true,
                simple: false,
            },
            reasons,
        );
    }

    /// The innermost field that began inside the innermost barrier, if it is a complex field; a reason if the event belongs to a field that began outside it.
    fn own_field(&mut self, reasons: &mut BTreeSet<Rejection>) -> Option<&mut Field> {
        if self.stack.len() <= self.floor() {
            if !self.stack.is_empty() {
                reasons.insert(Rejection::SplitField);
            }
            return None;
        }
        let field = self.stack.last_mut()?;
        if field.simple {
            // A `separate` or `end` inside a simple field's result that would close a field outside it.
            reasons.insert(Rejection::SplitField);
            return None;
        }
        Some(field)
    }

    fn separate(&mut self, reasons: &mut BTreeSet<Rejection>) {
        if self.abandoned {
            return;
        }
        if let Some(field) = self.own_field(reasons)
            && field.reading
        {
            field.reading = false;
            if let Some(reason) = field.instruction.classify() {
                reasons.insert(reason);
            }
        }
    }

    fn end(&mut self, reasons: &mut BTreeSet<Rejection>) {
        if self.abandoned {
            return;
        }
        if self.own_field(reasons).is_some()
            && let Some(field) = self.stack.pop()
            && field.reading
            && let Some(reason) = field.instruction.classify()
        {
            reasons.insert(reason);
        }
    }

    fn text(&mut self, text: &str, reasons: &mut BTreeSet<Rejection>) {
        if self.abandoned {
            return;
        }
        if self.stack.len() <= self.floor() {
            // Instruction text inside a barrier for a field that began outside it.
            if self.stack.last().is_some_and(|field| field.reading) {
                reasons.insert(Rejection::SplitField);
            }
            return;
        }
        if let Some(field) = self.stack.last_mut()
            && field.reading
        {
            field.instruction.push(text);
        }
    }

    /// A simple field begins: its instruction is classified, and its result is a barrier.
    fn begin_simple(
        &mut self,
        instruction: Instruction,
        reasons: &mut BTreeSet<Rejection>,
    ) -> bool {
        if self.abandoned {
            return false;
        }
        self.check_nesting(reasons);
        if let Some(reason) = instruction.classify() {
            reasons.insert(reason);
        }
        let pushed = self.push(
            Field {
                instruction,
                reading: false,
                simple: true,
            },
            reasons,
        );
        if pushed {
            self.barriers.push(self.stack.len());
        }
        pushed
    }

    /// A simple field that [`View::begin_simple`] pushed ends.
    fn end_simple(&mut self, reasons: &mut BTreeSet<Rejection>) {
        self.close_barrier(reasons);
        if !self.abandoned && self.stack.last().is_some_and(|field| field.simple) {
            self.stack.pop();
        }
    }

    fn open_barrier(&mut self) {
        self.barriers.push(self.stack.len());
    }

    /// A barrier or a simple field's result ends: fields that began inside it must have ended.
    fn close_barrier(&mut self, reasons: &mut BTreeSet<Rejection>) {
        let floor = self.barriers.pop().unwrap_or(0);
        if self.abandoned {
            return;
        }
        if self.stack.len() > floor {
            reasons.insert(Rejection::SplitField);
            self.stack.truncate(floor);
        }
    }

    /// The part ends: the instructions of fields that never ended are classified as they are.
    fn finish(&mut self, reasons: &mut BTreeSet<Rejection>) {
        for field in self.stack.drain(..) {
            if field.reading
                && let Some(reason) = field.instruction.classify()
            {
                reasons.insert(reason);
            }
        }
    }
}

/// Which views see an element: the current version (the document with its tracked changes accepted: insertions in, deletions out) unless it is deleted, the original version (the document before them: deletions in, insertions out) unless it is inserted. The third view, the document with every tracked change shown, sees every element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Visibility {
    /// Whether the current version has it.
    pub current: bool,
    /// Whether the original version has it.
    pub original: bool,
}

/// The fields of one part, followed in all three views.
#[derive(Debug, Default)]
pub struct Fields {
    current: View,
    original: View,
    /// The document with every tracked change shown, as Word shows it with all markup: it also has what one change inserted and another deleted, which neither of the other views has.
    marked: View,
    /// For each open simple field, whether each view (current, original, marked) pushed it.
    simple: Vec<[bool; 3]>,
}

impl Fields {
    fn views(&mut self, visibility: Visibility) -> impl Iterator<Item = &mut View> {
        [
            (visibility.current, &mut self.current),
            (visibility.original, &mut self.original),
            (true, &mut self.marked),
        ]
        .into_iter()
        .filter_map(|(visible, view)| visible.then_some(view))
    }

    /// `w:fldChar` with `w:fldCharType="begin"`.
    pub fn begin(&mut self, visibility: Visibility, reasons: &mut BTreeSet<Rejection>) {
        for view in self.views(visibility) {
            view.begin(reasons);
        }
    }

    /// `w:fldChar` with `w:fldCharType="separate"`.
    pub fn separate(&mut self, visibility: Visibility, reasons: &mut BTreeSet<Rejection>) {
        for view in self.views(visibility) {
            view.separate(reasons);
        }
    }

    /// `w:fldChar` with `w:fldCharType="end"`.
    pub fn end(&mut self, visibility: Visibility, reasons: &mut BTreeSet<Rejection>) {
        for view in self.views(visibility) {
            view.end(reasons);
        }
    }

    /// The text of `w:instrText` or `w:delInstrText`.
    pub fn instruction_text(
        &mut self,
        visibility: Visibility,
        text: &str,
        reasons: &mut BTreeSet<Rejection>,
    ) {
        for view in self.views(visibility) {
            view.text(text, reasons);
        }
    }

    /// A `w:fldSimple` starts, with the instruction of its `w:instr`.
    pub fn begin_simple(
        &mut self,
        visibility: Visibility,
        instruction: &Instruction,
        reasons: &mut BTreeSet<Rejection>,
    ) {
        let current = visibility.current && self.current.begin_simple(instruction.clone(), reasons);
        let original =
            visibility.original && self.original.begin_simple(instruction.clone(), reasons);
        let marked = self.marked.begin_simple(instruction.clone(), reasons);
        self.simple.push([current, original, marked]);
    }

    /// A `w:fldSimple` ends.
    pub fn end_simple(&mut self, reasons: &mut BTreeSet<Rejection>) {
        let [current, original, marked] = self.simple.pop().unwrap_or([false; 3]);
        if current {
            self.current.end_simple(reasons);
        }
        if original {
            self.original.end_simple(reasons);
        }
        if marked {
            self.marked.end_simple(reasons);
        }
    }

    /// A barrier starts: an element whose content is a story of its own (a text box, a footnote, a comment), or that Word may leave out or replace (a branch of Markup Compatibility, an element of a namespace Word may ignore, a content control whose content Word may fill in from data, a table cell whose row a tracked change inserts or deletes). A field that began outside a barrier may have no field character or instruction text inside it, and a field that begins inside one must end inside it, so that Word's reading and the check's agree on every field whatever Word leaves out.
    pub fn open_barrier(&mut self) {
        self.current.open_barrier();
        self.original.open_barrier();
        self.marked.open_barrier();
    }

    /// A barrier ends.
    pub fn close_barrier(&mut self, reasons: &mut BTreeSet<Rejection>) {
        self.current.close_barrier(reasons);
        self.original.close_barrier(reasons);
        self.marked.close_barrier(reasons);
    }

    /// Whether, in a view that sees an element here, the innermost field's code is being read before its type has ended, or it is a `HYPERLINK` field whose code is being read: there, the check allows nothing but instruction text, field characters and markup that holds no characters, because it cannot tell whether Word would read anything else as part of the type or the address.
    #[must_use]
    pub fn in_type(&self, visibility: Visibility) -> bool {
        (visibility.current && self.current.in_type())
            || (visibility.original && self.original.in_type())
            || self.marked.in_type()
    }

    /// The part ends.
    pub fn finish(&mut self, reasons: &mut BTreeSet<Rejection>) {
        self.current.finish(reasons);
        self.original.finish(reasons);
        self.marked.finish(reasons);
    }
}
