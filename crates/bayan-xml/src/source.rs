//! Decoding a part's bytes into the text that the reader reads and that every offset refers to.

use std::borrow::Cow;
use std::ops::Range;

use crate::chars::{find_invalid_char, is_space};
use crate::{Error, ErrorKind, Limits};

/// The character encoding a part was written in, as [`Source::new`] found it. The [`Writer`](crate::Writer) always writes UTF-8, one of the two encodings Office Open XML allows; a caller that must keep a part in UTF-16 converts the writer's output itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8, with or without a byte order mark.
    Utf8 {
        /// Whether the part starts with a byte order mark.
        bom: bool,
    },
    /// UTF-16, little-endian, with a byte order mark.
    Utf16Le,
    /// UTF-16, big-endian, with a byte order mark.
    Utf16Be,
}

/// The XML declaration at the start of a part (`<?xml version="1.0" encoding="UTF-8" standalone="yes"?>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    span: Range<usize>,
    declares_encoding: bool,
    standalone: Option<bool>,
}

impl Declaration {
    /// Where the declaration is in the text, from `<?xml` to `?>`.
    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    /// Whether the declaration names an encoding.
    pub fn declares_encoding(&self) -> bool {
        self.declares_encoding
    }

    /// The `standalone` pseudo-attribute: `Some(true)` for `yes`, `Some(false)` for `no`, `None` without one.
    pub fn standalone(&self) -> Option<bool> {
        self.standalone
    }
}

/// A part's XML, decoded and checked: valid UTF-8 or UTF-16, no character that XML does not allow, within [`Limits::max_size`], and with a well-formed XML declaration if it has one.
///
/// Every offset and span that bayan-xml reports refers to [`Source::text`]: the text after the byte order mark, if there is one, and, for UTF-16, the text converted to UTF-8.
#[derive(Clone, Debug)]
pub struct Source<'a> {
    text: Cow<'a, str>,
    encoding: Encoding,
    declaration: Option<Declaration>,
}

impl<'a> Source<'a> {
    /// Decodes and checks `bytes`.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::TooLarge`] if there are more than [`Limits::max_size`] bytes; [`ErrorKind::InvalidEncoding`] if they are not UTF-8, or not UTF-16 after a UTF-16 byte order mark; [`ErrorKind::InvalidCharacter`] for a character that XML does not allow; [`ErrorKind::MalformedDeclaration`], [`ErrorKind::UnexpectedEnd`] or [`ErrorKind::UnsupportedEncoding`] for an XML declaration that is malformed, cut short, or names an encoding other than the bytes'.
    pub fn new(bytes: &'a [u8], limits: &Limits) -> Result<Source<'a>, Error> {
        if bytes.len() > limits.max_size {
            return Err(Error::new(0, ErrorKind::TooLarge));
        }
        let (text, encoding) = decode(bytes)?;
        if let Some(offset) = find_invalid_char(&text) {
            return Err(Error::new(offset, ErrorKind::InvalidCharacter));
        }
        let declaration = declaration(&text, encoding)?;
        Ok(Source {
            text,
            encoding,
            declaration,
        })
    }

    /// The source with its own copy of the text, so that the bytes it was decoded from can be released: text decoded from UTF-16 is such a copy already and is moved, and UTF-8 text, which is borrowed from the bytes, is copied.
    pub fn into_owned(self) -> Source<'static> {
        Source {
            text: Cow::Owned(self.text.into_owned()),
            encoding: self.encoding,
            declaration: self.declaration,
        }
    }

    /// The decoded text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The decoded text, for a caller that keeps it: moved if the source has a copy of its own ([`Source::into_owned`]), copied if it is borrowed from the bytes.
    pub fn into_text(self) -> String {
        self.text.into_owned()
    }

    /// The encoding of the bytes.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The XML declaration, if the text starts with one.
    pub fn declaration(&self) -> Option<&Declaration> {
        self.declaration.as_ref()
    }
}

/// Decodes the bytes, after a byte order mark if there is one: UTF-8 is borrowed as it is, UTF-16 converted to UTF-8.
///
/// UTF-16 is decoded in two passes: the first checks the text and counts the bytes it takes in UTF-8, the second converts it into exactly that much room. A character takes up to one and a half times as many bytes in UTF-8 as in UTF-16 (two bytes become three for most of the Basic Multilingual Plane), so room for as many bytes as the part has would not do for such text, and the text would double its room as it grew: to twice the part, where one and a half times is all it needs (the architecture review of 2026-11-20, finding L14).
fn decode(bytes: &[u8]) -> Result<(Cow<'_, str>, Encoding), Error> {
    let utf16 = |rest: &[u8], encoding, unit: fn([u8; 2]) -> u16| {
        let (pairs, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return Err(Error::new(0, ErrorKind::InvalidEncoding));
        }
        let characters = || char::decode_utf16(pairs.iter().map(|&pair| unit(pair)));
        // The offset of a decoding error is that of the text decoded so far, where the bad character would have gone.
        let mut length = 0;
        for character in characters() {
            let character =
                character.map_err(|_| Error::new(length, ErrorKind::InvalidEncoding))?;
            length += character.len_utf8();
        }
        let mut text = String::with_capacity(length);
        for character in characters() {
            // The first pass found no error, so neither does this one.
            let character =
                character.map_err(|_| Error::new(text.len(), ErrorKind::InvalidEncoding))?;
            text.push(character);
        }
        Ok((Cow::Owned(text), encoding))
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, Encoding::Utf16Le, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, Encoding::Utf16Be, u16::from_be_bytes);
    }
    let (rest, bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    let text = core::str::from_utf8(rest)
        .map_err(|error| Error::new(error.valid_up_to(), ErrorKind::InvalidEncoding))?;
    Ok((Cow::Borrowed(text), Encoding::Utf8 { bom }))
}

/// A field of the XML declaration, in the order the fields must come in.
#[derive(Clone, Copy)]
enum Field {
    Version,
    Encoding,
    Standalone,
}

/// Reads the XML declaration at the start of `text`, if there is one: `version="1.0"`, then optionally `encoding`, which must name the encoding of the bytes, then optionally `standalone`, in this order (XML 1.0 §2.8). Each field is checked as soon as it is read, so that a field the declaration may not have there (an unknown name, a field out of order or repeated, a fourth field) is refused before anything after it is read, and nothing is kept of the fields but what the declaration reports.
fn declaration(text: &str, encoding: Encoding) -> Result<Option<Declaration>, Error> {
    let Some(rest) = text.strip_prefix("<?xml") else {
        return Ok(None);
    };
    // `<?xml-stylesheet …?>` and the like are processing instructions, not declarations.
    if rest
        .bytes()
        .next()
        .is_some_and(|byte| byte != b'?' && !is_space(byte))
    {
        return Ok(None);
    }
    let malformed = |offset| Error::new(offset, ErrorKind::MalformedDeclaration);
    let end = |offset| Error::new(offset, ErrorKind::UnexpectedEnd);
    let bytes = text.as_bytes();
    let mut position = "<?xml".len();
    // The field read last; each may be followed only by one that comes after it.
    let mut last = None;
    let mut declares_encoding = false;
    let mut standalone = None;
    loop {
        let start = position;
        while bytes.get(position).copied().is_some_and(is_space) {
            position += 1;
        }
        match bytes.get(position..position + 2) {
            Some(b"?>") => {
                position += 2;
                break;
            }
            None => return Err(end(text.len())),
            Some(_) => {}
        }
        if position == start {
            return Err(malformed(position));
        }
        let name_start = position;
        while bytes.get(position).is_some_and(u8::is_ascii_alphabetic) {
            position += 1;
        }
        // The name holds only ASCII letters, so both its ends are boundaries of characters and `get` finds it; the error only keeps this from ever panicking.
        let name = text
            .get(name_start..position)
            .ok_or_else(|| malformed(name_start))?;
        while bytes.get(position).copied().is_some_and(is_space) {
            position += 1;
        }
        match bytes.get(position) {
            Some(b'=') => position += 1,
            Some(_) => return Err(malformed(position)),
            None => return Err(end(text.len())),
        }
        while bytes.get(position).copied().is_some_and(is_space) {
            position += 1;
        }
        let quote = match bytes.get(position) {
            Some(&quote @ (b'"' | b'\'')) => quote,
            Some(_) => return Err(malformed(position)),
            None => return Err(end(text.len())),
        };
        position += 1;
        // Every value the declaration may hold (`1.0`, an encoding name, `yes` or `no`) is made of these characters (XML 1.0 productions [26] and [81]).
        let value_start = position;
        while bytes
            .get(position)
            .is_some_and(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            position += 1;
        }
        match bytes.get(position) {
            Some(&byte) if byte == quote => {}
            Some(_) => return Err(malformed(position)),
            None => return Err(end(text.len())),
        }
        // ASCII too, so `get` finds it.
        let value = text
            .get(value_start..position)
            .ok_or_else(|| malformed(value_start))?;
        last = Some(match (last, name) {
            (None, "version") => {
                if value != "1.0" {
                    return Err(malformed(value_start));
                }
                Field::Version
            }
            (Some(Field::Version), "encoding") => {
                let agrees = match encoding {
                    Encoding::Utf8 { .. } => value.eq_ignore_ascii_case("UTF-8"),
                    Encoding::Utf16Le | Encoding::Utf16Be => value.eq_ignore_ascii_case("UTF-16"),
                };
                if !agrees {
                    return Err(Error::new(value_start, ErrorKind::UnsupportedEncoding));
                }
                declares_encoding = true;
                Field::Encoding
            }
            (Some(Field::Version | Field::Encoding), "standalone") => {
                standalone = Some(match value {
                    "yes" => true,
                    "no" => false,
                    _ => return Err(malformed(value_start)),
                });
                Field::Standalone
            }
            _ => return Err(malformed(value_start)),
        });
        position += 1;
    }
    if last.is_none() {
        return Err(malformed(0));
    }
    Ok(Some(Declaration {
        span: 0..position,
        declares_encoding,
        standalone,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` in UTF-16, little-endian, with a byte order mark.
    fn utf16(text: &str) -> Vec<u8> {
        [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect()
    }

    #[test]
    fn decodes_utf16_into_exactly_the_room_the_text_needs() {
        // ASCII takes half the bytes in UTF-8; most of the Basic Multilingual Plane one and a half times as many; characters beyond it as many.
        for text in [
            "<r>plain</r>",
            "<r>\u{4E2D}\u{6587}</r>",
            "<r>\u{1F600}</r>",
            "",
        ] {
            let part = utf16(text);
            let (decoded, _) = decode(&part).unwrap();
            assert_eq!(decoded, text);
            let Cow::Owned(decoded) = decoded else {
                panic!("UTF-16 is decoded into a text of its own");
            };
            assert_eq!(decoded.capacity(), decoded.len(), "{text:?}");
        }
        // The largest case: a character of three bytes in UTF-8 for every two of the part.
        let text = format!("<r>{}</r>", "\u{4E2D}".repeat(4096));
        let part = utf16(&text);
        let (decoded, _) = decode(&part).unwrap();
        assert_eq!(decoded.len(), 3 * 4096 + 7);
        let Cow::Owned(decoded) = decoded else {
            panic!("UTF-16 is decoded into a text of its own");
        };
        assert_eq!(decoded.capacity(), decoded.len());
    }

    #[test]
    fn reports_a_decoding_error_where_the_bad_character_would_have_gone() {
        // `<r>` and then a lone low surrogate.
        let mut part = utf16("<r>");
        part.extend_from_slice(&[0x00, 0xDC]);
        assert_eq!(
            decode(&part).unwrap_err(),
            Error::new(3, ErrorKind::InvalidEncoding)
        );
        // An odd number of bytes after the byte order mark.
        assert_eq!(
            decode(&[0xFF, 0xFE, b'<']).unwrap_err(),
            Error::new(0, ErrorKind::InvalidEncoding)
        );
    }
}
