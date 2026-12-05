//! Records and their items.

use std::ops::Range;

use crate::cst::{CstChild, CstNode, NodeKind};
use crate::lexer::Token as Main;

use super::code::CodeBlock;
use super::token::main_kind;
use super::{Parse, RecordKind, Token, TokenKind, node_span};

/// One control record, from its header to the next record.
#[derive(Clone, Copy)]
pub struct Record<'p> {
    parse: &'p Parse,
    node: &'p CstNode,
    /// Where the next record starts, or the end of the text.
    end: usize,
}

impl<'p> Record<'p> {
    pub(super) fn new(parse: &'p Parse, node: &'p CstNode, end: usize) -> Self {
        Record { parse, node, end }
    }

    /// What the header names, if it names a record the parser reads.
    pub fn kind(&self) -> Option<RecordKind> {
        self.name().and_then(RecordKind::resolve)
    }

    /// The name as written, without the `$`: `THE` for `$THE`. `None` for a `$` alone and
    /// for text before the first record.
    pub fn name(&self) -> Option<&'p str> {
        let name = self.header()?.text.strip_prefix('$')?;
        (!name.is_empty()).then_some(name)
    }

    /// The header token, such as `$THETA`.
    pub fn header(&self) -> Option<Token<'p>> {
        match self.node.children.first() {
            Some(CstChild::Token(i)) if self.parse.tokens[*i].token == Main::ControlRecord => {
                Some(self.parse.main_token(*i))
            }
            _ => None,
        }
    }

    /// From the header to the last token that is not trivia.
    pub fn span(&self) -> Range<usize> {
        self.parse.trim(node_span(self.node, &self.parse.tokens))
    }

    /// From the header to where the next record starts, or to the end of the text:
    /// the comments and blank lines after the record included. Text typed there belongs
    /// to this record.
    pub fn region(&self) -> Range<usize> {
        node_span(self.node, &self.parse.tokens).start..self.end
    }

    pub fn text(&self) -> &'p str {
        &self.parse.text[self.span()]
    }

    /// The parser could not read this record. It has no items and no code.
    pub fn is_damaged(&self) -> bool {
        self.node.kind == NodeKind::Bogus
    }

    /// The items of the record, in order. A record the parser does not read, such as
    /// `$MODEL`, has one [`ItemKind::Word`] per word, number, string and punctuation mark.
    pub fn items(&self) -> impl Iterator<Item = Item<'p>> + use<'p> {
        let parse = self.parse;
        let children: &'p [CstChild] = if self.is_damaged() {
            &[]
        } else {
            &self.node.children[1..]
        };
        children.iter().filter_map(move |c| match c {
            CstChild::Node(node) => Some(Item::node(parse, node)),
            CstChild::Token(i) if !main_kind(&parse.tokens[*i].token).is_trivia() => {
                Some(Item::token(parse, *i))
            }
            _ => None,
        })
    }

    /// The abbreviated code of `$PK`, `$ERROR`, `$DES` and `$PRED`.
    pub fn code(&self) -> Option<CodeBlock<'p>> {
        // The code starts where what comes before it in the record ends.
        let mut start = node_span(self.node, &self.parse.tokens).start;
        for c in &self.node.children {
            match c {
                CstChild::Token(i) => start = self.parse.tokens[*i].span.end,
                CstChild::Node(n) => start = node_span(n, &self.parse.tokens).end,
                CstChild::CodeBlock(block) => {
                    return Some(CodeBlock::new(self.parse, block, start));
                }
            }
        }
        None
    }
}

/// What an item of a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ItemKind {
    /// A column of `$INPUT`: `ID`, `DOSE=AMT`, `DATE=DROP`.
    Column,
    /// An option with a value: `METHOD=1`, `IGNORE=(ID.EQ.1)`, `IGNORE=#`.
    Option,
    /// A word on its own: the file name of `$DATA`, `ADVAN4`, `FIX`, `NOPRINT`,
    /// `ETAS(1:LAST)`.
    Word,
    /// A filter of `IGNORE=(...)` or `ACCEPT=(...)`, inside an [`ItemKind::Option`].
    Filter,
    /// A value of `$THETA`, `$OMEGA` or `$SIGMA`, with its bounds and label, if any.
    Param,
    /// `xN` after a value: the value repeats N times.
    Repeat,
    /// `NAMES(...)`.
    Names,
    /// `VALUES(diagonal, off-diagonal)`.
    Values,
    /// `BLOCK` or `BLOCK(n)`.
    Block,
    /// `SAME` or `SAME(n)`.
    Same,
    /// `REPLACE ...` in `$ABBREVIATED`.
    Replace,
    /// `DECLARE ...` in `$ABBREVIATED`.
    Declare,
    /// Text the parser could not read.
    Damaged,
}

#[derive(Clone, Copy)]
enum ItemRepr<'p> {
    Node(&'p CstNode),
    Token(usize),
}

/// One item of a record.
#[derive(Clone, Copy)]
pub struct Item<'p> {
    parse: &'p Parse,
    repr: ItemRepr<'p>,
}

impl<'p> Item<'p> {
    fn node(parse: &'p Parse, node: &'p CstNode) -> Self {
        Item {
            parse,
            repr: ItemRepr::Node(node),
        }
    }

    fn token(parse: &'p Parse, index: usize) -> Self {
        Item {
            parse,
            repr: ItemRepr::Token(index),
        }
    }

    pub fn kind(&self) -> ItemKind {
        let ItemRepr::Node(node) = self.repr else {
            return ItemKind::Word;
        };
        match node.kind {
            NodeKind::InputColumn => ItemKind::Column,
            NodeKind::KeyValue => ItemKind::Option,
            NodeKind::Filter => ItemKind::Filter,
            NodeKind::Param => ItemKind::Param,
            NodeKind::Repeat => ItemKind::Repeat,
            NodeKind::ParamNames => ItemKind::Names,
            NodeKind::ParamValues => ItemKind::Values,
            NodeKind::Block => ItemKind::Block,
            NodeKind::Same => ItemKind::Same,
            NodeKind::Replace => ItemKind::Replace,
            NodeKind::Declare => ItemKind::Declare,
            NodeKind::Bogus => ItemKind::Damaged,
            _ => ItemKind::Word,
        }
    }

    /// From the first to the last token that is not trivia.
    pub fn span(&self) -> Range<usize> {
        match self.repr {
            ItemRepr::Node(node) => self.parse.trim(node_span(node, &self.parse.tokens)),
            ItemRepr::Token(i) => self.parse.tokens[i].span.clone(),
        }
    }

    pub fn text(&self) -> &'p str {
        &self.parse.text[self.span()]
    }

    /// The word that names the item: the column of a [`ItemKind::Column`], the option,
    /// the word itself, the label of a [`ItemKind::Param`] (`CL` in `CL=(0,1)`), or
    /// `BLOCK`, `SAME`, `NAMES`, `VALUES`, `REPLACE`, `DECLARE` or `xN`. `None` for a
    /// filter, a damaged item and a value without a label.
    pub fn key(&self) -> Option<Token<'p>> {
        let ItemRepr::Node(node) = self.repr else {
            return Some(self.parse.main_token(self.token_index()?));
        };
        let i = self.key_index(node)?;
        Some(self.parse.main_token(i))
    }

    /// The words, numbers and strings after the key, looking inside parentheses but not
    /// into nested items: `AMT` in `DOSE=AMT`, `0`, `1` and `2` in `(0,1,2) FIX`, `2` in
    /// `BLOCK(2)`, `1:LAST` in `ETAS(1:LAST)`. For a filter, every word of the filter.
    pub fn values(&self) -> Vec<Token<'p>> {
        let ItemRepr::Node(node) = self.repr else {
            return Vec::new();
        };
        let key = self.key_index(node);
        let mut out = Vec::new();
        let mut push = |i: usize| {
            let kind = main_kind(&self.parse.tokens[i].token);
            if Some(i) != key && is_value(kind) {
                out.push(self.parse.main_token(i));
            }
        };
        for child in &node.children {
            match child {
                CstChild::Token(i) => push(*i),
                CstChild::Node(n) if n.kind == NodeKind::Parens => {
                    for c in &n.children {
                        if let CstChild::Token(i) = c {
                            push(*i);
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Items inside this one, looking inside parentheses: the filters of an option, and
    /// the `FIX` and `xN` of a value.
    pub fn items(&self) -> Vec<Item<'p>> {
        let ItemRepr::Node(node) = self.repr else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for child in &node.children {
            if let CstChild::Node(n) = child {
                if n.kind == NodeKind::Parens {
                    for c in &n.children {
                        if let CstChild::Node(inner) = c {
                            out.push(Item::node(self.parse, inner));
                        }
                    }
                } else {
                    out.push(Item::node(self.parse, n));
                }
            }
        }
        out
    }

    /// Every token of the item, from the first to the last that is not trivia.
    pub fn tokens(&self) -> impl Iterator<Item = Token<'p>> + use<'p> {
        let span = self.span();
        let parse = self.parse;
        let start = parse.flat.partition_point(|(_, s)| s.start < span.start);
        parse.flat[start..]
            .iter()
            .take_while(move |(_, s)| s.end <= span.end)
            .map(move |(kind, s)| Token::new(*kind, s.clone(), &parse.text))
    }

    fn token_index(&self) -> Option<usize> {
        match self.repr {
            ItemRepr::Token(i) => Some(i),
            ItemRepr::Node(_) => None,
        }
    }

    fn key_index(&self, node: &CstNode) -> Option<usize> {
        let mut tokens = node.children.iter().filter_map(|c| match c {
            CstChild::Token(i) if !main_kind(&self.parse.tokens[*i].token).is_trivia() => {
                Some(Some(*i))
            }
            CstChild::Token(_) => None,
            _ => Some(None),
        });
        let first = tokens.next()??;
        match node.kind {
            NodeKind::Filter | NodeKind::Bogus => None,
            NodeKind::Param => {
                let next = tokens.next()??;
                (self.parse.tokens[next].token == Main::Equals).then_some(first)
            }
            _ => Some(first),
        }
    }
}

fn is_value(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Word | TokenKind::Number | TokenKind::String | TokenKind::Unknown
    )
}
