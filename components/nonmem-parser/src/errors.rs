use std::fmt;
use std::ops::Range;
use std::path::Path;

use crate::lexer::Token;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub(crate) message: String,
    pub(crate) span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseErrorKind {
    UnexpectedToken { expected: Vec<Token>, found: Token },
    UnexpectedEof { expected: Vec<Token> },
    InvalidLabel { text: String },
    Message(String),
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
            ParseErrorKind::Message(s) => write!(f, "{s}"),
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

impl Diagnostic {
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
