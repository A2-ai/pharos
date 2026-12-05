//! What is wrong, or worth a second look, in one revision of a control stream.
//!
//! [`diagnostics`] runs every check over an [`Analysis`] and returns the findings sorted
//! by range. Each finding has a stable [`Code`]; the code, not the message, is what a
//! client should match on. Checks stay silent where the analysis cannot be sure: a
//! parameter list whose numbering is uncertain, a name that a line kept as written may
//! assign, a record whose option list the catalogue does not hold in full.

mod catalog;
mod code;
mod data;
mod params;
mod parser;
mod rules;
mod semantics;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::ops::Range;

use nonmem_parser::syntax::Record;

use crate::{Analysis, TextEdit};

pub use code::Code;

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

/// One finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    pub range: Range<usize>,
    pub message: String,
    /// Other places that explain the finding.
    pub related: Vec<Related>,
    /// Edits that resolve it.
    pub fixes: Vec<Fix>,
    /// The text is not needed, such as an unused parameter. A client may fade it.
    pub unnecessary: bool,
}

/// Another place a finding refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Related {
    pub range: Range<usize>,
    pub message: String,
}

/// Edits that resolve a finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    pub edits: Vec<TextEdit>,
    /// The fix to apply when a client applies one without asking.
    pub preferred: bool,
}

impl Diagnostic {
    fn new(
        code: Code,
        severity: Severity,
        range: Range<usize>,
        message: impl Into<String>,
    ) -> Diagnostic {
        Diagnostic {
            code,
            severity,
            range,
            message: message.into(),
            related: Vec::new(),
            fixes: Vec::new(),
            unnecessary: false,
        }
    }

    fn related(mut self, range: Range<usize>, message: impl Into<String>) -> Diagnostic {
        self.related.push(Related {
            range,
            message: message.into(),
        });
        self
    }

    /// One fix per replacement of the whole range. The first is preferred when it is the
    /// only one.
    fn replacements(mut self, suggestions: &[String]) -> Diagnostic {
        let only = suggestions.len() == 1;
        for s in suggestions {
            self.fixes.push(Fix {
                title: format!("Change to {s}"),
                edits: vec![TextEdit {
                    range: self.range.clone(),
                    new_text: s.clone(),
                }],
                preferred: only,
            });
        }
        self
    }
}

/// Every diagnostic of the revision, data-file diagnostics included (they read
/// [`Analysis::data`]), sorted by range.
pub fn diagnostics(a: &Analysis) -> Vec<Diagnostic> {
    let cx = Context::new(a);
    let mut out = Vec::new();
    parser::check(&cx, &mut out);
    catalog::check(&cx, &mut out);
    rules::check(&cx, &mut out);
    params::check(&cx, &mut out);
    semantics::check(&cx, &mut out);
    data::check(&cx, &mut out);
    out.sort_by(|x, y| {
        (x.range.start, x.range.end, x.code).cmp(&(y.range.start, y.range.end, y.code))
    });
    // Two checks may see one problem; one finding per code and range is enough.
    out.dedup_by(|x, y| x.code == y.code && x.range == y.range);
    out
}

/// The fixes of the diagnostics that overlap `range`.
pub fn code_actions(a: &Analysis, range: Range<usize>) -> Vec<(Diagnostic, Fix)> {
    diagnostics(a)
        .into_iter()
        .filter(|d| d.range.start <= range.end && range.start <= d.range.end)
        .flat_map(|d| d.fixes.clone().into_iter().map(move |f| (d.clone(), f)))
        .collect()
}

/// What every check reads, computed once.
struct Context<'a> {
    a: &'a Analysis,
    /// The parser's records, in the order of [`Model::records`](crate::Model::records).
    records: Vec<Record<'a>>,
    /// Upper-case names that appear where the analysis cannot see what they do: lines
    /// kept as written, damaged lines, `CALL` statements, `$ABBREVIATED`, and code records
    /// that are not read as code, such as `$MIX` and `$INFN`. Such a name may be assigned
    /// or used there.
    opaque: BTreeSet<String>,
}

impl<'a> Context<'a> {
    fn new(a: &'a Analysis) -> Context<'a> {
        let text = a.text();
        let model = a.model();
        let opaque = model
            .unread()
            .into_iter()
            .flat_map(|r| {
                words(&text[r])
                    .map(str::to_ascii_uppercase)
                    .collect::<Vec<_>>()
            })
            .collect();
        Context {
            a,
            records: a.parse().records().collect(),
            opaque,
        }
    }

    fn text(&self) -> &'a str {
        self.a.text()
    }

    /// Whether the stream has one problem. Most checks that compare records with each
    /// other look at one problem only.
    fn single_problem(&self) -> bool {
        self.a.model().problems() <= 1
    }

    /// Whether some record names no record NONMEM knows, or is `$INCLUDE`. Either may hold
    /// anything, so checks that need the whole stream stay silent.
    fn has_unknown_records(&self) -> bool {
        self.a.model().records.iter().any(|r| {
            (r.kind.is_none() && r.catalog.is_none() && r.name.is_some())
                || r.canonical_name() == Some("INCLUDE")
        })
    }

    /// Whether `problem` has a record of the catalogue name `name`, such as `INPUT`.
    fn has_record(&self, problem: usize, name: &str) -> bool {
        self.a
            .model()
            .records
            .iter()
            .any(|r| r.problem == problem && r.canonical_name() == Some(name))
    }
}

/// The words of a text: runs of letters, digits and `_` that start with a letter.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// Whether a word has the shape of a record or option name.
fn name_shaped(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The edit distance between two words, counting a swap of neighbours as one edit.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut d = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = d;
        }
    }
    rows[a.len()][b.len()]
}

/// The candidates a word may misspell: one edit away, or two in a word of seven
/// characters or more. Only the nearest are kept, and none when more than three are as
/// near, since a guess among many helps no one.
fn nearest<'c>(word: &str, candidates: impl IntoIterator<Item = &'c str>) -> Vec<&'c str> {
    let word = word.to_ascii_uppercase();
    let limit = if word.len() >= 7 { 2 } else { 1 };
    let mut near: Vec<(usize, &str)> = Vec::new();
    for c in candidates {
        let d = distance(&word, &c.to_ascii_uppercase());
        if (1..=limit).contains(&d) && !near.iter().any(|(_, n)| n.eq_ignore_ascii_case(c)) {
            near.push((d, c));
        }
    }
    let Some(best) = near.iter().map(|(d, _)| *d).min() else {
        return Vec::new();
    };
    near.retain(|(d, _)| *d == best);
    if near.len() > 3 {
        return Vec::new();
    }
    near.into_iter().map(|(_, c)| c).collect()
}

/// A suggestion in the case the word was written in: lower case if the word is.
fn cased(written: &str, suggestion: &str) -> String {
    if written.chars().any(|c| c.is_ascii_lowercase())
        && !written.chars().any(|c| c.is_ascii_uppercase())
    {
        suggestion.to_ascii_lowercase()
    } else {
        suggestion.to_string()
    }
}

/// `A`, `A or B`, `A, B or C`.
fn or_list(items: &[String]) -> String {
    joined(items, "or")
}

/// `A`, `A and B`, `A, B and C`.
fn and_list(items: &[String]) -> String {
    joined(items, "and")
}

fn joined(items: &[String], word: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} {word} {last}", rest.join(", ")),
    }
}

/// ` Did you mean A or B?`, or nothing.
fn did_you_mean(suggestions: &[String]) -> String {
    if suggestions.is_empty() {
        String::new()
    } else {
        format!(" Did you mean {}?", or_list(suggestions))
    }
}
