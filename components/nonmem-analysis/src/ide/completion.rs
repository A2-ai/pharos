//! Completion: what can be written at the cursor.
//!
//! Every item replaces the word being typed. The client filters by what is typed, so the
//! items are not filtered here; `sort_text` puts the likeliest first.

use std::collections::HashSet;
use std::ops::Range;

use nonmem_catalog::Variable;
use nonmem_parser::syntax::RecordKind;

use super::cursor::{self, Place, Site, line_of};
use super::hover;
use crate::Analysis;
use crate::model::RecordInfo;
use crate::model::params::{self, ParamKind};
use crate::symbols::{self, DefSite};

/// What an item is, for the client's icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Record,
    Option,
    Value,
    Function,
    Variable,
    Parameter,
    Reserved,
    Column,
    Compartment,
    Routine,
    Keyword,
}

/// One completion item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    /// Markdown.
    pub documentation: Option<String>,
    /// The text to insert. `None` inserts the label.
    pub insert_text: Option<String>,
    /// The range the item replaces: the word being typed.
    pub replace: Range<usize>,
    pub sort_text: Option<String>,
}

/// What can be written at `offset`. Empty in comments and quoted strings.
pub fn completion(a: &Analysis, offset: usize) -> Vec<CompletionItem> {
    let Some(site) = cursor::site(a, offset) else {
        return Vec::new();
    };
    let mut out = Items::new(site.word.clone());
    match (&site.place, site.record) {
        (Place::RecordName(range), _) => {
            out.replace = range.clone();
            record_names(&mut out);
        }
        (Place::Code, Some((index, record))) => code(a, &site, index, record, &mut out),
        (Place::Items, Some((index, record))) => items(a, &site, index, record, &mut out),
        _ => {}
    }
    out.items
}

/// The items gathered so far. The first item with a label wins.
struct Items {
    replace: Range<usize>,
    items: Vec<CompletionItem>,
    seen: HashSet<String>,
}

impl Items {
    fn new(replace: Range<usize>) -> Items {
        Items {
            replace,
            items: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn push(
        &mut self,
        label: impl Into<String>,
        kind: CompletionKind,
        detail: Option<String>,
        documentation: Option<String>,
        sort: String,
    ) {
        let label = label.into();
        if label.is_empty() || !self.seen.insert(label.to_ascii_uppercase()) {
            return;
        }
        self.items.push(CompletionItem {
            sort_text: Some(format!("{sort}{label}")),
            label,
            kind,
            detail,
            documentation,
            insert_text: None,
            replace: self.replace.clone(),
        });
    }
}

/// Sort groups, likeliest first.
mod rank {
    /// Names the record must assign and does not yet.
    pub const NEEDED: &str = "0";
    /// Names the control stream defines.
    pub const DEFINED: &str = "1";
    /// Names PREDPP gives a meaning.
    pub const PREDPP: &str = "2";
    pub const FUNCTION: &str = "3";
}

fn record_names(out: &mut Items) {
    for r in &nonmem_catalog::catalog().records {
        out.push(
            format!("${}", r.name),
            CompletionKind::Record,
            Some(r.description.clone()),
            Some(hover::record_doc(r, None)),
            String::new(),
        );
    }
}

/// A record that is not code: its options, or after `NAME=` the option's values.
fn items(a: &Analysis, site: &Site, index: usize, record: &RecordInfo, out: &mut Items) {
    let text = a.text();
    let Some(catalog) = record.catalog else {
        return;
    };
    let floor = record
        .header
        .as_ref()
        .map_or(record.region.start, |h| h.end);
    if let Some(name) = cursor::option_before(text, site.word.start, floor) {
        let Some(option) = catalog.option(&text[name]).found() else {
            return;
        };
        for (i, v) in option.values.iter().enumerate() {
            out.push(
                v.name.clone(),
                CompletionKind::Value,
                v.description.clone(),
                Some(hover::value_doc(catalog, option, v, None)),
                format!("{i:03}"),
            );
        }
        return;
    }
    match catalog.name.as_str() {
        "SUBROUTINES" => routines(a, site, out),
        "INPUT" => header_columns(a, site, index, out),
        _ => {}
    }
    for o in &catalog.options {
        // `$SUBROUTINES` offers its routines by name instead.
        if catalog.name == "SUBROUTINES" && matches!(o.name.as_str(), "ADVAN" | "TRANS") {
            continue;
        }
        out.push(
            o.name.clone(),
            CompletionKind::Option,
            Some(first_sentence(&o.description)),
            Some(hover::option_doc(catalog, o, None)),
            "5".into(),
        );
    }
}

/// `$SUBROUTINES`: the ADVANs while none is chosen, then the TRANS routines the chosen
/// ADVAN takes while none is chosen. The routine being typed does not count as chosen.
fn routines(a: &Analysis, site: &Site, out: &mut Items) {
    let r = a.model().routines(site.problem());
    let here = |span: &Range<usize>| span.start <= site.offset && site.offset <= span.end;
    let advan = r.advan.as_ref().filter(|(_, s)| !here(s)).map(|(n, _)| *n);
    let trans = r.trans.as_ref().filter(|(_, s)| !here(s));
    let Some(advan) = advan else {
        for entry in &nonmem_catalog::catalog().advans {
            out.push(
                entry.name.clone(),
                CompletionKind::Routine,
                Some(entry.description.clone()),
                Some(hover::advan_doc(entry, None)),
                format!("0{:03}", entry.number),
            );
        }
        return;
    };
    let Some(entry) = nonmem_catalog::advan(advan) else {
        return;
    };
    if trans.is_some() {
        return;
    }
    for (i, t) in entry.trans.iter().enumerate() {
        let names: Vec<&str> = t.required.iter().map(|p| p.name.as_str()).collect();
        let mut detail = format!("{}: {}", entry.name, names.join(", "));
        if t.default {
            detail.push_str(" (default)");
        }
        out.push(
            t.name.clone(),
            CompletionKind::Routine,
            Some(detail),
            hover::trans_doc(&t.name, Some(entry)),
            format!("1{i:03}"),
        );
    }
}

/// `$INPUT` while it has no columns: the columns of the data file's header, one item with
/// all of them first.
fn header_columns(a: &Analysis, site: &Site, index: usize, out: &mut Items) {
    let Some(data) = a.data() else { return };
    let Some(header) = &data.header else { return };
    let Some(record) = a.parse().records().nth(index) else {
        return;
    };
    let written = record.items().any(|i| {
        let s = i.span();
        !(s.start <= site.offset && site.offset <= s.end)
    });
    if written {
        return;
    }
    let path = &data.plan.path;
    if header.len() > 1 {
        out.push(
            header.join(" "),
            CompletionKind::Column,
            Some(format!("every column of {path}")),
            None,
            "000".into(),
        );
    }
    for (i, c) in header.iter().enumerate() {
        out.push(
            c.clone(),
            CompletionKind::Column,
            Some(format!("column {} of {path}", i + 1)),
            None,
            format!("{:03}", i + 1),
        );
    }
}

/// Abbreviated code.
fn code(a: &Analysis, site: &Site, index: usize, record: &RecordInfo, out: &mut Items) {
    let text = a.text();
    let floor = record
        .header
        .as_ref()
        .map_or(record.region.start, |h| h.end);
    let calls = cursor::open_calls(text, floor, site.word.start);
    if let Some(call) = calls.last()
        && call.arg == 0
    {
        match call.name.as_str() {
            "THETA" | "ETA" | "EPS" | "ERR" => {
                indices(a, site, &call.name, out);
                return;
            }
            "A" | "DADT" | "A_0" | "A_U" => {
                compartment_numbers(a, &call.name, record, out);
                return;
            }
            _ => {}
        }
    }
    // A number is being typed.
    if text[site.word.clone()]
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_digit())
    {
        return;
    }
    let name = record.canonical_name().unwrap_or("");
    let line = cursor::line_start(text, site.word.start).max(floor);
    let before = text[line..site.word.start].trim();
    let continued = line > floor && text[..line - 1].trim_end().ends_with('&');
    if before.eq_ignore_ascii_case("CALL") {
        functions(name, true, out);
        return;
    }
    let starts = before.is_empty() && !continued;
    let body = a.model().body_of(index).map(|(b, _)| b);
    if starts {
        needed(a, site, name, out);
    }
    defined(a, site, body, out);
    if starts && name == "PK" {
        compartment_parameters(a, site.problem(), out);
    }
    reserved(a, site.problem(), name, starts, out);
    functions(name, false, out);
}

/// Inside `THETA(`, `ETA(` or `EPS(`: the numbers the lowering declares, with values and
/// labels.
fn indices(a: &Analysis, site: &Site, array: &str, out: &mut Items) {
    // The lowering numbers the parameters of the first problem only.
    if site.problem() != 0 {
        return;
    }
    let Some(kind) = ParamKind::from_name(array) else {
        return;
    };
    let lowered = a.lowered();
    let text = a.text();
    let declared: Vec<(usize, String, Option<String>)> = match kind {
        ParamKind::Theta => params::thetas(lowered)
            .known()
            .iter()
            .map(|t| {
                let init = match &t.source {
                    nonmem_parser::syntax::ThetaSource::Explicit { init, .. } => {
                        text[init.clone()].to_string()
                    }
                    _ => t.parameter.init.to_string(),
                };
                (t.number, init, t.parameter.name.clone())
            })
            .collect(),
        ParamKind::Eta | ParamKind::Eps => params::effects(lowered, kind)
            .map(|e| {
                let value = match &e.entry.source {
                    nonmem_parser::syntax::MatrixSource::Explicit { value, .. } => {
                        text[value.clone()].to_string()
                    }
                    _ => e.entry.parameter.value.to_string(),
                };
                (e.number, value, e.entry.parameter.name.clone())
            })
            .collect(),
    };
    for (n, value, label) in declared {
        let mut detail = format!("{array}({n}) = {value}");
        if let Some(l) = label {
            detail.push_str(&format!(" · {l}"));
        }
        out.push(
            n.to_string(),
            CompletionKind::Parameter,
            Some(detail),
            hover::parameter_doc(a, kind, n),
            format!("{n:06}"),
        );
    }
}

/// A compartment the model has.
struct Compartment {
    number: usize,
    name: String,
    /// Doses may enter it.
    dose: bool,
    /// The output compartment.
    output: bool,
}

/// A problem's compartments: those of its `$MODEL`, then the output compartment PREDPP
/// adds, or those the catalogue lists for an ADVAN with a fixed structure.
fn compartments(a: &Analysis, problem: usize) -> Vec<Compartment> {
    let m = a.model();
    let listed: Vec<_> = m.compartments_of(problem).collect();
    if !listed.is_empty() {
        let output = Compartment {
            number: listed.len() + 1,
            name: "OUTPUT".into(),
            dose: false,
            output: true,
        };
        return listed
            .into_iter()
            .map(|c| Compartment {
                number: c.number,
                name: c.name.text.clone(),
                dose: !c.attributes.iter().any(|x| x == "NODOSE"),
                output: false,
            })
            .chain([output])
            .collect();
    }
    let Some(advan) = m
        .routines(problem)
        .advan
        .as_ref()
        .and_then(|(n, _)| nonmem_catalog::advan(*n))
    else {
        return Vec::new();
    };
    advan
        .compartments
        .iter()
        .map(|c| Compartment {
            number: c.number as usize,
            name: c.name.clone(),
            dose: c.dose_allowed,
            output: c.output,
        })
        .collect()
}

/// Inside `A(`, `DADT(`, `A_0(` or `A_U(`: the compartment numbers, named. The output
/// compartment has no amount to set or derivative, and `$DES` does not see its amount.
fn compartment_numbers(a: &Analysis, array: &str, record: &RecordInfo, out: &mut Items) {
    let des = record.kind == Some(RecordKind::Des);
    for c in compartments(a, record.problem) {
        if c.output && (array != "A" || des) {
            continue;
        }
        out.push(
            c.number.to_string(),
            CompletionKind::Compartment,
            Some(c.name.clone()),
            None,
            format!("{:06}", c.number),
        );
    }
}

/// Where a statement starts: the parameters the ADVAN and TRANS require that `$PK` does
/// not assign yet, and `Y` in `$ERROR` or `$PRED` until it is assigned.
fn needed(a: &Analysis, site: &Site, record: &str, out: &mut Items) {
    let m = a.model();
    let problem = site.problem();
    // Whether a body of one of `kinds` assigns `name`. The word being typed does not count.
    let assigned = |name: &str, kinds: &[RecordKind]| {
        a.symbols().get(problem, name).is_some_and(|s| {
            s.defs.iter().any(|d| match d.site {
                DefSite::Code { body, .. } => {
                    d.span != site.word
                        && m.bodies.get(body).is_some_and(|b| kinds.contains(&b.kind))
                }
                _ => false,
            })
        })
    };
    if record == "PK"
        && let Some((advan, trans)) = hover::chosen_trans(a, problem)
    {
        for (i, p) in trans.required.iter().enumerate() {
            if assigned(&p.name, &[RecordKind::Pk]) {
                continue;
            }
            out.push(
                p.name.clone(),
                CompletionKind::Reserved,
                Some(format!(
                    "required by ADVAN{} {}, not yet assigned",
                    advan.number, trans.name
                )),
                Some(format!("{}\n\n{}", p.description, hover::cite(&trans.cite))),
                format!("{}{i:02}", rank::NEEDED),
            );
        }
    }
    if matches!(record, "ERROR" | "PRED") && !assigned("Y", &[RecordKind::Error, RecordKind::Pred])
    {
        out.push(
            "Y",
            CompletionKind::Reserved,
            Some(format!("required in ${record}, not yet assigned")),
            nonmem_catalog::reserved("Y").map(hover::reserved_doc),
            format!("{}99", rank::NEEDED),
        );
    }
}

/// Variables assigned where this body can see them, and `$INPUT` columns.
fn defined(a: &Analysis, site: &Site, body: Option<usize>, out: &mut Items) {
    let m = a.model();
    for sym in a.symbols().all() {
        if sym.problem != site.problem() {
            continue;
        }
        let assignment = body.and_then(|b| {
            symbols::visible(m, sym, b)
                .into_iter()
                .find(|d| matches!(d.site, DefSite::Code { .. }) && d.span != site.word)
        });
        let column = sym.defs.iter().find_map(|d| match d.site {
            DefSite::Input { column } => Some(column),
            _ => None,
        });
        if let Some(d) = assignment {
            out.push(
                sym.name.clone(),
                CompletionKind::Variable,
                Some(format!("assigned on line {}", line_of(a, d.span.start))),
                None,
                rank::DEFINED.into(),
            );
        } else if let Some(column) = column {
            out.push(
                sym.name.clone(),
                CompletionKind::Column,
                Some(format!("$INPUT column {column}")),
                None,
                rank::DEFINED.into(),
            );
        }
    }
}

/// The stem of a compartment parameter such as `S` of `Sn`: its pattern is the stem and
/// one compartment number.
fn indexed_stem(v: &Variable) -> Option<&str> {
    let stem = v.name.strip_suffix('n')?;
    (v.pattern.as_deref() == Some(&format!("^{stem}([1-9][0-9]*)$"))).then_some(stem)
}

/// Whether a catalogue entry applies to the chosen ADVAN.
fn applies(v: &Variable, advan: Option<u32>) -> bool {
    match (&v.advans, advan) {
        (None, _) => true,
        (Some(list), Some(n)) => list.iter().any(|x| *x == format!("ADVAN{n}")),
        (Some(_), None) => false,
    }
}

/// `$PK` compartment parameters, one per compartment that takes them: `S2`, `F1`,
/// `ALAG1`, and plain ones such as `SC`.
fn compartment_parameters(a: &Analysis, problem: usize, out: &mut Items) {
    let advan = a.model().routines(problem).advan.as_ref().map(|(n, _)| *n);
    let all = compartments(a, problem);
    for v in &nonmem_catalog::catalog().compartment_parameters {
        if !v.write.iter().any(|r| r == "PK") || !applies(v, advan) {
            continue;
        }
        let doc = Some(hover::reserved_doc(v));
        let Some(stem) = indexed_stem(v) else {
            // Names with other subscripts, such as `Kmn` and `P(n)`, are left out.
            if v.pattern.is_none() {
                out.push(
                    v.name.clone(),
                    CompletionKind::Reserved,
                    Some(first_sentence(&v.description)),
                    doc,
                    rank::PREDPP.into(),
                );
            }
            continue;
        };
        for c in &all {
            let takes = match stem {
                "S" => true,
                "F" => c.dose || c.output,
                _ => c.dose,
            };
            if takes {
                out.push(
                    format!("{stem}{}", c.number),
                    CompletionKind::Reserved,
                    Some(format!(
                        "{} for compartment {} ({})",
                        v.name, c.number, c.name
                    )),
                    doc.clone(),
                    rank::PREDPP.into(),
                );
            }
        }
    }
}

/// Names PREDPP reserves for this record and the chosen ADVAN: those the record reads,
/// and where a statement starts, those it assigns. An array such as `DADT(n)` is offered
/// by its name.
fn reserved(a: &Analysis, problem: usize, record: &str, starts: bool, out: &mut Items) {
    let advan = a.model().routines(problem).advan.as_ref().map(|(n, _)| *n);
    for v in &nonmem_catalog::catalog().reserved {
        let used =
            v.read.iter().any(|r| r == record) || (starts && v.write.iter().any(|r| r == record));
        if !used || !applies(v, advan) {
            continue;
        }
        let name = match v.name.split_once('(') {
            Some((stem, _)) => stem,
            None if v.pattern.is_some() => continue,
            None => v.name.as_str(),
        };
        // THETA, ETA and EPS come with the functions.
        if nonmem_catalog::function(name).is_some() {
            continue;
        }
        out.push(
            name,
            CompletionKind::Reserved,
            Some(first_sentence(&v.description)),
            Some(hover::reserved_doc(v)),
            rank::PREDPP.into(),
        );
    }
}

/// The catalogue's functions a record may use. After `CALL`, the subroutines only.
fn functions(record: &str, call: bool, out: &mut Items) {
    for f in &nonmem_catalog::catalog().functions {
        let subroutine = f.category == "subroutine";
        // A reserved user function such as FUNCA stands for a family, written by the user.
        if subroutine != call || f.category == "user-defined" {
            continue;
        }
        if let Some(records) = &f.records
            && !records.iter().any(|r| r == record)
        {
            continue;
        }
        out.push(
            f.name.clone(),
            CompletionKind::Function,
            Some(hover::signature(f).0),
            Some(hover::function_doc(f)),
            rank::FUNCTION.into(),
        );
    }
}

/// The first sentence of a description, for a one-line detail.
fn first_sentence(s: &str) -> String {
    match s.find(". ") {
        Some(i) => s[..=i].to_string(),
        None => s.to_string(),
    }
}
