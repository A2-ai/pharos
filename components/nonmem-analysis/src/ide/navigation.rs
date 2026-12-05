//! Go to definition, find references, highlight a name, and rename a variable.
//!
//! Three kinds of thing have definitions here: names (variables, `$INPUT` columns and
//! `$MODEL` compartments, through [`Symbols`](crate::Symbols)), and the parameters
//! `THETA(n)`, `ETA(n)` and `EPS(n)`, whose declarations come from the lowering. Only
//! parameters whose numbering is certain resolve, so damage in `$THETA` never sends the
//! cursor to the wrong value.

use std::ops::Range;

use nonmem_catalog as catalog;
use nonmem_parser::syntax::{MatrixSource, ThetaSource, TokenKind};

use crate::model::params::{effects, thetas};
use crate::model::{Index, ParamKind};
use crate::symbols::{
    DefSite, RefSite, Symbol, SymbolKind, rename_safe, unread_mention, visible, words,
};
use crate::{Analysis, Encoding, TextEdit};

/// What a highlighted range does with the name under the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    /// Neither a read nor a write.
    Text,
    /// A use.
    Read,
    /// A definition: an assignment, a declaration, a column or a compartment.
    Write,
}

/// One occurrence of the name under the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    pub range: Range<usize>,
    pub kind: HighlightKind,
}

/// Where the name or parameter at `offset` is defined: the assignments that can reach a
/// use, a column of `$INPUT`, a compartment of `$MODEL`, or the declaration of a
/// parameter. Empty when nothing there has a definition.
pub fn definition(a: &Analysis, offset: usize) -> Vec<Range<usize>> {
    let out = match target(a, offset) {
        Some(Target::Symbol { symbol, word }) => symbol_definitions(a, symbol, &word),
        Some(Target::Param {
            kind,
            number,
            label,
        }) => declaration(a, kind, number)
            .map(|d| {
                let label_span = d.label.filter(|_| label);
                vec![label_span.or(d.value).unwrap_or(d.decl)]
            })
            .unwrap_or_default(),
        None => Vec::new(),
    };
    sorted(out)
}

/// Every occurrence of the name or parameter at `offset`: uses in code and in `$TABLE`,
/// and the definitions too when `include_declaration` is set.
pub fn references(a: &Analysis, offset: usize, include_declaration: bool) -> Vec<Range<usize>> {
    let out = occurrences(a, offset)
        .into_iter()
        .filter(|h| include_declaration || h.kind != HighlightKind::Write)
        .map(|h| h.range)
        .collect();
    sorted(out)
}

/// Every occurrence of the name or parameter at `offset`, each marked as a definition or
/// a use, in order.
pub fn highlights(a: &Analysis, offset: usize) -> Vec<Highlight> {
    let mut out = occurrences(a, offset);
    out.sort_by_key(|h| (h.range.start, h.range.end));
    out.dedup_by(|x, y| x.range == y.range);
    out
}

/// The range of the variable at `offset`, if it can be renamed, or why it cannot.
pub fn prepare_rename(a: &Analysis, offset: usize) -> Result<Range<usize>, String> {
    renamable(a, offset).map(|(_, word)| word)
}

/// The edits that rename the variable at `offset` to `new_name` everywhere: its
/// assignments, its uses in code and its `$TABLE` items. Refused, with the reason, when the
/// variable cannot be renamed safely or `new_name` is not a name it can take.
pub fn rename(a: &Analysis, offset: usize, new_name: &str) -> Result<Vec<TextEdit>, String> {
    let (symbol, _) = renamable(a, offset)?;
    check_new_name(a, symbol, new_name)?;
    let spans = sorted(symbol.spans().cloned().collect());
    Ok(spans
        .into_iter()
        .map(|range| TextEdit {
            range,
            new_text: new_name.to_string(),
        })
        .collect())
}

/// What the cursor is on.
enum Target<'a> {
    /// A name, at the occurrence `word`.
    Symbol {
        symbol: &'a Symbol,
        word: Range<usize>,
    },
    /// A parameter of the first problem, by number. `label` is set when the cursor is on
    /// a label: `CL` in `THETA(CL)`, or the label of a declaration.
    Param {
        kind: ParamKind,
        number: usize,
        label: bool,
    },
}

fn target(a: &Analysis, offset: usize) -> Option<Target<'_>> {
    if let Some(word) = word_at(a, offset) {
        let name = a.text()[word.clone()].to_ascii_uppercase();
        // `DOSE=AMT` in `$INPUT` defines two names over one span, so the name must match
        // the word as well as the span.
        let symbol = a
            .symbols()
            .all()
            .iter()
            .find(|s| s.name == name && s.spans().any(|r| contains(r, &word)));
        if let Some(symbol) = symbol {
            return Some(Target::Symbol { symbol, word });
        }
    }
    // The innermost use, for a use nested in the index of another.
    let used = a
        .model()
        .parameters
        .refs
        .iter()
        .filter(|r| r.span.start <= offset && offset <= r.span.end)
        .min_by_key(|r| r.span.len());
    if let Some(r) = used {
        // The lowering numbers the first problem's parameters only.
        let number = (r.problem == 0).then(|| r.index.number()).flatten()?;
        let on_index = r
            .index_span
            .as_ref()
            .is_some_and(|s| s.start <= offset && offset <= s.end);
        return Some(Target::Param {
            kind: r.kind,
            number,
            label: on_index && matches!(r.index, Index::Label { .. }),
        });
    }
    declared_at(a, offset)
}

/// A declaration of one parameter.
struct Decl {
    kind: ParamKind,
    number: usize,
    /// The value as written. Values made by `xN`, `VALUES` or `SAME` share it.
    decl: Range<usize>,
    /// Where its label is written, if it has one.
    label: Option<Range<usize>>,
    /// Its own initial estimate or value, when it has one written: where a jump to the
    /// definition lands, since that is what is edited.
    value: Option<Range<usize>>,
}

/// The declarations whose numbering is certain: every THETA, and the diagonal elements
/// of OMEGA and SIGMA, which `ETA(n)` and `EPS(n)` name.
fn declarations(a: &Analysis) -> Vec<Decl> {
    let l = a.lowered();
    let mut out: Vec<Decl> = thetas(l)
        .known()
        .iter()
        .map(|t| Decl {
            kind: ParamKind::Theta,
            number: t.number,
            decl: t.source.decl(),
            label: t.name.clone(),
            value: match &t.source {
                ThetaSource::Explicit { init, .. } => Some(init.clone()),
                _ => None,
            },
        })
        .collect();
    for kind in [ParamKind::Eta, ParamKind::Eps] {
        out.extend(effects(l, kind).map(|e| Decl {
            kind,
            number: e.number,
            decl: e.entry.source.decl(),
            label: match &e.entry.source {
                MatrixSource::Explicit { label, .. } => label.clone(),
                _ => None,
            },
            value: match &e.entry.source {
                MatrixSource::Explicit { value, .. } => Some(value.clone()),
                _ => None,
            },
        }));
    }
    out
}

fn declaration(a: &Analysis, kind: ParamKind, number: usize) -> Option<Decl> {
    declarations(a)
        .into_iter()
        .find(|d| d.kind == kind && d.number == number)
}

/// The parameter whose declaration is at `offset`. A value shared by several parameters,
/// such as `BLOCK(2) SAME`, names none of them.
fn declared_at(a: &Analysis, offset: usize) -> Option<Target<'static>> {
    let inside = |r: &Range<usize>| r.start <= offset && offset <= r.end;
    let decls = declarations(a);
    if let Some(d) = decls.iter().find(|d| d.label.as_ref().is_some_and(inside)) {
        return Some(Target::Param {
            kind: d.kind,
            number: d.number,
            label: true,
        });
    }
    let mut hits = decls.iter().filter(|d| inside(&d.decl));
    let d = hits.next()?;
    if decls
        .iter()
        .any(|o| o.decl == d.decl && o.number != d.number)
    {
        return None;
    }
    Some(Target::Param {
        kind: d.kind,
        number: d.number,
        label: false,
    })
}

fn symbol_definitions(a: &Analysis, symbol: &Symbol, word: &Range<usize>) -> Vec<Range<usize>> {
    let text = a.text();
    let narrow = |r: &Range<usize>| narrow(text, r, &symbol.name);
    if let Some(d) = symbol.defs.iter().find(|d| contains(&d.span, word)) {
        return vec![narrow(&d.span)];
    }
    let Some(r) = symbol.refs.iter().find(|r| contains(&r.span, word)) else {
        return Vec::new();
    };
    let code = |d: &&crate::symbols::Def| matches!(d.site, DefSite::Code { .. });
    let others: Vec<Range<usize>> = symbol
        .defs
        .iter()
        .filter(|d| !code(d))
        .map(|d| narrow(&d.span))
        .collect();
    match r.site {
        RefSite::Code {
            body,
            statement,
            read,
        } => {
            let reach = a.flow().reach(body, statement, read);
            let reaching: Vec<Range<usize>> = reach
                .map(|reach| {
                    symbol
                        .defs
                        .iter()
                        .filter(|d| match d.site {
                            DefSite::Code { body, statement } => {
                                reach.defs.contains(&(body, statement))
                            }
                            _ => false,
                        })
                        .map(|d| d.span.clone())
                        .collect()
                })
                .unwrap_or_default();
            let unassigned = reach.is_none_or(|r| r.unassigned);
            if !reaching.is_empty() {
                // A column or compartment gives the value on the paths no assignment covers.
                let mut out = reaching;
                if unassigned {
                    out.extend(others);
                }
                out
            } else if !others.is_empty() {
                others
            } else {
                visible(a.model(), symbol, body)
                    .iter()
                    .map(|d| narrow(&d.span))
                    .collect()
            }
        }
        // A `$TABLE` writes what the code left in the variable, from any record.
        RefSite::Table { .. } => {
            let assigned: Vec<Range<usize>> = symbol
                .defs
                .iter()
                .filter(code)
                .map(|d| d.span.clone())
                .collect();
            if assigned.is_empty() {
                others
            } else {
                assigned
            }
        }
    }
}

/// Every occurrence of what is at `offset`, definitions marked as writes.
fn occurrences(a: &Analysis, offset: usize) -> Vec<Highlight> {
    let text = a.text();
    match target(a, offset) {
        Some(Target::Symbol { symbol, .. }) => {
            let narrow = |r: &Range<usize>| narrow(text, r, &symbol.name);
            let defs = symbol.defs.iter().map(|d| Highlight {
                range: narrow(&d.span),
                kind: HighlightKind::Write,
            });
            let refs = symbol.refs.iter().map(|r| Highlight {
                range: narrow(&r.span),
                kind: HighlightKind::Read,
            });
            defs.chain(refs).collect()
        }
        Some(Target::Param {
            kind,
            number,
            label,
        }) => {
            let mut out: Vec<Highlight> = a
                .model()
                .parameters
                .uses(kind, number)
                .map(|r| Highlight {
                    range: r.span.clone(),
                    kind: HighlightKind::Read,
                })
                .collect();
            if let Some(d) = declaration(a, kind, number) {
                let range = d.label.filter(|_| label).unwrap_or(d.decl);
                out.push(Highlight {
                    range,
                    kind: HighlightKind::Write,
                });
            }
            out
        }
        None => Vec::new(),
    }
}

/// The variable at `offset` and the occurrence the cursor is on, if it can be renamed.
fn renamable(a: &Analysis, offset: usize) -> Result<(&Symbol, Range<usize>), String> {
    let (symbol, word) = match target(a, offset) {
        None => return Err("There is no name here to rename.".to_string()),
        Some(Target::Param { kind, .. }) => {
            return Err(format!(
                "{} is numbered by its position in ${} and cannot be renamed.",
                kind.name(),
                kind.record()
            ));
        }
        Some(Target::Symbol { symbol, word }) => (symbol, word),
    };
    let name = &symbol.name;
    match symbol.kind() {
        SymbolKind::Variable => {}
        SymbolKind::Input => {
            return Err(format!(
                "{name} is a column of $INPUT. Rename it there and in the data file."
            ));
        }
        SymbolKind::Compartment => {
            return Err(format!("{name} is a compartment of $MODEL."));
        }
        SymbolKind::Reserved => return Err(format!("{name} is a name NONMEM reserves.")),
        SymbolKind::TableItem => {
            return Err(format!("{name} is an item NONMEM computes for $TABLE."));
        }
        SymbolKind::Unknown => {
            return Err(format!("{name} is not assigned in this control stream."));
        }
    }
    if !rename_safe(a, symbol) {
        return Err(unsafe_reason(a, symbol));
    }
    // An edit must replace the name and nothing else.
    let exact = symbol.spans().all(|s| {
        a.text()
            .get(s.clone())
            .is_some_and(|t| t.eq_ignore_ascii_case(name))
    });
    if !exact {
        return Err(format!(
            "{name} is written in a form that cannot be renamed."
        ));
    }
    Ok((symbol, word))
}

/// Why [`rename_safe`] refused a variable.
fn unsafe_reason(a: &Analysis, symbol: &Symbol) -> String {
    let name = &symbol.name;
    let m = a.model();
    if symbol.reserved.is_some() {
        format!("{name} is a name NONMEM reserves.")
    } else if symbol.table_item.is_some() {
        format!("{name} is an item NONMEM computes for $TABLE.")
    } else if symbol
        .defs
        .iter()
        .any(|d| matches!(d.site, DefSite::Input { .. }))
    {
        format!("{name} is also a column of $INPUT.")
    } else if symbol
        .defs
        .iter()
        .any(|d| matches!(d.site, DefSite::Compartment { .. }))
    {
        format!("{name} is also a compartment of $MODEL.")
    } else if m.problems() > 1 {
        "Names cannot be renamed in a control stream with more than one $PROBLEM.".to_string()
    } else if unread_mention(a, name) {
        format!(
            "{name} appears in text that is not read as abbreviated code, where its uses cannot be found."
        )
    } else if let Some(at) = a.symbols().elsewhere(name).first() {
        let line = a.line_index().line_col(at.start, Encoding::Utf8).line + 1;
        format!(
            "{name} is also written on line {line}, where it is not read as a name and would not be renamed."
        )
    } else {
        format!("{name} cannot be renamed safely.")
    }
}

/// The longest name NM-TRAN accepts by default (the `SD` constant of `SIZES`).
const LONGEST_NAME: usize = 20;

/// The keywords of abbreviated code, which cannot name a variable.
const KEYWORDS: &[&str] = &[
    "IF", "THEN", "ELSE", "ELSEIF", "ENDIF", "DO", "WHILE", "ENDDO", "CALL", "EXIT", "RETURN",
];

fn check_new_name(a: &Analysis, symbol: &Symbol, new_name: &str) -> Result<(), String> {
    let valid = new_name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && new_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && new_name.len() <= LONGEST_NAME;
    if !valid {
        return Err(format!(
            "'{new_name}' is not a name NM-TRAN accepts: use up to {LONGEST_NAME} letters, digits \
             and underscores, starting with a letter."
        ));
    }
    let upper = new_name.to_ascii_uppercase();
    // NM-TRAN ignores case, so a change of case only rewrites the text.
    if upper == symbol.name {
        return Ok(());
    }
    if let Some(why) = reserved(&upper) {
        return Err(format!("{upper} {why}."));
    }
    if a.symbols().get(symbol.problem, &upper).is_some() {
        return Err(format!("{upper} is already a name in this problem."));
    }
    if unread_mention(a, &upper) || !a.symbols().elsewhere(&upper).is_empty() {
        return Err(format!(
            "{upper} is already written in this control stream."
        ));
    }
    Ok(())
}

/// Why an upper-case name cannot name a variable, if it cannot.
fn reserved(name: &str) -> Option<&'static str> {
    if KEYWORDS.contains(&name) {
        return Some("is a keyword of abbreviated code");
    }
    if catalog::function(name).is_some() {
        return Some("is a function or parameter array of abbreviated code");
    }
    if catalog::reserved(name).is_some() || catalog::reserved(&format!("{name}(1)")).is_some() {
        return Some("is a name NONMEM reserves");
    }
    if catalog::table_item(name).is_some() {
        return Some("is an item NONMEM computes for $TABLE");
    }
    let forbidden = catalog::catalog()
        .rules
        .forbidden
        .iter()
        .any(|f| f.names.iter().chain(&f.indexed).any(|n| n == name));
    if forbidden || internal(name) {
        return Some("is a name NM-TRAN uses for its own code");
    }
    None
}

/// Names NM-TRAN gives its generated code: `A00001` to `F99999`, `P00001`, `Q00001`,
/// `MC0001`, `ME0001`, `MG0001`, `MT0001`, `BBBBBB`, `GETETA`, `SIMETA`, `SIMEPS` and
/// `ETA1` to `ETA99`.
fn internal(name: &str) -> bool {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let b = name.as_bytes();
    (b.len() == 6 && matches!(b[0], b'A'..=b'F' | b'P' | b'Q') && digits(&name[1..], 5))
        || (b.len() == 6
            && b[0] == b'M'
            && matches!(b[1], b'C' | b'E' | b'G' | b'T')
            && digits(&name[2..], 4))
        || matches!(name, "BBBBBB" | "GETETA" | "SIMETA" | "SIMEPS")
        || name.strip_prefix("ETA").is_some_and(|d| {
            !d.starts_with('0') && (1..=2).contains(&d.len()) && digits(d, d.len())
        })
}

/// The name token at `offset`: the one that contains it, else the one that ends at it.
pub(crate) fn word_at(a: &Analysis, offset: usize) -> Option<Range<usize>> {
    let parse = a.parse();
    let is_word = |k: TokenKind| matches!(k, TokenKind::Name | TokenKind::Word);
    let here = parse
        .token_at(offset)
        .filter(|t| is_word(t.kind) && t.span.start <= offset && offset <= t.span.end);
    if let Some(t) = here {
        return Some(t.span);
    }
    let before = parse
        .token_at(offset.checked_sub(1)?)
        .filter(|t| is_word(t.kind) && t.span.end == offset)?;
    Some(before.span)
}

/// Whether `outer` contains `inner`.
fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// The occurrence of the word `name` inside `span`: `AMT` in `DOSE=AMT`. The whole span
/// when the word is not there.
fn narrow(text: &str, span: &Range<usize>, name: &str) -> Range<usize> {
    let Some(inside) = text.get(span.clone()) else {
        return span.clone();
    };
    if inside.eq_ignore_ascii_case(name) {
        return span.clone();
    }
    words(inside)
        .find(|(_, w)| w.eq_ignore_ascii_case(name))
        .map_or(span.clone(), |(i, w)| {
            span.start + i..span.start + i + w.len()
        })
}

fn sorted(mut v: Vec<Range<usize>>) -> Vec<Range<usize>> {
    v.sort_by_key(|r| (r.start, r.end));
    v.dedup();
    v
}

#[cfg(test)]
pub(crate) mod tests;
