//! What single records say: `$TABLE`, `$SUBROUTINES` and `$MODEL`.

use std::ops::Range;

use nonmem_parser::syntax::{ItemKind, Parse, Record, RecordKind};

use super::body::Name;
use super::records::RecordInfo;

/// One `$TABLE`.
#[derive(Debug, Clone)]
pub struct TableInfo {
    /// The index of the record.
    pub record: usize,
    /// The items to write: `ID`, `CL`, `ETAS(1:LAST)`.
    pub columns: Vec<Name>,
    /// The options, by catalogue name, with the span of the whole option and its value.
    pub options: Vec<TableOption>,
    /// `FILE=name`.
    pub file: Option<(String, Range<usize>)>,
}

#[derive(Debug, Clone)]
pub struct TableOption {
    pub name: &'static str,
    pub span: Range<usize>,
    pub value: Option<Name>,
}

impl TableInfo {
    pub fn has(&self, option: &str) -> bool {
        self.options.iter().any(|o| o.name == option)
    }
}

/// `ADVANn` and `TRANSn` of one problem's `$SUBROUTINES`.
#[derive(Debug, Clone, Default)]
pub struct Routines {
    pub advan: Option<(u32, Range<usize>)>,
    pub trans: Option<(u32, Range<usize>)>,
}

/// A compartment of `$MODEL`.
#[derive(Debug, Clone)]
pub struct Compartment {
    /// The problem whose `$MODEL` lists it.
    pub problem: usize,
    /// From 1, in the order written within its problem.
    pub number: usize,
    pub name: Name,
    /// The attributes after the name: `DEFDOSE`, `DEFOBS`, `NOOFF` and the like.
    pub attributes: Vec<String>,
}

pub(crate) fn tables(parse: &Parse) -> Vec<TableInfo> {
    let table = nonmem_catalog::record("TABLE").found();
    parse
        .records()
        .enumerate()
        .filter(|(_, r)| r.kind() == Some(RecordKind::Table) && !r.is_damaged())
        .map(|(record, r)| {
            let mut info = TableInfo {
                record,
                columns: Vec::new(),
                options: Vec::new(),
                file: None,
            };
            for item in r.items() {
                let Some(key) = item.key() else { continue };
                let option = table.and_then(|t| t.option(key.text).found());
                match (item.kind(), option) {
                    (ItemKind::Option | ItemKind::Word, Some(o)) => {
                        let value = item.values().first().map(|v| Name {
                            text: v.text.to_string(),
                            span: v.span.clone(),
                        });
                        if o.name == "FILE"
                            && let Some(v) = &value
                        {
                            info.file = Some((
                                v.text.trim_matches(['\'', '"']).to_string(),
                                v.span.clone(),
                            ));
                        }
                        info.options.push(TableOption {
                            name: o.name.as_str(),
                            span: item.span(),
                            value,
                        });
                    }
                    (ItemKind::Word, None) => info.columns.push(Name {
                        text: item.text().to_ascii_uppercase(),
                        span: item.span(),
                    }),
                    _ => {}
                }
            }
            info
        })
        .collect()
}

/// The routines of each problem, by problem index.
pub(crate) fn routines(parse: &Parse, records: &[RecordInfo]) -> Vec<Routines> {
    let problems = records.iter().map(|r| r.problem + 1).max().unwrap_or(1);
    let mut all = vec![Routines::default(); problems];
    for (r, info) in parse.records().zip(records) {
        if r.kind() != Some(RecordKind::Subroutines) {
            continue;
        }
        let out = &mut all[info.problem];
        for item in r.items() {
            // `ADVAN4`, or `ADVAN=4`.
            let (word, span) = match item.kind() {
                ItemKind::Word => (item.text().to_ascii_uppercase(), item.span()),
                ItemKind::Option => {
                    let Some(key) = item.key() else { continue };
                    let value = item
                        .values()
                        .first()
                        .map(|v| v.text.to_string())
                        .unwrap_or_default();
                    (
                        format!(
                            "{}{}",
                            key.text.to_ascii_uppercase(),
                            value.to_ascii_uppercase()
                        ),
                        item.span(),
                    )
                }
                _ => continue,
            };
            if let Some(n) = number_after(&word, "ADVAN") {
                out.advan = Some((n, span));
            } else if let Some(n) = number_after(&word, "TRANS") {
                out.trans = Some((n, span));
            }
        }
    }
    all
}

fn number_after(word: &str, prefix: &str) -> Option<u32> {
    word.strip_prefix(prefix)?.parse().ok()
}

/// The compartments of every `$MODEL`: `COMP=(CENTRAL DEFDOSE)` or `COMP=CENTRAL`, in
/// order. The parser does not read `$MODEL`, so this reads its words.
pub(crate) fn compartments(parse: &Parse, records: &[RecordInfo]) -> Vec<Compartment> {
    let mut out: Vec<Compartment> = Vec::new();
    for (r, info) in parse.records().zip(records) {
        if !is_model(&r) {
            continue;
        }
        let problem = info.problem;
        let words: Vec<_> = r.items().filter_map(|i| i.key()).collect();
        let mut i = 0;
        while i < words.len() {
            let w = words[i].text.to_ascii_uppercase();
            let is_comp = w.len() >= 4 && "COMPARTMENT".starts_with(&w);
            if !(is_comp && words.get(i + 1).is_some_and(|t| t.text == "=")) {
                i += 1;
                continue;
            }
            i += 2;
            let mut attributes = Vec::new();
            let name = if words.get(i).is_some_and(|t| t.text == "(") {
                i += 1;
                let name = words.get(i).cloned();
                i += 1;
                while i < words.len() && words[i].text != ")" {
                    attributes.push(words[i].text.to_ascii_uppercase());
                    i += 1;
                }
                i += 1;
                name
            } else {
                let name = words.get(i).cloned();
                i += 1;
                name
            };
            if let Some(name) = name.filter(|n| n.text != ")" && n.text != "=") {
                let number = out.iter().filter(|c| c.problem == problem).count() + 1;
                out.push(Compartment {
                    problem,
                    number,
                    name: Name {
                        text: name.text.to_ascii_uppercase(),
                        span: name.span.clone(),
                    },
                    attributes,
                });
            }
        }
    }
    out
}

fn is_model(r: &Record) -> bool {
    r.name()
        .and_then(|n| nonmem_catalog::record(n).found())
        .is_some_and(|c| c.name == "MODEL")
}
