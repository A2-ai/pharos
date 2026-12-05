//! Rules of NONMEM the catalogue holds as data: record order, `$TABLE` limits,
//! compartments, MU referencing and forbidden names.

use std::collections::BTreeSet;
use std::ops::Range;

use nonmem_catalog::{self as catalog, Requirement};
use nonmem_parser::syntax::{Expr, ItemKind, RecordKind, Stmt};

use super::{Code, Context, Diagnostic, Severity, and_list, words};
use crate::model::{ParamKind, StatementKind, params};

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    abbreviated_first(cx, out);
    tables(cx, out);
    compartments(cx, out);
    mu_referencing(cx, out);
    forbidden(cx, out);
}

// record/abbr-after-code

/// `$ABBREVIATED` must come before the abbreviated code of its problem.
fn abbreviated_first(cx: &Context, out: &mut Vec<Diagnostic>) {
    let records = &cx.a.model().records;
    for (i, r) in records.iter().enumerate() {
        if r.canonical_name() != Some("ABBREVIATED") {
            continue;
        }
        let first_code = records[..i]
            .iter()
            .find(|o| o.problem == r.problem && o.catalog.is_some_and(|c| c.abbreviated_code));
        let (Some(code), Some(header)) = (first_code, &r.header) else {
            continue;
        };
        let name = code.canonical_name().unwrap_or("code");
        let mut d = Diagnostic::new(
            Code::RecordAbbrAfterCode,
            Severity::Error,
            header.clone(),
            format!("$ABBREVIATED must come before all abbreviated code, but ${name} comes first."),
        );
        if let Some(h) = &code.header {
            d = d.related(h.clone(), format!("${name} starts here"));
        }
        out.push(d);
    }
}

// table/too-many-records, table/requires-option

fn tables(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    let rules = &catalog::catalog().rules;
    let mut per_problem: Vec<usize> = Vec::new();
    for r in &model.records {
        if r.kind != Some(RecordKind::Table) {
            continue;
        }
        if per_problem.len() <= r.problem {
            per_problem.resize(r.problem + 1, 0);
        }
        per_problem[r.problem] += 1;
        let n = per_problem[r.problem];
        if n > rules.max_tables
            && let Some(header) = &r.header
        {
            out.push(Diagnostic::new(
                Code::TableTooManyRecords,
                Severity::Error,
                header.clone(),
                format!(
                    "This is $TABLE {n} of its problem; NONMEM allows at most {}.",
                    rules.max_tables
                ),
            ));
        }
    }
    conditional_items(cx, out);
}

/// Items such as `CWRES` need conditional estimates of the ETAs from an earlier
/// `$ESTIMATION`. Only the clear case is reported: no `$ESTIMATION` before the table, or
/// only ones that evaluate at the initial estimates with the first-order method.
fn conditional_items(cx: &Context, out: &mut Vec<Diagnostic>) {
    let model = cx.a.model();
    if !cx.single_problem()
        || cx.has_unknown_records()
        || model.bodies.is_empty()
        || ["MSFI", "SIMULATION", "NONPARAMETRIC", "PRIOR"]
            .iter()
            .any(|n| cx.has_record(0, n))
    {
        return;
    }
    let conditional = &catalog::catalog().rules.conditional_items;
    for table in &model.tables {
        let start = model.records[table.record].span.start;
        let earlier: Vec<usize> = model
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == Some(RecordKind::Estimation) && r.span.end <= start)
            .map(|(i, _)| i)
            .collect();
        if earlier.iter().any(|&i| gives_conditional_etas(cx, i)) {
            continue;
        }
        for c in &table.columns {
            if !conditional.contains(&c.text) {
                continue;
            }
            let why = if earlier.is_empty() {
                "no $ESTIMATION comes before this $TABLE"
            } else {
                "the $ESTIMATION before it is first-order with MAXEVAL=0 and no POSTHOC"
            };
            out.push(Diagnostic::new(
                Code::TableRequiresOption,
                Severity::Warning,
                c.span.clone(),
                format!(
                    "{} needs conditional ETA estimates from an earlier $ESTIMATION, but {why}.",
                    c.text
                ),
            ));
        }
    }
}

/// Whether the `$ESTIMATION` at `record` computes conditional ETA estimates: it runs
/// (MAXEVAL is not 0), or uses a conditional method, or asks for POSTHOC. A record that
/// cannot be read counts as one that does.
fn gives_conditional_etas(cx: &Context, record: usize) -> bool {
    let Some(r) = cx.records.get(record) else {
        return true;
    };
    let Some(entry) = catalog::record("ESTIMATION").found() else {
        return true;
    };
    if r.is_damaged() {
        return true;
    }
    let mut maxeval_zero = false;
    let mut first_order = true;
    for item in r.items() {
        if !matches!(item.kind(), ItemKind::Option | ItemKind::Word) {
            continue;
        }
        let Some(key) = item.key() else { continue };
        let Some(option) = entry.option(key.text).found() else {
            continue;
        };
        let value = item.values().first().map(|v| v.text.to_ascii_uppercase());
        match option.name.as_str() {
            "MAXEVALS" => maxeval_zero = value.as_deref() == Some("0"),
            "METHOD" => {
                first_order = value
                    .as_deref()
                    .and_then(|v| option.value(v).found())
                    .is_some_and(|v| v.name == "0");
            }
            "POSTHOC" => return true,
            _ => {}
        }
    }
    !(maxeval_zero && first_order)
}

// compartment/out-of-range, compartment/no-ode

/// The compartments of the model, the output compartment last, when they are certain:
/// from the catalogue for an ADVAN with a fixed structure, else from `$MODEL` when it
/// declares them only by `COMP=`.
fn compartment_count(cx: &Context, advan: &catalog::Advan) -> Option<usize> {
    if !advan.compartments.is_empty() {
        return Some(advan.compartments.len());
    }
    if advan.model_record != Some(Requirement::Required) {
        return None;
    }
    let model = cx.a.model();
    let records: Vec<usize> = model
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.canonical_name() == Some("MODEL"))
        .map(|(i, _)| i)
        .collect();
    let [record] = records.as_slice() else {
        return None;
    };
    // `NCOMPARTMENTS`, `LINK` and the like number compartments another way.
    let text = &cx.text()[model.records[*record].span.clone()];
    let other = words(text).skip(1).any(|w| {
        let w = w.to_ascii_uppercase();
        w.starts_with("NCOMP")
            || w.starts_with("NEQ")
            || w.starts_with("NPAR")
            || w.starts_with("LINK")
    });
    (!other && !model.compartments.is_empty()).then(|| model.compartments.len() + 1)
}

/// Whether compartment rules can be checked at all: one problem, the PREDPP routines of
/// the library, and no text that the analysis cannot see into.
fn compartments_checkable(cx: &Context) -> bool {
    let a = cx.a;
    cx.single_problem()
        && !cx.has_unknown_records()
        && a.lowered()
            .abbreviated()
            .is_none_or(|ab| ab.replaces.is_empty())
        && !user_routines(cx)
}

/// Whether `$SUBROUTINES` names a routine of the user's own, such as `PK=mypk.f90`.
fn user_routines(cx: &Context) -> bool {
    let Some(subs) = catalog::record("SUBROUTINES").found() else {
        return true;
    };
    cx.records
        .iter()
        .filter(|r| r.kind() == Some(RecordKind::Subroutines))
        .flat_map(|r| r.items())
        .any(|item| {
            item.kind() == ItemKind::Option
                && item
                    .key()
                    .and_then(|k| subs.option(k.text).found())
                    .is_some_and(|o| o.value_type == Some(catalog::ValueType::Filename))
        })
}

/// The number of the compartment an index names: a number, or a `$MODEL` name.
fn compartment_index(cx: &Context, call: &crate::model::Call) -> Option<usize> {
    if let Some(n) = call.index {
        return Some(n);
    }
    let label = call.label.as_ref()?;
    cx.a.model()
        .compartments
        .iter()
        .find(|c| c.name.text == label.text)
        .map(|c| c.number)
}

fn compartments(cx: &Context, out: &mut Vec<Diagnostic>) {
    let model = cx.a.model();
    // Checked only with one problem (see `compartments_checkable`).
    let Some((advan_number, _)) = model.routines(0).advan else {
        return;
    };
    let Some(advan) = catalog::advan(advan_number) else {
        return;
    };
    if !compartments_checkable(cx) {
        return;
    }
    let Some(count) = compartment_count(cx, advan) else {
        return;
    };
    let text = cx.text();
    for body in &model.bodies {
        for s in &body.statements {
            let mut uses: Vec<(&str, usize, Range<usize>)> = Vec::new();
            for call in &s.calls {
                if matches!(call.name.text.as_str(), "A" | "DADT")
                    && let Some(n) = compartment_index(cx, call)
                {
                    uses.push((&call.name.text, n, call.span.clone()));
                }
            }
            if s.kind == StatementKind::Assign
                && let (Some(t), Some(n)) = (&s.target, s.target_index)
                && matches!(t.text.as_str(), "A" | "DADT")
            {
                let end = text[t.span.end..]
                    .find(')')
                    .map_or(t.span.end, |i| t.span.end + i + 1);
                uses.push((&t.text, n, t.span.start..end));
            }
            for (name, n, span) in uses {
                let message = if n == 0 || n > count {
                    format!(
                        "{name}({n}) names no compartment: {} has {count}, the last being the output compartment.",
                        if advan.compartments.is_empty() {
                            "this $MODEL".to_string()
                        } else {
                            advan.name.clone()
                        }
                    )
                } else if name == "DADT" && n == count {
                    format!(
                        "DADT({n}) is the output compartment, which has no DADT; PREDPP computes it from the others."
                    )
                } else {
                    continue;
                };
                out.push(Diagnostic::new(
                    Code::CompartmentOutOfRange,
                    Severity::Warning,
                    span,
                    message,
                ));
            }
        }
    }
    no_ode(cx, advan, count, out);
}

/// A general nonlinear ADVAN needs `$DES` to give the derivative of every `$MODEL`
/// compartment.
fn no_ode(cx: &Context, advan: &catalog::Advan, count: usize, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    if advan.des_record != Some(Requirement::Required)
        || !advan.compartments.is_empty()
        || model
            .compartments
            .iter()
            .any(|c| c.attributes.iter().any(|x| x.starts_with("EQUI")))
    {
        return;
    }
    let des: Vec<usize> = (0..model.bodies.len())
        .filter(|&b| model.bodies[b].kind == RecordKind::Des)
        .collect();
    let [des] = des.as_slice() else { return };
    let body = &model.bodies[*des];
    if a.flow().opaque_at_exit(*des) {
        return;
    }
    let mut given = BTreeSet::new();
    for s in &body.statements {
        if s.kind == StatementKind::Assign
            && let Some(t) = &s.target
            && t.text == "DADT"
        {
            // `DADT(I) = ...` gives a derivative the analysis cannot number.
            match s.target_index {
                Some(n) => given.insert(n),
                None => return,
            };
        }
    }
    let Some(header) = model.records[body.record].header.clone() else {
        return;
    };
    if given.is_empty() {
        out.push(Diagnostic::new(
            Code::CompartmentNoOde,
            Severity::Error,
            header,
            "$DES assigns no DADT(n); it must give at least one derivative.",
        ));
        return;
    }
    for c in &model.compartments {
        if c.number >= count || given.contains(&c.number) {
            continue;
        }
        out.push(
            Diagnostic::new(
                Code::CompartmentNoOde,
                Severity::Warning,
                c.name.span.clone(),
                format!(
                    "$DES assigns no DADT({}) for compartment {} ({}).",
                    c.number, c.number, c.name.text
                ),
            )
            .related(header.clone(), "$DES"),
        );
    }
}

// mu/mismatched-eta

/// An added term of a sum: `MU_n` or `ETA(n)`.
struct Addend {
    shown: String,
    span: Range<usize>,
    number: Option<usize>,
}

/// The terms of one chain of `+` and `-`, each with whether it is added.
fn terms<'p>(e: &Expr<'p>, added: bool, out: &mut Vec<(Expr<'p>, bool)>) {
    if let Expr::Binary(b) = e
        && let Some(op) = b.op()
        && matches!(op.text, "+" | "-")
        && let (Some(l), Some(r)) = (b.lhs(), b.rhs())
    {
        terms(&l, added, out);
        terms(&r, if op.text == "-" { !added } else { added }, out);
        return;
    }
    out.push((e.clone(), added));
}

/// Every sum in an expression, at any depth.
fn sums<'p>(e: &Expr<'p>, out: &mut Vec<Vec<(Expr<'p>, bool)>>) {
    let is_sum =
        matches!(e, Expr::Binary(b) if b.op().is_some_and(|o| matches!(o.text, "+" | "-")));
    if is_sum {
        let mut chain = Vec::new();
        terms(e, true, &mut chain);
        for (t, _) in &chain {
            sums(t, out);
        }
        out.push(chain);
        return;
    }
    match e {
        Expr::Binary(b) => {
            for side in [b.lhs(), b.rhs()].into_iter().flatten() {
                sums(&side, out);
            }
        }
        Expr::Unary(u) => {
            if let Some(o) = u.operand() {
                sums(&o, out);
            }
        }
        Expr::Paren(p) => {
            if let Some(i) = p.inner() {
                sums(&i, out);
            }
        }
        Expr::Call(c) => {
            for arg in c.args() {
                sums(&arg, out);
            }
        }
        _ => {}
    }
}

/// Every assignment of abbreviated code, with its value, by the span of its target.
fn assignments<'p>(stmts: impl Iterator<Item = Stmt<'p>>, out: &mut Vec<(Range<usize>, Expr<'p>)>) {
    for s in stmts {
        match s {
            Stmt::Assign(a) => {
                if let (Some(t), Some(v)) = (a.target(), a.value()) {
                    out.push((t.span.clone(), v));
                }
            }
            Stmt::If(i) => {
                assignments(i.then_branch(), out);
                assignments(i.else_branch(), out);
            }
            Stmt::DoWhile(d) => assignments(d.body(), out),
            _ => {}
        }
    }
}

/// MU referencing pairs `MU_n` with `ETA(n)`. Reported on `ETA(m)` when a sum adds
/// `MU_n` and `ETA(m)` as direct terms, and adds neither `MU_m` nor `ETA(n)`.
///
/// Withheld where `ETA(n)` may reach the value another way: elsewhere in the statement,
/// through a variable it reads, or later, in a statement that reads what this one
/// assigns. Also withheld for a subtracted term, for terms inside parentheses or
/// products, and for any index that does not resolve to a number.
fn mu_referencing(cx: &Context, out: &mut Vec<Diagnostic>) {
    let a = cx.a;
    let model = a.model();
    if !cx.single_problem()
        || a.lowered()
            .abbreviated()
            .is_some_and(|ab| !ab.replaces.is_empty())
    {
        return;
    }
    let etas_known = matches!(
        params::matrix(a.lowered(), ParamKind::Eta),
        nonmem_parser::syntax::Params::Known(_)
    );
    let mu_number = |suffix: &str| -> Option<usize> {
        if suffix.bytes().all(|b| b.is_ascii_digit()) {
            return suffix.parse().ok().filter(|n| *n > 0);
        }
        if !etas_known {
            return None;
        }
        params::by_label(a.lowered(), ParamKind::Eta, suffix)
    };
    for (i, r) in cx.records.iter().enumerate() {
        let Some((b, body)) = model.body_of(i) else {
            continue;
        };
        let Some(code) = r.code() else { continue };
        let mut assigned = Vec::new();
        assignments(code.statements(), &mut assigned);
        for (target_span, value) in assigned {
            let Some((s, stmt)) = body.statements.iter().enumerate().find(|(_, st)| {
                st.kind == StatementKind::Assign
                    && st.target.as_ref().is_some_and(|t| t.span == target_span)
            }) else {
                continue;
            };
            if !stmt.reads.iter().any(|r| r.text.starts_with("MU_")) {
                continue;
            }
            let mut found = Vec::new();
            sums(&value, &mut found);
            for chain in found {
                let mut mus = Vec::new();
                let mut etas = Vec::new();
                for (term, added) in chain {
                    if !added {
                        continue;
                    }
                    match term {
                        Expr::Name(t) => {
                            let upper = t.text.to_ascii_uppercase();
                            if let Some(suffix) =
                                upper.strip_prefix("MU_").filter(|x| !x.is_empty())
                            {
                                mus.push(Addend {
                                    number: mu_number(suffix),
                                    shown: upper.clone(),
                                    span: t.span.clone(),
                                });
                            }
                        }
                        Expr::Call(_) => {
                            let span = term.span();
                            if let Some(p) = model
                                .parameters
                                .refs
                                .iter()
                                .find(|p| p.kind == ParamKind::Eta && p.span == span)
                            {
                                etas.push(Addend {
                                    shown: a.text()[span.clone()].to_ascii_uppercase(),
                                    span,
                                    number: p.index.number(),
                                });
                            }
                        }
                        _ => {}
                    }
                }
                mismatches(cx, b, s, &mus, &etas, out);
            }
        }
    }
}

fn mismatches(
    cx: &Context,
    b: usize,
    s: usize,
    mus: &[Addend],
    etas: &[Addend],
    out: &mut Vec<Diagnostic>,
) {
    let model = cx.a.model();
    let stmt = &model.bodies[b].statements[s];
    let pairs = |m: &Addend, e: &Addend| m.number.is_some() && m.number == e.number;
    let lone_etas: Vec<&Addend> = etas
        .iter()
        .filter(|e| !mus.iter().any(|m| pairs(m, e)))
        .collect();
    let mut lone_mus: Vec<&Addend> = mus
        .iter()
        .filter(|m| !etas.iter().any(|e| pairs(m, e)))
        .collect();
    if lone_etas.is_empty()
        || lone_mus.is_empty()
        || lone_etas
            .iter()
            .chain(&lone_mus)
            .any(|x| x.number.is_none())
    {
        return;
    }
    // ETAs that reach the statement another way.
    let mut elsewhere: BTreeSet<Option<usize>> = model
        .parameters
        .refs
        .iter()
        .filter(|p| {
            p.body == b
                && p.statement == s
                && p.kind == ParamKind::Eta
                && !etas.iter().any(|e| e.span == p.span)
        })
        .map(|p| p.index.number())
        .collect();
    for read in &stmt.reads {
        if read.text.starts_with("MU_") {
            continue;
        }
        elsewhere.extend(etas_assigned_to(cx, &read.text));
    }
    if elsewhere.contains(&None) {
        return;
    }
    lone_mus.retain(|m| !elsewhere.contains(&m.number));
    if let Some(target) = &stmt.target {
        lone_mus.retain(|m| !joined_later(cx, &target.text, m.number));
    }
    if lone_mus.is_empty() {
        return;
    }
    let shown: Vec<String> = lone_mus.iter().map(|m| m.shown.clone()).collect();
    let rule: Vec<String> = lone_mus
        .iter()
        .map(|m| format!("{} with ETA({})", m.shown, m.number.unwrap_or(0)))
        .collect();
    for e in lone_etas {
        let mut d = Diagnostic::new(
            Code::MuMismatchedEta,
            Severity::Warning,
            e.span.clone(),
            format!(
                "{} {} added to {}; MU referencing pairs {}.",
                and_list(&shown),
                if shown.len() == 1 { "is" } else { "are" },
                e.shown,
                and_list(&rule)
            ),
        );
        for m in &lone_mus {
            d = d.related(m.span.clone(), format!("{} is added here", m.shown));
        }
        out.push(d);
    }
}

/// The ETAs that assignments of `name` use directly, `None` for one whose number is not
/// known.
fn etas_assigned_to(cx: &Context, name: &str) -> Vec<Option<usize>> {
    let model = cx.a.model();
    let mut out = Vec::new();
    for (b, body) in model.bodies.iter().enumerate() {
        for (s, stmt) in body.statements.iter().enumerate() {
            if stmt.target.as_ref().is_some_and(|t| t.text == name) {
                out.extend(
                    model
                        .parameters
                        .refs
                        .iter()
                        .filter(|p| p.body == b && p.statement == s && p.kind == ParamKind::Eta)
                        .map(|p| p.index.number()),
                );
            }
        }
    }
    out
}

/// Whether `ETA(n)` joins `target` later: some statement that reads `target`, directly
/// or through the variables it feeds, uses `ETA(n)` or an ETA whose number is not known.
fn joined_later(cx: &Context, target: &str, n: Option<usize>) -> bool {
    let model = cx.a.model();
    let mut chain: BTreeSet<String> = BTreeSet::new();
    let mut stack = vec![target.to_string()];
    while let Some(name) = stack.pop() {
        if !chain.insert(name.clone()) {
            continue;
        }
        for body in &model.bodies {
            for st in &body.statements {
                if st.reads.iter().any(|r| r.text == name)
                    && let Some(t) = &st.target
                {
                    stack.push(t.text.clone());
                }
            }
        }
    }
    model.parameters.refs.iter().any(|p| {
        let st = &model.bodies[p.body].statements[p.statement];
        p.kind == ParamKind::Eta
            && st.reads.iter().any(|r| chain.contains(&r.text))
            && (p.index.number().is_none() || p.index.number() == n)
    })
}

// semantic/forbidden-name

fn forbidden(cx: &Context, out: &mut Vec<Diagnostic>) {
    let model = cx.a.model();
    let text = cx.text();
    for body in &model.bodies {
        let record = body.kind.name();
        let Some(rule) = catalog::catalog()
            .rules
            .forbidden
            .iter()
            .find(|f| f.record == record)
        else {
            continue;
        };
        let has = |list: &[String], name: &str| list.iter().any(|n| n == name);
        for s in &body.statements {
            if matches!(s.kind, StatementKind::Verbatim | StatementKind::Damaged) {
                continue;
            }
            let mut hits: Vec<(Range<usize>, String)> = Vec::new();
            if let Some(t) = &s.target {
                let indexed = text[t.span.end..].trim_start().starts_with('(');
                if (indexed && has(&rule.indexed, &t.text))
                    || (!indexed && has(&rule.names, &t.text))
                {
                    let shown = if indexed {
                        format!("{}(n)", t.text)
                    } else {
                        t.text.clone()
                    };
                    hits.push((t.span.clone(), shown));
                }
            }
            for r in &s.reads {
                if has(&rule.names, &r.text) {
                    hits.push((r.span.clone(), r.text.clone()));
                }
            }
            for c in &s.calls {
                if has(&rule.indexed, &c.name.text) || has(&rule.parameters, &c.name.text) {
                    hits.push((c.name.span.clone(), format!("{}(n)", c.name.text)));
                }
            }
            for (span, shown) in hits {
                out.push(Diagnostic::new(
                    Code::SemanticForbiddenName,
                    Severity::Error,
                    span,
                    format!("{shown} may not be used in ${record}."),
                ));
            }
        }
    }
}
