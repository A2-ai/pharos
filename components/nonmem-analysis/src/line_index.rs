//! Line and column positions.
//!
//! The analysis works on the parser's text, in which every line break is a single LF.
//! The original text has the same lines with the same contents, whatever its line
//! breaks were, so a line and a column computed here hold for the original text too.

use std::ops::Range;

/// How columns are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Bytes of UTF-8.
    Utf8,
    /// Code units of UTF-16.
    Utf16,
}

/// A zero-based line and column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineCol {
    pub line: u32,
    pub col: u32,
}

/// Where each line starts.
#[derive(Debug, Clone)]
pub struct LineIndex {
    text: std::sync::Arc<str>,
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> LineIndex {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        LineIndex {
            text: text.into(),
            starts,
        }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// The line and column of `offset`. An offset inside a character counts as its start,
    /// and one past the end as the end.
    pub fn line_col(&self, offset: usize, encoding: Encoding) -> LineCol {
        let offset = self.snap(offset);
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let start = self.starts[line];
        let col = match encoding {
            Encoding::Utf8 => offset - start,
            Encoding::Utf16 => self.text[start..offset].encode_utf16().count(),
        };
        LineCol {
            line: line as u32,
            col: col as u32,
        }
    }

    /// The offset at `pos`. A line past the last means the end of the text, and a column
    /// past the end of its line means the end of the line. A column inside a character
    /// counts as its start.
    pub fn offset(&self, pos: LineCol, encoding: Encoding) -> usize {
        let Some(&start) = self.starts.get(pos.line as usize) else {
            return self.text.len();
        };
        let end = self.line_end(pos.line as usize);
        let line = &self.text[start..end];
        let col = pos.col as usize;
        let within = match encoding {
            Encoding::Utf8 => {
                let mut c = col.min(line.len());
                while !line.is_char_boundary(c) {
                    c -= 1;
                }
                c
            }
            Encoding::Utf16 => {
                let mut units = 0;
                let mut at = line.len();
                for (i, ch) in line.char_indices() {
                    let next = units + ch.len_utf16();
                    if next > col {
                        at = i;
                        break;
                    }
                    units = next;
                }
                at
            }
        };
        start + within
    }

    /// The range of positions of `range`.
    pub fn range(&self, range: Range<usize>, encoding: Encoding) -> (LineCol, LineCol) {
        (
            self.line_col(range.start, encoding),
            self.line_col(range.end, encoding),
        )
    }

    /// The offset where line `line` ends, before its line break.
    fn line_end(&self, line: usize) -> usize {
        match self.starts.get(line + 1) {
            Some(next) => next - 1,
            None => self.text.len(),
        }
    }

    fn snap(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_in_either_encoding() {
        let index = LineIndex::new("$PROBLEM 🧪 é\n$THETA 1\n");
        let at = |o| index.line_col(o, Encoding::Utf16);
        assert_eq!(at(9), LineCol { line: 0, col: 9 });
        // The test tube is four bytes and two UTF-16 units.
        assert_eq!(at(14), LineCol { line: 0, col: 12 });
        assert_eq!(index.line_col(14, Encoding::Utf8).col, 14);
        assert_eq!(at(17), LineCol { line: 1, col: 0 });
        // An offset inside a character counts as its start.
        assert_eq!(at(11), LineCol { line: 0, col: 9 });
        for o in 0..=index.len() {
            let pos = index.line_col(o, Encoding::Utf16);
            let back = index.offset(pos, Encoding::Utf16);
            assert!(back <= o && index.line_col(back, Encoding::Utf16) == pos);
        }
    }

    #[test]
    fn positions_past_the_end_clamp() {
        let index = LineIndex::new("ab\ncd");
        let off = |line, col| index.offset(LineCol { line, col }, Encoding::Utf16);
        assert_eq!(off(0, 99), 2);
        assert_eq!(off(1, 99), 5);
        assert_eq!(off(7, 0), 5);
        // Inside the surrogate pair of an astral character: its start.
        let index = LineIndex::new("x🧪y");
        assert_eq!(
            index.offset(LineCol { line: 0, col: 2 }, Encoding::Utf16),
            1
        );
        assert_eq!(
            index.offset(LineCol { line: 0, col: 3 }, Encoding::Utf16),
            5
        );
    }
}
