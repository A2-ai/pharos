//! Abbreviated code: statements and expressions.

use std::ops::Range;

use crate::cst::{NmtranChild, NmtranCodeBlock, NmtranNode, NmtranNodeKind as K};
use crate::nmtran::NmtranToken as T;

use super::Parse;
use super::token::{Token, code_kind};

/// The abbreviated code of one record.
#[derive(Clone, Copy)]
pub struct CodeBlock<'p> {
    parse: &'p Parse,
    block: &'p NmtranCodeBlock,
    /// Where the code starts, which a block without tokens cannot say.
    start: usize,
}

/// What every view of code carries: the text, and the tokens of its block.
#[derive(Clone, Copy)]
struct Ctx<'p> {
    parse: &'p Parse,
    block: &'p NmtranCodeBlock,
    start: usize,
}

impl<'p> Ctx<'p> {
    fn token(self, i: usize) -> Token<'p> {
        let t = &self.block.tokens[i];
        Token::new(code_kind(&t.token), t.span.clone(), &self.parse.text)
    }

    fn kind(self, i: usize) -> &'p T {
        &self.block.tokens[i].token
    }

    fn span(self, node: &NmtranNode) -> Range<usize> {
        fn first(n: &NmtranNode) -> Option<usize> {
            n.children.iter().find_map(|c| match c {
                NmtranChild::Token(i) => Some(*i),
                NmtranChild::Node(n) => first(n),
            })
        }
        fn last(n: &NmtranNode) -> Option<usize> {
            n.children.iter().rev().find_map(|c| match c {
                NmtranChild::Token(i) => Some(*i),
                NmtranChild::Node(n) => last(n),
            })
        }
        match (first(node), last(node)) {
            (Some(a), Some(b)) => self
                .parse
                .trim(self.block.tokens[a].span.start..self.block.tokens[b].span.end),
            _ => self.start..self.start,
        }
    }

    /// The statements among `children`.
    fn statements(self, children: &'p [NmtranChild]) -> impl Iterator<Item = Stmt<'p>> + use<'p> {
        children.iter().filter_map(move |c| match c {
            NmtranChild::Node(n) => Stmt::new(self, n),
            NmtranChild::Token(_) => None,
        })
    }

    fn expr(self, child: &'p NmtranChild) -> Option<Expr<'p>> {
        match child {
            NmtranChild::Token(i) => match self.kind(*i) {
                T::Int | T::Float => Some(Expr::Number(self.token(*i))),
                T::Ident => Some(Expr::Name(self.token(*i))),
                _ => None,
            },
            NmtranChild::Node(n) => {
                let view = Node { cx: self, node: n };
                match n.kind {
                    K::BinaryExpr => Some(Expr::Binary(Binary(view))),
                    K::UnaryExpr => Some(Expr::Unary(Unary(view))),
                    K::ParenExpr => Some(Expr::Paren(Paren(view))),
                    K::FunctionCall => Some(Expr::Call(CallExpr(view))),
                    _ => None,
                }
            }
        }
    }

    fn exprs(self, children: &'p [NmtranChild]) -> impl Iterator<Item = Expr<'p>> + use<'p> {
        children.iter().filter_map(move |c| self.expr(c))
    }

    /// The expressions in the argument list among `children`.
    fn args(self, children: &'p [NmtranChild]) -> impl Iterator<Item = Expr<'p>> + use<'p> {
        children
            .iter()
            .filter_map(|c| match c {
                NmtranChild::Node(n) if n.kind == K::ArgList => Some(&n.children[..]),
                _ => None,
            })
            .flat_map(move |args| self.exprs(args))
    }

    /// The index of the first token child of kind `kind`.
    fn position(self, children: &[NmtranChild], kind: T) -> Option<usize> {
        children
            .iter()
            .position(|c| matches!(c, NmtranChild::Token(i) if *self.kind(*i) == kind))
    }
}

impl<'p> CodeBlock<'p> {
    pub(super) fn new(parse: &'p Parse, block: &'p NmtranCodeBlock, start: usize) -> Self {
        CodeBlock {
            parse,
            block,
            start,
        }
    }

    fn cx(&self) -> Ctx<'p> {
        Ctx {
            parse: self.parse,
            block: self.block,
            start: self.start,
        }
    }

    /// The span from the first token after the header to the end of the record. Empty
    /// code has an empty span where it would start.
    pub fn span(&self) -> Range<usize> {
        match (self.block.tokens.first(), self.block.tokens.last()) {
            (Some(a), Some(b)) => a.span.start..b.span.end,
            _ => self.start..self.start,
        }
    }

    /// The statements at the top level, in order.
    pub fn statements(&self) -> impl Iterator<Item = Stmt<'p>> + use<'p> {
        self.cx().statements(&self.block.children)
    }

    /// The tokens of the code, in order.
    pub fn tokens(&self) -> impl Iterator<Item = Token<'p>> + use<'p> {
        let cx = self.cx();
        (0..self.block.tokens.len()).map(move |i| cx.token(i))
    }
}

#[derive(Clone, Copy)]
struct Node<'p> {
    cx: Ctx<'p>,
    node: &'p NmtranNode,
}

impl<'p> Node<'p> {
    fn span(&self) -> Range<usize> {
        self.cx.span(self.node)
    }

    fn text(&self) -> &'p str {
        &self.cx.parse.text[self.span()]
    }

    fn children(&self) -> &'p [NmtranChild] {
        &self.node.children
    }

    fn tokens(&self) -> Vec<Token<'p>> {
        fn walk<'p>(cx: Ctx<'p>, n: &NmtranNode, out: &mut Vec<Token<'p>>) {
            for c in &n.children {
                match c {
                    NmtranChild::Token(i) => out.push(cx.token(*i)),
                    NmtranChild::Node(n) => walk(cx, n, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(self.cx, self.node, &mut out);
        out
    }

    /// The condition between the first `(` and its `)`.
    fn condition(&self) -> Option<Expr<'p>> {
        let open = self.cx.position(self.children(), T::LeftParen)?;
        self.cx.exprs(&self.children()[open + 1..]).next()
    }

    /// The children after the `)` that closes the condition.
    fn after_condition(&self) -> &'p [NmtranChild] {
        let children = self.children();
        match self.cx.position(children, T::RightParen) {
            Some(close) => &children[close + 1..],
            None => &[],
        }
    }
}

/// A statement of abbreviated code.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub enum Stmt<'p> {
    /// `NAME = value`, or `NAME(index) = value`.
    Assign(Assign<'p>),
    /// `IF (condition) statement`, or an `IF ... THEN` block.
    If(If<'p>),
    /// `DO WHILE (condition) ... ENDDO`.
    DoWhile(DoWhile<'p>),
    /// `CALL ...`.
    Call(Line<'p>),
    /// `EXIT ...`.
    Exit(Line<'p>),
    /// A line kept as written, such as verbatim FORTRAN.
    Verbatim(Line<'p>),
    /// A statement the parser could not read.
    Damaged(Line<'p>),
}

impl<'p> Stmt<'p> {
    fn new(cx: Ctx<'p>, node: &'p NmtranNode) -> Option<Self> {
        let n = Node { cx, node };
        Some(match node.kind {
            K::Assignment => Stmt::Assign(Assign(n)),
            K::If => Stmt::If(If(n)),
            K::DoWhile => Stmt::DoWhile(DoWhile(n)),
            K::Call => Stmt::Call(Line(n)),
            K::Exit => Stmt::Exit(Line(n)),
            K::Unknown => Stmt::Verbatim(Line(n)),
            K::Bogus => Stmt::Damaged(Line(n)),
            _ => return None,
        })
    }

    fn node(&self) -> Node<'p> {
        match self {
            Stmt::Assign(Assign(n))
            | Stmt::If(If(n))
            | Stmt::DoWhile(DoWhile(n))
            | Stmt::Call(Line(n))
            | Stmt::Exit(Line(n))
            | Stmt::Verbatim(Line(n))
            | Stmt::Damaged(Line(n)) => *n,
        }
    }

    pub fn span(&self) -> Range<usize> {
        self.node().span()
    }

    pub fn text(&self) -> &'p str {
        self.node().text()
    }

    /// Every token of the statement, nested statements included.
    pub fn tokens(&self) -> Vec<Token<'p>> {
        self.node().tokens()
    }
}

/// `NAME = value` or `NAME(index) = value`.
#[derive(Clone, Copy)]
pub struct Assign<'p>(Node<'p>);

impl<'p> Assign<'p> {
    /// The name assigned to.
    pub fn target(&self) -> Option<Token<'p>> {
        let i = self.0.children().iter().find_map(|c| match c {
            NmtranChild::Token(i) if *self.0.cx.kind(*i) == T::Ident => Some(*i),
            _ => None,
        })?;
        Some(self.0.cx.token(i))
    }

    /// The indices of an indexed assignment: `1` in `A(1) = 2`.
    pub fn indices(&self) -> impl Iterator<Item = Expr<'p>> + use<'p> {
        let children = self.0.children();
        let eq = self.0.cx.position(children, T::Equals).unwrap_or(0);
        self.0.cx.args(&children[..eq])
    }

    /// The value assigned.
    pub fn value(&self) -> Option<Expr<'p>> {
        let children = self.0.children();
        let eq = self.0.cx.position(children, T::Equals)?;
        self.0.cx.exprs(&children[eq + 1..]).next()
    }

    pub fn span(&self) -> Range<usize> {
        self.0.span()
    }
}

/// `IF (condition) statement`, or a block `IF (condition) THEN ... [ELSE ...] ENDIF`.
///
/// `ELSEIF (c) THEN ...` reads as an `ELSE` branch that holds one `If`, which is what it
/// means.
#[derive(Clone, Copy)]
pub struct If<'p>(Node<'p>);

impl<'p> If<'p> {
    /// The `IF` or `ELSEIF` keyword.
    pub fn keyword(&self) -> Option<Token<'p>> {
        let i = self.0.children().iter().find_map(|c| match c {
            NmtranChild::Token(i) if matches!(self.0.cx.kind(*i), T::IfKw | T::ElseIfKw) => {
                Some(*i)
            }
            _ => None,
        })?;
        Some(self.0.cx.token(i))
    }

    pub fn condition(&self) -> Option<Expr<'p>> {
        self.0.condition()
    }

    /// `IF ... THEN` with a block, rather than a one-line `IF`.
    pub fn is_block(&self) -> bool {
        self.0.cx.position(self.0.children(), T::ThenKw).is_some()
    }

    /// The statements run when the condition holds.
    pub fn then_branch(&self) -> impl Iterator<Item = Stmt<'p>> + use<'p> {
        let (then, _) = self.split();
        self.0.cx.statements(then)
    }

    /// The statements run otherwise. For an `ELSEIF`, one `If`.
    pub fn else_branch(&self) -> impl Iterator<Item = Stmt<'p>> + use<'p> {
        let (_, otherwise) = self.split();
        self.0.cx.statements(otherwise)
    }

    pub fn span(&self) -> Range<usize> {
        self.0.span()
    }

    /// The children of each branch.
    fn split(&self) -> (&'p [NmtranChild], &'p [NmtranChild]) {
        let body = self.0.after_condition();
        let cx = self.0.cx;
        let at = body.iter().position(|c| match c {
            NmtranChild::Token(i) => *cx.kind(*i) == T::ElseKw,
            NmtranChild::Node(n) => {
                n.kind == K::If
                    && If(Node { cx, node: n })
                        .keyword()
                        .is_some_and(|k| k.text.eq_ignore_ascii_case("ELSEIF"))
            }
        });
        match at {
            Some(at) => (&body[..at], &body[at..]),
            None => (body, &[]),
        }
    }
}

/// `DO WHILE (condition) ... ENDDO`.
#[derive(Clone, Copy)]
pub struct DoWhile<'p>(Node<'p>);

impl<'p> DoWhile<'p> {
    pub fn condition(&self) -> Option<Expr<'p>> {
        self.0.condition()
    }

    pub fn body(&self) -> impl Iterator<Item = Stmt<'p>> + use<'p> {
        self.0.cx.statements(self.0.after_condition())
    }

    pub fn span(&self) -> Range<usize> {
        self.0.span()
    }
}

/// A statement read as one line of tokens.
#[derive(Clone, Copy)]
pub struct Line<'p>(Node<'p>);

impl<'p> Line<'p> {
    pub fn span(&self) -> Range<usize> {
        self.0.span()
    }

    pub fn text(&self) -> &'p str {
        self.0.text()
    }
}

/// An expression.
#[derive(Clone)]
#[non_exhaustive]
pub enum Expr<'p> {
    Number(Token<'p>),
    Name(Token<'p>),
    /// A name applied to arguments: a function such as `LOG(X)`, or an indexed name such
    /// as `THETA(1)` or `A(2)`. The parser does not tell the two apart.
    Call(CallExpr<'p>),
    /// `-X`, `+X`, `.NOT. X`.
    Unary(Unary<'p>),
    Binary(Binary<'p>),
    /// `(X)`.
    Paren(Paren<'p>),
}

impl<'p> Expr<'p> {
    pub fn span(&self) -> Range<usize> {
        match self {
            Expr::Number(t) | Expr::Name(t) => t.span.clone(),
            Expr::Call(CallExpr(n))
            | Expr::Unary(Unary(n))
            | Expr::Binary(Binary(n))
            | Expr::Paren(Paren(n)) => n.span(),
        }
    }
}

/// `NAME(args)`.
#[derive(Clone, Copy)]
pub struct CallExpr<'p>(Node<'p>);

impl<'p> CallExpr<'p> {
    pub fn name(&self) -> Option<Token<'p>> {
        let i = self.0.children().iter().find_map(|c| match c {
            NmtranChild::Token(i) if *self.0.cx.kind(*i) == T::Ident => Some(*i),
            _ => None,
        })?;
        Some(self.0.cx.token(i))
    }

    pub fn args(&self) -> impl Iterator<Item = Expr<'p>> + use<'p> {
        self.0.cx.args(self.0.children())
    }
}

/// An operator and its operand.
#[derive(Clone, Copy)]
pub struct Unary<'p>(Node<'p>);

impl<'p> Unary<'p> {
    pub fn op(&self) -> Option<Token<'p>> {
        operator(self.0)
    }

    pub fn operand(&self) -> Option<Expr<'p>> {
        self.0.cx.exprs(self.0.children()).next()
    }
}

/// Two operands and the operator between them.
#[derive(Clone, Copy)]
pub struct Binary<'p>(Node<'p>);

impl<'p> Binary<'p> {
    pub fn op(&self) -> Option<Token<'p>> {
        operator(self.0)
    }

    pub fn lhs(&self) -> Option<Expr<'p>> {
        self.0.cx.exprs(self.0.children()).next()
    }

    pub fn rhs(&self) -> Option<Expr<'p>> {
        self.0.cx.exprs(self.0.children()).nth(1)
    }
}

/// `(X)`.
#[derive(Clone, Copy)]
pub struct Paren<'p>(Node<'p>);

impl<'p> Paren<'p> {
    pub fn inner(&self) -> Option<Expr<'p>> {
        self.0.cx.exprs(self.0.children()).next()
    }
}

fn operator(n: Node<'_>) -> Option<Token<'_>> {
    let i = n.children().iter().find_map(|c| match c {
        NmtranChild::Token(i) if code_kind(n.cx.kind(*i)) == super::TokenKind::Operator => Some(*i),
        _ => None,
    })?;
    Some(n.cx.token(i))
}
