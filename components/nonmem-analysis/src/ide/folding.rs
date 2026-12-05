//! Folding ranges and selection ranges.

use std::ops::Range;

use nonmem_parser::syntax::TokenKind;

use crate::Analysis;
use crate::model::{Body, StatementKind};

/// What a fold hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldKind {
    /// A whole record, from its header.
    Record,
    /// The statements of an `IF`, `ELSE` or `DO WHILE` block, from its first line.
    Block,
    /// A run of comment lines.
    Comment,
}

/// A range that can be folded. It always spans more than one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    pub range: Range<usize>,
    pub kind: FoldKind,
}

/// Every fold of the text, in order.
pub fn folding(a: &Analysis) -> Vec<Fold> {
    let text = a.text();
    let mut out = Vec::new();
    for r in &a.model().records {
        out.push(Fold {
            range: r.span.clone(),
            kind: FoldKind::Record,
        });
    }
    for body in &a.model().bodies {
        blocks(a, body, &mut out);
    }
    comments(text, &mut out);
    out.retain(|f| {
        f.range.start < f.range.end && text.get(f.range.clone()).is_some_and(|s| s.contains('\n'))
    });
    out.sort_by_key(|f| (f.range.start, f.range.end));
    out.dedup_by(|x, y| x.range == y.range);
    out
}

/// A fold for each branch of each block `IF` and each `DO WHILE`, from the line that opens
/// it to its last statement, so the line that closes it stays in view.
fn blocks(a: &Analysis, body: &Body, out: &mut Vec<Fold>) {
    let s = &body.statements;
    let last_child = |parent: usize| {
        s.iter()
            .filter(|c| c.parent == Some(parent))
            .map(|c| c.span.end)
            .max()
    };
    for (i, stmt) in s.iter().enumerate() {
        let start = match stmt.kind {
            StatementKind::If | StatementKind::DoWhile => stmt.span.start,
            StatementKind::Else => {
                // `ELSEIF` holds one `IF` that starts at the keyword and folds on its own.
                let elseif = s.iter().any(|c| {
                    c.parent == Some(i)
                        && c.kind == StatementKind::If
                        && c.span.start == stmt.span.start
                        && a.text()
                            .get(c.span.start..c.span.start + 6)
                            .is_some_and(|k| k.eq_ignore_ascii_case("ELSEIF"))
                });
                if elseif {
                    continue;
                }
                // The span of an `ELSE` starts at its first statement; the fold starts at
                // the keyword.
                let keyword = a
                    .parse()
                    .tokens()
                    .take_while(|t| t.span.end <= stmt.span.start)
                    .filter(|t| t.kind == TokenKind::Keyword && t.text.eq_ignore_ascii_case("ELSE"))
                    .last();
                match keyword {
                    Some(k) if k.span.start >= body.span.start => k.span.start,
                    _ => stmt.span.start,
                }
            }
            _ => continue,
        };
        if let Some(end) = last_child(i) {
            out.push(Fold {
                range: start..end,
                kind: FoldKind::Block,
            });
        }
    }
}

/// Runs of two or more lines that hold only a comment.
fn comments(text: &str, out: &mut Vec<Fold>) {
    let mut run: Option<Range<usize>> = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches('\n');
        let trimmed = body.trim_start();
        if trimmed.starts_with(';') {
            let first = start + (body.len() - trimmed.len());
            let end = start + body.trim_end().len();
            run = Some(run.map_or(first..end, |r| r.start..end));
        } else if let Some(r) = run.take() {
            out.push(Fold {
                range: r,
                kind: FoldKind::Comment,
            });
        }
        start += line.len();
    }
    if let Some(r) = run {
        out.push(Fold {
            range: r,
            kind: FoldKind::Comment,
        });
    }
}

/// The ranges to grow a selection through from `offset`, innermost first, each containing
/// the one before: the token, the expressions and statement around it, the enclosing
/// blocks, the record, then the whole text.
pub fn selection_ranges(a: &Analysis, offset: usize) -> Vec<Range<usize>> {
    let text = a.text();
    let offset = offset.min(text.len());
    let inside = |r: &Range<usize>| r.start <= offset && offset <= r.end;
    let mut candidates: Vec<Range<usize>> = Vec::new();
    let parse = a.parse();
    // Between `1` and `)` in `ETA(1)`, the number is meant rather than the parenthesis.
    let wordy = |k: TokenKind| {
        matches!(
            k,
            TokenKind::Name | TokenKind::Word | TokenKind::Number | TokenKind::String
        )
    };
    let here = parse
        .token_at(offset)
        .filter(|t| !t.kind.is_trivia() && inside(&t.span));
    let before = offset
        .checked_sub(1)
        .and_then(|o| parse.token_at(o))
        .filter(|t| !t.kind.is_trivia() && t.span.end == offset);
    let token = match (here, before) {
        (Some(h), Some(b)) if !wordy(h.kind) && wordy(b.kind) => Some(b),
        (Some(h), _) => Some(h),
        (None, b) => b,
    };
    candidates.extend(token.map(|t| t.span));
    let m = a.model();
    if let Some((record, r)) = m.record_at(offset) {
        if let Some((_, body)) = m.body_of(record) {
            for (_, s) in body.statements_at(offset) {
                candidates.push(s.span.clone());
                candidates.extend(s.value.clone());
                candidates.extend(s.target.as_ref().map(|t| t.span.clone()));
                for c in &s.calls {
                    candidates.push(c.span.clone());
                    candidates.extend(c.args.iter().cloned());
                }
            }
        } else if let Some(rec) = parse.records().nth(record) {
            let mut items: Vec<_> = rec.items().collect();
            while let Some(item) = items.pop() {
                candidates.push(item.span());
                items.extend(item.items());
            }
        }
        candidates.push(r.span.clone());
        candidates.push(r.region.clone());
    }
    candidates.push(0..text.len());
    candidates.retain(|r| inside(r) && r.end <= text.len());
    candidates.sort_by_key(|r| (r.len(), std::cmp::Reverse(r.start)));
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in candidates {
        let grows = out
            .last()
            .is_none_or(|l| r.start <= l.start && l.end <= r.end && r != *l);
        if grows {
            out.push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests;
