//! The records of a control stream.

use std::ops::Range;

use nonmem_parser::syntax::{Parse, Record, RecordKind};

/// One record.
#[derive(Debug, Clone)]
pub struct RecordInfo {
    /// What the parser reads it as. `None` for a record it does not read, such as
    /// `$MODEL`, and for a damaged header.
    pub kind: Option<RecordKind>,
    /// The name as written, upper case, without the `$`.
    pub name: Option<String>,
    /// The catalogue entry the name refers to, abbreviations included.
    pub catalog: Option<&'static nonmem_catalog::Record>,
    pub header: Option<Range<usize>>,
    /// From the header to the last token that is not trivia.
    pub span: Range<usize>,
    /// From the header to the next record.
    pub region: Range<usize>,
    /// The parser could not read the record.
    pub damaged: bool,
    /// Some item of the record could not be read.
    pub damaged_items: bool,
    /// Which problem it belongs to, from 0. Records before the first `$PROBLEM` count as
    /// problem 0.
    pub problem: usize,
}

impl RecordInfo {
    pub(crate) fn all(parse: &Parse) -> Vec<RecordInfo> {
        let mut problem = None::<usize>;
        parse
            .records()
            .map(|r| {
                if r.kind() == Some(RecordKind::Problem) {
                    problem = Some(problem.map_or(0, |p| p + 1));
                }
                RecordInfo::new(&r, problem.unwrap_or(0))
            })
            .collect()
    }

    fn new(r: &Record, problem: usize) -> RecordInfo {
        let name = r.name().map(str::to_ascii_uppercase);
        RecordInfo {
            kind: r.kind(),
            catalog: name
                .as_deref()
                .and_then(|n| nonmem_catalog::record(n).found()),
            name,
            header: r.header().map(|h| h.span),
            span: r.span(),
            region: r.region(),
            damaged: r.is_damaged(),
            damaged_items: r
                .items()
                .any(|i| i.kind() == nonmem_parser::syntax::ItemKind::Damaged),
            problem,
        }
    }

    /// The canonical name: the catalogue's, else the parser's, else as written.
    pub fn canonical_name(&self) -> Option<&str> {
        self.catalog
            .map(|c| c.name.as_str())
            .or_else(|| self.kind.map(RecordKind::name))
            .or(self.name.as_deref())
    }

    /// Whether the record holds abbreviated code.
    pub fn is_code(&self) -> bool {
        matches!(
            self.kind,
            Some(RecordKind::Pk | RecordKind::Error | RecordKind::Des | RecordKind::Pred)
        )
    }
}
