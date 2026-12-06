//! Hover: what the word under the cursor is, in compact markdown.
//!
//! What the control stream itself says about a name (a parameter's value, where a variable
//! is assigned, a column's position) wins over what the catalogue says about the word.

use std::fmt::Write;
use std::ops::Range;

use nonmem_catalog::{
    Advan, Cite, Function, OptionKind, OptionValue, Record, RecordOption, Resolved, TableItem,
    Variable,
};
use nonmem_parser::syntax::{MatrixSource, ThetaSource};

use super::cursor::{self, Place, Site, line_of};
use crate::Analysis;
use crate::model::params::{self, ParamKind};
use crate::model::{ParamRef, RecordInfo};
use crate::symbols::{DefSite, Symbol, SymbolKind};

/// A hover: the range it describes and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    pub range: Range<usize>,
    pub markdown: String,
}

/// What the word at `offset` is. `None` in comments and strings, and on words nothing is
/// known about.
pub fn hover(a: &Analysis, offset: usize) -> Option<Hover> {
    let site = cursor::site(a, offset)?;
    let (index, record) = site.record?;
    match site.place {
        Place::RecordName(_) | Place::Header => {
            let header = record.header.clone()?;
            let markdown = record_doc(record.catalog?, record.name.as_deref());
            Some(Hover {
                range: header,
                markdown,
            })
        }
        Place::Code => code(a, &site, record),
        Place::Items => items(a, &site, index, record),
        Place::Outside => None,
    }
}

fn code(a: &Analysis, site: &Site, record: &RecordInfo) -> Option<Hover> {
    let text = a.text();
    if let Some(r) = a.model().parameters.at(site.offset)
        && let Some(markdown) = param_use(a, r)
    {
        return Some(Hover {
            range: r.span.clone(),
            markdown,
        });
    }
    if site.word.is_empty() || !text.as_bytes()[site.word.start].is_ascii_alphabetic() {
        return None;
    }
    let word = site.word_text(text);
    let hover = |markdown: String| {
        Some(Hover {
            range: site.word.clone(),
            markdown,
        })
    };
    if let Some(sym) = a.symbols().get(site.problem(), &word)
        && let Some(markdown) = entity(a, sym)
    {
        return hover(markdown);
    }
    let called = text[site.word.end..]
        .trim_start_matches([' ', '\t'])
        .starts_with('(');
    if called && let Some(f) = nonmem_catalog::function(&word) {
        return hover(function_doc(f));
    }
    let reserved =
        nonmem_catalog::reserved(&word).or_else(|| nonmem_catalog::reserved(&format!("{word}(1)")));
    if let Some(v) = reserved {
        let mut out = reserved_doc(v);
        if record.canonical_name() == Some("PK")
            && let Some(note) = required_note(a, site.problem(), &word)
        {
            out = format!("{note}\n\n{out}");
        }
        return hover(out);
    }
    None
}

/// A word in a record that is not code.
fn items(a: &Analysis, site: &Site, index: usize, record: &RecordInfo) -> Option<Hover> {
    let text = a.text();
    if site.word.is_empty() {
        return None;
    }
    let word = site.word_text(text);
    let hover = |markdown: String| {
        Some(Hover {
            range: site.word.clone(),
            markdown,
        })
    };
    let within = |span: &Range<usize>| span.start <= site.offset && site.offset <= span.end;
    // A column of `$INPUT` or a compartment of `$MODEL`, where it is defined.
    if let Some(sym) = a.symbols().get(site.problem(), &word)
        && sym.defs.iter().any(|d| {
            within(&d.span) && matches!(d.site, DefSite::Input { .. } | DefSite::Compartment { .. })
        })
    {
        let mut out = entity(a, sym)?;
        if let Some(item) = record.catalog.and_then(|c| c.data_item(&word)) {
            write!(out, "\n\n{}\n\n{}", item.description, cite(&item.cite)).ok();
        }
        return hover(out);
    }
    // An item of `$TABLE`: a name of the control stream, else one NONMEM computes.
    let table = a.model().tables.iter().find(|t| t.record == index);
    if let Some(t) = table
        && t.columns.iter().any(|c| within(&c.span))
    {
        if let Some(sym) = a.symbols().get(site.problem(), &word)
            && matches!(sym.kind(), SymbolKind::Variable | SymbolKind::Input)
        {
            return hover(entity(a, sym)?);
        }
        return hover(table_item_doc(nonmem_catalog::table_item(&word)?));
    }
    let catalog = record.catalog?;
    let floor = record
        .header
        .as_ref()
        .map_or(record.region.start, |h| h.end);
    let option = cursor::option_before(text, site.word.start, floor);
    if catalog.name == "SUBROUTINES"
        && let Some(markdown) = routine(
            a,
            site.problem(),
            &word,
            option.clone().map(|o| text[o].to_ascii_uppercase()),
        )
    {
        return hover(markdown);
    }
    match option {
        Some(o) => {
            let option = catalog.option(&text[o]).found()?;
            let value = option.value(&word);
            hover(value_doc(catalog, option, value.found()?, Some(&word)))
        }
        None => {
            let resolved = catalog.option(&word);
            hover(option_doc(catalog, resolved.found()?, Some(&word)))
        }
    }
}

/// `ADVANn` or `TRANSn` in `$SUBROUTINES`, bare or as the value of `ADVAN=` or `TRANS=`.
fn routine(a: &Analysis, problem: usize, word: &str, option: Option<String>) -> Option<String> {
    let name = match option.as_deref() {
        Some(o @ ("ADVAN" | "TRANS")) if word.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{o}{word}")
        }
        _ => word.to_string(),
    };
    let routines = a.model().routines(problem);
    if let Some(n) = name.strip_prefix("ADVAN").and_then(|n| n.parse().ok()) {
        let trans = routines.trans.as_ref().map(|t| format!("TRANS{}", t.0));
        return Some(advan_doc(nonmem_catalog::advan(n)?, trans.as_deref()));
    }
    if name.starts_with("TRANS") {
        let advan = routines
            .advan
            .as_ref()
            .and_then(|(n, _)| nonmem_catalog::advan(*n));
        return trans_doc(&name, advan);
    }
    None
}

/// A use of `THETA`, `ETA` or `EPS` whose declaration is known.
fn param_use(a: &Analysis, r: &ParamRef) -> Option<String> {
    if r.problem != 0 {
        return None;
    }
    parameter_doc(a, r.kind, r.index.number()?)
}

/// The declaration of `THETA(n)`, `ETA(n)` or `EPS(n)`: its value, bounds, FIX, BLOCK,
/// label and comment. `None` unless the lowering numbers it with certainty.
pub(crate) fn parameter_doc(a: &Analysis, kind: ParamKind, n: usize) -> Option<String> {
    let text = a.text();
    let lowered = a.lowered();
    let mut out = format!("**{}({n})**", kind.name());
    let (facts, label, comment, decl) = match kind {
        ParamKind::Theta => {
            let t = params::thetas(lowered)
                .known()
                .iter()
                .find(|t| t.number == n)?;
            let p = &t.parameter;
            let num = |v: f64| format!("{v}");
            let mut facts = Vec::new();
            match &t.source {
                // In the order NONMEM writes them: `(low, init, up)`.
                ThetaSource::Explicit {
                    init, lower, upper, ..
                } => {
                    if let Some(l) = lower {
                        facts.push(format!("lower bound `{}`", &text[l.clone()]));
                    }
                    facts.push(format!("initial estimate `{}`", &text[init.clone()]));
                    if let Some(u) = upper {
                        facts.push(format!("upper bound `{}`", &text[u.clone()]));
                    }
                }
                ThetaSource::Repeated { of, .. } => {
                    facts.push(format!("initial estimate `{}`", num(p.init)));
                    facts.push(format!("a copy of THETA({of})"));
                }
                _ => facts.push(format!("initial estimate `{}`", num(p.init))),
            }
            if p.fixed {
                facts.push("FIX".into());
            }
            (facts, p.name.clone(), p.comment.clone(), t.source.decl())
        }
        ParamKind::Eta | ParamKind::Eps => {
            let entries = params::matrix(lowered, kind).known();
            let e = params::effects(lowered, kind)
                .find(|e| e.number == n)?
                .entry;
            let matrix = kind.record();
            let mut facts = Vec::new();
            match &e.source {
                MatrixSource::Explicit { value, .. } => {
                    facts.push(format!("{matrix}({n},{n}) `{}`", &text[value.clone()]));
                }
                _ => facts.push(format!("{matrix}({n},{n}) `{}`", e.parameter.value)),
            }
            // A block lists every element below its diagonal, so its rows are the run of
            // rows linked by the element just below the diagonal.
            let below = |r: usize| entries.iter().any(|x| x.row == r + 1 && x.col == r);
            let (mut lo, mut hi) = (n, n);
            while lo > 1 && below(lo - 1) {
                lo -= 1;
            }
            while below(hi) {
                hi += 1;
            }
            if hi > lo {
                facts.push(format!("in BLOCK({}) of rows {lo} to {hi}", hi - lo + 1));
            }
            if let MatrixSource::Same { .. } = e.source {
                facts.push("SAME as the block before".into());
            }
            let fixed = e.block_fixed || written_fix(a, &e.source.decl());
            if fixed {
                facts.push("FIX".into());
            }
            (
                facts,
                e.parameter.name.clone(),
                e.parameter.comment.clone(),
                e.source.decl(),
            )
        }
    };
    if let Some(l) = &label {
        write!(out, " {l}").ok();
    }
    write!(out, "\n\n{}.", capitalise(&facts.join(", "))).ok();
    let comment = comment
        .map(|c| c.trim().trim_start_matches(';').trim().to_string())
        .filter(|c| !c.is_empty() && Some(c) != label.as_ref());
    if let Some(c) = comment {
        write!(out, "\n\n_{c}_").ok();
    }
    write!(out, "\n\nDeclared on line {}.", line_of(a, decl.start)).ok();
    Some(out)
}

/// Whether `FIX` is written in a declaration, such as `0.1 FIX` in a list of diagonal
/// elements, which the lowering marks only on whole blocks.
fn written_fix(a: &Analysis, decl: &Range<usize>) -> bool {
    a.text().get(decl.clone()).is_some_and(|d| {
        d.to_ascii_uppercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "FIX" || w == "FIXED")
    })
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What a name of the control stream is: a variable and where it is assigned, a column of
/// `$INPUT` and its position, or a compartment of `$MODEL`.
fn entity(a: &Analysis, sym: &Symbol) -> Option<String> {
    let m = a.model();
    let mut out = format!("**{}**", sym.name);
    match sym.kind() {
        SymbolKind::Variable => {
            out.push_str(" · variable");
            let sites: Vec<String> = sym
                .defs
                .iter()
                .filter_map(|d| match d.site {
                    DefSite::Code { body, statement } => {
                        let b = m.bodies.get(body)?;
                        let s = b.statements.get(statement)?;
                        let record = m.records.get(b.record)?.canonical_name().unwrap_or("?");
                        let mut site = format!("line {} (`${record}`", line_of(a, d.span.start));
                        if s.conditional {
                            site.push_str(", conditional");
                        }
                        site.push(')');
                        Some(site)
                    }
                    _ => None,
                })
                .collect();
            const SHOWN: usize = 6;
            write!(
                out,
                "\n\nAssigned on {}",
                sites[..sites.len().min(SHOWN)].join(", ")
            )
            .ok();
            if sites.len() > SHOWN {
                write!(out, " and {} more", sites.len() - SHOWN).ok();
            }
            out.push('.');
            if let Some(note) = required_note(a, sym.problem, &sym.name) {
                write!(out, "\n\n{note}").ok();
            }
            if let Some(v) = sym.reserved {
                write!(out, "\n\nPREDPP: {}", v.description).ok();
            }
        }
        SymbolKind::Input => {
            let column = sym.defs.iter().find_map(|d| match d.site {
                DefSite::Input { column } => Some(column),
                _ => None,
            })?;
            let total = a.lowered().input_columns().known().len();
            write!(out, " · `$INPUT` column {column} of {total}").ok();
        }
        SymbolKind::Compartment => {
            let number = sym.defs.iter().find_map(|d| match d.site {
                DefSite::Compartment { number } => Some(number),
                _ => None,
            })?;
            write!(out, " · compartment {number} of `$MODEL`").ok();
        }
        SymbolKind::Reserved | SymbolKind::TableItem | SymbolKind::Unknown => return None,
    }
    Some(out)
}

/// For a parameter the chosen ADVAN and TRANS require: which, and what it is.
fn required_note(a: &Analysis, problem: usize, name: &str) -> Option<String> {
    let (advan, trans) = chosen_trans(a, problem)?;
    let p = trans.required.iter().find(|p| p.name == name)?;
    Some(format!(
        "Required by ADVAN{} {}: {}",
        advan.number, trans.name, p.description
    ))
}

/// The ADVAN of a problem's `$SUBROUTINES` and its TRANS: the one named, else its default.
pub(crate) fn chosen_trans(
    a: &Analysis,
    problem: usize,
) -> Option<(&'static Advan, &'static nonmem_catalog::AdvanTrans)> {
    let r = a.model().routines(problem);
    let advan = nonmem_catalog::advan(r.advan.as_ref()?.0)?;
    let trans = match &r.trans {
        Some((n, _)) => advan.trans(&format!("TRANS{n}"))?,
        None => advan.default_trans()?,
    };
    Some((advan, trans))
}

/// A citation, with the guide's title when the catalogue knows it.
pub(crate) fn cite(c: &Cite) -> String {
    match nonmem_catalog::catalog().sources.get(&c.source) {
        Some(s) => format!("_{} ({}), {}_", s.title, s.version, c.at),
        None => format!("_{}, {}_", c.source, c.at),
    }
}

/// How a written word relates to the name it resolves to.
fn written_as<T>(word: Option<&str>, name: &str, resolved: Resolved<'_, T>) -> String {
    let Some(word) = word.filter(|w| !w.eq_ignore_ascii_case(name)) else {
        return String::new();
    };
    match resolved {
        Resolved::Alias(_) => format!(" `{word}` is another name for it."),
        Resolved::Abbreviation(_) => format!(" `{word}` abbreviates it."),
        _ => String::new(),
    }
}

/// A record: its canonical name, description and citation. `written` is the name as
/// written, without the `$`.
pub(crate) fn record_doc(r: &Record, written: Option<&str>) -> String {
    let note = written
        .map(|w| written_as(Some(w), &r.name, nonmem_catalog::record(w)))
        .unwrap_or_default();
    format!(
        "**${}**{note}\n\n{}\n\n{}",
        r.name,
        r.description,
        cite(&r.cite)
    )
}

fn option_form(o: &RecordOption) -> String {
    match o.kind {
        OptionKind::Flag => "flag".into(),
        OptionKind::Value => format!("`{}=value`", o.name),
        OptionKind::List => format!("`{}(list)`", o.name),
        OptionKind::FlagOrValue => format!("flag or `{}=value`", o.name),
    }
}

/// An option of a record: how it is written, its default, its documented values and its
/// citation.
pub(crate) fn option_doc(record: &Record, o: &RecordOption, written: Option<&str>) -> String {
    let mut out = format!(
        "**{}** · `${}` option, {}",
        o.name,
        record.name,
        option_form(o)
    );
    if let Some(d) = &o.default {
        write!(out, ", default `{d}`").ok();
    }
    out.push('.');
    out.push_str(&written_as(
        written,
        &o.name,
        record.option(written.unwrap_or("")),
    ));
    write!(out, "\n\n{}", o.description).ok();
    if !o.values.is_empty() {
        let label = |v: &OptionValue| {
            if v.aliases.is_empty() {
                format!("`{}`", v.name)
            } else {
                format!("`{}` ({})", v.name, v.aliases.join(", "))
            }
        };
        if o.values.len() <= 8 {
            out.push_str("\n\nValues:");
            for v in &o.values {
                write!(out, "\n- {}", label(v)).ok();
                if let Some(d) = &v.description {
                    write!(out, ": {d}").ok();
                }
            }
        } else {
            let all: Vec<String> = o.values.iter().map(label).collect();
            write!(out, "\n\nValues: {}.", all.join(", ")).ok();
        }
    }
    write!(out, "\n\n{}", cite(&o.cite)).ok();
    out
}

/// A documented value of an option.
pub(crate) fn value_doc(
    record: &Record,
    o: &RecordOption,
    v: &OptionValue,
    written: Option<&str>,
) -> String {
    let mut out = format!(
        "**{}={}** · value of the `${}` option {}.",
        o.name, v.name, record.name, o.name
    );
    out.push_str(&written_as(
        written,
        &v.name,
        o.value(written.unwrap_or("")),
    ));
    if let Some(d) = &v.description {
        write!(out, "\n\n{d}").ok();
    }
    write!(out, "\n\n{}", cite(&v.cite)).ok();
    out
}

/// A function's signature, such as `MAX(a, b, ...)`, and the range of each parameter in it.
pub(crate) fn signature(f: &Function) -> (String, Vec<Range<usize>>) {
    let mut label = format!("{}(", f.name);
    let mut ranges = Vec::new();
    for (i, arg) in f.arguments.iter().enumerate() {
        if i > 0 {
            label.push_str(", ");
        }
        ranges.push(label.len()..label.len() + arg.len());
        label.push_str(arg);
    }
    label.push(')');
    (label, ranges)
}

/// What a function does and returns, with its citation, without its signature.
pub(crate) fn function_about(f: &Function) -> String {
    let mut out = f.description.clone();
    if let Some(r) = &f.returns {
        write!(out, " Returns {r}.").ok();
    }
    if let Some(v) = &f.min_version {
        write!(out, " Since NONMEM {v}.").ok();
    }
    write!(out, "\n\n{}", cite(&f.cite)).ok();
    out
}

/// A function: its signature, what it does and returns, and its citation.
pub(crate) fn function_doc(f: &Function) -> String {
    format!("**{}**\n\n{}", signature(f).0, function_about(f))
}

/// `ADVANn`: the model, its compartments, and the parameters its TRANS requires. `trans`
/// names the TRANS chosen, if any; otherwise the default one is described.
pub(crate) fn advan_doc(advan: &Advan, trans: Option<&str>) -> String {
    let mut out = format!(
        "**{}** · PREDPP model routine\n\n{}",
        advan.name, advan.description
    );
    if advan.compartments.is_empty() {
        out.push_str("\n\nCompartments: those of `$MODEL`.");
    } else {
        let all: Vec<String> = advan
            .compartments
            .iter()
            .map(|c| format!("{} {}", c.number, c.name))
            .collect();
        write!(out, "\n\nCompartments: {}.", all.join(", ")).ok();
    }
    let chosen = trans.and_then(|t| advan.trans(t)).or(advan.default_trans());
    if let Some(t) = chosen {
        let names: Vec<&str> = t.required.iter().map(|p| p.name.as_str()).collect();
        if !names.is_empty() {
            let which = if t.default && trans.is_none() {
                " (the default)"
            } else {
                ""
            };
            write!(
                out,
                "\n\nRequired with {}{which}: {}.",
                t.name,
                names.join(", ")
            )
            .ok();
        }
    }
    write!(out, "\n\n{}", cite(&advan.cite)).ok();
    out
}

/// `TRANSn`: what it is and, with an ADVAN, the parameters `$PK` must assign.
pub(crate) fn trans_doc(name: &str, advan: Option<&Advan>) -> Option<String> {
    let t = nonmem_catalog::trans(name)?;
    let mut out = format!("**{}** · PREDPP translator\n\n{}", t.name, t.description);
    let mut cited = &t.cite;
    if let Some(advan) = advan {
        match advan.trans(name) {
            Some(pair) => {
                if pair.required.is_empty() {
                    write!(out, "\n\nWith {} it requires no parameter.", advan.name).ok();
                } else {
                    write!(out, "\n\nWith {}, `$PK` must assign:", advan.name).ok();
                    for p in &pair.required {
                        write!(out, "\n- `{}`: {}", p.name, p.description).ok();
                    }
                }
                cited = &pair.cite;
            }
            None => {
                let listed: Vec<&str> = advan.trans.iter().map(|t| t.name.as_str()).collect();
                write!(
                    out,
                    "\n\n{} does not take {}; it takes {}.",
                    advan.name,
                    t.name,
                    listed.join(", ")
                )
                .ok();
            }
        }
    }
    write!(out, "\n\n{}", cite(cited)).ok();
    Some(out)
}

/// A name PREDPP reserves, or a compartment parameter.
pub(crate) fn reserved_doc(v: &Variable) -> String {
    let mut out = format!("**{}** · PREDPP name\n\n{}", v.name, v.description);
    if let Some(d) = &v.default {
        write!(out, " Default `{d}`.").ok();
    }
    write!(out, "\n\n{}", cite(&v.cite)).ok();
    out
}

/// An item `$TABLE` can write that NONMEM computes.
pub(crate) fn table_item_doc(t: &TableItem) -> String {
    let mut out = format!(
        "**{}** · `$TABLE` item ({})\n\n{}",
        t.name, t.category, t.description
    );
    if let Some(n) = &t.requires_note {
        write!(out, "\n\n{n}").ok();
    }
    write!(out, "\n\n{}", cite(&t.cite)).ok();
    out
}
