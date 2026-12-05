//! What the model's code must do and how values flow through it: required PK
//! parameters, `Y`, reads before assignment, and names nothing defines.

use std::collections::BTreeSet;

use nonmem_catalog as catalog;
use nonmem_parser::syntax::{Params, RecordKind};

use super::{Code, Context, Diagnostic, Severity, did_you_mean, distance};
use crate::flow::Assigned;
use crate::model::{Name, Statement};
use crate::symbols::{DefSite, Symbol, SymbolKind, visible};

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    required_parameters(cx, out);
    y_unassigned(cx, out);
    flow(cx, out);
    unresolved(cx, out);
}

/// The bodies of `kind` in `problem`.
fn bodies_of(cx: &Context, problem: usize, kind: RecordKind) -> Vec<usize> {
    let model = cx.a.model();
    (0..model.bodies.len())
        .filter(|&b| {
            model.bodies[b].kind == kind && model.records[model.bodies[b].record].problem == problem
        })
        .collect()
}

/// Whether a name was given a meaning outside abbreviated code: a column of `$INPUT`, a
/// name NONMEM provides, or one the analysis cannot see into.
fn provided(cx: &Context, symbol: &Symbol) -> bool {
    symbol
        .defs
        .iter()
        .any(|d| !matches!(d.site, DefSite::Code { .. }))
        || symbol.reserved.is_some()
        || symbol.table_item.is_some()
        || cx.opaque.contains(&symbol.name)
}

// model/required-parameter

/// The basic PK parameters that the chosen ADVAN and TRANS need, from the catalogue.
fn required_parameters(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    if !cx.single_problem() || cx.has_unknown_records() {
        return;
    }
    let Some((advan_number, advan_span)) = &model.routines(0).advan else {
        return;
    };
    let Some(advan) = catalog::advan(*advan_number) else {
        return;
    };
    let trans = match &model.routines(0).trans {
        Some((n, _)) => advan.trans(&format!("TRANS{n}")),
        None => advan.default_trans(),
    };
    let Some(trans) = trans else { return };
    let [pk] = bodies_of(cx, 0, RecordKind::Pk)[..] else {
        return;
    };
    if a.flow().opaque_at_exit(pk) {
        return;
    }
    let missing: Vec<String> = trans
        .required
        .iter()
        .map(|p| p.name.clone())
        .filter(|name| {
            a.flow().assigned_at_exit(pk, name) == Assigned::Never
                && !cx.opaque.contains(name)
                && a.symbols().get(0, name).is_none_or(|s| {
                    !s.defs
                        .iter()
                        .any(|d| matches!(d.site, DefSite::Input { .. }))
                })
        })
        .collect();
    if missing.is_empty() {
        return;
    }
    let Some(header) = model.records[model.bodies[pk].record].header.clone() else {
        return;
    };
    out.push(
        Diagnostic::new(
            Code::ModelRequiredParameter,
            Severity::Warning,
            header,
            format!(
                "{} {} needs {}, which $PK never assigns.",
                advan.name,
                trans.name,
                super::and_list(&missing)
            ),
        )
        .related(
            advan_span.clone(),
            format!("{} {} is chosen here", advan.name, trans.name),
        ),
    );
}

// model/y-unassigned

/// `$ERROR`, or `$PRED`, gives the model's prediction in `Y`.
fn y_unassigned(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    if cx.opaque.contains("Y") {
        return;
    }
    for problem in 0..model.problems().max(1) {
        for kind in [RecordKind::Error, RecordKind::Pred] {
            let [b] = bodies_of(cx, problem, kind)[..] else {
                continue;
            };
            if a.flow().opaque_at_exit(b) || a.flow().assigned_at_exit(b, "Y") != Assigned::Never {
                continue;
            }
            let Some(header) = model.records[model.bodies[b].record].header.clone() else {
                continue;
            };
            out.push(Diagnostic::new(
                Code::ModelYUnassigned,
                Severity::Warning,
                header,
                format!(
                    "${} never assigns Y, the model's prediction of DV.",
                    kind.name()
                ),
            ));
        }
    }
}

// semantic/read-before-assignment, semantic/possibly-unassigned

/// Reads that no assignment reaches on some path. NONMEM keeps a variable's value from
/// one data record to the next, so such a read sees the value from an earlier record.
fn flow(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    for (b, body) in model.bodies.iter().enumerate() {
        let problem = model.records[body.record].problem;
        for (s, stmt) in body.statements.iter().enumerate() {
            let mut seen = BTreeSet::new();
            for (n, read) in stmt.reads.iter().enumerate() {
                let Some(reach) = a.flow().reach(b, s, n) else {
                    continue;
                };
                if !reach.unassigned || !seen.insert(read.text.as_str()) {
                    continue;
                }
                let Some(symbol) = a.symbols().get(problem, &read.text) else {
                    continue;
                };
                if symbol.kind() != SymbolKind::Variable || provided(cx, symbol) {
                    continue;
                }
                // Two or more assignments that reach the read are a case analysis, such
                // as `IF (SEX.EQ.1) X = 1` and `IF (SEX.EQ.0) X = 2`, that the analysis
                // cannot prove complete; it is likely meant to be.
                if reach.defs.len() > 1 {
                    continue;
                }
                if let Some(d) = unassigned_read(cx, b, stmt, read, symbol, reach.defs.is_empty()) {
                    out.push(d);
                }
            }
        }
    }
}

fn unassigned_read(
    cx: &Context,
    b: usize,
    stmt: &Statement,
    read: &Name,
    symbol: &Symbol,
    none_reach: bool,
) -> Option<Diagnostic> {
    let model = cx.a.model();
    // Definitions this body cannot see belong to a record that runs at another time,
    // such as `$ERROR` read from `$PK`; how NONMEM orders those is not modelled.
    let defs = visible(model, symbol, b);
    let first = defs
        .iter()
        .find(|d| matches!(d.site, DefSite::Code { .. }))?;
    if none_reach {
        if stmt.in_loop {
            return None;
        }
        Some(
            Diagnostic::new(
                Code::SemanticReadBeforeAssignment,
                Severity::Information,
                read.span.clone(),
                format!(
                    "{} is read before it is assigned, so it keeps its value from the previous data record.",
                    read.text
                ),
            )
            .related(first.span.clone(), format!("{} is assigned here", read.text)),
        )
    } else {
        Some(
            Diagnostic::new(
                Code::SemanticPossiblyUnassigned,
                Severity::Information,
                read.span.clone(),
                format!(
                    "{} is not assigned on every path to this line; there it keeps its value from the previous data record.",
                    read.text
                ),
            )
            .related(first.span.clone(), format!("{} is assigned here", read.text)),
        )
    }
}

// semantic/unresolved-name

/// Names read in code that nothing gives a value: no assignment, no `$INPUT` column, no
/// name NONMEM provides. Checked only where every source of names is known: one
/// problem, a certain `$INPUT`, and no record the analysis cannot read.
fn unresolved(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    // Without `$INPUT` the stream is a fragment, or still being written.
    if !cx.single_problem()
        || cx.has_unknown_records()
        || !cx.has_record(0, "INPUT")
        || !matches!(a.lowered().input_columns(), Params::Known(_))
        || model.records.iter().any(|r| r.damaged)
    {
        return;
    }
    let input = catalog::record("INPUT").found();
    let defined: Vec<&str> = a
        .symbols()
        .all()
        .iter()
        .filter(|s| s.problem == 0 && !matches!(s.kind(), SymbolKind::Unknown))
        .map(|s| s.name.as_str())
        .collect();
    for symbol in a.symbols().all() {
        if symbol.problem != 0
            || symbol.kind() != SymbolKind::Unknown
            || cx.opaque.contains(&symbol.name)
            || catalog::function(&symbol.name).is_some()
            || input.is_some_and(|i| i.data_item(&symbol.name).is_some())
        {
            continue;
        }
        for r in &symbol.refs {
            if !matches!(r.site, crate::symbols::RefSite::Code { .. }) {
                continue;
            }
            let written = &a.text()[r.span.clone()];
            let suggestions = suggestions(&symbol.name, &defined);
            out.push(
                Diagnostic::new(
                    Code::SemanticUnresolvedName,
                    Severity::Warning,
                    r.span.clone(),
                    format!(
                        "{written} is not assigned, a data item, or a name NONMEM provides.{}",
                        did_you_mean(&suggestions)
                    ),
                )
                .replacements(&suggestions),
            );
        }
    }
}

/// What an unresolved name may have meant: `THETA(1)` for `THETA1`, else the defined
/// names nearest to it.
fn suggestions(name: &str, defined: &[&str]) -> Vec<String> {
    for prefix in ["THETA", "ETA", "EPS", "ERR"] {
        if let Some(rest) = name.strip_prefix(prefix)
            && !rest.is_empty()
            && !rest.starts_with('0')
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return vec![format!("{prefix}({rest})")];
        }
    }
    let limit = if name.len() >= 5 { 2 } else { 1 };
    let mut near: Vec<(usize, &str)> = defined
        .iter()
        .map(|d| (distance(name, d), *d))
        .filter(|(d, _)| (1..=limit).contains(d))
        .collect();
    near.sort();
    let Some(best) = near.first().map(|(d, _)| *d) else {
        return Vec::new();
    };
    near.into_iter()
        .filter(|(d, _)| *d == best)
        .take(3)
        .map(|(_, n)| n.to_string())
        .collect()
}
