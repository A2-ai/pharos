//! Names and what they refer to: variables assigned in code, `$INPUT` columns, names
//! PREDPP reserves, `$MODEL` compartments and `$TABLE` items.

use std::collections::BTreeMap;
use std::ops::Range;

use nonmem_parser::syntax::{InputColumnKind, Lowered, RecordKind};

use crate::Analysis;
use crate::flow::sees;
use crate::model::{Model, StatementKind};

/// Where a name is given a meaning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefSite {
    /// An assignment: the body and the statement.
    Code { body: usize, statement: usize },
    /// A column of `$INPUT`, by position from 1.
    Input { column: usize },
    /// A compartment of `$MODEL`, by number.
    Compartment { number: usize },
}

/// Where a name is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefSite {
    /// The `n`-th read of a statement.
    Code {
        body: usize,
        statement: usize,
        read: usize,
    },
    /// An item of a `$TABLE`, by index into [`Model::tables`].
    Table { table: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub span: Range<usize>,
    pub site: DefSite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub span: Range<usize>,
    pub site: RefSite,
}

/// One name within one problem.
#[derive(Debug, Clone)]
pub struct Symbol {
    /// Upper case.
    pub name: String,
    pub problem: usize,
    pub defs: Vec<Def>,
    pub refs: Vec<Ref>,
    /// The name PREDPP reserves, if it is one, such as `S2` or `T`.
    pub reserved: Option<&'static nonmem_catalog::Variable>,
    /// A `$TABLE` item NONMEM computes, such as `CWRES`.
    pub table_item: Option<&'static nonmem_catalog::TableItem>,
}

/// What a name refers to, in the order that decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    /// Assigned in code.
    Variable,
    /// A column of `$INPUT`.
    Input,
    /// A compartment of `$MODEL`.
    Compartment,
    /// A name PREDPP reserves.
    Reserved,
    /// A `$TABLE` item NONMEM computes.
    TableItem,
    /// Nothing known.
    Unknown,
}

impl Symbol {
    pub fn kind(&self) -> SymbolKind {
        let has = |f: fn(&DefSite) -> bool| self.defs.iter().any(|d| f(&d.site));
        if has(|s| matches!(s, DefSite::Code { .. })) {
            SymbolKind::Variable
        } else if has(|s| matches!(s, DefSite::Input { .. })) {
            SymbolKind::Input
        } else if has(|s| matches!(s, DefSite::Compartment { .. })) {
            SymbolKind::Compartment
        } else if self.reserved.is_some() {
            SymbolKind::Reserved
        } else if self.table_item.is_some() {
            SymbolKind::TableItem
        } else {
            SymbolKind::Unknown
        }
    }

    /// Every span of the name: definitions, then uses.
    pub fn spans(&self) -> impl Iterator<Item = &Range<usize>> {
        self.defs
            .iter()
            .map(|d| &d.span)
            .chain(self.refs.iter().map(|r| &r.span))
    }
}

/// Every name of the control stream.
#[derive(Debug, Clone, Default)]
pub struct Symbols {
    symbols: Vec<Symbol>,
    index: BTreeMap<(usize, String), usize>,
    /// For each upper-case word, where it is written outside comments and `$PROBLEM`
    /// titles at a place that is none of its symbols' definitions or uses: an option of
    /// a record, a `CALL` argument, a label, a record not read for names.
    elsewhere: BTreeMap<String, Vec<Range<usize>>>,
}

impl Symbols {
    pub(crate) fn new(model: &Model, lowered: &Lowered, text: &str) -> Symbols {
        let mut s = Symbols::default();
        // `$INPUT`: the first problem's columns, as far as the lowering is certain.
        for c in lowered.input_columns().known() {
            let names: Vec<&str> = match &c.column.kind {
                InputColumnKind::Included(n) => vec![n],
                InputColumnKind::Aliased { from, to } => vec![from, to],
                InputColumnKind::Dropped(_) => vec![],
            };
            for n in names {
                s.symbol(0, n).defs.push(Def {
                    span: c.decl.clone(),
                    site: DefSite::Input { column: c.number },
                });
            }
        }
        for c in &model.compartments {
            s.symbol(c.problem, &c.name.text).defs.push(Def {
                span: c.name.span.clone(),
                site: DefSite::Compartment { number: c.number },
            });
        }
        for (b, body) in model.bodies.iter().enumerate() {
            let problem = model.records[body.record].problem;
            for (st, stmt) in body.statements.iter().enumerate() {
                if stmt.kind == StatementKind::Assign
                    && let Some(t) = &stmt.target
                {
                    s.symbol(problem, &t.text).defs.push(Def {
                        span: t.span.clone(),
                        site: DefSite::Code {
                            body: b,
                            statement: st,
                        },
                    });
                }
                for (n, read) in stmt.reads.iter().enumerate() {
                    s.symbol(problem, &read.text).refs.push(Ref {
                        span: read.span.clone(),
                        site: RefSite::Code {
                            body: b,
                            statement: st,
                            read: n,
                        },
                    });
                }
            }
        }
        for (t, table) in model.tables.iter().enumerate() {
            let problem = model.records[table.record].problem;
            for c in &table.columns {
                // `ETAS(1:LAST)` and the like are not names.
                if c.text
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                {
                    s.symbol(problem, &c.text).refs.push(Ref {
                        span: c.span.clone(),
                        site: RefSite::Table { table: t },
                    });
                }
            }
        }
        for sym in &mut s.symbols {
            // An array such as `DADT` is reserved when its elements are.
            sym.reserved = nonmem_catalog::reserved(&sym.name)
                .or_else(|| nonmem_catalog::reserved(&format!("{}(1)", sym.name)));
            sym.table_item = nonmem_catalog::table_item(&sym.name);
        }
        s.elsewhere = elsewhere(model, &s.symbols, text);
        s
    }

    /// Every symbol, in the order first seen.
    pub fn all(&self) -> &[Symbol] {
        &self.symbols
    }

    /// Where the upper-case `name` is written but is not a definition or use of a symbol:
    /// an option of a record, a `CALL` argument, a label, a record not read for names.
    /// Comments and `$PROBLEM` titles are left out.
    pub fn elsewhere(&self, name: &str) -> &[Range<usize>] {
        self.elsewhere.get(name).map_or(&[], Vec::as_slice)
    }

    fn symbol(&mut self, problem: usize, name: &str) -> &mut Symbol {
        let name = name.to_ascii_uppercase();
        let next = self.symbols.len();
        let i = *self.index.entry((problem, name.clone())).or_insert(next);
        if i == next {
            self.symbols.push(Symbol {
                name,
                problem,
                defs: Vec::new(),
                refs: Vec::new(),
                reserved: None,
                table_item: None,
            });
        }
        &mut self.symbols[i]
    }

    pub fn get(&self, problem: usize, name: &str) -> Option<&Symbol> {
        let i = self.index.get(&(problem, name.to_ascii_uppercase()))?;
        Some(&self.symbols[*i])
    }

    /// The symbol with a definition or use at `offset`.
    pub fn at(&self, offset: usize) -> Option<&Symbol> {
        self.symbols
            .iter()
            .find(|s| s.spans().any(|r| r.start <= offset && offset <= r.end))
    }
}

/// Whether a variable can be renamed by editing every span of its symbol: it is
/// assigned in code, is not also a column, a reserved name or a table item, and is not
/// written anywhere else, such as a `CALL` argument, `$SCATTERPLOT` or text the
/// analysis does not read, where a rename would leave it behind.
pub fn rename_safe(a: &Analysis, symbol: &Symbol) -> bool {
    let model = a.model();
    symbol.kind() == SymbolKind::Variable
        && symbol.reserved.is_none()
        && symbol.table_item.is_none()
        && symbol
            .defs
            .iter()
            .all(|d| matches!(d.site, DefSite::Code { .. }))
        && model.problems() <= 1
        && a.symbols().elsewhere(&symbol.name).is_empty()
        && !unread_mention(a, &symbol.name)
}

/// Whether the upper-case `name` is written in text the analysis does not read for
/// names ([`Model::unread`]). Comments there count, since a line kept as written is
/// not NM-TRAN's to strip.
pub fn unread_mention(a: &Analysis, name: &str) -> bool {
    let text = a.text();
    a.model()
        .unread()
        .into_iter()
        .any(|r| words(&text[r]).any(|(_, w)| w.eq_ignore_ascii_case(name)))
}

/// The words of a text, with their offsets: runs of letters, digits and `_` that start
/// with a letter.
pub(crate) fn words(s: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = s.as_bytes();
    let part = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < bytes.len() {
            if !part(bytes[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && part(bytes[i]) {
                i += 1;
            }
            if bytes[start].is_ascii_alphabetic() {
                return Some((start, &s[start..i]));
            }
        }
        None
    })
}

/// The places each word is written, outside comments and `$PROBLEM` titles, that are
/// not a definition or use of a symbol with its name.
fn elsewhere(model: &Model, symbols: &[Symbol], text: &str) -> BTreeMap<String, Vec<Range<usize>>> {
    let mut known: BTreeMap<&str, Vec<&Range<usize>>> = BTreeMap::new();
    for s in symbols {
        known.entry(&s.name).or_default().extend(s.spans());
    }
    let titles: Vec<&Range<usize>> = model
        .records
        .iter()
        .filter(|r| r.kind == Some(RecordKind::Problem))
        .map(|r| &r.span)
        .collect();
    let mut out: BTreeMap<String, Vec<Range<usize>>> = BTreeMap::new();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let code = line.split(';').next().unwrap_or("");
        for (at, word) in words(code) {
            let span = line_start + at..line_start + at + word.len();
            let inside = |r: &&Range<usize>| r.start <= span.start && span.end <= r.end;
            if titles.iter().any(inside) {
                continue;
            }
            let name = word.to_ascii_uppercase();
            if known
                .get(name.as_str())
                .is_some_and(|k| k.iter().any(inside))
            {
                continue;
            }
            out.entry(name).or_default().push(span);
        }
        line_start += line.len();
    }
    out
}

/// The definitions a read in `body` can see: its own body's and those of the bodies
/// it sees.
pub fn visible(model: &Model, symbol: &Symbol, body: usize) -> Vec<Def> {
    let bodies: Vec<usize> = sees(model, body).into_iter().chain([body]).collect();
    symbol
        .defs
        .iter()
        .filter(|d| match d.site {
            DefSite::Code { body: b, .. } => bodies.contains(&b),
            _ => true,
        })
        .cloned()
        .collect()
}
