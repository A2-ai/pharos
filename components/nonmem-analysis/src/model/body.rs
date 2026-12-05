//! The abbreviated code of `$PK`, `$ERROR`, `$DES` and `$PRED`, as a flat list of
//! statements that remember their nesting.

use std::ops::Range;

use nonmem_parser::syntax::{Expr, RecordKind, Stmt};

/// A name as written, with the text in upper case: NM-TRAN ignores case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub text: String,
    pub span: Range<usize>,
}

/// An array element or a function call: `THETA(1)`, `A(2)`, `EXP(X)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub name: Name,
    /// The whole call.
    pub span: Range<usize>,
    /// The span of each argument.
    pub args: Vec<Range<usize>>,
    /// The argument when there is one and it is a whole number: `1` in `THETA(1)`.
    pub index: Option<usize>,
    /// The argument when there is one and it is a name: `CL` in `THETA(CL)`.
    pub label: Option<Name>,
}

/// What a statement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    Assign,
    /// `IF (...) THEN` or a one-line `IF`.
    If,
    /// The `ELSE` part of a block `IF`.
    Else,
    DoWhile,
    Call,
    Exit,
    /// A line kept as written, such as verbatim FORTRAN or `INCLUDE`.
    Verbatim,
    /// A line the parser could not read.
    Damaged,
}

/// One statement.
#[derive(Debug, Clone)]
pub struct Statement {
    pub kind: StatementKind,
    pub span: Range<usize>,
    /// The `IF`, `ELSE` or `DO WHILE` that holds it, as an index into the body.
    pub parent: Option<usize>,
    /// It runs only on some paths: inside an `IF` or `ELSE` branch or a loop.
    pub conditional: bool,
    pub in_loop: bool,
    /// The variable assigned: `CL` in `CL = ...`, `A` in `A(1) = ...`.
    pub target: Option<Name>,
    /// The index of an assigned array element: `1` in `DADT(1) = ...`.
    pub target_index: Option<usize>,
    /// The right-hand side of an assignment, or the condition.
    pub value: Option<Range<usize>>,
    /// Every name read, in order: in the value, the condition and the target's indices.
    pub reads: Vec<Name>,
    /// Every call and array element, in order, nested ones included.
    pub calls: Vec<Call>,
}

/// The code of one record.
#[derive(Debug, Clone)]
pub struct Body {
    /// The index of the record in [`Model::records`](super::Model::records).
    pub record: usize,
    pub kind: RecordKind,
    pub span: Range<usize>,
    pub statements: Vec<Statement>,
}

impl Body {
    pub(crate) fn new(
        record: usize,
        kind: RecordKind,
        code: &nonmem_parser::syntax::CodeBlock,
    ) -> Body {
        let mut body = Body {
            record,
            kind,
            span: code.span(),
            statements: Vec::new(),
        };
        let mut walk = Walk {
            out: &mut body.statements,
        };
        for stmt in code.statements() {
            walk.statement(stmt, None, false, false);
        }
        body
    }

    /// The statements whose span contains `offset`, innermost last.
    pub fn statements_at(&self, offset: usize) -> impl Iterator<Item = (usize, &Statement)> {
        self.statements
            .iter()
            .enumerate()
            .filter(move |(_, s)| s.span.start <= offset && offset <= s.span.end)
    }
}

struct Walk<'a> {
    out: &'a mut Vec<Statement>,
}

impl Walk<'_> {
    fn push(&mut self, s: Statement) -> usize {
        self.out.push(s);
        self.out.len() - 1
    }

    fn statement(&mut self, stmt: Stmt, parent: Option<usize>, conditional: bool, in_loop: bool) {
        let mut s = Statement {
            kind: StatementKind::Verbatim,
            span: stmt.span(),
            parent,
            conditional,
            in_loop,
            target: None,
            target_index: None,
            value: None,
            reads: Vec::new(),
            calls: Vec::new(),
        };
        match stmt {
            Stmt::Assign(a) => {
                s.kind = StatementKind::Assign;
                s.target = a.target().map(|t| name(&t));
                let indices: Vec<Expr> = a.indices().collect();
                if let [Expr::Number(n)] = indices.as_slice() {
                    s.target_index = n.text.parse().ok();
                }
                for e in &indices {
                    expr(e, &mut s);
                }
                if let Some(v) = a.value() {
                    s.value = Some(v.span());
                    expr(&v, &mut s);
                }
                self.push(s);
            }
            Stmt::If(i) => {
                s.kind = StatementKind::If;
                if let Some(c) = i.condition() {
                    s.value = Some(c.span());
                    expr(&c, &mut s);
                }
                let me = self.push(s);
                for t in i.then_branch() {
                    self.statement(t, Some(me), true, in_loop);
                }
                let mut else_branch = i.else_branch().peekable();
                if else_branch.peek().is_some() {
                    let first = else_branch.peek().map(|s| s.span().start).unwrap_or(0);
                    let end = self.out[me].span.end;
                    let e = self.push(Statement {
                        kind: StatementKind::Else,
                        span: first..end,
                        parent,
                        conditional: true,
                        in_loop,
                        target: None,
                        target_index: None,
                        value: None,
                        reads: Vec::new(),
                        calls: Vec::new(),
                    });
                    for t in else_branch {
                        self.statement(t, Some(e), true, in_loop);
                    }
                }
            }
            Stmt::DoWhile(d) => {
                s.kind = StatementKind::DoWhile;
                if let Some(c) = d.condition() {
                    s.value = Some(c.span());
                    expr(&c, &mut s);
                }
                let me = self.push(s);
                for t in d.body() {
                    self.statement(t, Some(me), true, true);
                }
            }
            Stmt::Call(_) => {
                s.kind = StatementKind::Call;
                self.push(s);
            }
            Stmt::Exit(_) => {
                s.kind = StatementKind::Exit;
                self.push(s);
            }
            Stmt::Damaged(_) => {
                s.kind = StatementKind::Damaged;
                self.push(s);
            }
            _ => {
                self.push(s);
            }
        }
    }
}

fn name(t: &nonmem_parser::syntax::Token) -> Name {
    Name {
        text: t.text.to_ascii_uppercase(),
        span: t.span.clone(),
    }
}

/// Record every name and call in `e`.
fn expr(e: &Expr, s: &mut Statement) {
    match e {
        Expr::Number(_) => {}
        Expr::Name(t) => s.reads.push(name(t)),
        Expr::Call(c) => {
            let args: Vec<Expr> = c.args().collect();
            if let Some(n) = c.name() {
                let (index, label) = match args.as_slice() {
                    [Expr::Number(n)] => (n.text.parse().ok(), None),
                    [Expr::Name(t)] => (None, Some(name(t))),
                    _ => (None, None),
                };
                s.calls.push(Call {
                    name: name(&n),
                    span: e.span(),
                    args: args.iter().map(Expr::span).collect(),
                    index,
                    label,
                });
            }
            // A label in `THETA(CL)` names a parameter, not a variable.
            let parameter = c.name().is_some_and(|n| {
                matches!(
                    n.text.to_ascii_uppercase().as_str(),
                    "THETA" | "ETA" | "EPS" | "ERR"
                )
            });
            for a in &args {
                if !(parameter && matches!(a, Expr::Name(_))) {
                    expr(a, s);
                }
            }
        }
        Expr::Unary(u) => {
            if let Some(o) = u.operand() {
                expr(&o, s);
            }
        }
        Expr::Binary(b) => {
            for side in [b.lhs(), b.rhs()].into_iter().flatten() {
                expr(&side, s);
            }
        }
        Expr::Paren(p) => {
            if let Some(i) = p.inner() {
                expr(&i, s);
            }
        }
        _ => {}
    }
}
