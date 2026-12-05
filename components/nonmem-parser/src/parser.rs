use std::ops::Range;

use crate::cst::{CstChild, CstNode, NodeKind};
use crate::errors::{Diagnostic, ParseErrorKind};
use crate::lexer;
use crate::lexer::{SpannedToken, Token};
use crate::nmtran::NmtranParser;
use crate::nmtran::lex_nmtran;
use crate::record_kind::RecordKind;

/// Each data item label consists of letters (A-Z) and numerals (0-9), but it must begin with a letter.
/// Starting with NONMEM 7.1, the underscore character _ may be used in a data item
fn is_valid_label(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// How the parser treats an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Stop at the first error and return it.
    Strict,
    /// Record the error, keep the damaged text as a [`NodeKind::Bogus`] node, and go on.
    /// Recovery happens at three places only: a control record, an item of `$INPUT`,
    /// `$DATA`, `$THETA`, `$OMEGA` or `$SIGMA`, and a statement of abbreviated code.
    Recover,
}

/// The result of parsing in [`Mode::Recover`].
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Recovered {
    pub(crate) root: CstNode,
    pub(crate) tokens: Vec<SpannedToken>,
    pub(crate) source: String,
    /// In source order. Errors first reported at the same place come in the order found.
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// A position to return to when a production fails: the token index and how many
/// children the node being built had.
#[derive(Clone, Copy)]
struct Checkpoint {
    idx: usize,
    children: usize,
}

#[derive(Debug)]
pub(crate) struct Parser {
    idx: usize,
    tokens: Vec<SpannedToken>,
    source: String,
    mode: Mode,
    diagnostics: Vec<Diagnostic>,
}

impl Parser {
    pub fn new(input: &str) -> Self {
        Self::with_mode(input, Mode::Strict)
    }

    pub(crate) fn with_mode(input: &str, mode: Mode) -> Self {
        let source = input.replace("\r\n", "\n");
        let tokens = lexer::lex(&source);
        Self {
            idx: 0,
            tokens,
            source,
            mode,
            diagnostics: Vec::new(),
        }
    }

    pub fn parse(mut self) -> Result<(CstNode, Vec<SpannedToken>, String), Diagnostic> {
        let root = self.parse_root()?;
        Ok((root, self.tokens, self.source))
    }

    /// Parse the whole text, recovering from every error. Never fails.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn parse_recovering(input: &str) -> Recovered {
        let mut parser = Self::with_mode(input, Mode::Recover);
        let root = parser
            .parse_root()
            .expect("a recovering parse reports errors instead of returning them");
        Recovered {
            root,
            tokens: parser.tokens,
            source: parser.source,
            diagnostics: parser.diagnostics,
        }
    }

    fn parse_root(&mut self) -> Result<CstNode, Diagnostic> {
        let mut root = CstNode::new(NodeKind::Root);

        while self.idx < self.tokens.len() {
            self.collect_trivia(&mut root);

            match self.peek() {
                Some(t) if t.token == Token::ControlRecord => {
                    let start = self.checkpoint(&root);
                    match self.parse_record() {
                        Ok(node) => root.children.push(CstChild::Node(node)),
                        Err(d) => self.recover_record(&mut root, start, d)?,
                    }
                }
                None => break,
                Some(t) => {
                    let d = Diagnostic::parse(
                        ParseErrorKind::ExpectedRecord {
                            found: t.text.clone(),
                        },
                        t.span.clone(),
                    );
                    let start = self.checkpoint(&root);
                    self.recover_record(&mut root, start, d)?;
                }
            }
        }

        Ok(root)
    }

    fn checkpoint(&self, node: &CstNode) -> Checkpoint {
        Checkpoint {
            idx: self.idx,
            children: node.children.len(),
        }
    }

    /// The index of the first token that ends at or after `offset`.
    fn token_at(&self, offset: usize) -> usize {
        self.tokens.partition_point(|t| t.span.end <= offset)
    }

    /// Is the token at `i` the first thing on its line, after blanks?
    fn starts_line(&self, i: usize) -> bool {
        self.tokens[..i]
            .iter()
            .rev()
            .find(|t| t.token != Token::Whitespace)
            .is_none_or(|t| t.token == Token::Newline)
    }

    /// The first record header after `from` that starts a line or comes at or after the
    /// error. Text between `from` and it belongs to the damaged record.
    fn next_header(&self, from: usize, error_at: usize) -> usize {
        (from + 1..self.tokens.len())
            .find(|&i| {
                self.tokens[i].token == Token::ControlRecord
                    && (i >= error_at || self.starts_line(i))
            })
            .unwrap_or(self.tokens.len())
    }

    /// Wrap the tokens from `start` up to (not including) `end` in a `Bogus` node.
    fn bogus(&mut self, start: usize, end: usize) -> CstNode {
        let mut node = CstNode::new(NodeKind::Bogus);
        self.idx = start;
        while self.idx < end.max(start + 1).min(self.tokens.len()) {
            self.eat(&mut node);
        }
        node
    }

    /// Record `error` and continue, or return it in strict mode.
    fn report(&mut self, error: Diagnostic) -> Result<(), Diagnostic> {
        match self.mode {
            Mode::Strict => Err(error),
            Mode::Recover => {
                self.diagnostics.push(error);
                Ok(())
            }
        }
    }

    /// A record (or text where one should start) failed: keep everything from its
    /// header to the next header as one `Bogus` node.
    fn recover_record(
        &mut self,
        root: &mut CstNode,
        start: Checkpoint,
        error: Diagnostic,
    ) -> Result<(), Diagnostic> {
        let error_at = self.token_at(error.span.start);
        self.report(error)?;
        root.children.truncate(start.children);
        let end = self.next_header(start.idx, error_at);
        let node = self.bogus(start.idx, end);
        root.children.push(CstChild::Node(node));
        Ok(())
    }

    /// An item of a record failed: drop what it built, and keep its text, from where it
    /// started to the end of the line with the error, as one `Bogus` node. The node never
    /// reaches into the next record.
    fn recover_item(
        &mut self,
        node: &mut CstNode,
        start: Checkpoint,
        error: Diagnostic,
    ) -> Result<(), Diagnostic> {
        let error_at = self.token_at(error.span.start);
        self.report(error)?;
        node.children.truncate(start.children);
        let line_end = (error_at.max(start.idx)..self.tokens.len())
            .find(|&i| self.tokens[i].token == Token::Newline)
            .unwrap_or(self.tokens.len());
        let end = line_end.min(self.next_header(start.idx, error_at));
        let bogus = self.bogus(start.idx, end);
        node.children.push(CstChild::Node(bogus));
        Ok(())
    }

    /// Parse one control record. The current token is its header.
    fn parse_record(&mut self) -> Result<CstNode, Diagnostic> {
        let header = &self.tokens[self.idx];
        let name = &header.text;
        if name == "$" {
            return Err(Diagnostic::parse(
                ParseErrorKind::MissingRecordName,
                header.span.clone(),
            ));
        }
        let Some(kind) = RecordKind::resolve(name) else {
            // Unrecognized or ambiguous: pass through unparsed (still round-trips),
            // but surface it — it will not be lowered into the model.
            if self.mode == Mode::Recover {
                let d = Diagnostic::parse(
                    ParseErrorKind::UnreadRecord {
                        name: name.to_uppercase(),
                    },
                    header.span.clone(),
                );
                self.diagnostics.push(d);
                return Ok(self.parse_unknown_record());
            }
            log::warn!(
                "control record '{}' not recognized; passing it \
                 through unparsed — it will not be lowered into the model",
                name.to_uppercase()
            );
            return Ok(self.parse_unknown_record());
        };
        match kind {
            RecordKind::Problem => self.parse_problem(),
            RecordKind::Input => self.parse_input(),
            RecordKind::Data => self.parse_data(),
            RecordKind::Subroutines => self.parse_subroutines(),
            RecordKind::Theta => self.parse_theta(),
            RecordKind::Omega => self.parse_omega(),
            RecordKind::Sigma => self.parse_sigma(),
            RecordKind::Estimation => self.parse_estimation(),
            RecordKind::Table => self.parse_table(),
            RecordKind::Simulation => self.parse_simulation(),
            RecordKind::Covariance => self.parse_covariance(),
            RecordKind::Abbreviated => self.parse_abbreviated(),
            RecordKind::Pk => self.parse_code_block(NodeKind::Pk),
            RecordKind::Error => self.parse_code_block(NodeKind::ErrorBlock),
            RecordKind::Des => self.parse_code_block(NodeKind::Des),
            RecordKind::Pred => self.parse_code_block(NodeKind::Pred),
            RecordKind::Msfi => self.parse_msfi(),
        }
    }

    /// Swallow an unrecognized `$RECORD` and its tokens into an [`NodeKind::UnknownRecord`]
    /// node. The tokens are preserved so the record round-trips verbatim, but lowering
    /// ignores it (it is never turned into a typed AST record).
    fn parse_unknown_record(&mut self) -> CstNode {
        let mut unknown = CstNode::new(NodeKind::UnknownRecord);
        self.eat(&mut unknown);
        while !self.at_end_of_record() {
            self.eat(&mut unknown);
        }
        unknown
    }

    fn peek(&self) -> Option<&SpannedToken> {
        self.tokens.get(self.idx)
    }

    fn peek_or_eof(&self, expected: &[Token]) -> Result<&SpannedToken, Diagnostic> {
        if let Some(t) = self.peek() {
            Ok(t)
        } else {
            Err(Diagnostic::parse(
                ParseErrorKind::UnexpectedEof {
                    expected: expected.to_vec(),
                },
                self.eof_span(),
            ))
        }
    }

    fn eof_span(&self) -> Range<usize> {
        self.tokens
            .last()
            .map(|t| t.span.end..t.span.end)
            .unwrap_or(0..0)
    }

    fn peek_non_trivia(&self) -> Option<&SpannedToken> {
        let mut i = self.idx;
        while i < self.tokens.len() {
            match self.tokens[i].token {
                Token::Whitespace | Token::Newline | Token::Comment => i += 1,
                _ => return Some(&self.tokens[i]),
            }
        }
        None
    }

    fn expect(&mut self, expected: Token, node: &mut CstNode) -> Result<usize, Diagnostic> {
        self.collect_trivia(node);
        match self.peek() {
            Some(tok) if tok.token == expected => {
                let idx = self.idx;
                self.eat(node);
                Ok(idx)
            }
            Some(tok) => Err(Diagnostic::parse(
                ParseErrorKind::UnexpectedToken {
                    expected: vec![expected],
                    found: tok.token.clone(),
                },
                tok.span.clone(),
            )),
            None => Err(Diagnostic::parse(
                ParseErrorKind::UnexpectedEof {
                    expected: vec![expected],
                },
                self.eof_span(),
            )),
        }
    }

    fn eat(&mut self, node: &mut CstNode) {
        node.children.push(CstChild::Token(self.idx));
        self.idx += 1;
    }

    fn collect_trivia(&mut self, node: &mut CstNode) {
        while let Some(tok) = self.peek() {
            match tok.token {
                Token::Whitespace | Token::Newline | Token::Comment => {
                    node.children.push(CstChild::Token(self.idx));
                    self.idx += 1;
                }
                _ => break,
            }
        }
    }

    /// Look ahead to see if current Symbol is followed by = (possibly with trivia in between)
    fn peek_is_named_param(&self) -> bool {
        let mut i = self.idx;
        if !matches!(self.tokens.get(i), Some(t) if t.token == Token::Symbol) {
            return false;
        }
        i += 1;
        while matches!(self.tokens.get(i), Some(t) if matches!(t.token, Token::Whitespace | Token::Newline))
        {
            i += 1;
        }
        matches!(self.tokens.get(i), Some(t) if t.token == Token::Equals)
    }

    fn at_end_of_record(&self) -> bool {
        match self.peek_non_trivia() {
            None => true,
            Some(tok) => tok.token == Token::ControlRecord,
        }
    }

    fn parse_code_block(&mut self, kind: NodeKind) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(kind);

        // Eat the control record token (e.g. $PK)
        let body_start = self.tokens[self.idx].span.end;
        self.eat(&mut node);

        // Skip all main-lexer tokens until the next record or EOF.
        // These tokens are incorrectly tokenized by the main lexer,
        // so we discard them and re-lex with the NMTRAN tokenizer.
        while !self.at_end_of_record() {
            self.idx += 1;
        }

        let body_end = if self.idx < self.tokens.len() {
            self.tokens[self.idx].span.start
        } else {
            self.source.len()
        };

        let body_text = &self.source[body_start..body_end];
        let nmtran_tokens = lex_nmtran(body_text, body_start);
        let code_block = match self.mode {
            Mode::Strict => NmtranParser::parse(nmtran_tokens)?,
            Mode::Recover => {
                let (block, diagnostics) = NmtranParser::parse_recovering(nmtran_tokens);
                self.diagnostics.extend(diagnostics);
                block
            }
        };
        node.children.push(CstChild::CodeBlock(code_block));

        Ok(node)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.1.%20$PROBLEM%20Record
    //
    // The problem text is the rest of the record's line, taken literally: a
    // `$` inside it (`$PROBLEM run 1 ($PRED version)`) is part of the title,
    // not the start of a new record. The record ends at the first newline;
    // whatever follows is parsed as usual.
    fn parse_problem(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Problem);
        self.eat(&mut node);
        while let Some(tok) = self.tokens.get(self.idx) {
            let is_newline = tok.token == Token::Newline;
            self.eat(&mut node);
            if is_newline {
                break;
            }
        }
        Ok(node)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.2.%20$INPUT%20Record
    //
    // $INPUT @item sub 1 ~ item sub 2 ~ item sub 3 ~...@
    fn parse_input(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Input);
        self.eat(&mut node);

        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);
            let start = self.checkpoint(&node);
            if let Err(d) = self.parse_input_item(&mut node) {
                self.recover_item(&mut node, start, d)?;
            }
        }

        Ok(node)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.5.%20$DATA%20Record
    //
    // $DATA [filename|*] [(format)] [IGNORE=@c sub 1@] [NULL=@c sub 2@]
    // [IGNORE=(list)...|ACCEPT=(list)...]
    // [PRED_IGNORE_DATA]
    // [NOWIDE|WIDE] [CHECKOUT]
    // [RECORDS=@n sub 1@|RECORDS=label]
    // [LRECL=@n sub 2@] [NOREWIND|REWIND]
    // [NOOPEN] [LAST20=@n sub 3@] [TRANSLATE=(list)]
    // [BLANKOK]
    // [MISDAT=@r@...]
    // [REPL=@n@...]
    // Notes:
    // = is optional for all A=B options. Commas are optional separators.
    fn parse_data(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Data);
        self.eat(&mut node);
        self.collect_trivia(&mut node);

        // First non-trivia is the filename/path which can be quoted or not
        match self.peek().map(|t| &t.token) {
            Some(Token::QuotedString | Token::Symbol) => self.eat(&mut node),
            _ => {
                return Err(Diagnostic::parse(
                    ParseErrorKind::MissingDataFile,
                    self.eof_span(),
                ));
            }
        }

        // Then we have a bunch of options, we don't care about all of them tbh
        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);
            let start = self.checkpoint(&node);
            if let Err(d) = self.parse_data_item(&mut node) {
                self.recover_item(&mut node, start, d)?;
            }
        }

        Ok(node)
    }

    /// Parse NAMES(...)
    fn parse_names(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::ParamNames);
        self.eat(&mut node);
        self.collect_trivia(&mut node);
        self.expect(Token::LeftParen, &mut node)?;

        loop {
            self.collect_trivia(&mut node);
            match self.peek().map(|t| &t.token) {
                Some(Token::RightParen) => {
                    self.eat(&mut node);
                    break;
                }
                Some(Token::Comma) => {
                    self.eat(&mut node);
                }
                Some(Token::Symbol) => {
                    self.eat(&mut node);
                }
                Some(_) => {
                    let tok = self.peek().unwrap();
                    return Err(Diagnostic::parse(
                        ParseErrorKind::UnexpectedToken {
                            expected: vec![Token::Symbol, Token::Comma, Token::RightParen],
                            found: tok.token.clone(),
                        },
                        tok.span.clone(),
                    ));
                }
                None => {
                    return Err(Diagnostic::parse(
                        ParseErrorKind::UnexpectedEof {
                            expected: vec![Token::Symbol, Token::Comma, Token::RightParen],
                        },
                        self.eof_span(),
                    ));
                }
            }
        }

        Ok(node)
    }

    fn parse_values(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::ParamValues);
        self.eat(&mut node);
        self.collect_trivia(&mut node);
        self.expect(Token::LeftParen, &mut node)?;

        loop {
            self.collect_trivia(&mut node);
            let tok =
                self.peek_or_eof(&[Token::RightParen, Token::Comma, Token::Int, Token::Float])?;
            match tok.token {
                Token::RightParen => {
                    self.eat(&mut node);
                    break;
                }
                Token::Comma => {
                    self.eat(&mut node);
                }
                Token::Int | Token::Float => {
                    self.eat(&mut node);
                }
                _ => {
                    return Err(Diagnostic::parse(
                        ParseErrorKind::UnexpectedToken {
                            expected: vec![
                                Token::Int,
                                Token::Float,
                                Token::Comma,
                                Token::RightParen,
                            ],
                            found: tok.token.clone(),
                        },
                        tok.span.clone(),
                    ));
                }
            }
        }

        Ok(node)
    }

    fn parse_params_parens(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Parens);
        self.eat(&mut node);

        loop {
            self.collect_trivia(&mut node);
            let tok = self.peek_or_eof(&[
                Token::RightParen,
                Token::Comma,
                Token::Int,
                Token::Float,
                Token::Infinity,
            ])?;
            match tok.token {
                Token::RightParen => {
                    self.eat(&mut node);
                    break;
                }
                Token::Comma | Token::Int | Token::Float | Token::Infinity => {
                    self.eat(&mut node);
                }
                Token::Symbol
                    if tok.text.eq_ignore_ascii_case("FIX")
                        || tok.text.eq_ignore_ascii_case("FIXED") =>
                {
                    let mut flag = CstNode::new(NodeKind::Flag);
                    self.eat(&mut flag);
                    node.children.push(CstChild::Node(flag));
                }
                _ => {
                    return Err(Diagnostic::parse(
                        ParseErrorKind::UnexpectedToken {
                            expected: vec![
                                Token::RightParen,
                                Token::Int,
                                Token::Float,
                                Token::Infinity,
                                Token::Comma,
                            ],
                            found: tok.token.clone(),
                        },
                        tok.span.clone(),
                    ));
                }
            }
        }

        Ok(node)
    }

    /// Parses simple key and key-val, eg $subroutines or $tables or $est
    fn parse_simple_options(&mut self, kind: NodeKind) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(kind);
        self.eat(&mut node);

        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);
            let tok = self.peek_or_eof(&[Token::Symbol, Token::LeftParen])?;
            match tok.token {
                Token::Comment | Token::Comma => {
                    self.eat(&mut node);
                }
                Token::LeftParen => {
                    let mut child = CstNode::new(NodeKind::Flag);
                    self.eat(&mut child); // (
                    while let Some(t) = self.peek() {
                        match t.token {
                            Token::RightParen => {
                                self.eat(&mut child); // )
                                break;
                            }
                            Token::ControlRecord | Token::Newline => break,
                            _ => self.eat(&mut child),
                        }
                    }
                    node.children.push(CstChild::Node(child));
                }
                Token::Symbol => {
                    // Start as Flag; upgrade to KeyValue if followed by = or bare value
                    let key_is_format = tok.text.eq_ignore_ascii_case("FORMAT");
                    let mut child = CstNode::new(NodeKind::Flag);
                    self.eat(&mut child);
                    self.collect_trivia(&mut child);

                    match self.peek() {
                        Some(t) if t.token == Token::Equals => {
                            // KEY=VALUE
                            child.kind = NodeKind::KeyValue;
                            self.eat(&mut child);
                            self.collect_trivia(&mut child);
                            if key_is_format {
                                // FORMAT value is a Fortran format spec that may start
                                // with a separator (e.g. `,1PE15.9`) and contain commas
                                // or parens. Slurp contiguous non-whitespace tokens.
                                while let Some(t) = self.peek() {
                                    match t.token {
                                        Token::Whitespace
                                        | Token::Newline
                                        | Token::Comment
                                        | Token::ControlRecord => break,
                                        _ => self.eat(&mut child),
                                    }
                                }
                            } else if matches!(
                                self.peek_or_eof(&[
                                    Token::Int,
                                    Token::Float,
                                    Token::Infinity,
                                    Token::Symbol,
                                    Token::QuotedString
                                ])?
                                .token,
                                Token::Int
                                    | Token::Float
                                    | Token::Infinity
                                    | Token::Symbol
                                    | Token::QuotedString
                            ) {
                                self.eat(&mut child);
                            }
                        }
                        Some(t)
                            if matches!(
                                t.token,
                                Token::Int | Token::Float | Token::Infinity | Token::QuotedString
                            ) =>
                        {
                            // KEY VALUE (no =)
                            child.kind = NodeKind::KeyValue;
                            self.eat(&mut child); // value
                        }
                        Some(t) if t.token == Token::LeftParen => {
                            // SYMBOL(...) — e.g., ETAS(1:LAST)
                            self.eat(&mut child); // (
                            while let Some(t) = self.peek() {
                                match t.token {
                                    Token::RightParen => {
                                        self.eat(&mut child); // )
                                        break;
                                    }
                                    Token::ControlRecord | Token::Newline => break,
                                    _ => self.eat(&mut child),
                                }
                            }
                        }
                        _ => (),
                    }
                    node.children.push(CstChild::Node(child));
                }
                _ => break,
            }
        }

        Ok(node)
    }

    fn parse_msfi(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Msfi)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.6.%20$SUBROUTINES%20Record
    // $SUBROUTINES [subname1 = name1] [subname2 = name2]
    fn parse_subroutines(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Subroutines)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.14.%20$ESTIMATION%20Record
    fn parse_estimation(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Estimation)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.16.%20$TABLE%20Record
    fn parse_table(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Table)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.13.%20$SIMULATION%20Record
    fn parse_simulation(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Simulation)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.15.%20$COVARIANCE%20Record
    fn parse_covariance(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_simple_options(NodeKind::Covariance)
    }

    // https://nmhelp.tingjieguo.com/IV/III#$ABBREVIATED
    fn parse_abbreviated(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Abbreviated);
        self.eat(&mut node);

        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);

            let tok = match self.peek() {
                Some(t) => t,
                None => break,
            };

            if tok.token != Token::Symbol {
                break;
            }

            let keyword = tok.text.to_uppercase();
            match keyword.as_str() {
                "REPLACE" => {
                    let mut replace = CstNode::new(NodeKind::Replace);
                    self.eat(&mut replace); // REPLACE
                    self.collect_trivia(&mut replace);

                    // left-hand side: eat tokens until =
                    while let Some(t) = self.peek() {
                        match t.token {
                            Token::Equals => break,
                            Token::ControlRecord | Token::Newline | Token::Comment => break,
                            _ => self.eat(&mut replace),
                        }
                    }

                    // expect =
                    self.expect(Token::Equals, &mut replace)?;
                    self.collect_trivia(&mut replace);

                    // right-hand side: eat tokens until next keyword, newline, or end-of-record
                    while let Some(t) = self.peek() {
                        match t.token {
                            Token::ControlRecord | Token::Newline | Token::Comment => break,
                            Token::Whitespace => {
                                // Check if next non-trivia is a keyword (REPLACE, DECLARE, etc.)
                                // or another symbol that starts a new option — peek ahead
                                if self.peek_is_named_param() {
                                    break;
                                }
                                // check if after whitespace we have a keyword
                                let mut j = self.idx + 1;
                                while j < self.tokens.len()
                                    && self.tokens[j].token == Token::Whitespace
                                {
                                    j += 1;
                                }
                                if j < self.tokens.len() && self.tokens[j].token == Token::Symbol {
                                    let next_upper = self.tokens[j].text.to_uppercase();
                                    if matches!(
                                        next_upper.as_str(),
                                        "REPLACE"
                                            | "DECLARE"
                                            | "FUNCTION"
                                            | "VECTOR"
                                            | "COMRES"
                                            | "DERIV2"
                                            | "TRANS"
                                    ) {
                                        break;
                                    }
                                }
                                self.eat(&mut replace);
                            }
                            _ => {
                                self.eat(&mut replace);
                            }
                        }
                    }

                    node.children.push(CstChild::Node(replace));
                }
                "DECLARE" => {
                    let mut declare = CstNode::new(NodeKind::Declare);
                    self.eat(&mut declare);
                    // collect tokens until next keyword or end of record
                    while !self.at_end_of_record() {
                        match self.peek() {
                            Some(t) if t.token == Token::Newline || t.token == Token::Comment => {
                                self.eat(&mut declare);
                                break;
                            }
                            Some(_) => self.eat(&mut declare),
                            None => break,
                        }
                    }
                    node.children.push(CstChild::Node(declare));
                }
                // Not parsed, just eaten as loose tokens
                "FUNCTION" | "VECTOR" => {
                    self.eat(&mut node);
                    while !self.at_end_of_record() {
                        match self.peek() {
                            Some(t) if t.token == Token::Newline || t.token == Token::Comment => {
                                self.eat(&mut node);
                                break;
                            }
                            Some(_) => self.eat(&mut node),
                            None => break,
                        }
                    }
                }
                _ => {
                    let mut child = CstNode::new(NodeKind::Flag);
                    self.eat(&mut child);
                    self.collect_trivia(&mut child);

                    match self.peek() {
                        Some(t) if t.token == Token::Equals => {
                            child.kind = NodeKind::KeyValue;
                            self.eat(&mut child);
                            self.collect_trivia(&mut child);
                            if matches!(
                                self.peek().map(|t| &t.token),
                                Some(
                                    Token::Int
                                        | Token::Float
                                        | Token::Infinity
                                        | Token::Symbol
                                        | Token::QuotedString
                                )
                            ) {
                                self.eat(&mut child);
                            }
                        }
                        Some(t)
                            if matches!(
                                t.token,
                                Token::Int | Token::Float | Token::Infinity | Token::QuotedString
                            ) =>
                        {
                            child.kind = NodeKind::KeyValue;
                            self.eat(&mut child);
                        }
                        _ => (),
                    }
                    node.children.push(CstChild::Node(child));
                }
            }
        }

        Ok(node)
    }

    fn maybe_parse_fix(&mut self, node: &mut CstNode) {
        if let Some(t) = self.peek_non_trivia()
            && t.token == Token::Symbol
            && (t.text.eq_ignore_ascii_case("FIX") || t.text.eq_ignore_ascii_case("FIXED"))
        {
            self.collect_trivia(node);
            let mut flag = CstNode::new(NodeKind::Flag);
            self.eat(&mut flag);
            node.children.push(CstChild::Node(flag));
        }
    }

    /// Eat trailing whitespace (not newlines) into `node`.
    fn collect_whitespace(&mut self, node: &mut CstNode) {
        while matches!(self.peek(), Some(t) if t.token == Token::Whitespace) {
            node.children.push(CstChild::Token(self.idx));
            self.idx += 1;
        }
    }

    fn is_omega_sigma_flag(s: &str) -> bool {
        matches!(
            s.to_uppercase().as_str(),
            "FIX"
                | "FIXED"
                | "SD"
                | "STANDARD"
                | "VAR"
                | "VARIANCE"
                | "CORR"
                | "CORRELATION"
                | "COV"
                | "COVAR"
                | "COVARIANCE"
                | "CHOLESKY"
                | "UNINT"
        )
    }

    /// Greedily eat all omega/sigma flags that appear on the current line (no newline crossing)
    /// into `node` as child Flag nodes.
    fn maybe_parse_omega_sigma_flags(&mut self, node: &mut CstNode) {
        loop {
            // Find next token, skipping only horizontal whitespace
            let mut i = self.idx;
            while i < self.tokens.len() && self.tokens[i].token == Token::Whitespace {
                i += 1;
            }
            let Some(tok) = self.tokens.get(i) else { break };
            // Stop at newlines, control records, or comments — don't cross line boundaries
            if matches!(
                tok.token,
                Token::Newline | Token::ControlRecord | Token::Comment
            ) {
                break;
            }
            if tok.token != Token::Symbol {
                break;
            }
            if !Self::is_omega_sigma_flag(&tok.text) {
                break;
            }
            // Eat any whitespace first, then the flag token
            self.collect_whitespace(node);
            let mut flag = CstNode::new(NodeKind::Flag);
            self.eat(&mut flag);
            node.children.push(CstChild::Node(flag));
        }
    }

    fn maybe_parse_repeat(&mut self, node: &mut CstNode) {
        if let Some(t) = self.peek_non_trivia()
            && t.token == Token::Symbol
            && (t.text.starts_with('x') || t.text.starts_with('X'))
        {
            self.collect_trivia(node);
            let mut rep = CstNode::new(NodeKind::Repeat);
            self.eat(&mut rep);
            node.children.push(CstChild::Node(rep));
        }
    }

    fn parse_bounds(&mut self) -> Result<CstNode, Diagnostic> {
        let mut param = CstNode::new(NodeKind::Param);
        param
            .children
            .push(CstChild::Node(self.parse_params_parens()?));

        // maybe there's xN syntax
        self.maybe_parse_repeat(&mut param);
        // maybe there's FIX/FIXED
        self.maybe_parse_fix(&mut param);
        Ok(param)
    }

    fn parse_record_option(&mut self) -> Result<CstNode, Diagnostic> {
        let mut opt = CstNode::new(NodeKind::KeyValue);
        self.eat(&mut opt); // key
        self.collect_trivia(&mut opt);
        self.expect(Token::Equals, &mut opt)?;
        self.collect_trivia(&mut opt);

        let next = self.peek_or_eof(&[Token::Int, Token::Float, Token::Infinity])?;
        match next.token {
            Token::Int | Token::Float | Token::Infinity => self.eat(&mut opt),
            _ => {
                return Err(Diagnostic::parse(
                    ParseErrorKind::UnexpectedToken {
                        expected: vec![Token::Int, Token::Float, Token::Infinity],
                        found: next.token.clone(),
                    },
                    next.span.clone(),
                ));
            }
        }

        Ok(opt)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.9.%20$THETA%20Record
    //
    // $THETA value1 [ value2 ] [ value3 ] ...
    // [( value_k ) x n ]
    // [label= value ... FIXED]
    // [NAMES (label ...)value ...]
    // [NUMBERPOINTS=n]
    // [ABORT|NOABORT|NOABORTFIRST]
    fn parse_theta(&mut self) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(NodeKind::Theta);
        self.eat(&mut node);
        self.collect_trivia(&mut node);

        // Look for NAMES syntax first
        if let Some(t) = self.peek()
            && t.token == Token::Symbol
            && t.text.eq_ignore_ascii_case("NAMES")
        {
            node.children.push(CstChild::Node(self.parse_names()?));
        }

        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);
            let start = self.checkpoint(&node);
            if let Err(d) = self.parse_theta_item(&mut node) {
                self.recover_item(&mut node, start, d)?;
            }
        }

        self.collect_trivia(&mut node);
        Ok(node)
    }

    fn parse_omega_sigma(&mut self, kind: NodeKind) -> Result<CstNode, Diagnostic> {
        let mut node = CstNode::new(kind);
        self.eat(&mut node);
        self.collect_trivia(&mut node);

        // Flags may appear before BLOCK
        self.maybe_parse_omega_sigma_flags(&mut node);
        self.collect_trivia(&mut node);

        // BLOCK comes here if present
        let mut has_block = false;
        let tok = self.peek_or_eof(&[Token::Symbol, Token::Int, Token::Float, Token::Infinity])?;
        if tok.token == Token::Symbol && tok.text.eq_ignore_ascii_case("BLOCK") {
            has_block = true;
            let mut block = CstNode::new(NodeKind::Block);
            self.eat(&mut block);
            self.collect_trivia(&mut block);
            // (n) is optional, it can inherit from previous block
            if matches!(
                self.peek_non_trivia().map(|t| &t.token),
                Some(Token::LeftParen)
            ) {
                self.expect(Token::LeftParen, &mut block)?;
                self.collect_trivia(&mut block);
                self.eat(&mut block);
                self.collect_trivia(&mut block);
                self.expect(Token::RightParen, &mut block)?;
            }
            node.children.push(CstChild::Node(block));
        }

        // Track the span of any SAME keyword for error reporting
        let mut same_span: Option<Range<usize>> = None;

        // then parse everything else
        while !self.at_end_of_record() {
            self.collect_trivia(&mut node);
            let start = self.checkpoint(&node);
            if let Err(d) = self.parse_omega_sigma_item(&mut node, &mut same_span) {
                self.recover_item(&mut node, start, d)?;
            }
        }

        self.collect_trivia(&mut node);

        // SAME requires an explicit BLOCK(n)
        if let Some(span) = same_span
            && !has_block
        {
            return Err(Diagnostic::parse(ParseErrorKind::SameWithoutBlock, span));
        }

        Ok(node)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.10.%20$OMEGA%20Record
    fn parse_omega(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_omega_sigma(NodeKind::Omega)
    }

    // https://nmhelp.tingjieguo.com/IV/III#III.III.III.B.11.%20$SIGMA%20Record
    fn parse_sigma(&mut self) -> Result<CstNode, Diagnostic> {
        self.parse_omega_sigma(NodeKind::Sigma)
    }

    fn parse_input_item(&mut self, node: &mut CstNode) -> Result<(), Diagnostic> {
        let tok = self.peek_or_eof(&[Token::Symbol, Token::Comma])?;
        // Commas can be used to separate items
        if tok.token == Token::Comma {
            self.eat(node);
            return Ok(());
        }

        if tok.token != Token::Symbol {
            return Err(Diagnostic::parse(
                ParseErrorKind::UnexpectedToken {
                    expected: vec![Token::Symbol],
                    found: tok.token.clone(),
                },
                tok.span.clone(),
            ));
        }
        if !is_valid_label(&tok.text) {
            return Err(Diagnostic::parse(
                ParseErrorKind::InvalidLabel {
                    text: tok.text.clone(),
                },
                tok.span.clone(),
            ));
        }

        let mut col_node = CstNode::new(NodeKind::InputColumn);
        self.eat(&mut col_node);
        self.collect_trivia(&mut col_node);
        // Now we check for `= alias`
        if matches!(self.peek(), Some(t) if t.token == Token::Equals) {
            self.eat(&mut col_node);
            self.collect_trivia(&mut col_node);
            match self.peek() {
                Some(t) if t.token == Token::Symbol => {
                    if !is_valid_label(&t.text) {
                        return Err(Diagnostic::parse(
                            ParseErrorKind::InvalidLabel {
                                text: t.text.clone(),
                            },
                            t.span.clone(),
                        ));
                    }
                    self.eat(&mut col_node);
                }
                other => {
                    return Err(match other {
                        Some(t) => Diagnostic::parse(
                            ParseErrorKind::UnexpectedToken {
                                expected: vec![Token::Symbol],
                                found: t.token.clone(),
                            },
                            t.span.clone(),
                        ),
                        None => Diagnostic::parse(
                            ParseErrorKind::UnexpectedEof {
                                expected: vec![Token::Symbol],
                            },
                            self.eof_span(),
                        ),
                    });
                }
            }
        }
        node.children.push(CstChild::Node(col_node));
        Ok(())
    }

    fn parse_data_item(&mut self, node: &mut CstNode) -> Result<(), Diagnostic> {
        match self.peek_or_eof(&[Token::Symbol, Token::Comma])? {
            // optional , between flags
            tok if tok.token == Token::Comma => {
                self.eat(node);
                return Ok(());
            }
            tok if tok.token == Token::Symbol => {
                let keyword = crate::keywords::canonicalize_data_option(&tok.text);

                match keyword.as_str() {
                    // key-value with filters as value
                    "IGNORE" | "ACCEPT" | "TRANSLATE" => {
                        let mut kv = CstNode::new(NodeKind::KeyValue);
                        self.eat(&mut kv);
                        self.collect_trivia(&mut kv);

                        // Optional = as something like IGN(ID.EQ.3.14) is valid
                        if matches!(self.peek(), Some(t) if t.token == Token::Equals) {
                            self.eat(&mut kv);
                            self.collect_trivia(&mut kv);
                        }

                        match self.peek() {
                            Some(t) if t.token == Token::LeftParen => {
                                // Inline filter list: (DVID.EQ.3) or (AGE.GT.3,SEX.EQ.1)
                                let mut parens = CstNode::new(NodeKind::Parens);
                                self.eat(&mut parens);

                                loop {
                                    self.collect_trivia(&mut parens);

                                    match self.peek().map(|t| &t.token) {
                                        Some(Token::RightParen) => {
                                            self.eat(&mut parens);
                                            break;
                                        }
                                        Some(Token::Comma) => {
                                            self.eat(&mut parens);
                                            continue;
                                        }
                                        None => {
                                            return Err(Diagnostic::parse(
                                                ParseErrorKind::UnexpectedEof {
                                                    expected: vec![Token::RightParen],
                                                },
                                                self.eof_span(),
                                            ));
                                        }
                                        Some(Token::ControlRecord) => {
                                            // The list was never closed: it ends where the next record starts.
                                            return Err(Diagnostic::parse(
                                                ParseErrorKind::UnexpectedToken {
                                                    expected: vec![Token::RightParen],
                                                    found: Token::ControlRecord,
                                                },
                                                self.tokens[self.idx].span.clone(),
                                            ));
                                        }
                                        _ => {
                                            // we will actually parse it later when lowering
                                            let mut filter = CstNode::new(NodeKind::Filter);
                                            while let Some(tok) = self.peek() {
                                                match tok.token {
                                                    Token::Comma
                                                    | Token::RightParen
                                                    | Token::ControlRecord => break,
                                                    _ => self.eat(&mut filter),
                                                }
                                            }
                                            parens.children.push(CstChild::Node(filter));
                                        }
                                    }
                                }

                                kv.children.push(CstChild::Node(parens));
                            }
                            Some(t) if !matches!(t.token, Token::ControlRecord | Token::Comma) => {
                                // Something like IGNORE=#
                                self.eat(&mut kv);
                            }
                            Some(t) => {
                                return Err(Diagnostic::parse(
                                    ParseErrorKind::UnexpectedToken {
                                        expected: vec![Token::LeftParen],
                                        found: t.token.clone(),
                                    },
                                    t.span.clone(),
                                ));
                            }
                            _ => {
                                return Err(Diagnostic::parse(
                                    ParseErrorKind::UnexpectedEof {
                                        expected: vec![Token::LeftParen, Token::Symbol],
                                    },
                                    self.eof_span(),
                                ));
                            }
                        }

                        node.children.push(CstChild::Node(kv));
                    }
                    // other key values with int/floats/symbol
                    "NULL" | "RECORDS" | "LRECL" | "LAST20" | "MISDAT" | "REPL" => {
                        let mut kv = CstNode::new(NodeKind::KeyValue);
                        self.eat(&mut kv);
                        self.collect_trivia(&mut kv);

                        // Optional =
                        if matches!(self.peek(), Some(t) if t.token == Token::Equals) {
                            self.eat(&mut kv); // =
                            self.collect_trivia(&mut kv);
                        }

                        match self.peek() {
                            Some(t)
                                if matches!(t.token, Token::Int | Token::Float | Token::Symbol) =>
                            {
                                self.eat(&mut kv); // value
                            }
                            Some(t) => {
                                return Err(Diagnostic::parse(
                                    ParseErrorKind::UnexpectedToken {
                                        expected: vec![Token::Int, Token::Float, Token::Symbol],
                                        found: t.token.clone(),
                                    },
                                    t.span.clone(),
                                ));
                            }
                            _ => {
                                return Err(Diagnostic::parse(
                                    ParseErrorKind::UnexpectedEof {
                                        expected: vec![Token::Int, Token::Float, Token::Symbol],
                                    },
                                    self.eof_span(),
                                ));
                            }
                        }

                        node.children.push(CstChild::Node(kv));
                    }
                    // just a flag
                    "NOWIDE" | "WIDE" | "CHECKOUT" | "NOREWIND" | "REWIND" | "NOOPEN"
                    | "BLANKOK" | "PRED_IGNORE_DATA" => {
                        let mut flag = CstNode::new(NodeKind::Flag);
                        self.eat(&mut flag);
                        node.children.push(CstChild::Node(flag));
                    }

                    _ => {
                        return Err(Diagnostic::parse(
                            ParseErrorKind::UnknownDataOption {
                                option: tok.text.clone(),
                            },
                            tok.span.clone(),
                        ));
                    }
                }
            }
            tok => {
                return Err(Diagnostic::parse(
                    ParseErrorKind::UnexpectedToken {
                        expected: vec![Token::Symbol],
                        found: tok.token.clone(),
                    },
                    tok.span.clone(),
                ));
            }
        }
        Ok(())
    }

    fn parse_theta_item(&mut self, node: &mut CstNode) -> Result<(), Diagnostic> {
        let tok = self.peek_or_eof(&[
            Token::Int,
            Token::Float,
            Token::Infinity,
            Token::LeftParen,
            Token::Symbol,
        ])?;
        match tok.token {
            Token::ControlRecord => return Ok(()),
            // Bare number: $THETA 1.5 or $THETA 2.3 FIX
            Token::Int | Token::Float | Token::Infinity => {
                let mut param = CstNode::new(NodeKind::Param);
                self.eat(&mut param);

                // Check for FIX/FIXED after
                self.maybe_parse_fix(&mut param);
                node.children.push(CstChild::Node(param));
            }

            // Parenthesized: (low, init, high) or (init FIX)
            Token::LeftParen => {
                node.children.push(CstChild::Node(self.parse_bounds()?));
            }

            // Named: CL=(0, 1.5, 10) or NAME=value
            Token::Symbol => {
                // NUMBERPOINTS=n is a documented record option, not a named parameter.
                // Capture it as a KeyValue node (ignored by lowering) so it does not
                // become a phantom theta and shift the positional .ext estimate mapping.
                if tok.text.eq_ignore_ascii_case("NUMBERPOINTS") {
                    node.children
                        .push(CstChild::Node(self.parse_record_option()?));
                    return Ok(());
                }

                let mut param = CstNode::new(NodeKind::Param);
                self.eat(&mut param);
                self.collect_trivia(&mut param);
                self.expect(Token::Equals, &mut param)?;
                self.collect_trivia(&mut param);

                let next = self.peek_or_eof(&[
                    Token::LeftParen,
                    Token::Int,
                    Token::Float,
                    Token::Infinity,
                ])?;
                match next.token {
                    Token::LeftParen => {
                        param
                            .children
                            .push(CstChild::Node(self.parse_params_parens()?));
                    }
                    Token::Int | Token::Float | Token::Infinity => {
                        self.eat(&mut param);
                    }
                    _ => {
                        return Err(Diagnostic::parse(
                            ParseErrorKind::UnexpectedToken {
                                expected: vec![
                                    Token::LeftParen,
                                    Token::Int,
                                    Token::Float,
                                    Token::Infinity,
                                ],
                                found: next.token.clone(),
                            },
                            next.span.clone(),
                        ));
                    }
                }

                // maybe there's xN syntax
                self.maybe_parse_repeat(&mut param);
                // maybe there's FIX/FIXED
                self.maybe_parse_fix(&mut param);
                node.children.push(CstChild::Node(param));
            }

            Token::Comment => {
                self.eat(node);
            }
            _ => {
                return Err(Diagnostic::parse(
                    ParseErrorKind::UnexpectedInRecord {
                        record: "$THETA",
                        found: tok.text.clone(),
                    },
                    tok.span.clone(),
                ));
            }
        }
        Ok(())
    }

    fn parse_omega_sigma_item(
        &mut self,
        node: &mut CstNode,
        same_span: &mut Option<Range<usize>>,
    ) -> Result<(), Diagnostic> {
        let tok = self.peek_or_eof(&[
            Token::Int,
            Token::Float,
            Token::Infinity,
            Token::LeftParen,
            Token::Symbol,
        ])?;

        match &tok.token {
            Token::Int | Token::Float | Token::Infinity => {
                let mut param = CstNode::new(NodeKind::Param);
                self.eat(&mut param);
                // Attach all inline flags on the same line to this param
                self.maybe_parse_omega_sigma_flags(&mut param);
                node.children.push(CstChild::Node(param));
            }
            Token::LeftParen => {
                // OMEGA/SIGMA: (value [flags]) [xN] [flags]
                // The paren content is wrapped in a Parens child of Param so the
                // lowerer can distinguish inside-paren from outside-paren flags
                // structurally rather than by scanning for raw token types.
                let mut param = CstNode::new(NodeKind::Param);
                let mut parens = CstNode::new(NodeKind::Parens);
                self.eat(&mut parens); // (
                self.collect_trivia(&mut parens);
                let tok = self.peek_or_eof(&[Token::Int, Token::Float, Token::Infinity])?;
                if matches!(tok.token, Token::Int | Token::Float | Token::Infinity) {
                    self.eat(&mut parens);
                } else {
                    return Err(Diagnostic::parse(
                        ParseErrorKind::UnexpectedToken {
                            expected: vec![Token::Int, Token::Float, Token::Infinity],
                            found: tok.token.clone(),
                        },
                        tok.span.clone(),
                    ));
                }

                // Flags inside parens go into the Parens node.
                while let Some(t) = self.peek_non_trivia()
                    && t.token == Token::Symbol
                    && Self::is_omega_sigma_flag(&t.text)
                {
                    self.collect_trivia(&mut parens);
                    let mut flag = CstNode::new(NodeKind::Flag);
                    self.eat(&mut flag);
                    parens.children.push(CstChild::Node(flag));
                }

                self.collect_trivia(&mut parens);
                self.expect(Token::RightParen, &mut parens)?;
                param.children.push(CstChild::Node(parens));
                self.maybe_parse_repeat(&mut param);
                // Flags after ) but on the same line also attach to this param.
                self.maybe_parse_omega_sigma_flags(&mut param);
                node.children.push(CstChild::Node(param));
            }
            Token::Symbol if Self::is_omega_sigma_flag(&tok.text) => {
                let mut flag = CstNode::new(NodeKind::Flag);
                self.eat(&mut flag);
                node.children.push(CstChild::Node(flag));
            }
            Token::Symbol => {
                let upper = tok.text.to_uppercase();
                match upper.as_str() {
                    // SAME or SAME(m)
                    "SAME" => {
                        *same_span = Some(tok.span.clone());
                        let mut same = CstNode::new(NodeKind::Same);
                        self.eat(&mut same);
                        // SAME(m) permitted since NONMEM 7.3
                        if matches!(self.peek_non_trivia(), Some(t) if t.token == Token::LeftParen)
                        {
                            self.collect_trivia(&mut same);
                            self.eat(&mut same); // (
                            self.collect_trivia(&mut same);
                            self.expect(Token::Int, &mut same)?;
                            self.collect_trivia(&mut same);
                            self.expect(Token::RightParen, &mut same)?;
                        }
                        node.children.push(CstChild::Node(same));
                    }
                    "NAMES" => {
                        node.children.push(CstChild::Node(self.parse_names()?));
                    }
                    "VALUES" => {
                        node.children.push(CstChild::Node(self.parse_values()?));
                    }
                    "NUMBERPOINTS" => {
                        node.children
                            .push(CstChild::Node(self.parse_record_option()?));
                    }
                    _ => {
                        // label=value(s) [flags]
                        let mut param = CstNode::new(NodeKind::Param);
                        self.eat(&mut param); // label
                        self.collect_trivia(&mut param);
                        self.expect(Token::Equals, &mut param)?;
                        self.collect_trivia(&mut param);

                        // A label names exactly one value. The values after it,
                        // such as the rest of a BLOCK row, are parameters of their own.
                        let next =
                            self.peek_or_eof(&[Token::Int, Token::Float, Token::Infinity])?;
                        if !matches!(next.token, Token::Int | Token::Float | Token::Infinity) {
                            return Err(Diagnostic::parse(
                                ParseErrorKind::LabelWithoutValue {
                                    found: next.text.clone(),
                                },
                                next.span.clone(),
                            ));
                        }
                        self.eat(&mut param);

                        // Attach inline flags on the same line
                        self.maybe_parse_omega_sigma_flags(&mut param);

                        node.children.push(CstChild::Node(param));
                    }
                }
            }
            _ => {
                return Err(Diagnostic::parse(
                    ParseErrorKind::UnexpectedInRecord {
                        record: "$OMEGA/$SIGMA",
                        found: tok.text.clone(),
                    },
                    tok.span.clone(),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lower::Lowerer;
    use insta::{assert_snapshot, glob};

    #[test]
    fn record_abbreviations_resolve() {
        // Legal NM-TRAN abbreviations (>=3 chars) and the curated non-prefix aliases all
        // resolve to the canonical record instead of silently becoming an UnknownRecord.
        use RecordKind::*;
        let known = [
            ("$EST", Estimation),
            ("$ESTIM", Estimation),
            ("$ESTIMATE", Estimation),
            ("$ESTIMATES", Estimation),
            ("$ESTIMATION", Estimation),
            ("$COVR", Covariance),
            ("$TAB", Table),
            ("$THE", Theta),
            ("$THTA", Theta),
            ("$OME", Omega),
            ("$SIG", Sigma),
            ("$SIM", Simulation),
            ("$PK", Pk),
            ("$INPT", Input),
            ("$sub", Subroutines),
        ];
        for (input, kind) in known {
            assert_eq!(RecordKind::resolve(input), Some(kind), "resolving {input}");
        }

        for input in ["$THETAP", "$OMEGAP", "$SIGMAP", "$FOOBAR", "$XY", "$"] {
            assert_eq!(RecordKind::resolve(input), None, "resolving {input}");
        }
    }

    #[test]
    fn same_without_block_is_a_parse_error() {
        // A modeler has a BLOCK(2) and wants to repeat it, but forgets the BLOCK flag.
        let input = "$PROBLEM test\n$OMEGA BLOCK(2)\n0.1\n0.01 0.1\n$OMEGA SAME\n";
        let result = Parser::new(input).parse();
        assert!(
            result.is_err(),
            "expected a parse error for SAME without BLOCK"
        );
        let err = result.unwrap_err();
        assert!(
            err.kind.to_string().contains("SAME requires"),
            "unexpected error message: {err:?}"
        );
    }

    #[test]
    fn unrecognized_characters_are_errors_not_panics() {
        // A non-breaking space where a value is expected is reported with its span.
        let input = "$PROBLEM x\n$THETA 1\u{00A0}2\n";
        let err = Parser::new(input).parse().unwrap_err();
        assert_eq!(&input[err.span.clone()], "\u{00A0}");

        // Vertical tab and form feed separate values like spaces.
        let input = "$PROBLEM x\n$THETA 1\x0B2\x0C3\n";
        let model = crate::Model::inner_parse(input).unwrap();
        assert_eq!(model.thetas.len(), 3);

        // Any blank character, inserted anywhere in any fixture, never panics: not in
        // the main lexer, not in abbreviated code, and not in lowering.
        let blanks = [
            '\u{000B}', '\u{000C}', '\u{0085}', '\u{00A0}', '\u{2028}', '\u{3000}',
        ];
        for path in glob::glob("test_data/*.mod").unwrap() {
            let text = fs_err::read_to_string(path.unwrap()).unwrap();
            let offsets = text.char_indices().map(|(i, _)| i).step_by(7);
            for offset in offsets {
                for c in blanks {
                    let mut input = text.clone();
                    input.insert(offset, c);
                    let _ = crate::Model::inner_parse(&input);
                }
            }
        }
    }

    #[test]
    fn abbreviated_code_reals_can_end_in_a_decimal_point() {
        use crate::ast::{NmtranExpr, NmtranStatement};
        let input = "$PROBLEM x\n$PK\nX=1.\nY=(0.)\nIF (X.GT.1.) Z=2.D0\n$THETA 1\n";
        let model = crate::Model::inner_parse(input).unwrap();
        let statements = &model.pk.unwrap().statements;
        let NmtranStatement::Assignment { expr, .. } = &statements[0] else {
            panic!("expected an assignment, got {:?}", statements[0]);
        };
        assert_eq!(*expr, NmtranExpr::Number(1.0));
        assert_eq!(statements.len(), 3);
    }

    fn record_kinds(input: &str) -> Vec<NodeKind> {
        let (cst, _, _) = Parser::new(input).parse().unwrap();
        cst.children
            .iter()
            .filter_map(|c| match c {
                CstChild::Node(n) => Some(n.kind),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_unmatched_quote_does_not_hide_later_records() {
        // A verbatim FORTRAN line in $PK with an apostrophe and no closing quote.
        let input = "$PROBLEM x\n$PK\n\" WRITE(*,*) 'it\nCL=THETA(1)\n$ERROR\nY=F\n$THETA 1\n";
        assert_eq!(
            record_kinds(input),
            [
                NodeKind::Problem,
                NodeKind::Pk,
                NodeKind::ErrorBlock,
                NodeKind::Theta
            ]
        );

        // Quoted values on one line still lower without their quotes.
        let input = "$PROBLEM x\n$DATA \"my data.csv\" IGNORE=@\n$THETA 1\n";
        let model = crate::Model::inner_parse(input).unwrap();
        assert_eq!(model.data.path, "my data.csv");
    }

    fn omega_params(input: &str) -> Vec<(f64, Option<String>, Option<String>)> {
        let model = crate::Model::inner_parse(input).unwrap();
        model
            .omega_blocks
            .iter()
            .flat_map(|b| &b.parameters)
            .map(|p| (p.value, p.name.clone(), p.comment.clone()))
            .collect()
    }

    #[test]
    fn a_label_names_one_value() {
        let cl = || Some("CL".to_string());
        // Every value after a label is kept, and only the first one is named.
        assert_eq!(
            omega_params("$PROBLEM x\n$OMEGA CL=0.1 0.2\n"),
            [(0.1, cl(), None), (0.2, None, None)]
        );
        // A comment belongs to the values on its own line.
        assert_eq!(
            omega_params("$PROBLEM x\n$OMEGA CL=0.1 ; c1\n 0.2 ; c2\n"),
            [
                (0.1, cl(), Some("c1".to_string())),
                (0.2, None, Some("c2".to_string()))
            ]
        );
        // In a BLOCK, labels name the diagonal and the other values stay in order.
        let block = omega_params("$PROBLEM x\n$OMEGA BLOCK(2)\nCL=0.1 ; c1\n0.01 V=0.2 ; c2\n");
        let values: Vec<_> = block.iter().map(|p| p.0).collect();
        let names: Vec<_> = block.iter().map(|p| p.1.as_deref()).collect();
        assert_eq!(values, [0.1, 0.01, 0.2]);
        assert_eq!(names, [Some("CL"), None, Some("V")]);
    }

    #[test]
    fn a_lone_dollar_starts_a_record_without_a_name() {
        // The lines after the `$` no longer become part of $PK.
        for (input, line) in [
            ("$PROBLEM x\n$PK\nCL=THETA(1)\n$\nY=F\n$THETA 1\n", 4),
            ("$PROBLEM x\n$THETA 1\n  $\n", 3),
            ("$\n$PROBLEM x\n", 1),
        ] {
            let err = Parser::new(input).parse().unwrap_err();
            assert_eq!(err.to_string(), "expected a record name after '$'");
            assert_eq!(&input[err.span.clone()], "$");
            assert_eq!(input[..err.span.start].matches('\n').count() + 1, line);
        }
        // A `$` inside a line is unchanged.
        let input = "$PROBLEM cost in $\n$DATA x.csv IGNORE=$\n$THETA 1\n";
        assert!(Parser::new(input).parse().is_ok());
    }

    #[test]
    fn an_unclosed_filter_list_ends_at_the_next_record() {
        // Before, the list ran on to the first `)` anywhere later in the file, here the
        // one in THETA(1), and the records between became filter text.
        let input = "$PROBLEM x\n$DATA x.csv IGNORE=(ID.EQ.1\n$THETA 1\n$PK\nCL=THETA(1)\n";
        let err = Parser::new(input).parse().unwrap_err();
        assert_eq!(err.code(), "syntax/unexpected-token");
        assert_eq!(&input[err.span.clone()], "$THETA");
        // A list may still continue onto the next line.
        let input = "$PROBLEM x\n$DATA x.csv IGNORE=(ID.EQ.1,\n  ID.EQ.2)\n$THETA 1\n";
        assert!(Parser::new(input).parse().is_ok());
    }

    #[test]
    fn can_parse_mod_files() {
        glob!("../test_data/", "*.mod", |path| {
            let input = fs_err::read_to_string(path).unwrap();
            let parser = Parser::new(&input);
            let (cst, tokens, _source) = parser.parse().unwrap();
            assert_snapshot!(cst.debug_tree(&tokens));
        });
    }

    #[test]
    fn parse_errors() {
        glob!("../test_data/errors/", "*.mod", |path| {
            let input = fs_err::read_to_string(path).unwrap();
            let display_path = std::path::Path::new(path.file_name().unwrap());
            let parser = Parser::new(&input);
            match parser.parse() {
                Err(diag) => {
                    let source = input.replace("\r\n", "\n");
                    assert_snapshot!(diag.render(display_path, &source));
                }
                Ok((cst, tokens, source)) => {
                    let lowerer = Lowerer::new(tokens.as_slice());
                    let (_model, diagnostics) = lowerer.lower(&cst);
                    assert!(!diagnostics.is_empty(), "expected errors but got none");
                    let rendered: Vec<String> = diagnostics
                        .iter()
                        .map(|d| d.render(display_path, &source))
                        .collect();
                    assert_snapshot!(rendered.join("\n"));
                }
            }
        });
    }
}
