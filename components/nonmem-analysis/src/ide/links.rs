//! Document links: the files a control stream names.

use std::ops::Range;

use nonmem_catalog as catalog;
use nonmem_parser::syntax::{Item, ItemKind, RecordKind};

use crate::Analysis;

/// A file name in the text. `path` is as written, without quotes; a client resolves it
/// against the document's directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub path: String,
}

/// The data file of each `$DATA`, the `FILE=` of each `$TABLE`, and the `FILE=` and
/// `MSFO=` of each `$ESTIMATION`, in order.
pub fn links(a: &Analysis) -> Vec<Link> {
    let text = a.text();
    let m = a.model();
    let mut out = Vec::new();
    for (i, r) in a.parse().records().enumerate() {
        let canonical = m.records.get(i).and_then(|r| r.canonical_name());
        match canonical {
            Some("DATA") => {
                // The file name comes first; an option there means there is none.
                let first = r.items().next().filter(|item| {
                    item.kind() == ItemKind::Word
                        && catalog::record("DATA")
                            .found()
                            .and_then(|d| d.option(item.text()).found())
                            .is_none()
                });
                if let Some(item) = first {
                    out.extend(link(text, item.span()));
                }
            }
            Some("ESTIMATION") => {
                for item in r.items().filter(|i| i.kind() == ItemKind::Option) {
                    if let Some(span) = file_value(&item, "ESTIMATION", &["FILE", "MSFO"]) {
                        out.extend(link(text, span));
                    }
                }
            }
            _ if r.kind() == Some(RecordKind::Table) => {
                if let Some((_, span)) = m
                    .tables
                    .iter()
                    .find(|t| t.record == i)
                    .and_then(|t| t.file.as_ref())
                {
                    out.extend(link(text, span.clone()));
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|l| l.range.start);
    out
}

/// The value of an option of `record` that names a file.
fn file_value(item: &Item, record: &str, options: &[&str]) -> Option<Range<usize>> {
    let key = item.key()?;
    let option = catalog::record(record).found()?.option(key.text).found()?;
    if !options.contains(&option.name.as_str()) {
        return None;
    }
    item.values().first().map(|v| v.span.clone())
}

/// A link over `span`, without the quotes around a quoted name, or the opening quote of
/// one left open.
fn link(text: &str, span: Range<usize>) -> Option<Link> {
    let written = text.get(span.clone())?;
    let mut range = span;
    if let Some(q) = written.chars().next().filter(|c| matches!(c, '\'' | '"')) {
        range.start += 1;
        if written.len() >= 2 && written.ends_with(q) {
            range.end -= 1;
        }
    }
    let path = text[range.clone()].to_string();
    (!path.is_empty()).then_some(Link { range, path })
}

#[cfg(test)]
mod tests;
