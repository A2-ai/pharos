//! THETA, ETA and EPS: uses past the declarations, declarations no code uses, one ETA
//! in several variables, and `THETA(n)` where a label exists.
//!
//! Only the first problem's uses count, since the lowering numbers only its parameters,
//! and a list counts as complete only when its numbering is certain.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use nonmem_parser::syntax::{MatrixSource, Params, RecordKind, ThetaSource, TokenKind};

use super::{Code, Context, Diagnostic, Fix, Severity, and_list, words};
use crate::TextEdit;
use crate::model::{Index, ParamKind, ParamRef, StatementKind, params};

/// A finding on a parameter that enters this many variables directly, or more, is a
/// modelling choice rather than a slip, and a finding on every use would bury the editor.
const MAX_SHARED_TARGETS: usize = 4;

const KINDS: [ParamKind; 3] = [ParamKind::Theta, ParamKind::Eta, ParamKind::Eps];

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    for kind in KINDS {
        undeclared(cx, kind, out);
        unused(cx, kind, out);
    }
    shared(cx, out);
    labelled(cx, out);
}

/// The uses of the first problem.
fn uses<'a>(cx: &Context<'a>) -> impl Iterator<Item = &'a ParamRef> + use<'a> {
    cx.a.model()
        .parameters
        .refs
        .iter()
        .filter(|r| r.problem == 0)
}

/// The record kind that declares `kind`.
fn declaring(kind: ParamKind) -> RecordKind {
    match kind {
        ParamKind::Theta => RecordKind::Theta,
        ParamKind::Eta => RecordKind::Omega,
        ParamKind::Eps => RecordKind::Sigma,
    }
}

/// How many parameters of `kind` the first problem declares, when that is certain and
/// some record declares them. Without any `$OMEGA` the stream is still being written, or
/// is a fragment, and every use would be reported.
fn declared(cx: &Context, kind: ParamKind) -> Option<usize> {
    let declares =
        cx.a.model()
            .records
            .iter()
            .any(|r| r.problem == 0 && r.kind == Some(declaring(kind)));
    declares
        .then(|| params::declared(cx.a.lowered(), kind))
        .flatten()
}

/// The code name of the use as written: `ERR` stays `ERR`.
fn written(cx: &Context, r: &ParamRef) -> String {
    let text = &cx.text()[r.span.clone()];
    text.split('(')
        .next()
        .unwrap_or(r.kind.name())
        .trim()
        .to_ascii_uppercase()
}

fn undeclared(cx: &Context, kind: ParamKind, out: &mut Vec<Diagnostic>) {
    let count = declared(cx, kind);
    let code = match kind {
        ParamKind::Theta => Code::ThetaUndeclared,
        ParamKind::Eta => Code::EtaUndeclared,
        ParamKind::Eps => Code::EpsUndeclared,
    };
    for r in uses(cx).filter(|r| r.kind == kind) {
        let Index::Number(n) = r.index else { continue };
        let name = written(cx, r);
        let message = if n == 0 {
            format!("{name}(0) is not valid; numbering starts at 1.")
        } else {
            match count {
                Some(count) if n > count => {
                    let plural = if count == 1 { "" } else { "s" };
                    format!(
                        "{name}({n}) is not declared: ${} declares {count} {}{plural}.",
                        kind.record(),
                        kind.name()
                    )
                }
                _ => continue,
            }
        };
        out.push(Diagnostic::new(
            code,
            Severity::Error,
            r.span.clone(),
            message,
        ));
    }
}

/// One declared parameter: its number, where to report it, and whether it is fixed.
struct Declared {
    number: usize,
    range: Range<usize>,
    decl: Range<usize>,
    fixed: bool,
}

fn declarations(cx: &Context, kind: ParamKind) -> Option<Vec<Declared>> {
    let lowered = cx.a.lowered();
    match kind {
        ParamKind::Theta => {
            let Params::Known(thetas) = params::thetas(lowered) else {
                return None;
            };
            Some(
                thetas
                    .iter()
                    .map(|t| Declared {
                        number: t.number,
                        range: match &t.source {
                            ThetaSource::Explicit { init, .. } => init.clone(),
                            other => other.decl(),
                        },
                        decl: t.source.decl(),
                        fixed: t.parameter.fixed,
                    })
                    .collect(),
            )
        }
        _ => {
            let Params::Known(_) = params::matrix(lowered, kind) else {
                return None;
            };
            Some(
                params::effects(lowered, kind)
                    .map(|e| Declared {
                        number: e.number,
                        range: match &e.entry.source {
                            MatrixSource::Explicit { value, .. } => value.clone(),
                            other => other.decl(),
                        },
                        decl: e.entry.source.decl(),
                        fixed: e.entry.block_fixed || fixed_after(cx, &e.entry.source.decl()),
                    })
                    .collect(),
            )
        }
    }
}

/// Whether `FIX` is written inside a value or right after it: `(0.1 FIX)`, `0.1 FIX`.
fn fixed_after(cx: &Context, decl: &Range<usize>) -> bool {
    let is_fix = |w: &str| {
        let w = w.to_ascii_uppercase();
        w == "FIX" || w == "FIXED"
    };
    if words(&cx.text()[decl.clone()]).any(is_fix) {
        return true;
    }
    cx.a.parse()
        .tokens()
        .skip_while(|t| t.span.start < decl.end)
        .find(|t| !t.kind.is_trivia())
        .is_some_and(|t| t.kind == TokenKind::Word && is_fix(t.text))
}

/// Whether some code the analysis does not read as code may use parameters of `kind`:
/// a line kept as written, a damaged line, or a code record such as `$MIX`.
fn hidden_uses(cx: &Context, kind: ParamKind) -> bool {
    let names: &[&str] = match kind {
        ParamKind::Theta => &["THETA"],
        ParamKind::Eta => &["ETA"],
        ParamKind::Eps => &["EPS", "ERR"],
    };
    names.iter().any(|n| cx.opaque.contains(*n))
}

fn unused(cx: &Context, kind: ParamKind, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    // A stream without code, or one where uses may be hidden or computed, says nothing
    // about which parameters are used.
    if model.bodies.is_empty()
        || hidden_uses(cx, kind)
        || uses(cx).any(|r| r.kind == kind && r.index.number().is_none())
    {
        return;
    }
    let Some(declared) = declarations(cx, kind) else {
        return;
    };
    let used: BTreeSet<usize> = uses(cx)
        .filter(|r| r.kind == kind)
        .filter_map(|r| r.index.number())
        .collect();
    let code = match kind {
        ParamKind::Theta => Code::ThetaUnused,
        ParamKind::Eta => Code::EtaUnused,
        ParamKind::Eps => Code::EpsUnused,
    };
    for d in declared.iter().filter(|d| !used.contains(&d.number)) {
        let name = format!("{}({})", kind.name(), d.number);
        let (severity, message) = if d.fixed {
            (
                Severity::Hint,
                format!("{name} is fixed and no code uses it."),
            )
        } else {
            (
                Severity::Warning,
                format!("{name} is estimated but no code uses it."),
            )
        };
        let mut diagnostic = Diagnostic::new(code, severity, d.range.clone(), message);
        diagnostic.unnecessary = true;
        if d.decl != d.range {
            diagnostic = diagnostic.related(d.decl.clone(), format!("{name} is declared here"));
        }
        out.push(diagnostic);
    }
}

/// One ETA in the assignments of two to four variables, which makes their random
/// effects correlated. A plain copy, `ETA1 = ETA(1)`, is not counted.
fn shared(cx: &Context, out: &mut Vec<Diagnostic>) {
    let model = cx.a.model();
    if !matches!(
        params::matrix(cx.a.lowered(), ParamKind::Eta),
        Params::Known(_)
    ) {
        return;
    }
    let mut targets: BTreeMap<usize, BTreeMap<String, Vec<Range<usize>>>> = BTreeMap::new();
    for r in uses(cx).filter(|r| r.kind == ParamKind::Eta) {
        let Some(n) = r.index.number() else { continue };
        let stmt = &model.bodies[r.body].statements[r.statement];
        let Some(target) = stmt
            .target
            .as_ref()
            .filter(|_| stmt.kind == StatementKind::Assign)
        else {
            continue;
        };
        let copy = stmt.value.as_ref().is_some_and(|v| {
            cx.text()[v.clone()]
                .trim()
                .eq_ignore_ascii_case(&cx.text()[r.span.clone()])
        });
        if copy {
            continue;
        }
        targets
            .entry(n)
            .or_default()
            .entry(target.text.clone())
            .or_default()
            .push(r.span.clone());
    }
    for (n, groups) in targets {
        if !(2..=MAX_SHARED_TARGETS).contains(&groups.len()) {
            continue;
        }
        let names: Vec<String> = groups.keys().cloned().collect();
        for (target, spans) in &groups {
            for span in spans {
                let mut d = Diagnostic::new(
                    Code::EtaShared,
                    Severity::Warning,
                    span.clone(),
                    format!(
                        "ETA({n}) enters {}, so their random effects are correlated. Intended?",
                        and_list(&names)
                    ),
                );
                for (other, others) in &groups {
                    if other != target {
                        for o in others {
                            d = d.related(o.clone(), format!("ETA({n}) in {other}"));
                        }
                    }
                }
                out.push(d);
            }
        }
    }
}

/// `THETA(2)` where `$THETA` labels THETA 2 `V`: `THETA(V)` says what it is.
fn labelled(cx: &Context, out: &mut Vec<Diagnostic>) {
    let thetas = params::thetas(cx.a.lowered());
    for r in uses(cx).filter(|r| r.kind == ParamKind::Theta) {
        let (&Index::Number(n), Some(arg)) = (&r.index, &r.index_span) else {
            continue;
        };
        let Some(label) = thetas
            .known()
            .iter()
            .find(|t| t.number == n && t.name.is_some())
            .and_then(|t| t.parameter.name.clone())
        else {
            continue;
        };
        let mut d = Diagnostic::new(
            Code::ThetaUseLabelledIndex,
            Severity::Hint,
            arg.clone(),
            format!("THETA({n}) has the label {label}; THETA({label}) says what it is."),
        );
        d.fixes.push(Fix {
            title: format!("Write THETA({label})"),
            edits: vec![TextEdit {
                range: arg.clone(),
                new_text: label,
            }],
            preferred: true,
        });
        out.push(d);
    }
}
