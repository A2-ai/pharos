//! One token type over the two lexers: the control-record lexer and the abbreviated-code
//! lexer.

use std::ops::Range;

use crate::cst::{CstChild, CstNode};
use crate::lexer::{SpannedToken, Token as Main};
use crate::nmtran::NmtranToken as Code;

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TokenKind {
    /// A record header, such as `$PK`.
    RecordName,
    /// A word in a control record: an option, a value, a column, a file name.
    Word,
    /// A name in abbreviated code: a variable, a function, `THETA`.
    Name,
    /// An integer or real number, or `INF` with its sign.
    Number,
    /// A quoted string.
    String,
    /// A keyword of abbreviated code, such as `IF`, `THEN` or `ENDDO`.
    Keyword,
    /// An operator of abbreviated code, such as `+`, `**` or `.EQ.`.
    Operator,
    LeftParen,
    RightParen,
    Comma,
    Equals,
    /// `&`, which continues a line of abbreviated code.
    Continuation,
    /// From `;` to the end of the line.
    Comment,
    Whitespace,
    Newline,
    /// A character neither lexer accepts.
    Unknown,
}

impl TokenKind {
    /// Whitespace, newlines, comments and continuations.
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            TokenKind::Whitespace
                | TokenKind::Newline
                | TokenKind::Comment
                | TokenKind::Continuation
        )
    }
}

/// A token: what it is, where it is, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token<'p> {
    pub kind: TokenKind,
    pub span: Range<usize>,
    pub text: &'p str,
}

impl<'p> Token<'p> {
    pub(super) fn new(kind: TokenKind, span: Range<usize>, text: &'p str) -> Self {
        let text = &text[span.clone()];
        Token { kind, span, text }
    }
}

pub(super) fn main_kind(token: &Main) -> TokenKind {
    match token {
        Main::QuotedString => TokenKind::String,
        Main::LeftParen => TokenKind::LeftParen,
        Main::RightParen => TokenKind::RightParen,
        Main::Comma => TokenKind::Comma,
        Main::Equals => TokenKind::Equals,
        Main::Newline => TokenKind::Newline,
        Main::Whitespace => TokenKind::Whitespace,
        Main::Float | Main::Int | Main::Infinity => TokenKind::Number,
        Main::ControlRecord => TokenKind::RecordName,
        Main::Comment => TokenKind::Comment,
        Main::Symbol => TokenKind::Word,
        Main::Unknown => TokenKind::Unknown,
    }
}

pub(super) fn code_kind(token: &Code) -> TokenKind {
    match token {
        Code::StarStar
        | Code::Star
        | Code::SlashEq
        | Code::Slash
        | Code::Plus
        | Code::Minus
        | Code::EqEq
        | Code::LtEq
        | Code::GtEq
        | Code::Lt
        | Code::Gt
        | Code::DotEq
        | Code::DotNe
        | Code::DotLt
        | Code::DotLe
        | Code::DotGt
        | Code::DotGe
        | Code::DotAnd
        | Code::DotOr
        | Code::DotNot => TokenKind::Operator,
        Code::Equals => TokenKind::Equals,
        Code::LeftParen => TokenKind::LeftParen,
        Code::RightParen => TokenKind::RightParen,
        Code::Comma => TokenKind::Comma,
        Code::Ampersand => TokenKind::Continuation,
        Code::Float | Code::Int => TokenKind::Number,
        Code::ElseIfKw
        | Code::EndIfKw
        | Code::EndDoKw
        | Code::DoWhileKw
        | Code::ThenKw
        | Code::ElseKw
        | Code::EndKw
        | Code::WhileKw
        | Code::CallKw
        | Code::ExitKw
        | Code::IfKw
        | Code::DoKw => TokenKind::Keyword,
        Code::Ident => TokenKind::Name,
        Code::Newline => TokenKind::Newline,
        Code::Whitespace => TokenKind::Whitespace,
        Code::Comment => TokenKind::Comment,
        Code::Unknown => TokenKind::Unknown,
    }
}

/// Every token under `root` in order. The tokens of abbreviated code replace the
/// control-record tokens that the same text was first read as.
pub(super) fn flatten(root: &CstNode, tokens: &[SpannedToken]) -> Vec<(TokenKind, Range<usize>)> {
    fn walk(node: &CstNode, tokens: &[SpannedToken], out: &mut Vec<(TokenKind, Range<usize>)>) {
        for child in &node.children {
            match child {
                CstChild::Token(i) => {
                    out.push((main_kind(&tokens[*i].token), tokens[*i].span.clone()))
                }
                CstChild::Node(n) => walk(n, tokens, out),
                CstChild::CodeBlock(b) => out.extend(
                    b.tokens
                        .iter()
                        .map(|t| (code_kind(&t.token), t.span.clone())),
                ),
            }
        }
    }
    let mut out = Vec::new();
    walk(root, tokens, &mut out);
    out
}
