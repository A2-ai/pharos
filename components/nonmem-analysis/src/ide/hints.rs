//! Inlay hints: the initial value of each parameter where code uses it, and which block a
//! `BLOCK SAME` copies.

use std::ops::Range;

use nonmem_parser::syntax::{MatrixEntry, MatrixSource, Theta, ThetaSource};

use crate::model::params::{effects, matrix, thetas};
use crate::model::{Index, ParamKind};
use crate::{Analysis, Encoding};

/// A label shown at `offset`, after the text there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHint {
    pub offset: usize,
    pub label: String,
    pub tooltip: Option<String>,
    /// A space goes between the text and the label.
    pub padding_left: bool,
}

/// The hints whose offset lies within `range`, in order.
pub fn inlay_hints(a: &Analysis, range: Range<usize>) -> Vec<InlayHint> {
    let mut out = Vec::new();
    uses(a, &mut out);
    copies(a, ParamKind::Eta, &mut out);
    copies(a, ParamKind::Eps, &mut out);
    out.retain(|h| range.start <= h.offset && h.offset <= range.end);
    out.sort_by_key(|h| h.offset);
    out
}

/// The line, from 1, of `offset`.
fn line(a: &Analysis, offset: usize) -> u32 {
    a.line_index().line_col(offset, Encoding::Utf8).line + 1
}

/// The value at each use of a parameter whose declaration is certain.
fn uses(a: &Analysis, out: &mut Vec<InlayHint>) {
    let text = a.text();
    let l = a.lowered();
    let known = thetas(l).known();
    for r in &a.model().parameters.refs {
        let Some(number) = (r.problem == 0).then(|| r.index.number()).flatten() else {
            continue;
        };
        // A label written in the use is already in view.
        let numbered = matches!(r.index, Index::Number(_));
        let (value, label, tooltip) = match r.kind {
            ParamKind::Theta => {
                let Some(t) = known.iter().find(|t| t.number == number) else {
                    continue;
                };
                let tooltip = format!(
                    "THETA({number}): initial estimate, declared on line {}",
                    line(a, t.source.decl().start)
                );
                (
                    theta_value(text, known, t),
                    t.parameter.name.clone(),
                    tooltip,
                )
            }
            kind => {
                let list = matrix(l, kind).known();
                let Some(e) = effects(l, kind).find(|e| e.number == number) else {
                    continue;
                };
                let entry = e.entry;
                let name = kind.record();
                let mut value = matrix_value(text, list, entry);
                let mut tooltip = format!(
                    "{}({number}): {name}({number},{number}) initial estimate, declared on line {}",
                    kind.name(),
                    line(a, entry.source.decl().start)
                );
                if let MatrixSource::Same { of, .. } = &entry.source
                    && let Some(source) = list.get(*of)
                {
                    value.push_str(&format!(" (SAME as {}({}))", kind.name(), source.row));
                    tooltip.push_str(&format!(
                        "; BLOCK SAME copies it from {name}({},{}) on line {}",
                        source.row,
                        source.col,
                        line(a, source.source.decl().start)
                    ));
                }
                (value, entry.parameter.name.clone(), tooltip)
            }
        };
        let label = match label.filter(|_| numbered) {
            Some(name) => format!("{name} {value}"),
            None => value,
        };
        out.push(InlayHint {
            offset: r.span.end,
            label,
            tooltip: Some(tooltip),
            padding_left: true,
        });
    }
}

/// A THETA's value as written: `= 0.5`, `(0,0.5,1)`, with ` FIX` when fixed. A copy made
/// by `xN` shows the value it copies.
fn theta_value(text: &str, known: &[Theta], t: &Theta) -> String {
    let source = match &t.source {
        ThetaSource::Repeated { of, .. } => known
            .iter()
            .find(|o| o.number == *of)
            .map_or(&t.source, |o| &o.source),
        s => s,
    };
    let written = |r: &Option<Range<usize>>| {
        r.as_ref()
            .and_then(|r| text.get(r.clone()))
            .unwrap_or("")
            .to_string()
    };
    let mut out = match source {
        ThetaSource::Explicit {
            init, lower, upper, ..
        } => {
            let init = written(&Some(init.clone()));
            match (lower, upper) {
                (None, None) => format!("= {init}"),
                (_, None) => format!("({},{init})", written(lower)),
                _ => format!("({},{init},{})", written(lower), written(upper)),
            }
        }
        _ => format!("= {}", t.parameter.init),
    };
    if t.parameter.fixed {
        out.push_str(" FIX");
    }
    out
}

/// An element's value: as written when it is, else as `VALUES` or `SAME` made it.
fn matrix_value(text: &str, list: &[MatrixEntry], entry: &MatrixEntry) -> String {
    let fixed = |e: &MatrixEntry| {
        e.block_fixed
            || text.get(e.source.decl()).is_some_and(|d| {
                d.to_ascii_uppercase()
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .any(|w| w == "FIX" || w == "FIXED")
            })
    };
    let original = match &entry.source {
        MatrixSource::Same { of, .. } => list.get(*of).unwrap_or(entry),
        _ => entry,
    };
    let value = match &original.source {
        MatrixSource::Explicit { value, .. } => text
            .get(value.clone())
            .map_or_else(|| original.parameter.value.to_string(), str::to_string),
        _ => original.parameter.value.to_string(),
    };
    let mut out = format!("= {value}");
    if fixed(entry) || fixed(original) {
        out.push_str(" FIX");
    }
    out
}

/// After each `BLOCK SAME`, the elements it makes and the ones it copies:
/// `ETA(3)-ETA(4) same as ETA(1)-ETA(2)`.
fn copies(a: &Analysis, kind: ParamKind, out: &mut Vec<InlayHint>) {
    let l = a.lowered();
    let list = matrix(l, kind).known();
    let mut groups: Vec<(Range<usize>, Vec<usize>, Vec<usize>)> = Vec::new();
    for e in list.iter().filter(|e| e.row == e.col) {
        let MatrixSource::Same { decl, of } = &e.source else {
            continue;
        };
        let Some(source) = list.get(*of) else {
            continue;
        };
        match groups.iter_mut().find(|(d, _, _)| d == decl) {
            Some((_, made, copied)) => {
                made.push(e.row);
                copied.push(source.row);
            }
            None => groups.push((decl.clone(), vec![e.row], vec![source.row])),
        }
    }
    let name = kind.name();
    let rows = |rows: &[usize]| {
        let lo = rows.iter().min().copied().unwrap_or(0);
        let hi = rows.iter().max().copied().unwrap_or(0);
        if lo == hi {
            format!("{name}({lo})")
        } else {
            format!("{name}({lo})-{name}({hi})")
        }
    };
    for (decl, made, copied) in groups {
        let source_line = copied
            .first()
            .and_then(|r| list.iter().find(|e| e.row == *r && e.col == *r))
            .map(|e| line(a, e.source.decl().start));
        out.push(InlayHint {
            offset: decl.end,
            label: format!("{} same as {}", rows(&made), rows(&copied)),
            tooltip: source_line.map(|l| {
                format!(
                    "BLOCK SAME repeats the {} block declared on line {l}",
                    kind.record()
                )
            }),
            padding_left: true,
        });
    }
}

#[cfg(test)]
mod tests;
