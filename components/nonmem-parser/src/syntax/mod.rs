//! A read-only view of a control stream as written, for editors and other tools that
//! need the text's structure even when part of it is broken.
//!
//! [`parse`] never fails. Text the parser cannot read is kept, reported in
//! [`Parse::diagnostics`], and marked as damaged where it sits: a whole record, one item
//! of a record, or one statement of abbreviated code. Everything around it is read as
//! usual.
//!
//! Every offset is a byte offset into [`Parse::text`], the text with its newlines made
//! uniform. [`Parse::to_original`] and [`Parse::to_normalized`] convert offsets to and
//! from the text that was passed in.
//!
//! [`Model::parse`](crate::Model::parse) remains the way to read a model to run it: it
//! fails on the first error.

mod code;
mod lowered;
#[cfg(test)]
mod lowered_tests;
mod newlines;
mod record;
#[cfg(test)]
mod tests;
mod token;

use std::ops::Range;

pub use code::{Assign, Binary, CallExpr, CodeBlock, DoWhile, Expr, If, Line, Paren, Stmt, Unary};
pub use lowered::{
    Column, Dataset, Lowered, MOST_PARAMETERS, MatrixEntry, MatrixSource, Params, Theta,
    ThetaSource, Uncertain,
};

pub use crate::ast::{
    Abbreviated, Data, DataFilter, Estimation, InputColumn, InputColumnKind, OmegaSigmaParam,
    Subroutines, Table, ThetaParameter,
};
pub use record::{Item, ItemKind, Record};
pub use token::{Token, TokenKind};

pub use crate::record_kind::RecordKind;

use crate::cst::{CstChild, CstNode};
use crate::errors::Diagnostic;
use crate::lexer::SpannedToken;
use crate::parser::Parser;
use newlines::Newlines;

/// Read `text`, recovering from every error.
pub fn parse(text: &str) -> Parse {
    let (normalized, newlines) = Newlines::normalize(text);
    let recovered = Parser::parse_recovering(&normalized);
    let mut parse = Parse {
        text: recovered.source,
        root: recovered.root,
        tokens: recovered.tokens,
        diagnostics: recovered.diagnostics,
        newlines,
        flat: Vec::new(),
    };
    parse.flat = token::flatten(&parse.root, &parse.tokens);
    parse
}

/// The result of [`parse`].
pub struct Parse {
    text: String,
    root: CstNode,
    tokens: Vec<SpannedToken>,
    diagnostics: Vec<Diagnostic>,
    newlines: Newlines,
    /// Every token of the text in order, from both lexers.
    flat: Vec<(TokenKind, Range<usize>)>,
}

impl Parse {
    /// The text that was read, with each CRLF and each lone CR replaced by LF.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The records, in order. Text before the first record that is not a comment or a
    /// blank line is a damaged record with no name.
    pub fn records(&self) -> impl Iterator<Item = Record<'_>> {
        let mut nodes = self
            .root
            .children
            .iter()
            .filter_map(|c| match c {
                CstChild::Node(node) => Some(node),
                _ => None,
            })
            .peekable();
        std::iter::from_fn(move || {
            let node = nodes.next()?;
            let end = match nodes.peek() {
                Some(next) => node_span(next, &self.tokens).start,
                None => self.text.len(),
            };
            Some(Record::new(self, node, end))
        })
    }

    /// The first record of the given kind.
    pub fn record(&self, kind: RecordKind) -> Option<Record<'_>> {
        self.records().find(|r| r.kind() == Some(kind))
    }

    /// The errors and warnings found while reading the text, in order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Every token of the text, abbreviated code included, in order. Together they cover
    /// the text exactly.
    pub fn tokens(&self) -> impl Iterator<Item = Token<'_>> {
        self.flat
            .iter()
            .map(|(kind, span)| Token::new(*kind, span.clone(), &self.text))
    }

    /// The token that contains `offset`, or that ends at it when none starts there.
    pub fn token_at(&self, offset: usize) -> Option<Token<'_>> {
        let i = self.flat.partition_point(|(_, s)| s.end <= offset);
        let i = match self.flat.get(i) {
            Some((_, s)) if s.start <= offset => i,
            _ => i.checked_sub(1)?,
        };
        let (kind, span) = &self.flat[i];
        Some(Token::new(*kind, span.clone(), &self.text))
    }

    /// The offset in the original text of `offset` in [`Parse::text`]. The LF that
    /// replaced a CRLF maps to its CR, so a range that ends at the end of a line leaves
    /// the line break out.
    pub fn to_original(&self, offset: usize) -> usize {
        self.newlines.to_original(offset)
    }

    /// The offset in [`Parse::text`] of `offset` in the original text. Both bytes of a
    /// CRLF map to the LF that replaced it.
    pub fn to_normalized(&self, offset: usize) -> usize {
        self.newlines.to_normalized(offset)
    }

    /// `span` without the trivia at either end.
    fn trim(&self, span: Range<usize>) -> Range<usize> {
        let first = self.flat.partition_point(|(_, s)| s.start < span.start);
        let inside = self.flat[first..]
            .iter()
            .take_while(|(_, s)| s.end <= span.end)
            .filter(|(kind, _)| !kind.is_trivia());
        let mut inside = inside.map(|(_, s)| s);
        match inside.next() {
            Some(a) => a.start..inside.last().unwrap_or(a).end,
            None => span.start..span.start,
        }
    }

    fn main_token(&self, index: usize) -> Token<'_> {
        let t = &self.tokens[index];
        Token::new(token::main_kind(&t.token), t.span.clone(), &self.text)
    }
}

/// The span from the first to the last token under `node`, abbreviated code included.
fn node_span(node: &CstNode, tokens: &[SpannedToken]) -> Range<usize> {
    fn first(node: &CstNode, tokens: &[SpannedToken]) -> Option<usize> {
        node.children.iter().find_map(|c| match c {
            CstChild::Token(i) => Some(tokens[*i].span.start),
            CstChild::Node(n) => first(n, tokens),
            CstChild::CodeBlock(b) => b.tokens.first().map(|t| t.span.start),
        })
    }
    fn last(node: &CstNode, tokens: &[SpannedToken]) -> Option<usize> {
        node.children.iter().rev().find_map(|c| match c {
            CstChild::Token(i) => Some(tokens[*i].span.end),
            CstChild::Node(n) => last(n, tokens),
            CstChild::CodeBlock(b) => b.tokens.last().map(|t| t.span.end),
        })
    }
    let start = first(node, tokens).unwrap_or(0);
    start..last(node, tokens).unwrap_or(start)
}
