//! The outline of a control stream: its records, and under them the parameters,
//! assignments, columns and compartments they declare.

use std::collections::BTreeSet;
use std::ops::Range;

use nonmem_parser::syntax::{ItemKind, MatrixSource, RecordKind, ThetaSource};

use crate::Analysis;
use crate::model::params::thetas;
use crate::model::{Model, StatementKind};

/// What an outline entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineKind {
    Record,
    /// A THETA, or an element of OMEGA or SIGMA.
    Parameter,
    /// A variable, at its first assignment.
    Variable,
    /// A column of `$INPUT`.
    Column,
    /// A compartment of `$MODEL`.
    Compartment,
    /// A `$TABLE` record.
    Table,
}

/// One entry of the outline. `selection` lies within `range`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub name: String,
    pub detail: Option<String>,
    pub kind: OutlineKind,
    /// The whole entry.
    pub range: Range<usize>,
    /// The part to select when the entry is picked: a name or a header.
    pub selection: Range<usize>,
    pub children: Vec<OutlineItem>,
}

/// The records in order, each with what it declares.
pub fn outline(a: &Analysis) -> Vec<OutlineItem> {
    let text = a.text();
    let m = a.model();
    // Records without a header are text before the first record; they have no name.
    let mut slots: Vec<Option<usize>> = Vec::with_capacity(m.records.len());
    let mut out: Vec<OutlineItem> = Vec::new();
    for (index, r) in m.records.iter().enumerate() {
        let Some(header) = r.header.clone() else {
            slots.push(None);
            continue;
        };
        let canonical = r.canonical_name();
        let table = canonical == Some("TABLE");
        let detail = if r.kind == Some(RecordKind::Problem) {
            // The title, which is the rest of the first line.
            let title = text[header.end..r.span.end.max(header.end)]
                .lines()
                .next()
                .unwrap_or("")
                .trim();
            (!title.is_empty()).then(|| title.to_string())
        } else if table {
            m.tables
                .iter()
                .find(|t| t.record == index)
                .and_then(|t| t.file.as_ref())
                .map(|(file, _)| file.clone())
        } else {
            canonical
                .filter(|c| r.name.as_deref() != Some(*c))
                .map(str::to_string)
        };
        slots.push(Some(out.len()));
        out.push(OutlineItem {
            name: text[header.clone()].to_string(),
            detail,
            kind: if table {
                OutlineKind::Table
            } else {
                OutlineKind::Record
            },
            range: r.span.start.min(header.start)..r.span.end.max(header.end),
            selection: header,
            children: Vec::new(),
        });
    }
    let mut add = |item: OutlineItem| {
        let Some((record, _)) = m.record_at(item.selection.start) else {
            return;
        };
        if let Some(Some(i)) = slots.get(record) {
            out[*i].children.push(item);
        }
    };
    parameters(a, &mut add);
    assignments(text, m, &mut add);
    columns(a, &mut add);
    for c in &m.compartments {
        let mut detail = format!("compartment {}", c.number);
        for attr in &c.attributes {
            detail.push(' ');
            detail.push_str(attr);
        }
        add(leaf(
            c.name.text.clone(),
            Some(detail),
            OutlineKind::Compartment,
            c.name.span.clone(),
            c.name.span.clone(),
        ));
    }
    for item in &mut out {
        item.children.sort_by_key(|c| (c.range.start, c.range.end));
    }
    out
}

fn leaf(
    name: String,
    detail: Option<String>,
    kind: OutlineKind,
    range: Range<usize>,
    selection: Range<usize>,
) -> OutlineItem {
    OutlineItem {
        name,
        detail,
        kind,
        range,
        selection,
        children: Vec::new(),
    }
}

/// Every THETA and every element of OMEGA and SIGMA whose numbering is certain.
fn parameters(a: &Analysis, add: &mut impl FnMut(OutlineItem)) {
    let l = a.lowered();
    for t in thetas(l).known() {
        let decl = t.source.decl();
        // A label written before the value belongs to its entry; one in NAMES(...) is
        // elsewhere in the record.
        let (range, selection) = match &t.source {
            ThetaSource::Explicit {
                label: Some(label), ..
            } => (
                label.start.min(decl.start)..decl.end.max(label.end),
                label.clone(),
            ),
            _ => (decl.clone(), decl),
        };
        add(leaf(
            format!("THETA({})", t.number),
            t.parameter.name.clone(),
            OutlineKind::Parameter,
            range,
            selection,
        ));
    }
    for (name, params) in [("OMEGA", l.omegas()), ("SIGMA", l.sigmas())] {
        for e in params.known() {
            let decl = e.source.decl();
            let (range, selection) = match &e.source {
                MatrixSource::Explicit {
                    label: Some(label), ..
                } => (
                    label.start.min(decl.start)..decl.end.max(label.end),
                    label.clone(),
                ),
                _ => (decl.clone(), decl),
            };
            add(leaf(
                format!("{name}({},{})", e.row, e.col),
                e.parameter.name.clone(),
                OutlineKind::Parameter,
                range,
                selection,
            ));
        }
    }
}

/// Each variable once per problem, at its first assignment.
fn assignments(text: &str, m: &Model, add: &mut impl FnMut(OutlineItem)) {
    let mut seen = BTreeSet::new();
    for body in &m.bodies {
        let problem = m.records[body.record].problem;
        for s in &body.statements {
            let Some(target) = s
                .target
                .as_ref()
                .filter(|_| s.kind == StatementKind::Assign)
            else {
                continue;
            };
            if !seen.insert((problem, target.text.clone())) {
                continue;
            }
            add(leaf(
                text[target.span.clone()].to_string(),
                None,
                OutlineKind::Variable,
                s.span.start.min(target.span.start)..s.span.end.max(target.span.end),
                target.span.clone(),
            ));
        }
    }
}

/// The columns of every `$INPUT`, with their position when it is certain.
fn columns(a: &Analysis, add: &mut impl FnMut(OutlineItem)) {
    let known = a.lowered().input_columns();
    for r in a.parse().records() {
        if r.kind() != Some(RecordKind::Input) {
            continue;
        }
        for item in r.items().filter(|i| i.kind() == ItemKind::Column) {
            let span = item.span();
            let detail = known
                .known()
                .iter()
                .find(|c| c.decl == span)
                .map(|c| format!("column {}", c.number));
            add(leaf(
                item.text().to_string(),
                detail,
                OutlineKind::Column,
                span.clone(),
                span,
            ));
        }
    }
}

#[cfg(test)]
mod tests;
