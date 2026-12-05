use std::fmt;
use std::ops::Range;
use std::path::Path;

use crate::lexer::Token;

/// A secondary location attached to a [`Diagnostic`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub(crate) message: String,
    pub(crate) span: Range<usize>,
}

impl Note {
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Byte range in the parsed text.
    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }
}

/// What the parser found wrong in the text of a control record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseErrorKind {
    UnexpectedToken {
        expected: Vec<Token>,
        found: Token,
    },
    UnexpectedEof {
        expected: Vec<Token>,
    },
    InvalidLabel {
        text: String,
    },
    /// Text where a record header (`$NAME`) should start.
    ExpectedRecord {
        found: String,
    },
    /// A `$` alone at the start of a line.
    MissingRecordName,
    MissingDataFile,
    UnknownDataOption {
        option: String,
    },
    /// A token that cannot start an item of `record`.
    UnexpectedInRecord {
        record: &'static str,
        found: String,
    },
    LabelWithoutValue {
        found: String,
    },
    SameWithoutBlock,
    /// A record this parser does not read: one it does not know, such as `$MODEL` or
    /// `$SIZES`, a misspelling, or an ambiguous abbreviation. Strict parsing passes such a
    /// record through; only a recovering parse reports it, as a warning.
    UnreadRecord {
        name: String,
    },
    /// A problem in abbreviated code (`$PK`, `$ERROR`, `$DES`, `$PRED`).
    Code(CodeErrorKind),
}

/// What the parser found wrong in abbreviated code.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodeErrorKind {
    /// `found` is `None` at the end of the code.
    Expected {
        expected: String,
        found: Option<String>,
    },
    /// ELSE, ELSEIF, ENDIF or ENDDO with no block to close.
    UnexpectedTerminator {
        terminator: String,
    },
    TrailingInput,
    UnexpectedEnd,
    /// `IF ()` or `DO WHILE ()`.
    MissingCondition {
        statement: &'static str,
    },
    /// `X =` with nothing after it.
    MissingValue,
    /// More text on a line that should end, such as after an assignment.
    ExpectedEndOf {
        construct: &'static str,
    },
    /// `IF (cond)` with neither THEN nor a statement.
    MissingStatement,
    /// An IF or DO block that the code ends before closing.
    Unterminated {
        terminator: String,
    },
    UnexpectedInExpression {
        found: String,
    },
    UnexpectedEndOfExpression,
}

impl ParseErrorKind {
    /// A stable identifier for this kind of problem, such as `syntax/unexpected-token`.
    pub fn code(&self) -> &'static str {
        match self {
            ParseErrorKind::UnexpectedToken { .. } | ParseErrorKind::UnexpectedInRecord { .. } => {
                "syntax/unexpected-token"
            }
            ParseErrorKind::UnexpectedEof { .. } => "syntax/unexpected-end",
            ParseErrorKind::InvalidLabel { .. } => "syntax/invalid-label",
            ParseErrorKind::ExpectedRecord { .. } => "syntax/expected-record",
            ParseErrorKind::MissingRecordName => "syntax/missing-record-name",
            ParseErrorKind::MissingDataFile => "syntax/missing-data-file",
            ParseErrorKind::UnknownDataOption { .. } => "syntax/unknown-data-option",
            ParseErrorKind::LabelWithoutValue { .. } => "syntax/label-without-value",
            ParseErrorKind::SameWithoutBlock => "syntax/same-without-block",
            ParseErrorKind::UnreadRecord { .. } => "syntax/unread-record",
            ParseErrorKind::Code(kind) => kind.code(),
        }
    }
}

impl CodeErrorKind {
    /// A stable identifier for this kind of problem, such as `code/unterminated-block`.
    pub fn code(&self) -> &'static str {
        match self {
            CodeErrorKind::Expected { .. } | CodeErrorKind::UnexpectedInExpression { .. } => {
                "code/unexpected-token"
            }
            CodeErrorKind::UnexpectedTerminator { .. } => "code/unexpected-terminator",
            CodeErrorKind::TrailingInput => "code/trailing-input",
            CodeErrorKind::UnexpectedEnd | CodeErrorKind::UnexpectedEndOfExpression => {
                "code/unexpected-end"
            }
            CodeErrorKind::MissingCondition { .. } => "code/missing-condition",
            CodeErrorKind::MissingValue => "code/missing-value",
            CodeErrorKind::ExpectedEndOf { .. } => "code/expected-end-of-line",
            CodeErrorKind::MissingStatement => "code/missing-statement",
            CodeErrorKind::Unterminated { .. } => "code/unterminated-block",
        }
    }
}

impl fmt::Display for CodeErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodeErrorKind::Expected {
                expected,
                found: Some(found),
            } => write!(f, "expected {expected}, found {found}"),
            CodeErrorKind::Expected {
                expected,
                found: None,
            } => write!(f, "expected {expected}, found end of input"),
            CodeErrorKind::UnexpectedTerminator { terminator } => {
                write!(f, "unexpected {terminator}")
            }
            CodeErrorKind::TrailingInput => write!(f, "unexpected trailing input"),
            CodeErrorKind::UnexpectedEnd => write!(f, "unexpected end of input"),
            CodeErrorKind::MissingCondition { statement } => {
                write!(f, "missing {statement} condition")
            }
            CodeErrorKind::MissingValue => write!(f, "missing assignment right-hand side"),
            CodeErrorKind::ExpectedEndOf { construct } => write!(f, "expected end of {construct}"),
            CodeErrorKind::MissingStatement => {
                write!(f, "expected THEN or statement after IF condition")
            }
            CodeErrorKind::Unterminated { terminator } => write!(f, "missing {terminator}"),
            CodeErrorKind::UnexpectedInExpression { found } => {
                write!(f, "unexpected {found} in expression")
            }
            CodeErrorKind::UnexpectedEndOfExpression => write!(f, "unexpected end of expression"),
        }
    }
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseErrorKind::UnexpectedToken { expected, found } => match expected.len() {
                1 => write!(f, "expected {}, found {}", expected[0], found),
                _ => {
                    write!(f, "expected one of ")?;
                    for (i, tok) in expected.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{tok}")?;
                    }
                    write!(f, ", found {found}")
                }
            },
            ParseErrorKind::UnexpectedEof { expected } => {
                if expected.is_empty() {
                    write!(f, "unexpected end of file")
                } else {
                    write!(f, "unexpected end of file, expected ")?;
                    for (i, tok) in expected.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{tok}")?;
                    }
                    Ok(())
                }
            }
            ParseErrorKind::InvalidLabel { text } => write!(
                f,
                "invalid label '{text}': must start with a letter and contain only letters, digits, or underscores"
            ),
            ParseErrorKind::ExpectedRecord { found } => write!(
                f,
                "expected a control record (e.g. $PROBLEM, $DATA), found '{found}'"
            ),
            ParseErrorKind::MissingRecordName => write!(f, "expected a record name after '$'"),
            ParseErrorKind::MissingDataFile => write!(f, "expected a filename after $DATA"),
            ParseErrorKind::UnknownDataOption { option } => {
                write!(f, "unknown $DATA option '{option}'")
            }
            ParseErrorKind::UnexpectedInRecord { record, found } => {
                write!(f, "unexpected token '{found}' in {record}")
            }
            ParseErrorKind::LabelWithoutValue { found } => write!(
                f,
                "expected a number after '=' in label assignment, found '{found}'"
            ),
            ParseErrorKind::SameWithoutBlock => write!(
                f,
                "SAME requires an explicit BLOCK(n) \u{2014} $OMEGA SAME alone is invalid"
            ),
            ParseErrorKind::UnreadRecord { name } => write!(
                f,
                "the parser does not read {name} records; this one is kept as written"
            ),
            ParseErrorKind::Code(kind) => write!(f, "{kind}"),
        }
    }
}

/// What lowering found wrong with a control stream that parsed.
///
/// `Display` gives the message shown to users.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoweringErrorKind {
    // $DATA
    InvalidFilter {
        text: String,
    },
    RecordsNotInteger {
        value: String,
    },
    AcceptWithIgnore,
    // $THETA
    ThetaWithoutValue,
    ThetaValueCount {
        found: usize,
    },
    ThetaBoundsViolated,
    NamesCountMismatch {
        names: usize,
        parameters: usize,
    },
    // $OMEGA and $SIGMA
    DuplicateDiagonalScale,
    DuplicateOffDiagonalScale,
    CholeskyWithScale,
    OffDiagonalScaleOnBlock1,
    BlockSizeNotPositive,
    BlockSizeMissing,
    InvalidSameCount {
        text: String,
    },
    NamesRequireBlock,
    FlagNotInline {
        flag: String,
    },
    OffDiagonalFlagOnDiagonal {
        flag: String,
    },
    ConflictingParametrization {
        flag: String,
    },
    ParametrizationInParensInBlock,
    ValuesCount {
        found: usize,
    },
    BlockValueCount {
        size: u64,
        expected: u128,
        found: usize,
    },
    FlagOnSame {
        flag: String,
    },
    SameWithValues,
    /// `size` is 0 when the SAME record had no size and no BLOCK before it.
    SameWithoutPrecedingBlock {
        size: u64,
    },
    // $SIMULATION
    SeedGroupTooManyValues {
        found: usize,
    },
    SeedMissing,
    Seed2WithNegativeSeed1,
    FirstSourceDistribution {
        found: String,
    },
    SeedOutOfRange {
        text: String,
    },
    DuplicateDistribution {
        found: String,
    },
    TooManySources {
        found: usize,
    },
    OmittedWithOthers,
    MissingSource,
    ClockseedMissing,
    OptionRequiresValue {
        option: String,
    },
    OptionTakesNoValue {
        option: String,
    },
    ClockseedValue {
        value: String,
    },
    TrueValue {
        value: String,
    },
    IntegerRequired {
        option: String,
        value: String,
    },
    NonparametricWithoutMsfi,
    OnlysimWithEstimation,
    NegativeSeed1OnFirstProblem,
    // Abbreviated code
    MissingCodeBlock,
}

impl LoweringErrorKind {
    /// A stable identifier for this kind of problem, such as `theta/bounds`.
    pub fn code(&self) -> &'static str {
        use LoweringErrorKind::*;
        match self {
            InvalidFilter { .. } => "data/invalid-filter",
            RecordsNotInteger { .. } => "data/records-not-integer",
            AcceptWithIgnore => "data/accept-and-ignore",
            ThetaWithoutValue => "theta/no-value",
            ThetaValueCount { .. } => "theta/value-count",
            ThetaBoundsViolated => "theta/bounds",
            NamesCountMismatch { .. } => "theta/names-count",
            DuplicateDiagonalScale => "matrix/duplicate-diagonal-scale",
            DuplicateOffDiagonalScale => "matrix/duplicate-off-diagonal-scale",
            CholeskyWithScale => "matrix/cholesky-with-scale",
            OffDiagonalScaleOnBlock1 => "matrix/off-diagonal-scale-on-block-1",
            BlockSizeNotPositive => "matrix/block-size",
            BlockSizeMissing => "matrix/block-size-missing",
            InvalidSameCount { .. } => "matrix/same-count",
            NamesRequireBlock => "matrix/names-without-block",
            FlagNotInline { .. } => "matrix/flag-position",
            OffDiagonalFlagOnDiagonal { .. } => "matrix/off-diagonal-flag-on-diagonal",
            ConflictingParametrization { .. } => "matrix/conflicting-parametrization",
            ParametrizationInParensInBlock => "matrix/parametrization-in-block",
            ValuesCount { .. } => "matrix/values-count",
            BlockValueCount { .. } => "matrix/block-value-count",
            FlagOnSame { .. } => "matrix/flag-on-same",
            SameWithValues => "matrix/same-with-values",
            SameWithoutPrecedingBlock { .. } => "matrix/same-without-block",
            SeedGroupTooManyValues { .. } => "simulation/seed-count",
            SeedMissing => "simulation/seed-missing",
            Seed2WithNegativeSeed1 => "simulation/seed2-with-negative-seed1",
            FirstSourceDistribution { .. } => "simulation/first-distribution",
            SeedOutOfRange { .. } => "simulation/seed-range",
            DuplicateDistribution { .. } => "simulation/duplicate-distribution",
            TooManySources { .. } => "simulation/source-count",
            OmittedWithOthers => "simulation/omitted-with-others",
            MissingSource => "simulation/missing-source",
            ClockseedMissing => "simulation/clockseed-missing",
            OptionRequiresValue { .. } => "simulation/option-requires-value",
            OptionTakesNoValue { .. } => "simulation/option-takes-no-value",
            ClockseedValue { .. } => "simulation/clockseed-value",
            TrueValue { .. } => "simulation/true-value",
            IntegerRequired { .. } => "simulation/integer-required",
            NonparametricWithoutMsfi => "simulation/nonparametric-without-msfi",
            OnlysimWithEstimation => "simulation/onlysim-with-estimation",
            NegativeSeed1OnFirstProblem => "simulation/negative-seed1-on-first-problem",
            MissingCodeBlock => "code/missing-block",
        }
    }
}

impl fmt::Display for LoweringErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use LoweringErrorKind::*;
        match self {
            InvalidFilter { text } => write!(f, "invalid filter: '{text}'"),
            RecordsNotInteger { value } => {
                write!(f, "RECORDS value '{value}' is not a valid integer")
            }
            AcceptWithIgnore => write!(f, "ACCEPT and IGNORE cannot both be specified in $DATA"),
            ThetaWithoutValue => write!(f, "theta requires at least one numeric value"),
            ThetaValueCount { found } => write!(
                f,
                "expected 1 to 3 numeric values in theta bounds, found {found}"
            ),
            ThetaBoundsViolated => {
                write!(f, "theta bounds violated: requires lower <= init <= upper")
            }
            NamesCountMismatch { names, parameters } => write!(
                f,
                "NAMES count ({names}) does not match parameter count ({parameters})"
            ),
            DuplicateDiagonalScale => write!(
                f,
                "duplicate diagonal axis flag: SD and VAR cannot both be specified"
            ),
            DuplicateOffDiagonalScale => write!(
                f,
                "duplicate off-diagonal axis flag: CORR and COV cannot both be specified"
            ),
            CholeskyWithScale => write!(
                f,
                "CHOLESKY is mutually exclusive with SD, VAR, CORR, and COV"
            ),
            OffDiagonalScaleOnBlock1 => write!(
                f,
                "CORR and COV require n >= 2 \u{2014} BLOCK(1) has no off-diagonal elements"
            ),
            BlockSizeNotPositive => write!(f, "BLOCK size must be a positive integer"),
            BlockSizeMissing => write!(f, "BLOCK requires a size, e.g. BLOCK(2)"),
            InvalidSameCount { text } => write!(
                f,
                "invalid SAME count '{text}': expected a positive integer"
            ),
            NamesRequireBlock => write!(
                f,
                "NAMES requires BLOCK \u{2014} it is not valid on a diagonal $OMEGA/$SIGMA record"
            ),
            FlagNotInline { flag } => write!(
                f,
                "{flag} must appear inline after a value, not at record level"
            ),
            OffDiagonalFlagOnDiagonal { flag } => write!(
                f,
                "off-diagonal flag {flag} is not valid on diagonal $OMEGA/$SIGMA values"
            ),
            ConflictingParametrization { flag } => write!(
                f,
                "conflicting parametrization flag {flag}: only one of CHOLESKY, SD, or VAR may be specified per value"
            ),
            ParametrizationInParensInBlock => write!(
                f,
                "parametrization flags inside parentheses are not valid in a BLOCK record"
            ),
            ValuesCount { found } => write!(
                f,
                "VALUES requires exactly 2 values (diagonal, off-diagonal), found {found}"
            ),
            BlockValueCount {
                size,
                expected,
                found,
            } => write!(
                f,
                "BLOCK({size}) expects {expected} lower-triangle values, found {found}"
            ),
            FlagOnSame { flag } => write!(f, "{flag} is not allowed on a SAME block"),
            SameWithValues => write!(f, "SAME block cannot contain parameter values"),
            SameWithoutPrecedingBlock { size } => write!(
                f,
                "SAME must immediately follow a {} record",
                block_label(*size)
            ),
            SeedGroupTooManyValues { found } => write!(
                f,
                "seed group allows at most 2 seed values (seed1 and optional seed2), found {found}"
            ),
            SeedMissing => write!(f, "seed group requires an integer seed1"),
            Seed2WithNegativeSeed1 => write!(f, "seed2 must be 0 or omitted when seed1 is -1"),
            FirstSourceDistribution { found } => write!(
                f,
                "first $SIMULATION seed group's distribution must be NORMAL, found {found}"
            ),
            SeedOutOfRange { text } => write!(
                f,
                "seed value '{text}' is out of range: must be -1 or an integer in [0, 2147483647]"
            ),
            DuplicateDistribution { found } => write!(
                f,
                "seed group already has a distribution; duplicate: {found}"
            ),
            TooManySources { found } => write!(
                f,
                "$SIMULATION allows at most 10 random-number sources, found {found}"
            ),
            OmittedWithOthers => write!(f, "OMITTED cannot be used with other $SIMULATION options"),
            MissingSource => write!(
                f,
                "$SIMULATION requires a random-number source: specify at least one (seed) group, e.g. $SIMULATION (1)"
            ),
            ClockseedMissing => write!(f, "CLOCKSEED requires a value of 0 or 1"),
            OptionRequiresValue { option } => {
                write!(f, "$SIMULATION option {option} requires a value")
            }
            OptionTakesNoValue { option } => {
                write!(f, "$SIMULATION option {option} does not take a value")
            }
            ClockseedValue { value } => write!(f, "CLOCKSEED must be 0 or 1, found '{value}'"),
            TrueValue { value } => {
                write!(f, "TRUE must be INITIAL, FINAL, or PRIOR, found '{value}'")
            }
            IntegerRequired { option, value } => {
                write!(f, "{option} requires an integer value, found '{value}'")
            }
            NonparametricWithoutMsfi => {
                write!(f, "NONPARAMETRIC distribution requires a $MSFI record")
            }
            OnlysimWithEstimation => {
                write!(f, "$SIMULATION ONLYSIM is incompatible with $ESTIMATION")
            }
            NegativeSeed1OnFirstProblem => write!(f, "seed1 may not be -1 on the first $PROBLEM"),
            MissingCodeBlock => write!(f, "missing code block"),
        }
    }
}

/// `BLOCK(n)`, or `BLOCK` when the size is unknown (0).
pub(crate) fn block_label(size: u64) -> String {
    if size == 0 {
        "BLOCK".to_string()
    } else {
        format!("BLOCK({size})")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    Parse(ParseErrorKind),
    Lowering(LoweringErrorKind),
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorKind::Parse(kind) => write!(f, "{kind}"),
            ErrorKind::Lowering(kind) => write!(f, "{kind}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: ErrorKind,
    pub span: Range<usize>,
    pub notes: Vec<Note>,
}

/// How serious a [`Diagnostic`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
}

impl ErrorKind {
    pub fn severity(&self) -> Severity {
        match self {
            ErrorKind::Parse(ParseErrorKind::UnreadRecord { .. }) => Severity::Warning,
            _ => Severity::Error,
        }
    }

    /// A stable identifier for this kind of problem. See [`ParseErrorKind::code`] and
    /// [`LoweringErrorKind::code`].
    pub fn code(&self) -> &'static str {
        match self {
            ErrorKind::Parse(kind) => kind.code(),
            ErrorKind::Lowering(kind) => kind.code(),
        }
    }
}

impl Diagnostic {
    /// A stable identifier for this kind of problem, such as `theta/bounds`. Codes
    /// do not change when a message is reworded.
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }

    pub fn severity(&self) -> Severity {
        self.kind.severity()
    }

    pub fn new(kind: ErrorKind, span: Range<usize>) -> Self {
        Self {
            kind,
            span,
            notes: Vec::new(),
        }
    }

    pub fn parse(kind: ParseErrorKind, span: Range<usize>) -> Self {
        Self::new(ErrorKind::Parse(kind), span)
    }

    pub fn lowering(kind: LoweringErrorKind, span: Range<usize>) -> Self {
        Self::new(ErrorKind::Lowering(kind), span)
    }

    pub fn with_note(mut self, message: impl Into<String>, span: Range<usize>) -> Self {
        self.notes.push(Note {
            message: message.into(),
            span,
        });
        self
    }

    /// Render this diagnostic as a compiler-style error message.
    pub fn render(&self, file: &Path, source: &str) -> String {
        let mut out = String::new();

        // header
        out.push_str(&format!("error: {}\n", self.kind));

        // main span
        Self::render_span(&mut out, file, source, &self.span);

        // notes
        for note in &self.notes {
            out.push_str(&format!("  = note: {}\n", note.message));
            if note.span != self.span {
                Self::render_span(&mut out, file, source, &note.span);
            }
        }

        out
    }

    fn render_span(out: &mut String, file: &Path, source: &str, span: &Range<usize>) {
        let (line, col) = byte_offset_to_line_col(source, span.start);
        let line_text = source_line(source, line);
        let line_num = line + 1;
        let display = file.display();

        out.push_str(&format!(" --> {display}:{line_num}:{}\n", col + 1));

        let gutter_width = line_num.to_string().len();
        let blank_gutter = " ".repeat(gutter_width);

        out.push_str(&format!("{blank_gutter} |\n"));
        out.push_str(&format!("{line_num} | {line_text}\n"));

        // underline: compute how many chars to underline
        let line_start = source[..span.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let underline_start = span.start - line_start;
        let underline_len = (span.end - span.start).max(1);

        out.push_str(&format!(
            "{blank_gutter} | {}{}\n",
            " ".repeat(underline_start),
            "^".repeat(underline_len)
        ));
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind)
    }
}

impl std::error::Error for Diagnostic {}

/// Convert a byte offset to a (0-based line, 0-based column) pair.
fn byte_offset_to_line_col(source: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(source.len());
    let before = &source[..offset];
    let line = before.matches('\n').count();
    let col = before.len() - before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    (line, col)
}

/// Extract the text of a given 0-based line number.
fn source_line(source: &str, line: usize) -> &str {
    source.split('\n').nth(line).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use crate::model::Model;

    fn is_code(code: &str) -> bool {
        let mut parts = code.split('/');
        let ok = |s: Option<&str>| {
            s.is_some_and(|s| {
                !s.is_empty()
                    && !s.starts_with('-')
                    && s.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            })
        };
        ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
    }

    /// The code of every diagnostic the error fixtures produce. Codes are an interface:
    /// a change here is a change for every program that reads them.
    #[test]
    fn error_fixture_codes() {
        let mut lines = Vec::new();
        for path in glob::glob("test_data/errors/*.mod").unwrap() {
            let path = path.unwrap();
            let text = fs_err::read_to_string(&path).unwrap();
            let diagnostics = Model::inner_parse(&text).expect_err("an error fixture");
            let codes: Vec<&str> = diagnostics.iter().map(|d| d.code()).collect();
            for code in &codes {
                assert!(is_code(code), "{code}");
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            lines.push(format!("{name}: {}", codes.join(", ")));
        }
        lines.sort();
        insta::assert_snapshot!(lines.join("\n"));
    }

    #[test]
    fn abbreviated_code_errors_have_codes() {
        let cases = [
            ("X=", "code/missing-value"),
            ("IF (X.GT.1) THEN\nY=1\n", "code/unterminated-block"),
            ("ENDIF\n", "code/unexpected-terminator"),
            ("IF () Y=1\n", "code/missing-condition"),
            ("X=1 2\n", "code/expected-end-of-line"),
            ("X=(1+)\n", "code/unexpected-token"),
            ("X=(1+\n", "code/unexpected-end"),
        ];
        for (code, expected) in cases {
            let text = format!("$PROBLEM x\n$PK\n{code}\n$THETA 1\n");
            let diagnostics = Model::inner_parse(&text).expect_err(code);
            assert_eq!(
                diagnostics[0].code(),
                expected,
                "{code:?}: {}",
                diagnostics[0]
            );
        }
    }
}
