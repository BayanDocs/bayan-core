//! The strict reader of the checks in `downloads.rs` (FU-36): before they read a workflow with the outline of `workflows.rs`, [`check`] reads every line of it and refuses, naming the line, each form that YAML parsers read otherwise than that outline does, or that does not show as it is read, so that a workflow it would misread fails the tests instead of passing unchecked. It is a port of the reader that bayan-web's tests use since FU-36 (bayan-web#28, `tests/unit/workflows.ts`), and refuses the same characters as the shared test `.github/supply-chain/test_shared_workflows.py`.
//!
//! Block scalars must be literal (`|`, with or without `-` or `+`): the reader refuses folded ones (`>`, with or without an indentation or chomping indicator, as a key's value or as a list item), because YAML joins the lines of a folded scalar into one while the outline reads them one by one, so a guard written as one would read as a check to the tests but run as something else, a comment line above it turning the whole script into one comment (the orchestrator's correction to FU-36's second wave, from the security review of bayan-desktop's pull request, which found it in bayan-web's and bayan-desktop's readers).
//!
//! Outside block scalars, every line that holds something must be a comment, a key (`name:` or `- name:`, the name made of ASCII letters, digits, `_` and `-`, followed directly by its colon) with a value that the reader reads, or a list item (`- value`); a value is `{}`, a list on one line (`[a, b]`), or a plain or quoted scalar that ends on its line. So it refuses quoted keys (`"if": …`), a space before a key's colon (`if : …`), explicit keys (`? if`), flow mappings other than `{}`, anchors (`&name`), aliases (`*name`), tags (`!!int`), merge keys (`<<:`), a value continued on the next line, a quoted value that does not end on its line or that more than a comment follows, an escape in a double-quoted value, and a colon that YAML reads as a key's (`name: a: b`). Everywhere, block scalars included, it refuses the characters of [`refused`]: a tab, a carriage return that does not end a line (a carriage return before a line feed ends it), U+0085, U+2028, U+2029 and every other control character but the line feed, every format character, and every space but ASCII's. An indentation indicator after a literal block scalar's `|` (`|2`), or a comment after it, is refused as a value that the reader cannot read.
//!
//! The reader of `workflows.rs` cannot be made this strict without changing what its own tests check: it reads quoted keys (`"pull_request":`) and decodes the escapes of double-quoted values (`"\x63argo build"`), and its tests check that it does, because the checks that use it look for compilers that a workflow could hide that way. So the checks of FU-36 read every workflow through [`check`] first and use that outline only for what [`check`] lets through.

/// The format characters (general category Cf) of Unicode 15.1, as ranges: Rust's standard library has no table of general categories, and these, such as U+200B (zero width space), the bidirectional controls (U+202A to U+202E, U+2066 to U+2069) and U+FEFF (byte order mark), do not show. Taken from Python's `unicodedata` 15.1.0, which the shared test uses (it refuses category Cf too), on 2026-12-07, and still equal to category Cf of Unicode 18.0.0 (`DerivedGeneralCategory.txt`, checked on 2026-12-24); a later version of Unicode can add some, which the monthly dependency session adds here when it moves the toolchain.
const FORMAT_CHARACTERS: [(char, char); 21] = [
    ('\u{00AD}', '\u{00AD}'),   // SOFT HYPHEN
    ('\u{0600}', '\u{0605}'),   // ARABIC NUMBER SIGN to ARABIC NUMBER MARK ABOVE
    ('\u{061C}', '\u{061C}'),   // ARABIC LETTER MARK
    ('\u{06DD}', '\u{06DD}'),   // ARABIC END OF AYAH
    ('\u{070F}', '\u{070F}'),   // SYRIAC ABBREVIATION MARK
    ('\u{0890}', '\u{0891}'),   // ARABIC POUND MARK ABOVE to ARABIC PIASTRE MARK ABOVE
    ('\u{08E2}', '\u{08E2}'),   // ARABIC DISPUTED END OF AYAH
    ('\u{180E}', '\u{180E}'),   // MONGOLIAN VOWEL SEPARATOR
    ('\u{200B}', '\u{200F}'),   // ZERO WIDTH SPACE to RIGHT-TO-LEFT MARK
    ('\u{202A}', '\u{202E}'),   // LEFT-TO-RIGHT EMBEDDING to RIGHT-TO-LEFT OVERRIDE
    ('\u{2060}', '\u{2064}'),   // WORD JOINER to INVISIBLE PLUS
    ('\u{2066}', '\u{206F}'),   // LEFT-TO-RIGHT ISOLATE to NOMINAL DIGIT SHAPES
    ('\u{FEFF}', '\u{FEFF}'),   // ZERO WIDTH NO-BREAK SPACE
    ('\u{FFF9}', '\u{FFFB}'),   // INTERLINEAR ANNOTATION ANCHOR to TERMINATOR
    ('\u{110BD}', '\u{110BD}'), // KAITHI NUMBER SIGN
    ('\u{110CD}', '\u{110CD}'), // KAITHI NUMBER SIGN ABOVE
    ('\u{13430}', '\u{1343F}'), // EGYPTIAN HIEROGLYPH VERTICAL JOINER to END WALLED ENCLOSURE
    ('\u{1BCA0}', '\u{1BCA3}'), // SHORTHAND FORMAT LETTER OVERLAP to UP STEP
    ('\u{1D173}', '\u{1D17A}'), // MUSICAL SYMBOL BEGIN BEAM to END PHRASE
    ('\u{E0001}', '\u{E0001}'), // LANGUAGE TAG
    ('\u{E0020}', '\u{E007F}'), // TAG SPACE to CANCEL TAG
];

/// Whether `character` is one that YAML parsers may read as a line break (U+0085, U+2028, U+2029, a carriage return) or that does not show: every control character but the line feed (general category Cc, a tab included), every format character ([`FORMAT_CHARACTERS`]), the line and paragraph separators, and every space but ASCII's (the characters of the property White_Space, which holds every space separator, the two separators and some control characters). These are the categories Cc, Cf, Zl, Zp and Zs that the shared test refuses.
pub fn refused(character: char) -> bool {
    character != '\n'
        && character != ' '
        && (character.is_control()
            || character.is_whitespace()
            || FORMAT_CHARACTERS
                .iter()
                .any(|&(first, last)| (first..=last).contains(&character)))
}

/// A block scalar's indicator, `|` or `>`, with or without `-` or `+`: no indentation indicator and no comment after it.
fn is_block_scalar(value: &str) -> bool {
    let mut characters = value.chars();
    matches!(characters.next(), Some('|' | '>'))
        && matches!(characters.next(), None | Some('-' | '+'))
        && characters.next().is_none()
}

/// A key's line, `name:` or `- name:` with nothing or spaces and a value after its colon: the column of the key (its indentation, and two more after `- `) and its value. The name is made of ASCII letters, digits, `_` and `-`, and its colon follows it directly.
fn key_line(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start_matches(' ');
    let mut column = line.len() - rest.len();
    let rest = match rest.strip_prefix("- ") {
        Some(after) => {
            column += 2;
            after
        }
        None => rest,
    };
    let end = rest
        .find(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '_' || character == '-')
        })
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let after = rest.get(end..)?.strip_prefix(':')?;
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    Some((column, after.trim_start_matches(' ')))
}

/// Whether `text` is nothing, or a comment after spaces.
fn comment_or_nothing(text: &str) -> bool {
    text.is_empty() || (text.starts_with(' ') && text.trim_start_matches(' ').starts_with('#'))
}

/// Checks that `text`, a value or a list item, is a plain or quoted scalar that YAML reads as the outline does.
fn check_scalar(text: &str, number: usize) -> Result<(), String> {
    if let Some(quote) = text
        .chars()
        .next()
        .filter(|&first| first == '\'' || first == '"')
    {
        let mut end = 1;
        loop {
            let Some(found) = text.get(end..).and_then(|rest| rest.find(quote)) else {
                return Err(format!(
                    "line {number}: a quoted value that does not end on its line: {text}"
                ));
            };
            end += found;
            // In single quotes, two quotes stand for one.
            if quote == '\''
                && text
                    .get(end + 1..)
                    .is_some_and(|rest| rest.starts_with('\''))
            {
                end += 2;
                continue;
            }
            break;
        }
        if !comment_or_nothing(text.get(end + 1..).unwrap_or_default()) {
            return Err(format!("line {number}: text after a quoted value: {text}"));
        }
        if quote == '"' && text.get(1..end).is_some_and(|inner| inner.contains('\\')) {
            return Err(format!(
                "line {number}: an escape in a double-quoted value: {text}"
            ));
        }
        return Ok(());
    }
    // An anchor, an alias, a tag, a directive, a reserved character, a flow collection, a block scalar with an indicator or a comment, a nested list item, an explicit key or an empty value.
    let mut characters = text.chars();
    let first = characters.next();
    let second = characters.next();
    if first.is_none_or(|first| "&*!%@`{}[]|>,#".contains(first))
        || (matches!(first, Some('-' | '?' | ':')) && matches!(second, None | Some(' ')))
    {
        return Err(format!(
            "line {number}: a value this reader cannot read: {text}"
        ));
    }
    let without_comment = text
        .find(" #")
        .map_or(text, |at| text.get(..at).unwrap_or(text));
    if without_comment.contains(": ") || without_comment.ends_with(':') {
        return Err(format!(
            "line {number}: a value with a colon that YAML reads as a key's: {text}"
        ));
    }
    Ok(())
}

/// Checks that `value`, a key's value on its line or a list item, is `{}`, a list on one line (`[a, b]`) of scalars that [`check_scalar`] passes, or such a scalar.
fn check_value(value: &str, number: usize) -> Result<(), String> {
    let text = value.trim_end();
    if text.strip_prefix("{}").is_some_and(comment_or_nothing) {
        return Ok(());
    }
    if let Some(inner) = text.strip_prefix('[') {
        let Some((items, after)) = inner.split_once(']') else {
            return Err(format!(
                "line {number}: a list this reader cannot read: {text}"
            ));
        };
        if items.contains(['[', '{', '}']) || !comment_or_nothing(after) {
            return Err(format!(
                "line {number}: a list this reader cannot read: {text}"
            ));
        }
        for item in items.split(',').map(str::trim) {
            if !item.is_empty() {
                check_scalar(item, number)?;
            }
        }
        return Ok(());
    }
    check_scalar(text, number)
}

/// Checks that the outline of `workflows.rs` reads every line of `workflow` as YAML parsers do, and that every character shows as it is read (see the module's documentation). A carriage return before a line feed ends a line, as a line feed alone does.
///
/// # Errors
///
/// The first line that it refuses, as `line <number>: <what>`.
pub fn check(workflow: &str) -> Result<(), String> {
    let text = workflow.replace("\r\n", "\n");
    // The column of the key whose block scalar the lines below belong to, while they do.
    let mut scalar_of: Option<usize> = None;
    for (index, line) in text.split('\n').enumerate() {
        let number = index + 1;
        if let Some(character) = line.chars().find(|&character| refused(character)) {
            return Err(format!(
                "line {number}: the character U+{:04X}, which YAML parsers may read as a line break, or which does not show",
                u32::from(character)
            ));
        }
        let rest = line.trim_start_matches(' ');
        let indent = line.len() - rest.len();
        if let Some(column) = scalar_of {
            if rest.is_empty() || indent > column {
                continue;
            }
            scalar_of = None;
        }
        if rest.is_empty() || rest.starts_with('#') {
            continue;
        }
        if let Some((column, value)) = key_line(line) {
            folded(value, number)?;
            if is_block_scalar(value.trim_end()) {
                scalar_of = Some(column);
            } else if !value.trim_end().is_empty() && !value.starts_with('#') {
                check_value(value, number)?;
            }
            continue;
        }
        let Some(item) = rest.strip_prefix("- ") else {
            return Err(format!(
                "line {number}: a line this reader cannot read: {rest}"
            ));
        };
        folded(item, number)?;
        check_value(item, number)?;
    }
    Ok(())
}

/// Refuses a value or a list item that is a folded block scalar: `>`, with or without an indentation indicator, a chomping indicator or a comment after it (`>`, `>-`, `>+`, `>2`, `>-2`, `>2+`), which is what a value that begins with `>` always is in YAML. YAML joins its lines into one, while the outline reads them one by one, so a guard written as one would read as a check to the tests but run as something else, a comment line above it turning the whole script into one comment (as the shared test refuses them since FU-41).
fn folded(value: &str, number: usize) -> Result<(), String> {
    if value.starts_with('>') {
        return Err(format!(
            "line {number}: a folded block scalar ({}), whose lines YAML joins into one while the outline reads them one by one; write a literal block scalar (|) instead",
            value.trim_end()
        ));
    }
    Ok(())
}
