//! Where the cursor is: in which record, on which word, and inside which calls. Shared by
//! completion, hover and signature help.
//!
//! These helpers read the text around the cursor rather than the syntax tree, because the
//! line being typed is usually incomplete and the parser reads it as damaged.

use std::ops::Range;

use crate::Analysis;
use crate::model::RecordInfo;

/// What part of the control stream the cursor is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// On a record name being written: `$` first on its line, then a word. The range runs
    /// from the `$` to the end of the word.
    RecordName(Range<usize>),
    /// On the header of a record, past what [`Place::RecordName`] covers.
    Header,
    /// In abbreviated code.
    Code,
    /// In the items of a record that is not code.
    Items,
    /// Before the first record.
    Outside,
}

/// The cursor and what surrounds it.
#[derive(Debug, Clone)]
pub(crate) struct Site<'a> {
    /// The cursor, on a character boundary.
    pub offset: usize,
    /// The word around the cursor: letters, digits and `_`. Empty between words.
    pub word: Range<usize>,
    /// The record the cursor is in, with its index.
    pub record: Option<(usize, &'a RecordInfo)>,
    pub place: Place,
}

impl Site<'_> {
    /// The word as written, upper case.
    pub fn word_text(&self, text: &str) -> String {
        text[self.word.clone()].to_ascii_uppercase()
    }

    /// The problem the cursor is in, from 0.
    pub fn problem(&self) -> usize {
        self.record.map_or(0, |(_, r)| r.problem)
    }
}

/// Where the cursor is. `None` in a comment or a quoted string, where no feature answers.
pub(crate) fn site(a: &Analysis, offset: usize) -> Option<Site<'_>> {
    let text = a.text();
    let offset = floor_boundary(text, offset);
    if in_comment_or_string(text, offset) {
        return None;
    }
    let word = word_at(text, offset);
    let start = line_start(text, offset);
    let record = a.model().record_at(offset);
    let dollar = word.start > start && text.as_bytes()[word.start - 1] == b'$';
    let place = if dollar && text[start..word.start - 1].trim().is_empty() {
        Place::RecordName(word.start - 1..word.end)
    } else {
        match record {
            None => Place::Outside,
            Some((_, r)) => match &r.header {
                Some(h) if offset <= h.end => Place::Header,
                _ if is_code(r) => Place::Code,
                _ => Place::Items,
            },
        }
    };
    Some(Site {
        offset,
        word,
        record,
        place,
    })
}

/// Whether a record holds abbreviated code, by the parser or by the catalogue (which also
/// knows `$AES`, `$INFN` and the like).
pub(crate) fn is_code(r: &RecordInfo) -> bool {
    r.is_code() || r.catalog.is_some_and(|c| c.abbreviated_code)
}

/// `offset`, moved back to a character boundary and into the text.
pub(crate) fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

pub(crate) fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The word around `offset`.
pub(crate) fn word_at(text: &str, offset: usize) -> Range<usize> {
    let bytes = text.as_bytes();
    let mut start = offset;
    while start > 0 && is_word_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    start..end
}

/// Where the line holding `offset` starts.
pub(crate) fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |i| i + 1)
}

/// Whether `offset` is in a comment or a quoted string. Both end with their line. In
/// abbreviated code a line that starts with `"` is FORTRAN kept as written, which reads
/// here as a string, so features stay silent there too.
fn in_comment_or_string(text: &str, offset: usize) -> bool {
    let mut quote = None;
    for b in text[line_start(text, offset)..offset].bytes() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b';' => return true,
            None if b == b'\'' || b == b'"' => quote = Some(b),
            None => {}
        }
    }
    quote.is_some()
}

/// The word that names the option of `NAME=` just before `at`, if the text before `at` is
/// such an option. Searches no further back than `floor`.
pub(crate) fn option_before(text: &str, at: usize, floor: usize) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let blank = |b: u8| b == b' ' || b == b'\t';
    let mut i = at;
    while i > floor && blank(bytes[i - 1]) {
        i -= 1;
    }
    if i <= floor || bytes[i - 1] != b'=' {
        return None;
    }
    i -= 1;
    while i > floor && blank(bytes[i - 1]) {
        i -= 1;
    }
    let word = word_at(text, i);
    (word.start >= floor && !word.is_empty() && word.end == i).then_some(word)
}

/// A call or array element left open before the cursor: `EXP(` in `CL = EXP(THETA(1) + `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenCall {
    /// The name before the parenthesis, upper case. Empty for a parenthesis that groups.
    pub name: String,
    pub name_span: Range<usize>,
    /// Which argument the cursor is in, from 0.
    pub arg: usize,
}

/// The calls left open before `offset` in the statement that holds it, outermost first.
/// The statement starts on the first of the lines joined to the cursor's by `&`, and not
/// before `floor`.
pub(crate) fn open_calls(text: &str, floor: usize, offset: usize) -> Vec<OpenCall> {
    let floor = floor.min(offset);
    let mut start = line_start(text, offset).max(floor);
    // Join the lines before that end with `&`.
    while start > floor {
        let prev = line_start(text, start - 1).max(floor);
        if !code_part(&text[prev..start - 1]).trim_end().ends_with('&') {
            break;
        }
        start = prev;
    }
    let mut stack: Vec<OpenCall> = Vec::new();
    let mut line = start;
    while line < offset {
        let end = text[line..offset].find('\n').map_or(offset, |i| line + i);
        let code = code_part(&text[line..end]);
        for (i, b) in code.bytes().enumerate() {
            let at = line + i;
            match b {
                b'(' => {
                    let before = text[..at].trim_end_matches([' ', '\t']).len();
                    let name = word_at(text, before);
                    let name = if name.end == before && name.start >= line {
                        name
                    } else {
                        at..at
                    };
                    stack.push(OpenCall {
                        name: text[name.clone()].to_ascii_uppercase(),
                        name_span: name,
                        arg: 0,
                    });
                }
                b')' => {
                    stack.pop();
                }
                b',' => {
                    if let Some(top) = stack.last_mut() {
                        top.arg += 1;
                    }
                }
                _ => {}
            }
        }
        line = end + 1;
    }
    stack
}

/// A line without its comment.
fn code_part(line: &str) -> &str {
    line.find(';').map_or(line, |i| &line[..i])
}

/// The line, from 1, of `offset`.
pub(crate) fn line_of(a: &Analysis, offset: usize) -> u32 {
    a.line_index()
        .line_col(offset, crate::Encoding::Utf8)
        .line
        .saturating_add(1)
}

/// A control stream with the cursor marked `$0`, read, and the cursor's offset.
#[cfg(test)]
pub(crate) fn marked(text: &str) -> (Analysis, usize) {
    let offset = text.find("$0").expect("a `$0` marker");
    (Analysis::new(&text.replace("$0", "")), offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_calls_track_nesting_and_arguments() {
        let names = |text: &str| -> Vec<(String, usize)> {
            open_calls(text, 0, text.len())
                .into_iter()
                .map(|c| (c.name, c.arg))
                .collect()
        };
        assert_eq!(
            names("X = MAX(A(1), EXP("),
            [("MAX".into(), 1), ("EXP".into(), 0)]
        );
        assert_eq!(names("X = EXP(THETA(1))"), []);
        assert_eq!(names("X = (A + "), [(String::new(), 0)]);
        // A comment ends the line, and `&` joins the next one.
        assert_eq!(names("X = MAX(A, & ; (\n B, "), [("MAX".into(), 2)]);
        assert_eq!(names("X = MAX(A,\nY = EXP("), [("EXP".into(), 0)]);
    }

    #[test]
    fn options_before_an_equals_sign() {
        let text = "$EST METHOD = CO";
        let w = option_before(text, 14, 4).unwrap();
        assert_eq!(&text[w], "METHOD");
        assert_eq!(option_before(text, 5, 4), None);
    }
}
