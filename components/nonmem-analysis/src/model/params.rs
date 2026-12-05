//! THETA, OMEGA and SIGMA: the declarations, from the lowering, and the uses in code.

use std::ops::Range;

use nonmem_parser::syntax::{Lowered, MatrixEntry, Params, Theta};

use super::body::{Body, Call};
use super::records::RecordInfo;

/// The kind of a random or fixed effect used in code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParamKind {
    /// `THETA(n)`.
    Theta,
    /// `ETA(n)`, an element of OMEGA.
    Eta,
    /// `EPS(n)` or `ERR(n)`, an element of SIGMA.
    Eps,
}

impl ParamKind {
    pub fn from_name(name: &str) -> Option<ParamKind> {
        match name {
            "THETA" => Some(ParamKind::Theta),
            "ETA" => Some(ParamKind::Eta),
            "EPS" | "ERR" => Some(ParamKind::Eps),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ParamKind::Theta => "THETA",
            ParamKind::Eta => "ETA",
            ParamKind::Eps => "EPS",
        }
    }

    /// The record that declares it.
    pub fn record(self) -> &'static str {
        match self {
            ParamKind::Theta => "THETA",
            ParamKind::Eta => "OMEGA",
            ParamKind::Eps => "SIGMA",
        }
    }
}

/// How a use names its parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Index {
    /// `THETA(2)`.
    Number(usize),
    /// `THETA(CL)`, resolved to a number when a declaration has that label.
    Label {
        label: String,
        number: Option<usize>,
    },
    /// Anything else, such as `THETA(I)` in a loop over a symbolic index that no label
    /// names, or `THETA(1+1)`.
    Other,
}

impl Index {
    /// The number the use names, whether or not that parameter is declared.
    pub fn number(&self) -> Option<usize> {
        match self {
            Index::Number(n)
            | Index::Label {
                number: Some(n), ..
            } => Some(*n),
            _ => None,
        }
    }
}

/// One use of a parameter in code.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamRef {
    pub kind: ParamKind,
    pub index: Index,
    /// The whole use: `THETA(1)`.
    pub span: Range<usize>,
    /// The argument: `1` in `THETA(1)`.
    pub index_span: Option<Range<usize>>,
    /// The body and statement it is in.
    pub body: usize,
    pub statement: usize,
    /// The problem it is in, from 0. The lowering numbers the parameters of the first
    /// problem only, so a use in a later one does not resolve.
    pub problem: usize,
}

/// One diagonal element of OMEGA or SIGMA, as `ETA(n)` or `EPS(n)` names it.
#[derive(Debug, Clone)]
pub struct Effect<'a> {
    pub number: usize,
    pub entry: &'a MatrixEntry,
}

/// The declarations and their uses.
#[derive(Debug, Clone, Default)]
pub struct Parameters {
    pub refs: Vec<ParamRef>,
}

impl Parameters {
    pub(crate) fn new(lowered: &Lowered, bodies: &[Body], records: &[RecordInfo]) -> Parameters {
        let mut refs = Vec::new();
        for (b, body) in bodies.iter().enumerate() {
            let problem = records[body.record].problem;
            for (s, stmt) in body.statements.iter().enumerate() {
                for call in &stmt.calls {
                    if let Some(r) = param_ref(lowered, call, b, s, problem) {
                        refs.push(r);
                    }
                }
            }
        }
        Parameters { refs }
    }

    /// The uses of one parameter of the first problem.
    pub fn uses(&self, kind: ParamKind, number: usize) -> impl Iterator<Item = &ParamRef> {
        self.refs
            .iter()
            .filter(move |r| r.problem == 0 && r.kind == kind && r.index.number() == Some(number))
    }

    /// The use at `offset`.
    pub fn at(&self, offset: usize) -> Option<&ParamRef> {
        self.refs
            .iter()
            .find(|r| r.span.start <= offset && offset <= r.span.end)
    }
}

fn param_ref(
    lowered: &Lowered,
    call: &Call,
    body: usize,
    statement: usize,
    problem: usize,
) -> Option<ParamRef> {
    let kind = ParamKind::from_name(&call.name.text)?;
    let index = match (&call.index, &call.label) {
        (Some(n), _) => Index::Number(*n),
        (None, Some(label)) => Index::Label {
            label: label.text.clone(),
            number: (problem == 0)
                .then(|| {
                    replaced(lowered, &call.name.text, &label.text)
                        .or_else(|| by_label(lowered, kind, &label.text))
                })
                .flatten(),
        },
        _ => Index::Other,
    };
    Some(ParamRef {
        kind,
        index,
        span: call.span.clone(),
        index_span: call.args.first().cloned(),
        body,
        statement,
        problem,
    })
}

/// The number that `$ABBREVIATED REPLACE ETA(CL)=ETA(1)` gives `ETA(CL)`.
fn replaced(lowered: &Lowered, array: &str, label: &str) -> Option<usize> {
    let squash = |s: &str| {
        s.split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase()
    };
    let from = format!("{array}({label})");
    lowered.abbreviated()?.replaces.iter().find_map(|r| {
        if squash(&r.from) != from {
            return None;
        }
        let to = squash(&r.to);
        let inner = to
            .strip_prefix(array)?
            .strip_prefix('(')?
            .strip_suffix(')')?;
        inner.parse().ok()
    })
}

/// The number of the declaration labelled `label`: a NAMES entry or `CL=` before a
/// THETA, or a label before a diagonal OMEGA or SIGMA element.
pub fn by_label(lowered: &Lowered, kind: ParamKind, label: &str) -> Option<usize> {
    let named = |n: &Option<String>| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(label));
    match kind {
        ParamKind::Theta => thetas(lowered)
            .known()
            .iter()
            .find(|t| named(&t.parameter.name))
            .map(|t| t.number),
        ParamKind::Eta | ParamKind::Eps => effects(lowered, kind)
            .find(|e| named(&e.entry.parameter.name))
            .map(|e| e.number),
    }
}

pub fn thetas(lowered: &Lowered) -> Params<'_, Theta> {
    lowered.thetas()
}

/// The matrix that declares `kind`, which must be ETA or EPS.
pub fn matrix(lowered: &Lowered, kind: ParamKind) -> Params<'_, MatrixEntry> {
    match kind {
        ParamKind::Eps => lowered.sigmas(),
        _ => lowered.omegas(),
    }
}

/// The diagonal elements of the matrix of `kind`, each with the number `ETA(n)` or
/// `EPS(n)` gives it.
pub fn effects(lowered: &Lowered, kind: ParamKind) -> impl Iterator<Item = Effect<'_>> {
    matrix(lowered, kind)
        .known()
        .iter()
        .filter(|e| e.row == e.col)
        .map(|entry| Effect {
            number: entry.row,
            entry,
        })
}

/// How many parameters of `kind` are declared, if that is certain.
pub fn declared(lowered: &Lowered, kind: ParamKind) -> Option<usize> {
    match kind {
        ParamKind::Theta => match thetas(lowered) {
            Params::Known(k) => Some(k.len()),
            _ => None,
        },
        _ => match matrix(lowered, kind) {
            Params::Known(k) => Some(k.iter().map(|e| e.row).max().unwrap_or(0)),
            _ => None,
        },
    }
}
