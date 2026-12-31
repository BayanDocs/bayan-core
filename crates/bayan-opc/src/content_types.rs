//! The content types stream, `[Content_Types].xml`, which gives every part its media type (ECMA-376 Part 2 §7.2.3).

use std::borrow::Cow;
use std::collections::{BTreeMap, btree_map};
use std::ops::Range;

use bayan_xml::{Event, StartTag};

use crate::ignore_case::SharedName;
// The XML of the metadata parts, read with bayan-xml (`crate::metadata_xml`).
use crate::metadata_xml::{self as xml, Encoding, Written};
use crate::part_name::PartName;
use crate::percent;
use crate::{ContentTypesError, Error, Limits, PackageError};

/// The namespace of the content types stream.
pub const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// The name of the ZIP entry that holds the content types stream. It is not a part: the brackets make it an invalid part name on purpose (§7.3.7).
pub const ZIP_NAME: &str = "[Content_Types].xml";

/// The XML declaration that new metadata parts start with, as Word writes it.
pub(crate) const DECLARATION: &str =
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";

/// The content types stream: default media types by extension and media types for individual parts.
///
/// It keeps the document it was read from, so that writing it back without changes gives exactly the original text ([`ContentTypes::to_xml`]), and a change rewrites only the entries it touches: the rest, with its formatting, comments and order, is copied as it was (ADR-0018 rule 3).
///
/// The entries are kept in an ordered map by extension and by part name, so looking one up, or refusing a duplicate, takes logarithmic time however many entries a stream has.
#[derive(Clone, Debug)]
pub struct ContentTypes {
    original: Option<Original>,
    /// The entries, and the text between them, in document order.
    items: Vec<Item>,
    /// The entries, by what they are for.
    entries: BTreeMap<Key, Entry>,
    modified: bool,
}

/// The document a stream was read from, and where its pieces are.
#[derive(Clone, Debug)]
struct Original {
    text: String,
    encoding: Encoding,
    /// The root's start tag (or empty-element tag).
    root_start: Range<usize>,
    /// The root's end tag; `None` if the root is an empty-element tag.
    root_end: Option<Range<usize>>,
    /// Where the root element ends, and what follows it begins.
    root_span_end: usize,
    /// The root's name as written, for an end tag that has to be added.
    root_name: String,
}

#[derive(Clone, Debug)]
enum Item {
    /// White space, comments or processing instructions between the entries of the original, kept as written.
    Trivia(Range<usize>),
    /// A `Default` or `Override` element, kept in the map under this key.
    Entry(Key),
}

/// What an entry gives a media type to, and the key it is kept under. Keys are equal without regard to the case of ASCII letters; the one in the map has the spelling that is written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    /// The parts with this extension, as an `Extension` attribute holds it: in ASCII, other characters percent-encoded.
    Default(SharedName),
    /// One part.
    Override(PartName),
}

impl Key {
    /// The key of the default for `extension`, spelled as in a part name, with non-ASCII characters as themselves, or as in an `Extension` attribute (§7.2.3.4 c). `None` if it has a character that neither of them holds as itself: no default is for it.
    fn default_for(extension: &str) -> Option<Key> {
        extension
            .chars()
            .all(|character| character.is_ascii() || percent::is_ucschar(character))
            .then(|| Key::Default(SharedName::new(&percent::encode_non_ascii(extension))))
    }

    /// The extension or part name as written.
    fn spelling(&self) -> &str {
        match self {
            Key::Default(extension) => extension.as_str(),
            Key::Override(part) => part.as_str(),
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    content_type: Box<str>,
    written: Written,
}

impl Entry {
    /// An entry that is written anew, after the white space `indent`.
    fn new(content_type: &str, indent: String) -> Entry {
        Entry {
            content_type: content_type.into(),
            written: Written::New { indent },
        }
    }
}

impl Default for ContentTypes {
    fn default() -> Self {
        ContentTypes::new()
    }
}

impl ContentTypes {
    /// An empty content types stream, for a new package.
    pub fn new() -> Self {
        ContentTypes {
            original: None,
            items: Vec::new(),
            entries: BTreeMap::new(),
            modified: true,
        }
    }

    /// Reads a content types stream.
    ///
    /// # Errors
    ///
    /// [`Error::Limit`] if it is larger than [`Limits::max_metadata_size`], [`Error::Xml`] if it is not acceptable XML or has more than [`Limits::max_xml_nodes`] nodes, and [`PackageError::ContentTypes`] if it breaks a rule of §7.2.3: an unexpected element, attribute or text (the stream may not use extensions), a missing attribute, an invalid extension, media type or part name, or two entries for the same extension or part.
    pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Self, Error> {
        let mut nodes = limits.max_xml_nodes;
        ContentTypes::parse_entry(bytes.into(), limits, None, &mut nodes)
    }

    /// Reads the part at ZIP entry `entry` (if known), counting its XML nodes against `nodes`, a budget that the metadata parts of one package share.
    ///
    /// The stream is read event by event, and only the entries and the text between them are kept. The rules are checked in the order of the document: the root element first, then each entry and the text between the entries, and within an entry its content before its attributes; the first rule broken is the error, unless the stream is not acceptable XML at all, which comes first.
    pub(crate) fn parse_entry(
        bytes: Cow<'_, [u8]>,
        limits: &Limits,
        entry: Option<usize>,
        nodes: &mut usize,
    ) -> Result<Self, Error> {
        let invalid = |error| Error::Package(PackageError::ContentTypes(error));
        let mut reading = Reading {
            content_types: ContentTypes {
                original: None,
                items: Vec::new(),
                entries: BTreeMap::new(),
                modified: false,
            },
            root: None,
            open: None,
        };
        let document = xml::read(bytes, limits, entry, nodes, |event, depth| {
            reading
                .event(event, depth, limits.max_name_length)
                .map_err(invalid)
        })?;
        let Reading {
            mut content_types,
            root,
            ..
        } = reading;
        // The root element is the first event of every document that bayan-xml reads without an error.
        let Some(root) = root else {
            return Err(invalid(ContentTypesError::UnexpectedRoot));
        };
        content_types.items.shrink_to_fit();
        content_types.original = Some(Original {
            root_start: root.start_tag,
            root_end: root.end_tag,
            root_span_end: root.span_end,
            root_name: root.name,
            encoding: document.encoding,
            text: document.text,
        });
        Ok(content_types)
    }

    /// Adds an entry read from the stream after the others, refusing a second default for one extension and a second override for one part.
    fn push_read(&mut self, key: Key, entry: Entry) -> Result<(), ContentTypesError> {
        match self.entries.entry(key) {
            btree_map::Entry::Occupied(taken) => Err(match taken.key() {
                Key::Default(_) => ContentTypesError::DuplicateDefault,
                Key::Override(_) => ContentTypesError::DuplicateOverride,
            }),
            btree_map::Entry::Vacant(free) => {
                self.items.push(Item::Entry(free.key().clone()));
                free.insert(entry);
                Ok(())
            }
        }
    }

    /// The entries, in document order, each with its key as the map has it.
    fn entries(&self) -> impl Iterator<Item = (&Key, &Entry)> {
        self.items.iter().filter_map(|item| match item {
            Item::Entry(key) => self.entries.get_key_value(key),
            Item::Trivia(_) => None,
        })
    }

    /// The media type of `part`: its override if there is one, otherwise the default for its extension (§7.2.3.5). Part names and extensions are compared without regard to the case of ASCII letters.
    pub fn content_type(&self, part: &PartName) -> Option<&str> {
        let entry = match self.entries.get(&Key::Override(part.clone())) {
            Some(entry) => entry,
            None => self.entries.get(&Key::default_for(part.extension()?)?)?,
        };
        Some(&entry.content_type)
    }

    /// The default media types: pairs of an extension and a media type, in document order.
    pub fn defaults(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries().filter_map(|(key, entry)| match key {
            Key::Default(extension) => Some((extension.as_str(), entry.content_type.as_ref())),
            Key::Override(_) => None,
        })
    }

    /// The overrides: pairs of a part name and a media type, in document order.
    pub fn overrides(&self) -> impl Iterator<Item = (&PartName, &str)> {
        self.entries().filter_map(|(key, entry)| match key {
            Key::Override(part) => Some((part, entry.content_type.as_ref())),
            Key::Default(_) => None,
        })
    }

    /// Sets the default media type for `extension`, replacing an existing default for it in place.
    ///
    /// # Errors
    ///
    /// [`PackageError::ContentTypes`] with [`ContentTypesError::InvalidExtension`] or [`ContentTypesError::InvalidContentType`] if either is not valid.
    pub fn set_default(&mut self, extension: &str, content_type: &str) -> Result<(), Error> {
        let invalid = |error| Error::Package(PackageError::ContentTypes(error));
        if !is_extension(extension) {
            return Err(invalid(ContentTypesError::InvalidExtension));
        }
        if !is_media_type(content_type) {
            return Err(invalid(ContentTypesError::InvalidContentType));
        }
        self.put(Key::Default(SharedName::new(extension)), content_type);
        Ok(())
    }

    /// Removes the default media type for `extension`. Returns whether there was one.
    pub fn remove_default(&mut self, extension: &str) -> bool {
        Key::default_for(extension).is_some_and(|key| self.remove(&key))
    }

    /// Sets the media type of `part`, replacing an existing override for it in place.
    ///
    /// # Errors
    ///
    /// [`PackageError::ContentTypes`] with [`ContentTypesError::InvalidContentType`] if `content_type` is not a valid media type.
    pub fn set_override(&mut self, part: &PartName, content_type: &str) -> Result<(), Error> {
        if !is_media_type(content_type) {
            return Err(Error::Package(PackageError::ContentTypes(
                ContentTypesError::InvalidContentType,
            )));
        }
        self.put(Key::Override(part.clone()), content_type);
        Ok(())
    }

    /// Removes the override for `part`. Returns whether there was one.
    pub fn remove_override(&mut self, part: &PartName) -> bool {
        self.remove(&Key::Override(part.clone()))
    }

    /// Makes sure that `part` has the media type `content_type`, the way §7.2.3.4 describes it: a part without an extension gets an override; a part whose extension has a default with another media type gets an override; an extension without a default gets one. Media types are compared without regard to case. An existing override for the part is updated.
    ///
    /// # Errors
    ///
    /// As for [`ContentTypes::set_override`].
    pub fn register(&mut self, part: &PartName, content_type: &str) -> Result<(), Error> {
        if !is_media_type(content_type) {
            return Err(Error::Package(PackageError::ContentTypes(
                ContentTypesError::InvalidContentType,
            )));
        }
        let has_override = self.entries.contains_key(&Key::Override(part.clone()));
        let extension = part.extension().filter(|extension| is_extension(extension));
        let Some(extension) = extension else {
            return self.set_override(part, content_type);
        };
        if has_override {
            if self
                .content_type(part)
                .is_some_and(|current| current.eq_ignore_ascii_case(content_type))
            {
                return Ok(());
            }
            return self.set_override(part, content_type);
        }
        match self.entries.get(&Key::Default(SharedName::new(extension))) {
            Some(default) if default.content_type.eq_ignore_ascii_case(content_type) => Ok(()),
            Some(_) => self.set_override(part, content_type),
            None => self.set_default(extension, content_type),
        }
    }

    /// Whether the stream differs from the one it was read from (always true for a new stream).
    pub fn is_modified(&self) -> bool {
        self.modified
    }

    /// Replaces the entry for the same extension or part in place, or adds a new one: a default after the last default, an override at the end.
    fn put(&mut self, key: Key, content_type: &str) {
        if let Some((kept, entry)) = self.entries.get_key_value(&key) {
            if *entry.content_type == *content_type && kept.spelling() == key.spelling() {
                return;
            }
            let indent = match &entry.written {
                Written::Original(_) => String::new(),
                Written::New { indent } => indent.clone(),
            };
            // A map that replaces an entry keeps its key, and with it the old spelling, so the entry is removed first.
            self.entries.remove(&key);
            self.entries.insert(key, Entry::new(content_type, indent));
            self.modified = true;
            return;
        }
        // A new default goes after the last default, a new override after the last entry, so that both stay inside the original's indentation.
        let last_entry = self
            .items
            .iter()
            .rposition(|item| matches!(item, Item::Entry(_)));
        let after = match key {
            Key::Default(_) => self
                .items
                .iter()
                .rposition(|item| matches!(item, Item::Entry(Key::Default(_))))
                .or(last_entry),
            Key::Override(_) => last_entry,
        };
        let index = after.map_or(0, |index| index + 1);
        let indent = self.indent_before_entries();
        self.items.insert(index, Item::Entry(key.clone()));
        self.entries.insert(key, Entry::new(content_type, indent));
        self.modified = true;
    }

    /// The white space that precedes the original entries, if they are indented, so that a new entry lines up with them.
    fn indent_before_entries(&self) -> String {
        let Some(original) = &self.original else {
            return String::new();
        };
        let mut previous: Option<&Range<usize>> = None;
        for item in &self.items {
            match item {
                Item::Trivia(span) => previous = Some(span),
                Item::Entry(key)
                    if self
                        .entries
                        .get(key)
                        .is_some_and(|entry| matches!(entry.written, Written::Original(_))) =>
                {
                    return previous
                        .and_then(|span| original.text.get(span.clone()))
                        .filter(|text| text.chars().all(xml::is_space))
                        .map(str::to_owned)
                        .unwrap_or_default();
                }
                Item::Entry(_) => previous = None,
            }
        }
        String::new()
    }

    /// Removes the entry kept under `key`, with the white space before it. Returns whether there was one.
    fn remove(&mut self, key: &Key) -> bool {
        let Some(index) = self
            .items
            .iter()
            .position(|item| matches!(item, Item::Entry(other) if other == key))
        else {
            return false;
        };
        self.items.remove(index);
        self.entries.remove(key);
        if let Some(previous) = index.checked_sub(1)
            && let Some(Item::Trivia(span)) = self.items.get(previous)
            && self
                .original
                .as_ref()
                .and_then(|original| original.text.get(span.clone()))
                .is_some_and(|text| text.chars().all(xml::is_space))
        {
            self.items.remove(previous);
        }
        self.modified = true;
        true
    }

    /// The stream as XML. Unchanged, it is exactly the text it was read from, in its original encoding; changed, only the changed entries are written anew.
    pub fn to_xml(&self) -> Vec<u8> {
        let Some(original) = &self.original else {
            let mut text = String::from(DECLARATION);
            text.push_str("<Types xmlns=\"");
            text.push_str(NAMESPACE);
            text.push_str("\">");
            self.write_items(&mut text, None, "");
            text.push_str("</Types>");
            return text.into_bytes();
        };
        let source = &original.text;
        let prefix = original
            .root_name
            .split_once(':')
            .map_or("", |(prefix, _)| prefix);
        let mut text = String::with_capacity(source.len());
        text.push_str(source.get(..original.root_start.start).unwrap_or_default());
        let start_tag = source.get(original.root_start.clone()).unwrap_or_default();
        match &original.root_end {
            Some(end_tag) => {
                text.push_str(start_tag);
                self.write_items(&mut text, Some(source), prefix);
                text.push_str(source.get(end_tag.clone()).unwrap_or_default());
            }
            None if self.items.is_empty() => text.push_str(start_tag),
            None => {
                // `<Types/>` gains content: it becomes a start tag and an end tag.
                let open = start_tag.strip_suffix("/>").unwrap_or(start_tag);
                text.push_str(open);
                text.push('>');
                self.write_items(&mut text, Some(source), prefix);
                text.push_str("</");
                text.push_str(&original.root_name);
                text.push('>');
            }
        }
        text.push_str(source.get(original.root_span_end..).unwrap_or_default());
        xml::encode(&text, original.encoding)
    }

    fn write_items(&self, text: &mut String, source: Option<&str>, prefix: &str) {
        let original = |span: &Range<usize>| {
            source
                .and_then(|source| source.get(span.clone()))
                .unwrap_or_default()
        };
        for item in &self.items {
            let key = match item {
                Item::Trivia(span) => {
                    text.push_str(original(span));
                    continue;
                }
                Item::Entry(key) => key,
            };
            let Some((key, entry)) = self.entries.get_key_value(key) else {
                continue;
            };
            match &entry.written {
                Written::Original(span) => {
                    text.push_str(original(span));
                    continue;
                }
                Written::New { indent } => text.push_str(indent),
            }
            text.push('<');
            if !prefix.is_empty() {
                text.push_str(prefix);
                text.push(':');
            }
            match key {
                Key::Default(extension) => {
                    text.push_str("Default Extension=\"");
                    xml::escape_attribute(extension.as_str(), text);
                }
                Key::Override(part) => {
                    // In ASCII, as ZIP entry names are, for readers that follow the 2006 edition of the standard.
                    text.push_str("Override PartName=\"/");
                    xml::escape_attribute(&part.zip_name(), text);
                }
            }
            text.push_str("\" ContentType=\"");
            xml::escape_attribute(&entry.content_type, text);
            text.push_str("\"/>");
        }
    }
}

/// What reading a content types stream has found so far.
struct Reading {
    content_types: ContentTypes,
    root: Option<Root>,
    /// The `Default` or `Override` element being read.
    open: Option<OpenEntry>,
}

/// Where the root element is, and its name as written.
struct Root {
    start_tag: Range<usize>,
    /// `None` while it is open, and for an empty-element tag.
    end_tag: Option<Range<usize>>,
    /// Where the root element ends, and what follows it begins.
    span_end: usize,
    name: String,
}

/// A `Default` or `Override` element whose end has not been read yet.
struct OpenEntry {
    /// What its start tag gives: what the entry is for, and its media type.
    attributes: Result<(Key, Box<str>), ContentTypesError>,
    /// The first rule its content breaks, which comes before what its attributes break.
    content: Option<ContentTypesError>,
}

impl Reading {
    /// Reads one event of the stream at `depth` (see [`xml::read`]).
    fn event(
        &mut self,
        event: &Event<'_>,
        depth: usize,
        max_name_length: usize,
    ) -> Result<(), ContentTypesError> {
        match (event, depth) {
            (Event::Start(tag), 1) => {
                let name = tag.name();
                if !xml::is(&name, NAMESPACE, "Types") {
                    return Err(ContentTypesError::UnexpectedRoot);
                }
                if tag
                    .attributes()
                    .any(|attribute| !attribute.is_namespace_declaration())
                {
                    return Err(ContentTypesError::UnexpectedAttribute);
                }
                self.root = Some(Root {
                    start_tag: tag.span(),
                    end_tag: None,
                    span_end: tag.span().end,
                    name: xml::qualified_name(&name),
                });
            }
            (Event::Start(tag), 2) => {
                let name = tag.name();
                if !xml::is(&name, NAMESPACE, "Default") && !xml::is(&name, NAMESPACE, "Override") {
                    return Err(ContentTypesError::UnexpectedElement);
                }
                self.open = Some(OpenEntry {
                    attributes: read_entry(tag, max_name_length),
                    content: None,
                });
            }
            // An element inside an entry; what is inside it does not matter any more.
            (Event::Start(_), 3) => self.break_content(ContentTypesError::UnexpectedElement),
            (Event::Text(text), 2) if !text.value().chars().all(xml::is_space) => {
                self.break_content(ContentTypesError::UnexpectedText);
            }
            (Event::CData(_), 2) => self.break_content(ContentTypesError::UnexpectedText),
            (Event::End(end), 2) => {
                if let Some(open) = self.open.take() {
                    if let Some(error) = open.content {
                        return Err(error);
                    }
                    let (key, content_type) = open.attributes?;
                    let written = Written::Original(end.element_span());
                    let entry = Entry {
                        content_type,
                        written,
                    };
                    self.content_types.push_read(key, entry)?;
                }
            }
            (Event::End(end), 1) => {
                if let Some(root) = &mut self.root {
                    if !end.span().is_empty() {
                        root.end_tag = Some(end.span());
                    }
                    root.span_end = end.span().end;
                }
            }
            // White space, comments and processing instructions between the entries are kept as written; other text is not allowed there.
            (Event::Text(text), 1) => {
                if !text.value().chars().all(xml::is_space) {
                    return Err(ContentTypesError::UnexpectedText);
                }
                self.content_types.items.push(Item::Trivia(text.span()));
            }
            (Event::CData(_), 1) => return Err(ContentTypesError::UnexpectedText),
            (Event::Comment(comment), 1) => {
                self.content_types.items.push(Item::Trivia(comment.span()));
            }
            (Event::ProcessingInstruction(instruction), 1) => {
                self.content_types
                    .items
                    .push(Item::Trivia(instruction.span()));
            }
            _ => {}
        }
        Ok(())
    }

    /// Notes that the content of the entry being read breaks `rule`, unless it broke one before.
    fn break_content(&mut self, rule: ContentTypesError) {
        if let Some(open) = &mut self.open {
            open.content.get_or_insert(rule);
        }
    }
}

/// Reads the attributes of a `Default` or `Override` start tag. Names longer than any ZIP entry name may be (`max_name_length` bytes) are refused: they could never apply to a part.
fn read_entry(
    tag: &StartTag<'_>,
    max_name_length: usize,
) -> Result<(Key, Box<str>), ContentTypesError> {
    let is_default = xml::is(&tag.name(), NAMESPACE, "Default");
    let allowed: &[&str] = if is_default {
        &["Extension", "ContentType"]
    } else {
        &["PartName", "ContentType"]
    };
    if tag.attributes().any(|attribute| {
        let name = attribute.name();
        !attribute.is_namespace_declaration()
            && (name.namespace().is_some() || !allowed.contains(&name.local()))
    }) {
        return Err(ContentTypesError::UnexpectedAttribute);
    }
    let attribute = |local| tag.attribute(None, local).map(|value| value.value());
    let content_type = attribute("ContentType").ok_or(ContentTypesError::MissingAttribute)?;
    if !is_media_type(content_type) {
        return Err(ContentTypesError::InvalidContentType);
    }
    let key = if is_default {
        let extension = attribute("Extension").ok_or(ContentTypesError::MissingAttribute)?;
        if extension.len() > max_name_length {
            return Err(ContentTypesError::NameTooLong);
        }
        if !is_extension(extension) {
            return Err(ContentTypesError::InvalidExtension);
        }
        Key::Default(SharedName::new(extension))
    } else {
        let written = attribute("PartName").ok_or(ContentTypesError::MissingAttribute)?;
        // `PartName` is an xsd:anyURI, so non-ASCII characters may be percent-encoded, as in ZIP entry names.
        let decoded = percent::decode_ucschar(written);
        // The shortest entry name of a part is its name without the leading slash.
        if decoded.len().saturating_sub(1) > max_name_length {
            return Err(ContentTypesError::NameTooLong);
        }
        Key::Override(PartName::new(&decoded).map_err(ContentTypesError::InvalidPartName)?)
    };
    Ok((key, content_type.into()))
}

/// Whether `extension` matches `ST_Extension`: letters, digits, `-_~`, `!$&'()*+,:=@` and percent-encoded bytes, at least one, and no dot.
fn is_extension(extension: &str) -> bool {
    let bytes = extension.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'%' {
            let valid = bytes
                .get(at + 1)
                .copied()
                .and_then(percent::hex_digit)
                .is_some()
                && bytes
                    .get(at + 2)
                    .copied()
                    .and_then(percent::hex_digit)
                    .is_some();
            if !valid {
                return false;
            }
            at += 3;
        } else if byte.is_ascii_alphanumeric() || b"-_~!$&'()*+,:=@".contains(&byte) {
            at += 1;
        } else {
            return false;
        }
    }
    true
}

/// Whether `text` is a media type (RFC 7231 §3.1.1.1): `type/subtype`, optionally followed by parameters `; name=value`, where the value is a token or a quoted string.
pub(crate) fn is_media_type(text: &str) -> bool {
    let (media, parameters) = text
        .split_once(';')
        .map_or((text, None), |(media, rest)| (media, Some(rest)));
    let Some((kind, subtype)) = media.split_once('/') else {
        return false;
    };
    // White space may follow the subtype only before parameters.
    let subtype_token = subtype.trim_end_matches([' ', '\t']);
    if !is_token(kind) || !is_token(subtype_token) {
        return false;
    }
    if parameters.is_none() && subtype_token.len() != subtype.len() {
        return false;
    }
    let Some(mut rest) = parameters else {
        return true;
    };
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        let Some((name, value)) = rest.split_once('=') else {
            return false;
        };
        if !is_token(name) {
            return false;
        }
        let after_value = if let Some(quoted) = value.strip_prefix('"') {
            let Some(length) = quoted_string_length(quoted) else {
                return false;
            };
            quoted.get(length..).unwrap_or_default()
        } else {
            let end = value.find([';', ' ', '\t']).unwrap_or(value.len());
            if !is_token(value.get(..end).unwrap_or_default()) {
                return false;
            }
            value.get(end..).unwrap_or_default()
        };
        let after_value = after_value.trim_start_matches([' ', '\t']);
        if after_value.is_empty() {
            return true;
        }
        match after_value.strip_prefix(';') {
            Some(next) => rest = next,
            None => return false,
        }
    }
}

/// The length of a quoted string's content and closing quote, after its opening quote; `None` if it is not closed or has a character it may not have.
fn quoted_string_length(text: &str) -> Option<usize> {
    let mut characters = text.char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            '"' => return Some(index + 1),
            '\\' => {
                // A quoted pair: a backslash and a tab, a space, a visible ASCII character or a byte above 127.
                characters.next().filter(
                    |&(_, escaped)| matches!(escaped, '\t' | ' '..='~' | '\u{80}'..='\u{FF}'),
                )?;
            }
            '\t' | ' ' | '!' | '#'..='[' | ']'..='~' | '\u{80}'..='\u{FF}' => {}
            _ => return None,
        }
    }
    None
}

/// Whether `text` is an RFC 7230 token: one or more of the visible ASCII characters other than the separators `"(),/:;<=>?@[\]{}`.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ignore_case::every_sequence;

    const WORD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";

    fn name(text: &str) -> PartName {
        PartName::new(text).unwrap()
    }

    fn parse(text: &str) -> Result<ContentTypes, Error> {
        ContentTypes::parse(text.as_bytes(), &Limits::default())
    }

    fn error(text: &str) -> ContentTypesError {
        match parse(text).unwrap_err() {
            Error::Package(PackageError::ContentTypes(error)) => error,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn looks_up_media_types() {
        let types = parse(WORD).unwrap();
        assert_eq!(
            types.content_type(&name("/word/document.xml")),
            Some(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
            )
        );
        assert_eq!(
            types.content_type(&name("/WORD/Document.XML")),
            types.content_type(&name("/word/document.xml"))
        );
        assert_eq!(
            types.content_type(&name("/word/styles.xml")),
            Some("application/xml")
        );
        assert_eq!(
            types.content_type(&name("/word/styles.XML")),
            Some("application/xml")
        );
        assert_eq!(
            types.content_type(&name("/_rels/.rels")),
            Some("application/vnd.openxmlformats-package.relationships+xml")
        );
        assert_eq!(types.content_type(&name("/word/media/image1.png")), None);
        assert_eq!(types.content_type(&name("/noextension")), None);
        assert_eq!(types.defaults().count(), 2);
        assert_eq!(types.overrides().count(), 1);
    }

    #[test]
    fn writes_an_unchanged_stream_back_exactly() {
        let indented = "<?xml version='1.0' encoding='UTF-8' standalone='yes'?>\n<!-- made by hand -->\n<ct:Types xmlns:ct=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n  <ct:Default Extension='png' ContentType='image/png' />\n  <ct:Override PartName=\"/m%C3%A9dia/a.xml\" ContentType=\"application/xml\"></ct:Override>\n</ct:Types>\n";
        for text in [WORD, indented] {
            let types = parse(text).unwrap();
            assert!(!types.is_modified());
            assert_eq!(types.to_xml(), text.as_bytes());
        }
        let types = parse(indented).unwrap();
        assert_eq!(
            types.content_type(&name("/média/a.xml")),
            Some("application/xml")
        );
    }

    #[test]
    fn changes_only_what_it_changes() {
        let mut types = parse(WORD).unwrap();
        types
            .set_override(
                &name("/word/styles.xml"),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
            )
            .unwrap();
        types.set_default("png", "image/png").unwrap();
        let text = String::from_utf8(types.to_xml()).unwrap();
        assert_eq!(text, WORD.replace(
            "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
            "<Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>",
        ).replace(
            "</Types>",
            "<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>",
        ));
        // Removing what was added gives back the original text.
        assert!(types.remove_override(&name("/word/styles.xml")));
        assert!(types.remove_default("PNG"));
        assert!(types.is_modified());
        assert_eq!(types.to_xml(), WORD.as_bytes());
    }

    #[test]
    fn indents_new_entries_like_their_neighbours() {
        let text = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n  <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n</Types>";
        let mut types = parse(text).unwrap();
        types
            .set_override(&name("/a.bin"), "application/octet-stream")
            .unwrap();
        assert_eq!(
            String::from_utf8(types.to_xml()).unwrap(),
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n  <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n  <Override PartName=\"/a.bin\" ContentType=\"application/octet-stream\"/>\n</Types>"
        );
        let empty =
            "<p:Types xmlns:p=\"http://schemas.openxmlformats.org/package/2006/content-types\"/>";
        let mut types = parse(empty).unwrap();
        assert_eq!(types.to_xml(), empty.as_bytes());
        types.set_default("xml", "application/xml").unwrap();
        assert_eq!(
            String::from_utf8(types.to_xml()).unwrap(),
            "<p:Types xmlns:p=\"http://schemas.openxmlformats.org/package/2006/content-types\"><p:Default Extension=\"xml\" ContentType=\"application/xml\"/></p:Types>"
        );
    }

    #[test]
    fn writes_a_new_stream_like_word() {
        let mut types = ContentTypes::new();
        types
            .register(
                &name("/_rels/.rels"),
                "application/vnd.openxmlformats-package.relationships+xml",
            )
            .unwrap();
        types
            .register(
                &name("/word/document.xml"),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            )
            .unwrap();
        types
            .register(
                &name("/word/styles.xml"),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
            )
            .unwrap();
        types
            .register(&name("/word/media/é.png"), "image/png")
            .unwrap();
        types
            .register(&name("/word/media/b.PNG"), "image/PNG")
            .unwrap();
        types.register(&name("/LICENSE"), "text/plain").unwrap();
        assert_eq!(
            String::from_utf8(types.to_xml()).unwrap(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/LICENSE\" ContentType=\"text/plain\"/></Types>"
        );
        let read = ContentTypes::parse(&types.to_xml(), &Limits::default()).unwrap();
        assert_eq!(
            read.content_type(&name("/word/media/é.png")),
            Some("image/png")
        );
        assert_eq!(
            read.content_type(&name("/word/styles.xml")),
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml")
        );
    }

    #[test]
    fn compares_extensions_after_percent_decoding() {
        // `Extension` is part of a URI, so `%C3%A9` stands for `é`, which part names hold as itself.
        let types = parse(&format!(
            "<Types xmlns=\"{NAMESPACE}\"><Default Extension=\"%C3%A9\" ContentType=\"a/b\"/></Types>"
        ))
        .unwrap();
        assert_eq!(types.content_type(&name("/a.é")), Some("a/b"));
        assert_eq!(types.content_type(&name("/a.É")), None);
    }

    /// What decides whether two extensions are the same (§7.2.3.4 c): the characters that part names hold as themselves percent-decoded, as in part names, and ASCII letters in lower case.
    fn extension_key(extension: &str) -> String {
        percent::decode_ucschar(extension).to_ascii_lowercase()
    }

    #[test]
    fn finds_a_default_by_every_spelling_of_its_extension() {
        // Every extension of one or two of these pieces against every text of up to two: a letter in both cases, `é` percent-encoded with both cases of digits and as itself, a percent-encoded letter, which stays as it is, and U+E000, which no part name holds as itself.
        let pieces = [
            "a",
            "A",
            "%c3%a9",
            "%C3%A9",
            "%41",
            "%EE%80%80",
            "é",
            "\u{E000}",
        ];
        let texts = every_sequence(&pieces, 2);
        let mut found = 0;
        for extension in texts.iter().filter(|text| is_extension(text)) {
            let mut types = ContentTypes::new();
            types.set_default(extension, "a/b").unwrap();
            for text in &texts {
                let same = extension_key(text) == extension_key(extension);
                if let Ok(part) = PartName::new(&format!("/x.{text}")) {
                    let expected = same.then_some("a/b");
                    assert_eq!(types.content_type(&part), expected, "{extension} {text}");
                    found += usize::from(same);
                }
                let mut without = types.clone();
                assert_eq!(without.remove_default(text), same, "{extension} {text}");
                assert_eq!(without.defaults().count(), usize::from(!same));
            }
        }
        // Of these pieces, an extension's and a part name's mean the same in seven ways: `a` and `A` in four, `é`, which part names hold only as itself, in two, and `%EE%80%80` in one.
        assert_eq!(found, 7 + 7 * 7);
    }

    #[test]
    fn replaces_an_entry_in_place_with_its_new_spelling() {
        let mut types = parse(WORD).unwrap();
        // The same extension and part in another case, with the media types they have.
        types.set_default("XML", "application/xml").unwrap();
        let document =
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
        types
            .set_override(&name("/Word/Document.xml"), document)
            .unwrap();
        let text = String::from_utf8(types.to_xml()).unwrap();
        let expected = WORD
            .replace("Extension=\"xml\"", "Extension=\"XML\"")
            .replace("/word/document.xml", "/Word/Document.xml");
        assert_eq!(text, expected);
        let extensions: Vec<&str> = types.defaults().map(|(extension, _)| extension).collect();
        assert_eq!(extensions, ["rels", "XML"]);
        let parts: Vec<&str> = types.overrides().map(|(part, _)| part.as_str()).collect();
        assert_eq!(parts, ["/Word/Document.xml"]);
        // Every spelling still finds them, and setting them again the same changes nothing.
        let part = name("/word/document.XML");
        assert_eq!(types.content_type(&part), Some(document));
        types.set_default("XML", "application/xml").unwrap();
        assert_eq!(String::from_utf8(types.to_xml()).unwrap(), expected);
        assert!(types.remove_override(&part));
        assert_eq!(types.content_type(&part), Some("application/xml"));
        assert!(types.remove_default("xml"));
        assert_eq!(types.content_type(&part), None);
    }

    #[test]
    fn keeps_one_copy_of_each_name() {
        let mut types = parse(WORD).unwrap();
        types.set_default("png", "image/png").unwrap();
        types
            .set_override(&name("/word/styles.xml"), "a/b")
            .unwrap();
        // The place of an entry in the stream and the map that finds it hold the same string.
        let mut names = Vec::new();
        for item in &types.items {
            let Item::Entry(key) = item else {
                continue;
            };
            let (kept, _) = types.entries.get_key_value(key).unwrap();
            assert!(
                core::ptr::eq(key.spelling(), kept.spelling()),
                "{}",
                key.spelling()
            );
            names.push(key.spelling());
        }
        assert_eq!(
            names,
            [
                "rels",
                "xml",
                "png",
                "/word/document.xml",
                "/word/styles.xml"
            ]
        );
    }

    #[test]
    fn refuses_names_longer_than_entry_names() {
        // A part name or extension longer than a ZIP entry name may be could never apply to a part, so it is refused (the review of pull request 17: one override, written in UTF-16, made opening a package take 164 MiB while each was kept several times).
        let limit = Limits::default().max_name_length;
        let types = |body: &str| format!("<Types xmlns=\"{NAMESPACE}\">{body}</Types>");
        let part = |length: usize| {
            format!(
                "<Override PartName=\"/{}\" ContentType=\"a/b\"/>",
                "a".repeat(length)
            )
        };
        assert!(parse(&types(&part(limit))).is_ok());
        assert_eq!(
            error(&types(&part(limit + 1))),
            ContentTypesError::NameTooLong
        );
        // Percent-encoded characters count as the characters they stand for, as in ZIP entry names: `%E4%B8%AD` is three bytes, `中`.
        let encoded = format!(
            "<Override PartName=\"/{}\" ContentType=\"a/b\"/>",
            "%E4%B8%AD".repeat(limit / 3)
        );
        assert!(parse(&types(&encoded)).is_ok());
        let extension = |length: usize| {
            format!(
                "<Default Extension=\"{}\" ContentType=\"a/b\"/>",
                "e".repeat(length)
            )
        };
        assert!(parse(&types(&extension(limit))).is_ok());
        assert_eq!(
            error(&types(&extension(limit + 1))),
            ContentTypesError::NameTooLong
        );
    }

    #[test]
    fn refuses_streams_that_break_the_rules() {
        let types = |body: &str| format!("<Types xmlns=\"{NAMESPACE}\">{body}</Types>");
        assert_eq!(error("<Types/>"), ContentTypesError::UnexpectedRoot);
        assert_eq!(
            error(&format!("<Typez xmlns=\"{NAMESPACE}\"/>")),
            ContentTypesError::UnexpectedRoot
        );
        assert_eq!(
            error(&format!("<Types xmlns=\"{NAMESPACE}\" a=\"1\"/>")),
            ContentTypesError::UnexpectedAttribute
        );
        assert_eq!(
            error(&types("<Other/>")),
            ContentTypesError::UnexpectedElement
        );
        assert_eq!(
            error(&types(
                "<Default xmlns=\"urn:x\" Extension=\"a\" ContentType=\"a/b\"/>"
            )),
            ContentTypesError::UnexpectedElement
        );
        assert_eq!(error(&types("text")), ContentTypesError::UnexpectedText);
        assert_eq!(
            error(&types("<![CDATA[ ]]>")),
            ContentTypesError::UnexpectedText
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"a\" ContentType=\"a/b\"><x/></Default>"
            )),
            ContentTypesError::UnexpectedElement
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"a\" ContentType=\"a/b\" Other=\"1\"/>"
            )),
            ContentTypesError::UnexpectedAttribute
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"a\" xmlns:m=\"urn:m\" m:x=\"1\" ContentType=\"a/b\"/>"
            )),
            ContentTypesError::UnexpectedAttribute
        );
        assert_eq!(
            error(&types("<Default Extension=\"a\"/>")),
            ContentTypesError::MissingAttribute
        );
        assert_eq!(
            error(&types("<Override ContentType=\"a/b\"/>")),
            ContentTypesError::MissingAttribute
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"tar.gz\" ContentType=\"a/b\"/>"
            )),
            ContentTypesError::InvalidExtension
        );
        assert_eq!(
            error(&types("<Default Extension=\"\" ContentType=\"a/b\"/>")),
            ContentTypesError::InvalidExtension
        );
        assert_eq!(
            error(&types("<Default Extension=\"a\" ContentType=\"text\"/>")),
            ContentTypesError::InvalidContentType
        );
        assert_eq!(
            error(&types("<Override PartName=\"a.xml\" ContentType=\"a/b\"/>")),
            ContentTypesError::InvalidPartName(crate::PartNameError::MissingLeadingSlash)
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"xml\" ContentType=\"a/b\"/><Default Extension=\"XML\" ContentType=\"a/c\"/>"
            )),
            ContentTypesError::DuplicateDefault
        );
        assert_eq!(
            error(&types(
                "<Override PartName=\"/a\" ContentType=\"a/b\"/><Override PartName=\"/A\" ContentType=\"a/b\"/>"
            )),
            ContentTypesError::DuplicateOverride
        );
    }

    #[test]
    fn checks_the_rules_in_the_order_of_the_stream() {
        // The stream is read event by event, and its rules are checked in the order they always were: an entry's content before its attributes, and the entries in the order of the stream; the first rule broken is the error, unless the stream is not XML, which comes first.
        let types = |body: &str| format!("<Types xmlns=\"{NAMESPACE}\">{body}</Types>");
        assert_eq!(
            error(&types(
                "<Default Extension=\"a.b\" ContentType=\"a/b\"><x/></Default>"
            )),
            ContentTypesError::UnexpectedElement
        );
        assert_eq!(
            error(&types(
                "<Override ContentType=\"a/b\"> text <x/></Override>"
            )),
            ContentTypesError::UnexpectedText
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"a\" ContentType=\"a/b\"/><Default Extension=\"A\" ContentType=\"a/b\"/><Other/>"
            )),
            ContentTypesError::DuplicateDefault
        );
        assert_eq!(
            error(&types(
                "<Default Extension=\"a\"/>text<Default Extension=\"a\" ContentType=\"a/b\"/>"
            )),
            ContentTypesError::MissingAttribute
        );
        assert!(matches!(
            parse(&format!("<Other xmlns=\"{NAMESPACE}\"><x></Other>")),
            Err(Error::Xml {
                error: crate::XmlError {
                    kind: crate::XmlErrorKind::MismatchedEndTag,
                    ..
                },
                ..
            })
        ));
        // Namespace declarations on the root are not attributes of the stream.
        assert!(
            parse(&format!(
                "<p:Types xmlns:p=\"{NAMESPACE}\" xmlns:q=\"urn:q\"/>"
            ))
            .is_ok()
        );
    }

    #[test]
    fn checks_media_types_and_extensions() {
        for valid in [
            "text/plain",
            "application/vnd.openxmlformats-package.relationships+xml",
            "text/plain;charset=utf-8",
            "text/plain ; charset=\"utf-8\"",
            "a/b;x=y;z=\"q\\\"t\"",
            "image/svg+xml",
        ] {
            assert!(is_media_type(valid), "{valid}");
        }
        for invalid in [
            "",
            "text",
            "/plain",
            "text/",
            "text/pl ain",
            "text/plain;",
            "text/plain;x",
            "text/plain;x=",
            "text/plain;x=\"open",
            "text/plain x=y",
            "a/b/c",
            "té/xt",
        ] {
            assert!(!is_media_type(invalid), "{invalid}");
        }
        for valid in ["xml", "rels", "png", "x-y_z~", "%41", "a:b", "a@b"] {
            assert!(is_extension(valid), "{valid}");
        }
        for invalid in ["", "a.b", "a b", "é", "%4", "a/b", "a?b"] {
            assert!(!is_extension(invalid), "{invalid}");
        }
    }

    #[test]
    fn keeps_utf16_streams_in_utf16() {
        let text = WORD.replace("UTF-8", "UTF-16");
        let bytes = xml::encode(&text, Encoding::Utf16Le);
        let mut types = ContentTypes::parse(&bytes, &Limits::default()).unwrap();
        assert_eq!(types.to_xml(), bytes);
        types.set_default("png", "image/png").unwrap();
        let changed = types.to_xml();
        assert_eq!(changed.get(..2), Some(&[0xFF, 0xFE][..]));
        let read = ContentTypes::parse(&changed, &Limits::default()).unwrap();
        assert_eq!(read.content_type(&name("/a.png")), Some("image/png"));
    }
}
