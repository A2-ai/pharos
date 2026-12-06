//! The data file that `$DATA` names: what to read, and what was read.
//!
//! The analysis does no I/O. [`DataPlan`] says which file a client should read, and
//! [`DataFacts::read`] turns the bytes it read into facts.

use std::ops::Range;

use nonmem_parser::syntax::{DataFilter, Lowered};

/// What to read for the `$DATA` of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPlan {
    /// The path as written, relative to the control stream's directory unless absolute.
    pub path: String,
    /// Where the path is written.
    pub span: Range<usize>,
    /// The characters of `IGNORE=c`. Empty means the default, `#`.
    pub ignore: Vec<char>,
}

impl DataPlan {
    pub(crate) fn new(lowered: &Lowered) -> Option<DataPlan> {
        let data = lowered.data()?;
        let span = data.path?.clone();
        if data.data.path.is_empty() || data.data.path == "*" {
            return None;
        }
        let ignore = data
            .data
            .ignore
            .iter()
            .filter_map(|f| match f {
                DataFilter::Marker(m) => m.trim_matches(['\'', '"']).chars().next(),
                DataFilter::ValueFilter(_) => None,
            })
            .collect();
        Some(DataPlan {
            path: data.data.path.clone(),
            span,
            ignore,
        })
    }

    /// Whether NONMEM skips a line of the file because of `IGNORE=c`.
    pub fn ignores(&self, line: &str) -> bool {
        let first = line.trim_start().chars().next();
        let markers: &[char] = if self.ignore.is_empty() {
            &['#']
        } else {
            &self.ignore
        };
        markers.iter().any(|&m| match m {
            // Any line that starts with a letter or `@`, such as a header.
            '@' => first.is_some_and(|c| c == '@' || c.is_ascii_alphabetic()),
            m => line.starts_with(m),
        })
    }
}

/// Whether the file could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataStatus {
    /// No answer yet.
    Pending,
    /// There is no file at the path.
    Missing,
    /// The path names a directory, a pipe or a device.
    NotAFile,
    /// The file exists but cannot be read, with the reason.
    Unreadable(String),
    /// The file was read.
    Read,
}

/// What was learnt about the data file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFacts {
    /// The plan the facts answer.
    pub plan: DataPlan,
    pub status: DataStatus,
    /// The column names of a header line that `IGNORE` skips, if the file has one.
    pub header: Option<Vec<String>>,
    /// The number of fields in the first line that is not skipped. NM-TRAN reads items
    /// left out at the end of a record as null, so fewer fields than `$INPUT` lists is
    /// not an error.
    pub columns: Option<usize>,
}

impl DataFacts {
    /// Facts without a file: pending, missing, not a file or unreadable.
    pub fn without_file(plan: DataPlan, status: DataStatus) -> DataFacts {
        DataFacts {
            plan,
            status,
            header: None,
            columns: None,
        }
    }

    /// Facts from the first bytes of the file. Only the first lines matter, so a client
    /// may read a prefix.
    pub fn read(plan: DataPlan, bytes: &[u8]) -> DataFacts {
        let text = String::from_utf8_lossy(bytes);
        let mut header = None;
        let mut columns = None;
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if plan.ignores(line) {
                if i == 0 {
                    let names = fields(line.trim_start().trim_start_matches(['#', '@']));
                    if !names.is_empty() && names.iter().all(|n| looks_like_name(n)) {
                        header = Some(names.into_iter().map(str::to_ascii_uppercase).collect());
                    }
                }
                continue;
            }
            columns = Some(fields(line).len());
            break;
        }
        DataFacts {
            plan,
            status: DataStatus::Read,
            header,
            columns,
        }
    }
}

/// The fields of a line, as NM-TRAN separates data items: by commas, tabs and blanks.
/// Blanks around a separator do not count, so `1, 2` and `1,0 2` have two and three
/// fields. Two commas in a row, or two tabs, leave a null field between them, and so
/// does a comma or tab that starts the line.
fn fields(line: &str) -> Vec<&str> {
    let line = line.trim_end_matches(['\r', '\n']);
    let blank = |c: char| c == ' ';
    let separator = |c: char| c == ',' || c == '\t' || blank(c);
    let mut out = Vec::new();
    let mut rest = line.trim_start_matches(blank);
    let mut first = true;
    while !rest.is_empty() {
        let run = rest.find(|c: char| !separator(c)).unwrap_or(rest.len());
        let (seps, after) = rest.split_at(run);
        let commas = seps.matches(',').count();
        let tabs = seps.matches('\t').count();
        // How many separators the run stands for: its commas, else its tabs, else one blank
        // run. Each beyond the first leaves a null field, and at the start of the line
        // every one does.
        let count = if commas > 0 { commas } else { tabs.max(1) };
        let nulls = if first {
            if seps.is_empty() { 0 } else { count }
        } else {
            count - 1
        };
        out.extend(std::iter::repeat_n("", nulls));
        if after.is_empty() {
            break;
        }
        let len = after.find(separator).unwrap_or(after.len());
        out.push(&after[..len]);
        rest = &after[len..];
        first = false;
    }
    out
}

fn looks_like_name(s: &str) -> bool {
    let s = s.trim_matches(['"', '\'']);
    s.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(ignore: &[char]) -> DataPlan {
        DataPlan {
            path: "d.csv".into(),
            span: 0..0,
            ignore: ignore.to_vec(),
        }
    }

    #[test]
    fn a_header_that_ignore_skips_names_the_columns() {
        let facts = DataFacts::read(plan(&['@']), b"ID,TIME,DV\n1,0,0\n1,1,3.2\n");
        assert_eq!(facts.header.unwrap(), ["ID", "TIME", "DV"]);
        assert_eq!(facts.columns, Some(3));
        let facts = DataFacts::read(plan(&[]), b"#ID TIME DV AMT\n1 0 . 100\n");
        assert_eq!(facts.header.unwrap(), ["ID", "TIME", "DV", "AMT"]);
        assert_eq!(facts.columns, Some(4));
        // A header that IGNORE does not skip is data to NONMEM, and not a header here.
        let facts = DataFacts::read(plan(&['C']), b"ID,TIME\n1,0\n");
        assert_eq!(facts.header, None);
        assert_eq!(facts.columns, Some(2));
    }

    #[test]
    fn fields_are_separated_as_nm_tran_separates_them() {
        let count = |line: &str| fields(line).len();
        assert_eq!(fields("1,0,2"), ["1", "0", "2"]);
        assert_eq!(fields("1, 0 , 2"), ["1", "0", "2"]);
        assert_eq!(fields("1,0 2"), ["1", "0", "2"]);
        assert_eq!(fields("  1   0\t2"), ["1", "0", "2"]);
        assert_eq!(fields("1\t\t2"), ["1", "", "2"]);
        assert_eq!(fields("1,,2"), ["1", "", "2"]);
        assert_eq!(fields("1, ,2"), ["1", "", "2"]);
        assert_eq!(fields(",1"), ["", "1"]);
        assert_eq!(fields("1,2,"), ["1", "2"]);
        assert_eq!(fields("1,2,,"), ["1", "2", ""]);
        assert_eq!(count(""), 0);
        assert_eq!(count("   "), 0);
    }

    #[test]
    fn ignore_characters() {
        assert!(plan(&['@']).ignores("  ID,TIME"));
        assert!(plan(&['@']).ignores("@ note"));
        assert!(!plan(&['@']).ignores("1,0"));
        assert!(plan(&[]).ignores("#ID"));
        assert!(!plan(&[]).ignores("ID"));
        assert!(plan(&['C']).ignores("C comment"));
    }
}
