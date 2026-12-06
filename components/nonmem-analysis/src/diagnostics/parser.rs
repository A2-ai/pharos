//! The parser's and the lowering's findings, by their stable codes.

use nonmem_parser::errors::{self, ErrorKind, LoweringErrorKind, ParseErrorKind};
use nonmem_parser::syntax::{InputColumnKind, ItemKind, RecordKind};

use super::{Code, Context, Diagnostic, Severity, name_shaped};

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    for d in a
        .parse()
        .diagnostics()
        .iter()
        .chain(a.lowered().diagnostics())
    {
        // A record the parser does not read is either one NONMEM knows, such as `$MODEL`,
        // which is fine, or one it does not, which `record/unknown` reports with a fix.
        if matches!(
            d.kind,
            ErrorKind::Parse(ParseErrorKind::UnreadRecord { .. })
        ) {
            continue;
        }
        let (severity, message) = match accepted(cx, d) {
            Some(message) => (Severity::Information, message),
            None => (
                match d.severity() {
                    errors::Severity::Error => Severity::Error,
                    errors::Severity::Warning => Severity::Warning,
                },
                sentence(&d.kind.to_string()),
            ),
        };
        let mut diagnostic = Diagnostic::new(
            Code::from_parser(d.code()),
            severity,
            clamp(d.span.clone(), a.text().len()),
            message,
        );
        for note in &d.notes {
            diagnostic = diagnostic.related(clamp(note.span(), a.text().len()), note.message());
        }
        out.push(diagnostic);
    }
}

/// For the three findings that describe valid NONMEM the parser does not read, the
/// message to report them with, as information.
fn accepted(cx: &Context, d: &errors::Diagnostic) -> Option<String> {
    match &d.kind {
        ErrorKind::Lowering(LoweringErrorKind::RecordsNotInteger { value }) => {
            records_label(cx, value).then(|| {
                format!(
                    "RECORDS={value} reads the records that share the first record's {value}, which NONMEM accepts. The analysis reads only a number of records here."
                )
            })
        }
        ErrorKind::Lowering(LoweringErrorKind::AcceptWithIgnore) => {
            ignore_character(cx, d.span.start).map(|c| {
                format!(
                    "IGNORE={c} with an ACCEPT list is valid NONMEM. The analysis does not read the two together."
                )
            })
        }
        ErrorKind::Lowering(LoweringErrorKind::BlockValueCount { size, found: 0, .. }) => {
            Some(format!(
                "BLOCK({size}) has no values, so NONMEM finds initial estimates itself. The analysis needs them written to number the parameters."
            ))
        }
        _ => None,
    }
}

/// Whether `RECORDS=value` names a data item: a label that `$INPUT` lists, or any
/// label when `$INPUT` lists nothing to compare with.
fn records_label(cx: &Context, value: &str) -> bool {
    if !name_shaped(value) {
        return false;
    }
    let columns = cx.a.lowered().input_columns();
    let columns = columns.known();
    columns.is_empty()
        || columns.iter().any(|c| match &c.column.kind {
            InputColumnKind::Included(n) | InputColumnKind::Dropped(n) => {
                n.eq_ignore_ascii_case(value)
            }
            InputColumnKind::Aliased { from, to } => {
                from.eq_ignore_ascii_case(value) || to.eq_ignore_ascii_case(value)
            }
        })
}

/// The character of `IGNORE=c` in the `$DATA` at `offset`, when every `IGNORE` there is a
/// character rather than a list of conditions.
fn ignore_character(cx: &Context, offset: usize) -> Option<String> {
    let (i, info) = cx.a.model().record_at(offset)?;
    if info.kind != Some(RecordKind::Data) {
        return None;
    }
    let record = cx.records.get(i)?;
    let mut found = None;
    for item in record.items() {
        if item.kind() != ItemKind::Option {
            continue;
        }
        let Some(key) = item.key() else { continue };
        if !key.text.eq_ignore_ascii_case("IGNORE") {
            continue;
        }
        if item.items().iter().any(|i| i.kind() == ItemKind::Filter) {
            return None;
        }
        found = item.values().first().map(|v| v.text.to_string());
    }
    found
}

/// The parser's wording as a sentence: a capital first letter and a final stop.
fn sentence(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .chain(text.chars().skip(1))
        .collect();
    if !out.ends_with(['.', '?', '!']) {
        out.push('.');
    }
    out
}

/// A range inside the text, so a finding can always be shown.
fn clamp(range: std::ops::Range<usize>, len: usize) -> std::ops::Range<usize> {
    let end = range.end.min(len);
    range.start.min(end)..end
}
