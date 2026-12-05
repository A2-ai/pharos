//! Facts read from a parse that may have damage in it.
//!
//! A damaged tree lowers like a whole one, with the damaged parts left out. Leaving a
//! part out can shift what comes after it: a `$THETA` value that cannot be read makes
//! every later THETA one lower than it should be. So the parameter lists stop where the
//! numbering stops being certain, and say why.

use std::ops::Range;

use crate::ast::{
    Abbreviated, BlockStructure, Data, Estimation, InputColumn, OmegaSigmaBlock, OmegaSigmaParam,
    Subroutines, Table, ThetaParameter,
};
use crate::cst::{CstChild, CstNode, NmtranChild, NmtranCodeBlock, NmtranNodeKind, NodeKind};
use crate::errors::Diagnostic;
use crate::lexer::{SpannedToken, Token as Main};
use crate::lower::Lowerer;
use crate::model::Model;

use super::{Parse, RecordKind, Stmt, node_span};

/// What a recovered parse says about the model. It is not a [`Model`]: a model with
/// parts left out must never be run, so this type only answers questions about it.
pub struct Lowered {
    model: Model,
    diagnostics: Vec<Diagnostic>,
    thetas: Numbered<Theta>,
    omegas: Numbered<MatrixEntry>,
    sigmas: Numbered<MatrixEntry>,
    columns: Numbered<Column>,
    /// The last `$DATA`, when it could be read.
    data: Option<(Range<usize>, Option<Range<usize>>)>,
    /// Whether the last `$SUBROUTINES` could be read.
    subroutines: bool,
}

/// The most parameters of one kind that are listed. Real models have hundreds at most.
/// The limit keeps a mistyped size, such as `BLOCK(100000) VALUES(0.1,0)`, from filling
/// memory: the record that goes past it is not lowered, and numbering stops there.
pub const MOST_PARAMETERS: usize = 100_000;

/// A list of parameters in the order NONMEM numbers them, as far as that numbering is
/// certain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Params<'a, T> {
    /// Every parameter of this kind.
    Known(&'a [T]),
    /// The parameters before `reason`. Those after it, if any, are not listed.
    Prefix {
        known: &'a [T],
        reason: &'a Uncertain,
    },
    /// No parameter of this kind can be numbered with certainty.
    Withheld(&'a Uncertain),
}

impl<'a, T> Params<'a, T> {
    /// The parameters whose numbers are certain.
    pub fn known(&self) -> &'a [T] {
        match self {
            Params::Known(known) | Params::Prefix { known, .. } => known,
            Params::Withheld(_) => &[],
        }
    }

    /// Why the list stops, if it does.
    pub fn uncertain(&self) -> Option<&'a Uncertain> {
        match self {
            Params::Known(_) => None,
            Params::Prefix { reason, .. } | Params::Withheld(reason) => Some(reason),
        }
    }
}

/// Why the numbering of parameters stops being certain, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Uncertain {
    /// Text that could declare parameters of this kind could not be read.
    Damaged { span: Range<usize> },
    /// A declaration that was read but could not be turned into values: it has a
    /// lowering error, a repeat count `xN` that cannot be read, or it would take the
    /// count of its kind past [`MOST_PARAMETERS`].
    NotLowered { span: Range<usize> },
    /// A second `$PROBLEM`. Each problem numbers its own parameters.
    Problem { span: Range<usize> },
    /// `$MSFI`: the estimates come from a model specification file.
    Msfi { span: Range<usize> },
    /// A record or an `INCLUDE` that is not read and can add parameters, such as
    /// `$PRIOR`, `$THETAP` and `$OMEGAPD`, or change their values, such as `$THETAI`
    /// and `$CHAIN`. A record whose name NONMEM does not know counts too: it may be a
    /// parameter record misspelt.
    Unread { span: Range<usize> },
}

impl Uncertain {
    pub fn span(&self) -> Range<usize> {
        match self {
            Uncertain::Damaged { span }
            | Uncertain::NotLowered { span }
            | Uncertain::Problem { span }
            | Uncertain::Msfi { span }
            | Uncertain::Unread { span } => span.clone(),
        }
    }
}

/// One THETA.
#[derive(Debug, Clone, PartialEq)]
pub struct Theta {
    /// `n` in `THETA(n)`.
    pub number: usize,
    pub parameter: ThetaParameter,
    pub source: ThetaSource,
    /// Where `parameter.name` comes from: its entry in `NAMES(...)`, or the label in
    /// `CL=1.5`.
    pub name: Option<Range<usize>>,
}

/// Where a THETA is written.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ThetaSource {
    /// Written out: `(0, 1.5, 10) FIX` or `CL=1.5`. `decl` covers the whole value, and
    /// `label` the label written before `=`.
    Explicit {
        decl: Range<usize>,
        init: Range<usize>,
        lower: Option<Range<usize>>,
        upper: Option<Range<usize>>,
        fix: Option<Range<usize>>,
        label: Option<Range<usize>>,
    },
    /// A copy made by `xN` after a value. `of` is the number of the THETA it copies.
    Repeated { decl: Range<usize>, of: usize },
}

impl ThetaSource {
    /// The value as written; for a copy, the value it copies.
    pub fn decl(&self) -> Range<usize> {
        match self {
            ThetaSource::Explicit { decl, .. } | ThetaSource::Repeated { decl, .. } => decl.clone(),
        }
    }
}

/// One element of the OMEGA or SIGMA matrix.
#[derive(Debug, Clone, PartialEq)]
pub struct MatrixEntry {
    /// The row, from 1: `i` in `OMEGA(i,j)`, and `n` in `ETA(n)` for a diagonal element.
    pub row: usize,
    /// The column, from 1.
    pub col: usize,
    /// The whole block is fixed.
    pub block_fixed: bool,
    pub parameter: OmegaSigmaParam,
    pub source: MatrixSource,
}

/// Where an element of a matrix is written.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum MatrixSource {
    /// Written out. `decl` covers the value with its parentheses and label, `value` the
    /// number alone.
    Explicit {
        decl: Range<usize>,
        value: Range<usize>,
        label: Option<Range<usize>>,
    },
    /// Made by `VALUES(diagonal, off-diagonal)`, which `decl` covers.
    Values { decl: Range<usize> },
    /// Copied by `BLOCK SAME`, which `decl` covers, from the element at index `of` of the
    /// same list.
    Same { decl: Range<usize>, of: usize },
}

impl MatrixSource {
    pub fn decl(&self) -> Range<usize> {
        match self {
            MatrixSource::Explicit { decl, .. }
            | MatrixSource::Values { decl }
            | MatrixSource::Same { decl, .. } => decl.clone(),
        }
    }
}

/// One column of `$INPUT`.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// Its position in a row of the data file, from 1.
    pub number: usize,
    pub column: InputColumn,
    /// The column as written: `ID` or `DOSE=AMT`.
    pub decl: Range<usize>,
}

/// The dataset that the last `$DATA` names.
#[derive(Debug, Clone, Copy)]
pub struct Dataset<'a> {
    pub data: &'a Data,
    /// The record.
    pub decl: &'a Range<usize>,
    /// The file name as written.
    pub path: Option<&'a Range<usize>>,
}

struct Numbered<T> {
    known: Vec<T>,
    uncertain: Option<Uncertain>,
}

impl<T> Numbered<T> {
    fn params(&self) -> Params<'_, T> {
        match &self.uncertain {
            None => Params::Known(&self.known),
            Some(reason) if self.known.is_empty() => Params::Withheld(reason),
            Some(reason) => Params::Prefix {
                known: &self.known,
                reason,
            },
        }
    }
}

impl Lowered {
    /// Problems found while turning the text into values. Problems in a part whose
    /// meaning damage elsewhere may have changed are left out.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn thetas(&self) -> Params<'_, Theta> {
        self.thetas.params()
    }

    /// The OMEGA elements, row by row within each block.
    pub fn omegas(&self) -> Params<'_, MatrixEntry> {
        self.omegas.params()
    }

    /// The SIGMA elements, row by row within each block.
    pub fn sigmas(&self) -> Params<'_, MatrixEntry> {
        self.sigmas.params()
    }

    /// The columns of every `$INPUT`, in order, as far as their positions are certain.
    pub fn input_columns(&self) -> Params<'_, Column> {
        self.columns.params()
    }

    /// The last `$DATA`. `None` when there is none, or when it, or a damaged record of
    /// no kind after it, cannot be read: an earlier `$DATA` is then not the dataset.
    pub fn data(&self) -> Option<Dataset<'_>> {
        self.data.as_ref().map(|(decl, path)| Dataset {
            data: &self.model.data,
            decl,
            path: path.as_ref(),
        })
    }

    /// The last `$SUBROUTINES`, on the same terms as [`data`](Self::data).
    pub fn subroutines(&self) -> Option<&Subroutines> {
        self.model.subroutines.as_ref().filter(|_| self.subroutines)
    }

    /// The `$ESTIMATION` records that could be read. One that could not is left out, so
    /// a position in this list is a step number only when [`Parse::records`] shows no
    /// damaged `$ESTIMATION`.
    pub fn estimations(&self) -> &[Estimation] {
        &self.model.estimations
    }

    /// The `$TABLE` records that could be read.
    pub fn tables(&self) -> &[Table] {
        &self.model.tables
    }

    /// Every `$ABBREVIATED` that could be read, merged.
    pub fn abbreviated(&self) -> Option<&Abbreviated> {
        self.model.abbreviated.as_ref()
    }
}

/// The parameter kinds whose numbering damage can disturb.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Theta,
    Omega,
    Sigma,
    /// The columns of `$INPUT`, whose positions damage can shift too.
    Input,
}

const KINDS: [Kind; 4] = [Kind::Theta, Kind::Omega, Kind::Sigma, Kind::Input];
const PARAMETERS: [Kind; 3] = [Kind::Theta, Kind::Omega, Kind::Sigma];

impl Kind {
    fn of(record: Option<RecordKind>) -> Option<Kind> {
        KINDS.into_iter().find(|k| Some(k.record()) == record)
    }

    fn record(self) -> RecordKind {
        match self {
            Kind::Theta => RecordKind::Theta,
            Kind::Omega => RecordKind::Omega,
            Kind::Sigma => RecordKind::Sigma,
            Kind::Input => RecordKind::Input,
        }
    }

    fn node(self) -> NodeKind {
        match self {
            Kind::Theta => NodeKind::Theta,
            Kind::Omega => NodeKind::Omega,
            Kind::Sigma => NodeKind::Sigma,
            Kind::Input => NodeKind::Input,
        }
    }
}

/// The earliest reason, per kind, after which numbering is uncertain.
#[derive(Default)]
struct Cuts([Option<(usize, Uncertain)>; 4]);

impl Cuts {
    fn add(&mut self, kinds: &[Kind], at: usize, reason: Uncertain) {
        for &kind in kinds {
            let slot = &mut self.0[kind as usize];
            if slot.as_ref().is_none_or(|(old, _)| at < *old) {
                *slot = Some((at, reason.clone()));
            }
        }
    }

    fn at(&self, kind: Kind) -> usize {
        self.0[kind as usize]
            .as_ref()
            .map_or(usize::MAX, |(at, _)| *at)
    }

    /// The `known` values of `kind`, with the reason their list stops.
    fn numbered<T>(&mut self, known: Vec<T>, kind: Kind) -> Numbered<T> {
        Numbered {
            known,
            uncertain: self.0[kind as usize].take().map(|(_, reason)| reason),
        }
    }
}

/// Records, not read by the parser, that can add parameters.
const PRIOR_RECORDS: &[&str] = &[
    "THETAP", "THETAPV", "OMEGAP", "OMEGAPD", "SIGMAP", "SIGMAPD",
];

/// Records, not read by the parser, that transform the value of every THETA.
const THETA_TRANSFORMS: &[&str] = &["THETAI", "THI", "THETAR", "THR"];

/// Records, not read by the parser, that neither declare nor change parameters or data
/// columns, and that may be abbreviated to three characters or more.
const HARMLESS: &[&str] = &[
    "AES",
    "AESINITIAL",
    "BIND",
    "CONTR",
    "INDEX",
    "INFN",
    "MIX",
    "MODEL",
    "NONPARAMETRIC",
    "OMIT",
    "SCATTERPLOT",
    "SUPERPROBLEM",
    "TOL",
    "WARNINGS",
];

/// The same, written only in full.
const HARMLESS_IN_FULL: &[&str] = &[
    "AES0",
    "ANNEAL",
    "DEFAULT",
    "DEFAULTS",
    "DESIGN",
    "ETAS",
    "FORMAT",
    "INDEXES",
    "INDXS",
    "LEVEL",
    "NONP",
    "OLKJDF",
    "OPTDESIGN",
    "OVARF",
    "PHIS",
    "RCOV",
    "RCOVI",
    "SCAT",
    "SCATTER",
    "SCATTERGRAMS",
    "SCATTERS",
    "SIZES",
    "SLKJDF",
    "SUPER",
    "SVARF",
    "TTDF",
    "WARNING",
];

/// Whether `name`, upper case, is a record in [`HARMLESS`] or [`HARMLESS_IN_FULL`].
fn harmless(name: &str) -> bool {
    HARMLESS_IN_FULL.contains(&name)
        || HARMLESS
            .iter()
            .any(|full| *full == name || (name.len() >= 3 && full.starts_with(name)))
}

/// Parameter records the lowering must not read, and why numbering stops at each.
#[derive(Default)]
struct Unlowerable {
    records: Vec<usize>,
    cuts: Vec<(Kind, usize, Uncertain)>,
}

impl Parse {
    /// Turn the parse into values, leaving out the damaged parts.
    pub fn lower(&self) -> Lowered {
        let unlowerable = self.unlowerable();
        let (copy, tokens) = self.without_damage(&unlowerable.records);
        let (model, diagnostics) = Lowerer::new(&tokens).lower(&copy);
        // The copy that was lowered has the same records and items at the same positions,
        // so its indices hold in the original tree.
        let root = &self.root;
        let starts: Vec<usize> = root
            .children
            .iter()
            .map(|c| match c {
                CstChild::Node(n) => node_span(n, &self.tokens).start,
                _ => usize::MAX,
            })
            .collect();

        let mut cuts = self.uncertainty();
        for (kind, at, reason) in unlowerable.cuts {
            cuts.add(&[kind], at, reason);
        }
        let mut damaged_records = Vec::new();
        for record in self.records() {
            if record.items().any(|i| i.kind() == super::ItemKind::Damaged) {
                damaged_records.push(record.region());
            }
        }
        let thetas = self.thetas(&model, &mut cuts);

        // A lowering problem in a record whose values are numbered means its values did
        // not come out as declared.
        for d in &diagnostics {
            for (idx, child) in root.children.iter().enumerate() {
                let CstChild::Node(node) = child else {
                    continue;
                };
                let Some(kind) = KINDS.iter().find(|k| k.node() == node.kind) else {
                    continue;
                };
                let span = node_span(node, &self.tokens);
                if span.contains(&d.span.start) {
                    cuts.add(
                        &[*kind],
                        starts[idx],
                        Uncertain::NotLowered {
                            span: self.trim(span),
                        },
                    );
                }
            }
        }

        let diagnostics = diagnostics
            .into_iter()
            .filter(|d| {
                let in_damaged = damaged_records.iter().any(|r| r.contains(&d.span.start));
                let past_cut = root.children.iter().any(|c| match c {
                    CstChild::Node(node) => KINDS.iter().any(|&k| {
                        let span = node_span(node, &self.tokens);
                        k.node() == node.kind
                            && span.contains(&d.span.start)
                            && span.start > cuts.at(k)
                    }),
                    _ => false,
                });
                !in_damaged && !past_cut
            })
            .collect();

        let theta_cut = cuts.at(Kind::Theta);
        let thetas: Vec<_> = thetas
            .into_iter()
            .take_while(|t| t.source.decl().start < theta_cut)
            .collect();
        let omegas = self.matrix(&model.omega_blocks, cuts.at(Kind::Omega));
        let sigmas = self.matrix(&model.sigma_blocks, cuts.at(Kind::Sigma));
        let input_cut = cuts.at(Kind::Input);
        let columns: Vec<_> = self
            .columns(&copy, &tokens)
            .into_iter()
            .take_while(|c| c.decl.start < input_cut)
            .collect();
        let data = self.readable(RecordKind::Data).map(|decl| {
            let path = model.data.path_idx.map(|i| self.tokens[i].span.clone());
            (decl, path)
        });
        let subroutines = self.readable(RecordKind::Subroutines).is_some();

        Lowered {
            thetas: cuts.numbered(thetas, Kind::Theta),
            omegas: cuts.numbered(omegas, Kind::Omega),
            sigmas: cuts.numbered(sigmas, Kind::Sigma),
            columns: cuts.numbered(columns, Kind::Input),
            model,
            diagnostics,
            data,
            subroutines,
        }
    }

    /// A copy of the tree the lowering can read: each damaged item becomes blank, so the
    /// positions of the items around it do not change, damaged statements go, and the
    /// `unlowerable` records are marked damaged, which the lowering skips.
    fn without_damage(&self, unlowerable: &[usize]) -> (CstNode, Vec<SpannedToken>) {
        let mut tokens = self.tokens.clone();
        let blank = tokens.len();
        tokens.push(SpannedToken {
            token: Main::Whitespace,
            span: 0..0,
            text: String::new(),
        });
        let mut root = self.root.clone();
        for (idx, child) in root.children.iter_mut().enumerate() {
            let CstChild::Node(record) = child else {
                continue;
            };
            if unlowerable.contains(&idx) {
                record.kind = NodeKind::Bogus;
                continue;
            }
            for item in &mut record.children {
                match item {
                    CstChild::Node(n) if n.kind == NodeKind::Bogus => {
                        *item = CstChild::Token(blank);
                    }
                    CstChild::CodeBlock(block) => drop_damaged_statements(block),
                    _ => {}
                }
            }
        }
        (root, tokens)
    }

    /// The parameter records whose values cannot be listed: one with a repeat count that
    /// cannot be read, and the one that would take its kind past [`MOST_PARAMETERS`],
    /// with every record of that kind after either.
    fn unlowerable(&self) -> Unlowerable {
        let mut out = Unlowerable::default();
        let mut totals = [0usize; 3];
        let mut stopped = [false; 3];
        // The size of the last block of each kind, which `BLOCK SAME` takes on.
        let mut sizes = [0usize; 3];
        let int = |node: &CstNode| -> Option<Option<usize>> {
            significant(node, &self.tokens)
                .find(|&i| self.tokens[i].token == Main::Int)
                .map(|i| self.tokens[i].text.parse().ok())
        };
        for (idx, child) in self.root.children.iter().enumerate() {
            let CstChild::Node(record) = child else {
                continue;
            };
            let Some(kind) = PARAMETERS.into_iter().find(|k| k.node() == record.kind) else {
                continue;
            };
            let k = kind as usize;
            if stopped[k] {
                out.records.push(idx);
                continue;
            }
            // How many values the record declares, or `None` if that cannot be known.
            let mut count = Some(0usize);
            let mut add = |n: Option<usize>| count = count.zip(n).map(|(a, b)| a.saturating_add(b));
            for c in &record.children {
                if let CstChild::Node(n) = c
                    && n.kind == NodeKind::Param
                {
                    add(repeat_count(n, &self.tokens).unwrap_or(Some(1)));
                }
            }
            let explicit = find(record, NodeKind::Block).and_then(int).flatten();
            if let Some(size) = explicit {
                sizes[k] = size;
            }
            let elements = sizes[k].saturating_mul(sizes[k].saturating_add(1)) / 2;
            match find(record, NodeKind::Same) {
                Some(same) => add(Some(
                    int(same).flatten().unwrap_or(1).saturating_mul(elements),
                )),
                None if explicit.is_some() && find(record, NodeKind::ParamValues).is_some() => {
                    add(Some(elements))
                }
                None => {}
            }
            totals[k] = totals[k].saturating_add(count.unwrap_or(usize::MAX));
            if count.is_none() || totals[k] > MOST_PARAMETERS {
                let span = node_span(record, &self.tokens);
                out.cuts.push((
                    kind,
                    span.start,
                    Uncertain::NotLowered {
                        span: self.trim(span),
                    },
                ));
                out.records.push(idx);
                stopped[k] = true;
            }
        }
        out
    }

    /// The reasons for uncertainty that the text alone shows.
    fn uncertainty(&self) -> Cuts {
        let mut cuts = Cuts::default();
        let mut problems = 0;
        // The kind and start of the record before.
        let mut before: Option<(Kind, usize)> = None;
        for record in self.records() {
            let at = record.region().start;
            let span = record.span();
            let name = record.name().map(str::to_ascii_uppercase);
            // A record of no kind whose header does not start its line may be text of the
            // record before it: `1 $FIX`.
            let mid_line = self.text[..span.start]
                .rsplit('\n')
                .next()
                .is_some_and(|line| !line.trim().is_empty());
            let unknown = record.kind().is_none()
                && (record.is_damaged() || !name.as_deref().is_some_and(harmless));
            if let Some((kind, start)) = before
                && mid_line
                && unknown
            {
                cuts.add(&[kind], start, Uncertain::Damaged { span: span.clone() });
            }
            if let Some(kind) = Kind::of(record.kind()) {
                before = Some((kind, at));
            } else if record.kind().is_some() {
                before = None;
            }
            if record.kind() == Some(RecordKind::Problem) {
                problems += 1;
                if problems > 1 {
                    cuts.add(&KINDS, at, Uncertain::Problem { span: span.clone() });
                }
            }
            if record.is_damaged() {
                let kinds = match record.kind() {
                    Some(kind) => Kind::of(Some(kind)).into_iter().collect(),
                    // A `$` alone, or text outside any record: it could have been anything.
                    None => KINDS.to_vec(),
                };
                cuts.add(&kinds, at, Uncertain::Damaged { span });
                continue;
            }
            match (record.kind(), name.as_deref()) {
                (Some(RecordKind::Msfi), _) => cuts.add(&PARAMETERS, 0, Uncertain::Msfi { span }),
                (Some(_), _) | (None, None) => {}
                (None, Some(name)) if name.starts_with("PRI") || PRIOR_RECORDS.contains(&name) => {
                    cuts.add(&PARAMETERS, at, Uncertain::Unread { span })
                }
                // These change the values of parameters declared before them too.
                (None, Some(name)) if THETA_TRANSFORMS.contains(&name) => {
                    cuts.add(&[Kind::Theta], 0, Uncertain::Unread { span })
                }
                (None, Some("CHAIN")) => cuts.add(&PARAMETERS, 0, Uncertain::Unread { span }),
                (None, Some(name)) if harmless(name) => {}
                // `$INCLUDE`, or a name NONMEM does not know, which may be a parameter
                // record misspelt.
                (None, Some(_)) => cuts.add(&KINDS, at, Uncertain::Unread { span }),
            }
            let kind = Kind::of(record.kind());
            let mut previous = at;
            for item in record.items() {
                if item.kind() == super::ItemKind::Damaged {
                    let span = item.span();
                    if self.starts_a_line_with_dollar(&span) {
                        // It may hold a record header that could not be read.
                        cuts.add(
                            &KINDS,
                            span.start,
                            Uncertain::Damaged { span: span.clone() },
                        );
                    }
                    // The column before it may be part of it: `DOSE(=AMT`, `DOSE,=AMT`.
                    let reach = if item.text().starts_with(|c: char| c.is_ascii_alphabetic()) {
                        span.start
                    } else {
                        previous
                    };
                    match kind {
                        // The damaged item could have been an option that changes every
                        // value of the record, such as BLOCK, VALUES or NAMES.
                        Some(kind) if PARAMETERS.contains(&kind) => {
                            cuts.add(&[kind], at, Uncertain::Damaged { span })
                        }
                        Some(kind) => cuts.add(&[kind], reach, Uncertain::Damaged { span }),
                        None => {}
                    }
                } else if item
                    .key()
                    .is_some_and(|k| k.text.eq_ignore_ascii_case("INCLUDE"))
                {
                    let span = item.span();
                    cuts.add(&KINDS, span.start, Uncertain::Unread { span });
                }
                if item.text() != "," {
                    previous = item.span().start;
                }
            }
            if let Some(code) = record.code() {
                for stmt in code.statements() {
                    let Stmt::Verbatim(line) = stmt else { continue };
                    let word = line.text().split_whitespace().next().unwrap_or("");
                    if word.eq_ignore_ascii_case("INCLUDE") {
                        let span = line.span();
                        cuts.add(&KINDS, span.start, Uncertain::Unread { span });
                    }
                }
            }
        }
        cuts
    }

    /// Whether a line in `span` has `$` as its first character that is not blank.
    fn starts_a_line_with_dollar(&self, span: &Range<usize>) -> bool {
        let text = &self.text;
        let line_start = text[..span.start].rfind('\n').map_or(0, |i| i + 1);
        let mut at = line_start;
        for line in text[line_start..span.end].split_inclusive('\n') {
            let first = line.len() - line.trim_start_matches([' ', '\t']).len();
            if at + first >= span.start && at + first < span.end && line[first..].starts_with('$') {
                return true;
            }
            at += line.len();
        }
        false
    }

    /// The span of the last record of `kind`, if it and every record after it that could
    /// have been of that kind can be read.
    fn readable(&self, kind: RecordKind) -> Option<Range<usize>> {
        let mut last = None;
        for record in self.records() {
            let damaged =
                record.is_damaged() || record.items().any(|i| i.kind() == super::ItemKind::Damaged);
            if record.kind() == Some(kind) {
                last = (!damaged).then(|| record.span());
            } else if record.kind().is_none() && damaged {
                last = None;
            }
        }
        last
    }

    /// Every lowered THETA with where it is written. A value that did not lower into as
    /// many THETAs as it declares makes the numbering uncertain from there.
    fn thetas(&self, model: &Model, cuts: &mut Cuts) -> Vec<Theta> {
        let mut out: Vec<Theta> = Vec::new();
        for (record_idx, child) in self.root.children.iter().enumerate() {
            let CstChild::Node(record) = child else {
                continue;
            };
            if record.kind != NodeKind::Theta {
                continue;
            }
            // `NAMES(...)` names the THETAs of its record in order.
            let names: Vec<Range<usize>> = find(record, NodeKind::ParamNames)
                .map(|n| {
                    significant(n, &self.tokens)
                        .filter(|&i| {
                            self.tokens[i].token == Main::Symbol
                                && !self.tokens[i].text.eq_ignore_ascii_case("NAMES")
                        })
                        .map(|i| self.tokens[i].span.clone())
                        .collect()
                })
                .unwrap_or_default();
            let mut in_record = 0;
            for (child_idx, c) in record.children.iter().enumerate() {
                let CstChild::Node(param) = c else { continue };
                if param.kind != NodeKind::Param {
                    continue;
                }
                let decl = self.trim(node_span(param, &self.tokens));
                let label = label_span(param, &self.tokens);
                let lowered: Vec<_> = model
                    .thetas
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.record_idx == record_idx && t.param_child_idx == child_idx)
                    .collect();
                let declared = repeat_count(param, &self.tokens).unwrap_or(Some(1));
                if Some(lowered.len()) != declared {
                    cuts.add(
                        &[Kind::Theta],
                        decl.start,
                        Uncertain::NotLowered { span: decl.clone() },
                    );
                }
                for (k, (i, t)) in lowered.iter().enumerate() {
                    let source = if k == 0 {
                        let span = |i: Option<usize>| i.map(|i| self.tokens[i].span.clone());
                        ThetaSource::Explicit {
                            decl: decl.clone(),
                            init: self.tokens[t.init_idx].span.clone(),
                            lower: span(t.lower_idx),
                            upper: span(t.upper_idx),
                            fix: fix_span(param, &self.tokens),
                            label: label.clone(),
                        }
                    } else {
                        ThetaSource::Repeated {
                            decl: decl.clone(),
                            of: lowered[0].0 + 1,
                        }
                    };
                    let name = t
                        .name
                        .as_ref()
                        .and_then(|_| names.get(in_record).cloned().or_else(|| label.clone()));
                    in_record += 1;
                    out.push(Theta {
                        number: i + 1,
                        parameter: (*t).clone(),
                        source,
                        name,
                    });
                }
            }
        }
        out.sort_by_key(|t| t.number);
        out
    }

    /// The elements of a matrix in the order
    /// [`Model::get_omega_parameters`](crate::Model::get_omega_parameters) numbers them,
    /// with where each is written, up to the record that starts at or after `cut`.
    fn matrix(&self, blocks: &[OmegaSigmaBlock], cut: usize) -> Vec<MatrixEntry> {
        let mut out: Vec<MatrixEntry> = Vec::new();
        // Where each block's elements start in `out`.
        let mut starts: Vec<usize> = Vec::new();
        let mut base = 1usize;
        for (b, block) in blocks.iter().enumerate() {
            let CstChild::Node(record) = &self.root.children[block.record_idx] else {
                break;
            };
            if node_span(record, &self.tokens).start >= cut {
                break;
            }
            starts.push(out.len());
            match &block.structure {
                BlockStructure::Diagonal => {
                    for p in &block.parameters {
                        out.push(self.entry(record, block, p, base, base));
                        base += 1;
                    }
                }
                BlockStructure::Block { size } => {
                    for (p, (row, col)) in block.parameters.iter().zip(row_major(*size)) {
                        out.push(self.entry(record, block, p, base + row, base + col));
                    }
                    base = base.saturating_add(*size);
                }
                BlockStructure::BlockSame { size, repeats } => {
                    let reference = (0..b).rev().find(|&i| {
                        matches!(blocks[i].structure, BlockStructure::Block { size: s } if s == *size)
                    });
                    let Some(reference) = reference else { break };
                    let from = starts[reference];
                    let count = blocks[reference].parameters.len();
                    let decl = find(record, NodeKind::Same)
                        .map(|n| self.trim(node_span(n, &self.tokens)))
                        .unwrap_or_else(|| self.trim(node_span(record, &self.tokens)));
                    for _ in 0..*repeats {
                        for (k, (row, col)) in row_major(*size).take(count).enumerate() {
                            let of = from + k;
                            out.push(MatrixEntry {
                                row: base + row,
                                col: base + col,
                                block_fixed: out[of].block_fixed,
                                parameter: out[of].parameter.clone(),
                                source: MatrixSource::Same {
                                    decl: decl.clone(),
                                    of,
                                },
                            });
                        }
                        base = base.saturating_add(*size);
                    }
                }
            }
        }
        out
    }

    fn entry(
        &self,
        record: &CstNode,
        block: &OmegaSigmaBlock,
        p: &OmegaSigmaParam,
        row: usize,
        col: usize,
    ) -> MatrixEntry {
        // The lowering points an element at the value it came from. One that `VALUES`
        // made points at the record's header, which is not a value.
        let source = match record.children.get(p.param_child_idx) {
            Some(CstChild::Node(param)) if param.kind == NodeKind::Param => {
                MatrixSource::Explicit {
                    decl: self.trim(node_span(param, &self.tokens)),
                    value: self.tokens[p.value_idx].span.clone(),
                    label: label_span(param, &self.tokens),
                }
            }
            _ => MatrixSource::Values {
                decl: self.trim(node_span(
                    find(record, NodeKind::ParamValues).unwrap_or(record),
                    &self.tokens,
                )),
            },
        };
        MatrixEntry {
            row,
            col,
            block_fixed: block.fixed,
            parameter: p.clone(),
            source,
        }
    }

    /// The columns of every `$INPUT` that the lowering reads, with where each is written.
    fn columns(&self, copy: &CstNode, tokens: &[SpannedToken]) -> Vec<Column> {
        let lowerer = Lowerer::new(tokens);
        let mut out = Vec::new();
        for child in &copy.children {
            let CstChild::Node(record) = child else {
                continue;
            };
            if record.kind != NodeKind::Input {
                continue;
            }
            for column in lowerer.lower_input(record) {
                let CstChild::Node(node) = &record.children[column.child_idx] else {
                    continue;
                };
                out.push(Column {
                    number: out.len() + 1,
                    column,
                    decl: self.trim(node_span(node, &self.tokens)),
                });
            }
        }
        out
    }
}

fn drop_damaged_statements(block: &mut NmtranCodeBlock) {
    fn walk(children: &mut Vec<NmtranChild>) {
        children.retain(|c| !matches!(c, NmtranChild::Node(n) if n.kind == NmtranNodeKind::Bogus));
        for c in children {
            if let NmtranChild::Node(n) = c {
                walk(&mut n.children);
            }
        }
    }
    walk(&mut block.children);
}

fn find(node: &CstNode, kind: NodeKind) -> Option<&CstNode> {
    node.children.iter().find_map(|c| match c {
        CstChild::Node(n) if n.kind == kind => Some(n),
        _ => None,
    })
}

/// The significant tokens directly under `node`.
fn significant<'a>(
    node: &'a CstNode,
    tokens: &'a [SpannedToken],
) -> impl Iterator<Item = usize> + 'a {
    node.children.iter().filter_map(|c| match c {
        CstChild::Token(i)
            if !matches!(
                tokens[*i].token,
                Main::Whitespace | Main::Newline | Main::Comment
            ) =>
        {
            Some(*i)
        }
        _ => None,
    })
}

/// N in `xN` after a value: `None` without one, `Some(None)` when N cannot be read.
fn repeat_count(param: &CstNode, tokens: &[SpannedToken]) -> Option<Option<usize>> {
    let repeat = find(param, NodeKind::Repeat)?;
    Some(
        significant(repeat, tokens)
            .next()
            .and_then(|i| tokens[i].text.get(1..)?.parse().ok()),
    )
}

/// The `(row, column)` of each element of a block of `size`, row by row, from 0.
fn row_major(size: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..size).flat_map(|row| (0..=row).map(move |col| (row, col)))
}

/// `CL` in `CL=(0,1)`.
fn label_span(param: &CstNode, tokens: &[SpannedToken]) -> Option<Range<usize>> {
    let mut sig = significant(param, tokens);
    let first = sig.next()?;
    let second = sig.next()?;
    (tokens[first].token == Main::Symbol && tokens[second].token == Main::Equals)
        .then(|| tokens[first].span.clone())
}

/// `FIX` or `FIXED` anywhere in the value.
fn fix_span(node: &CstNode, tokens: &[SpannedToken]) -> Option<Range<usize>> {
    node.children.iter().find_map(|c| match c {
        CstChild::Node(n) if n.kind == NodeKind::Flag => significant(n, tokens)
            .find(|&i| {
                let t = &tokens[i].text;
                t.eq_ignore_ascii_case("FIX") || t.eq_ignore_ascii_case("FIXED")
            })
            .map(|i| tokens[i].span.clone()),
        CstChild::Node(n) => fix_span(n, tokens),
        _ => None,
    })
}
