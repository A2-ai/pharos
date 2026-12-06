//! The data file: whether it could be read, and whether `$INPUT` matches its columns.

use nonmem_parser::syntax::{InputColumnKind, Params, RecordKind};

use super::{Code, Context, Diagnostic, Severity, and_list};
use crate::DataStatus;

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    let Some(facts) = cx.a.data() else { return };
    let span = facts.plan.span.clone();
    let path = &facts.plan.path;
    let (code, severity, message) = match &facts.status {
        DataStatus::Pending => (
            Code::DataPending,
            Severity::Information,
            format!("The data file {path} is being read."),
        ),
        DataStatus::Missing => (
            Code::DataMissingFile,
            Severity::Warning,
            format!("The data file {path} does not exist."),
        ),
        DataStatus::NotAFile => (
            Code::DataNotAFile,
            Severity::Warning,
            format!("The data path {path} is not a file."),
        ),
        DataStatus::Unreadable(why) => (
            Code::DataUnreadable,
            Severity::Warning,
            format!("The data file {path} cannot be read: {why}."),
        ),
        DataStatus::Read => {
            columns(cx, facts, out);
            return;
        }
    };
    out.push(Diagnostic::new(code, severity, span, message));
}

/// The names a column of `$INPUT` goes by.
fn names(kind: &InputColumnKind) -> Vec<&str> {
    match kind {
        InputColumnKind::Included(n) | InputColumnKind::Dropped(n) => vec![n],
        InputColumnKind::Aliased { from, to } => vec![from, to],
    }
}

fn columns(cx: &Context, facts: &crate::DataFacts, out: &mut Vec<Diagnostic>) {
    let Params::Known(columns) = cx.a.lowered().input_columns() else {
        return;
    };
    if columns.is_empty() || formatted(cx) {
        return;
    }
    let path = &facts.plan.path;
    // data/header-mismatch: a column of `$INPUT` that the header names at another
    // position, reported once, where the two first part.
    if let Some(header) = &facts.header {
        for (i, c) in columns.iter().enumerate() {
            let names = names(&c.column.kind);
            let here = header.get(i);
            if here.is_some_and(|h| names.iter().any(|n| n.eq_ignore_ascii_case(h))) {
                continue;
            }
            let Some(j) = header
                .iter()
                .position(|h| names.iter().any(|n| n.eq_ignore_ascii_case(h)))
            else {
                continue;
            };
            let there = here.map_or("no column".to_string(), String::clone);
            out.push(
                Diagnostic::new(
                    Code::DataHeaderMismatch,
                    Severity::Warning,
                    c.decl.clone(),
                    format!(
                        "$INPUT reads column {} as {}, but the header of {path} has {there} there and {} in column {}.",
                        i + 1,
                        names[0],
                        header[j],
                        j + 1
                    ),
                )
                .related(facts.plan.span.clone(), format!("$DATA {path}")),
            );
            break;
        }
    }
    // data/column-count: the first data record has k fields, and `$INPUT` lists n.
    if let Some(k) = facts.columns {
        let n = columns.len();
        if k < n {
            let missing: Vec<String> = columns[k..]
                .iter()
                .map(|c| names(&c.column.kind)[0].to_string())
                .collect();
            // NM-TRAN reads items left out at the end of a record as null, so this is
            // valid; it is worth knowing when the file was meant to have them.
            out.push(Diagnostic::new(
                Code::DataColumnCount,
                Severity::Information,
                columns[k].decl.start..columns[n - 1].decl.end,
                format!(
                    "$INPUT lists {n} columns, but the first record of {path} has {k}; NM-TRAN reads {} as null.",
                    and_list(&missing),
                ),
            ));
        } else if k > n {
            out.push(Diagnostic::new(
                Code::DataColumnCount,
                Severity::Information,
                facts.plan.span.clone(),
                format!("{path} has {k} columns; $INPUT names the first {n}."),
            ));
        }
    }
}

/// Whether `$DATA` gives a FORTRAN format, which reads columns by position rather than
/// by separator.
fn formatted(cx: &Context) -> bool {
    cx.records
        .iter()
        .filter(|r| r.kind() == Some(RecordKind::Data))
        .flat_map(|r| r.items())
        .any(|i| i.text().starts_with('('))
}
