//! Semantic tokens: the parser's tokens, classified by what the analysis knows about the
//! names in them.

use std::collections::HashMap;
use std::ops::Range;

use nonmem_catalog as catalog;
use nonmem_parser::syntax::{Item, ItemKind, Record, RecordKind, TokenKind};

use crate::Analysis;
use crate::model::{ParamKind, StatementKind};
use crate::symbols::{DefSite, SymbolKind};

/// The token types, by index, as LSP names them.
pub const TOKEN_TYPES: &[&str] = &[
    "namespace",
    "keyword",
    "variable",
    "parameter",
    "function",
    "number",
    "string",
    "comment",
    "operator",
    "property",
    "enumMember",
    "macro",
];

/// The token modifiers, by bit, as LSP names them.
pub const TOKEN_MODIFIERS: &[&str] = &["declaration", "readonly", "defaultLibrary", "modification"];

/// One token: a range on one line, a type from [`TOKEN_TYPES`] by index, and a set of
/// [`TOKEN_MODIFIERS`] by bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticToken {
    pub range: Range<usize>,
    pub token_type: u32,
    pub modifiers: u32,
}

/// The index of each token type in [`TOKEN_TYPES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Type {
    /// A record header.
    Namespace,
    /// A keyword of code, or an option, attribute or word NONMEM defines in a record.
    Keyword,
    Variable,
    /// THETA, ETA, EPS and ERR, and parameter labels.
    Parameter,
    Function,
    Number,
    String,
    Comment,
    Operator,
    /// A column of `$INPUT`.
    Property,
    /// A compartment of `$MODEL`.
    EnumMember,
    /// A line kept as written, such as verbatim FORTRAN.
    Macro,
}

const DECLARATION: u32 = 1;
const READONLY: u32 = 2;
const DEFAULT_LIBRARY: u32 = 4;
const MODIFICATION: u32 = 8;

type Class = (Type, u32);

/// Every token worth colouring, in order, each on one line and none overlapping.
pub fn semantic_tokens(a: &Analysis) -> Vec<SemanticToken> {
    let text = a.text();
    let names = classify_names(a);
    let words = classify_words(a);
    let verbatim: Vec<Range<usize>> = a
        .model()
        .bodies
        .iter()
        .flat_map(|b| &b.statements)
        .filter(|s| s.kind == StatementKind::Verbatim)
        .map(|s| s.span.clone())
        .collect();
    let mut out = Vec::new();
    let mut end = 0;
    let mut push = |range: Range<usize>, (ty, modifiers): Class, end: &mut usize| {
        if range.start < *end || range.end > text.len() {
            return;
        }
        *end = range.end;
        for range in lines(text, range) {
            out.push(SemanticToken {
                range,
                token_type: ty as u32,
                modifiers,
            });
        }
    };
    for t in a.parse().tokens() {
        if let Some(v) = verbatim
            .iter()
            .find(|v| v.start <= t.span.start && t.span.start < v.end)
        {
            push(v.clone(), (Type::Macro, 0), &mut end);
            continue;
        }
        let class = match t.kind {
            TokenKind::RecordName => Some((Type::Namespace, 0)),
            TokenKind::Comment => Some((Type::Comment, 0)),
            TokenKind::String => Some(
                words
                    .get(&t.span.start)
                    .copied()
                    .unwrap_or((Type::String, 0)),
            ),
            TokenKind::Number => Some((Type::Number, 0)),
            TokenKind::Operator => Some((Type::Operator, 0)),
            TokenKind::Keyword => Some((Type::Keyword, 0)),
            TokenKind::Name => Some(
                names
                    .get(&t.span.start)
                    .copied()
                    .unwrap_or((Type::Variable, 0)),
            ),
            TokenKind::Word => words.get(&t.span.start).copied(),
            _ => None,
        };
        if let Some(class) = class {
            push(t.span, class, &mut end);
        }
    }
    out
}

/// The non-empty pieces of `range` on each line. A client draws a token on one line, so a
/// token that spans lines is split.
fn lines(text: &str, range: Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = range.start;
    for piece in text[range].split('\n') {
        if !piece.is_empty() {
            out.push(start..start + piece.len());
        }
        start += piece.len() + 1;
    }
    out
}

/// The class of each name in code, by where it starts.
fn classify_names(a: &Analysis) -> HashMap<usize, Class> {
    let mut out = HashMap::new();
    let symbols = a.symbols();
    let m = a.model();
    for sym in symbols.all() {
        let first = sym
            .defs
            .iter()
            .find(|d| matches!(d.site, DefSite::Code { .. }))
            .map(|d| d.span.start);
        let (ty, base) = match sym.kind() {
            SymbolKind::Variable if sym.reserved.is_some() => (Type::Variable, DEFAULT_LIBRARY),
            SymbolKind::Variable | SymbolKind::Unknown => (Type::Variable, 0),
            SymbolKind::Input => (Type::Property, READONLY),
            SymbolKind::Compartment => (Type::EnumMember, 0),
            SymbolKind::Reserved => (Type::Variable, DEFAULT_LIBRARY),
            SymbolKind::TableItem => (Type::Variable, DEFAULT_LIBRARY | READONLY),
        };
        for d in &sym.defs {
            if let DefSite::Code { .. } = d.site {
                let m = if Some(d.span.start) == first {
                    DECLARATION
                } else {
                    MODIFICATION
                };
                // An assignment to a column replaces its value, so it is not read-only there.
                out.insert(d.span.start, (ty, (base & !READONLY) | m));
            }
        }
        for r in &sym.refs {
            out.insert(r.span.start, (ty, base));
        }
    }
    for s in m.bodies.iter().flat_map(|b| &b.statements) {
        for c in &s.calls {
            let name = c.name.text.as_str();
            let class = if ParamKind::from_name(name).is_some() {
                if let Some(label) = &c.label {
                    out.insert(label.span.start, (Type::Parameter, READONLY));
                }
                (Type::Parameter, READONLY | DEFAULT_LIBRARY)
            } else if catalog::function(name).is_some() {
                (Type::Function, DEFAULT_LIBRARY)
            } else if catalog::reserved(&format!("{name}(1)")).is_some() {
                (Type::Variable, DEFAULT_LIBRARY)
            } else {
                continue;
            };
            out.insert(c.name.span.start, class);
        }
    }
    out
}

/// The class of each word and string in control records, by where it starts. Words left
/// out, such as the text of `$PROBLEM`, are not coloured.
fn classify_words(a: &Analysis) -> HashMap<usize, Class> {
    let mut out = HashMap::new();
    let m = a.model();
    for (i, r) in a.parse().records().enumerate() {
        let info = &m.records[i];
        if info.is_code() || r.is_damaged() {
            continue;
        }
        let canonical = info.canonical_name().unwrap_or("");
        match canonical {
            "PROBLEM" => {}
            "MODEL" => {
                for item in r.items() {
                    for t in item.tokens().filter(|t| t.kind == TokenKind::Word) {
                        out.insert(t.span.start, (Type::Keyword, 0));
                    }
                }
            }
            "DATA" => {
                let mut first = true;
                for item in r.items() {
                    if first && item.kind() == ItemKind::Word {
                        out.insert(item.span().start, (Type::String, 0));
                    } else {
                        option_words(&r, &item, &mut out);
                    }
                    first = false;
                }
            }
            "TABLE" | "SCATTERPLOT" => {
                for item in r.items() {
                    if item.kind() == ItemKind::Word && is_option(&r, item.text()).is_none() {
                        let class = table_item(a, info.problem, item.text());
                        out.insert(item.span().start, class);
                    } else {
                        option_words(&r, &item, &mut out);
                    }
                }
            }
            _ => {
                for item in r.items() {
                    record_item(&r, &item, &mut out);
                }
            }
        }
    }
    for c in &m.compartments {
        out.insert(c.name.span.start, (Type::EnumMember, DECLARATION));
    }
    out
}

/// The catalogue's option that `word` names in record `r`, if any.
fn is_option(r: &Record, word: &str) -> Option<&'static catalog::RecordOption> {
    catalog::record(r.name()?).found()?.option(word).found()
}

/// The keys of options, and words that are options.
fn option_words(r: &Record, item: &Item, out: &mut HashMap<usize, Class>) {
    match item.kind() {
        ItemKind::Option => {
            if let Some(k) = item.key() {
                out.insert(k.span.start, (Type::Keyword, 0));
            }
        }
        ItemKind::Word if is_option(r, item.text()).is_some() => {
            out.insert(item.span().start, (Type::Keyword, 0));
        }
        _ => {}
    }
}

/// One item of a record that is not code, `$MODEL`, `$DATA` or `$TABLE`.
fn record_item(r: &Record, item: &Item, out: &mut HashMap<usize, Class>) {
    let words = |item: &Item| -> Vec<Range<usize>> {
        item.tokens()
            .filter(|t| t.kind == TokenKind::Word)
            .map(|t| t.span)
            .collect()
    };
    match item.kind() {
        ItemKind::Column => {
            let tokens = item.tokens().filter(|t| t.kind == TokenKind::Word);
            for (k, t) in tokens.enumerate() {
                // `DATE=DROP` drops the column; `DROP` is not a name.
                let dropped = ["DROP", "SKIP"]
                    .iter()
                    .any(|w| w.eq_ignore_ascii_case(t.text));
                let class = if k > 0 && dropped {
                    (Type::Keyword, 0)
                } else {
                    (Type::Property, DECLARATION)
                };
                out.insert(t.span.start, class);
            }
        }
        ItemKind::Param => {
            if let Some(k) = item.key() {
                out.insert(k.span.start, (Type::Parameter, DECLARATION));
            }
            for inner in item.items() {
                for span in words(&inner) {
                    out.insert(span.start, (Type::Keyword, 0));
                }
            }
        }
        ItemKind::Names => {
            let key = item.key().map(|k| k.span.start);
            for span in words(item) {
                let class = if Some(span.start) == key {
                    (Type::Keyword, 0)
                } else {
                    (Type::Parameter, DECLARATION)
                };
                out.insert(span.start, class);
            }
        }
        ItemKind::Block
        | ItemKind::Same
        | ItemKind::Values
        | ItemKind::Repeat
        | ItemKind::Replace
        | ItemKind::Declare => {
            if let Some(k) = item.key() {
                out.insert(k.span.start, (Type::Keyword, 0));
            }
        }
        ItemKind::Option => option_words(r, item, out),
        ItemKind::Word => {
            let parameter_record = matches!(
                r.kind(),
                Some(
                    RecordKind::Theta
                        | RecordKind::Omega
                        | RecordKind::Sigma
                        | RecordKind::Subroutines
                )
            );
            if parameter_record || is_option(r, item.text()).is_some() {
                out.insert(item.span().start, (Type::Keyword, 0));
            }
        }
        _ => {}
    }
}

/// How a `$TABLE` item is coloured: by what its name refers to.
fn table_item(a: &Analysis, problem: usize, word: &str) -> Class {
    let upper = word.to_ascii_uppercase();
    let parameter = ["THETA", "ETA", "EPS", "ERR", "ETAS", "OMEGA", "SIGMA"]
        .iter()
        .any(|p| {
            upper.starts_with(p)
                && upper[p.len()..].starts_with(|c: char| c == '(' || c.is_ascii_digit())
        });
    if parameter {
        return (Type::Parameter, READONLY | DEFAULT_LIBRARY);
    }
    match a.symbols().get(problem, &upper).map(|s| s.kind()) {
        Some(SymbolKind::Input) => (Type::Property, READONLY),
        Some(SymbolKind::Compartment) => (Type::EnumMember, 0),
        Some(SymbolKind::Reserved | SymbolKind::TableItem) => {
            (Type::Variable, READONLY | DEFAULT_LIBRARY)
        }
        _ => (Type::Variable, 0),
    }
}

#[cfg(test)]
mod tests;
