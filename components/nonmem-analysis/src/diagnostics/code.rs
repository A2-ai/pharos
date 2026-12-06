//! The stable codes of diagnostics. A client may filter or document findings by code, so
//! a code never changes when a message is reworded.

macro_rules! codes {
    ($($(#[doc = $doc:literal])+ $variant:ident => $text:literal,)*) => {
        /// What kind of problem a diagnostic reports. [`Code::as_str`] gives the stable
        /// string, such as `theta/undeclared`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Code {
            $($(#[doc = $doc])+ $variant,)*
        }

        impl Code {
            /// Every code, in the order declared.
            pub const ALL: &[Code] = &[$(Code::$variant,)*];

            /// The stable string, such as `theta/undeclared`.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Code::$variant => $text,)*
                }
            }
        }
    };
}

codes! {
    // From the parser: the text cannot be read.
    /// A token that does not fit where it stands.
    SyntaxUnexpectedToken => "syntax/unexpected-token",
    /// The text ends where more was expected.
    SyntaxUnexpectedEnd => "syntax/unexpected-end",
    /// A label that is not a valid name.
    SyntaxInvalidLabel => "syntax/invalid-label",
    /// Text where a record should start.
    SyntaxExpectedRecord => "syntax/expected-record",
    /// A `$` with no record name.
    SyntaxMissingRecordName => "syntax/missing-record-name",
    /// `$DATA` without a file name.
    SyntaxMissingDataFile => "syntax/missing-data-file",
    /// An option `$DATA` does not have.
    SyntaxUnknownDataOption => "syntax/unknown-data-option",
    /// `NAME=` with no number after it.
    SyntaxLabelWithoutValue => "syntax/label-without-value",
    /// `SAME` without `BLOCK`.
    SyntaxSameWithoutBlock => "syntax/same-without-block",
    /// A token that does not fit in abbreviated code.
    CodeUnexpectedToken => "code/unexpected-token",
    /// `ELSE`, `ENDIF` or `ENDDO` with nothing to close.
    CodeUnexpectedTerminator => "code/unexpected-terminator",
    /// Text left over after a statement.
    CodeTrailingInput => "code/trailing-input",
    /// Abbreviated code that ends too early.
    CodeUnexpectedEnd => "code/unexpected-end",
    /// `IF ()` or `DO WHILE ()`.
    CodeMissingCondition => "code/missing-condition",
    /// `X =` with nothing after it.
    CodeMissingValue => "code/missing-value",
    /// More text on a line that should end.
    CodeExpectedEndOfLine => "code/expected-end-of-line",
    /// `IF (...)` with neither `THEN` nor a statement.
    CodeMissingStatement => "code/missing-statement",
    /// An `IF` or `DO` block that is never closed.
    CodeUnterminatedBlock => "code/unterminated-block",
    /// A code record with no code.
    CodeMissingBlock => "code/missing-block",

    // From the lowering: the text reads, but its values do not fit together.
    /// An `IGNORE` or `ACCEPT` filter that cannot be read.
    DataInvalidFilter => "data/invalid-filter",
    /// `RECORDS=` with a value that is not a number. Information when it names a data
    /// item, which NONMEM accepts.
    DataRecordsNotInteger => "data/records-not-integer",
    /// `IGNORE` and `ACCEPT` together. Information when `IGNORE` is a character, which
    /// NONMEM accepts.
    DataAcceptAndIgnore => "data/accept-and-ignore",
    /// A THETA with no value.
    ThetaNoValue => "theta/no-value",
    /// A THETA with more than three numbers.
    ThetaValueCount => "theta/value-count",
    /// A THETA whose initial value is outside its bounds.
    ThetaBounds => "theta/bounds",
    /// `NAMES(...)` with another count than the values.
    ThetaNamesCount => "theta/names-count",
    /// `SD` and `VAR` together.
    MatrixDuplicateDiagonalScale => "matrix/duplicate-diagonal-scale",
    /// `CORR` and `COV` together.
    MatrixDuplicateOffDiagonalScale => "matrix/duplicate-off-diagonal-scale",
    /// `CHOLESKY` with `SD`, `VAR`, `CORR` or `COV`.
    MatrixCholeskyWithScale => "matrix/cholesky-with-scale",
    /// `CORR` or `COV` on `BLOCK(1)`.
    MatrixOffDiagonalScaleOnBlock1 => "matrix/off-diagonal-scale-on-block-1",
    /// A `BLOCK` size that is not a positive whole number.
    MatrixBlockSize => "matrix/block-size",
    /// `BLOCK` without a size.
    MatrixBlockSizeMissing => "matrix/block-size-missing",
    /// A `SAME(n)` count that cannot be read.
    MatrixSameCount => "matrix/same-count",
    /// `NAMES` on a record without `BLOCK`.
    MatrixNamesWithoutBlock => "matrix/names-without-block",
    /// A value flag at record level.
    MatrixFlagPosition => "matrix/flag-position",
    /// An off-diagonal flag on a diagonal value.
    MatrixOffDiagonalFlagOnDiagonal => "matrix/off-diagonal-flag-on-diagonal",
    /// Two of `CHOLESKY`, `SD` and `VAR` on one value.
    MatrixConflictingParametrization => "matrix/conflicting-parametrization",
    /// A flag in parentheses inside a `BLOCK`.
    MatrixParametrizationInBlock => "matrix/parametrization-in-block",
    /// `VALUES` without exactly two numbers.
    MatrixValuesCount => "matrix/values-count",
    /// A `BLOCK(n)` with another count of values than its lower triangle. Information
    /// when no value is written, which NONMEM accepts.
    MatrixBlockValueCount => "matrix/block-value-count",
    /// A flag on a `SAME` block.
    MatrixFlagOnSame => "matrix/flag-on-same",
    /// A `SAME` block with values.
    MatrixSameWithValues => "matrix/same-with-values",
    /// `SAME` that follows no `BLOCK`.
    MatrixSameWithoutBlock => "matrix/same-without-block",
    /// A seed group with more than two seeds.
    SimulationSeedCount => "simulation/seed-count",
    /// A seed group without a seed.
    SimulationSeedMissing => "simulation/seed-missing",
    /// A second seed after a first seed of -1.
    SimulationSeed2WithNegativeSeed1 => "simulation/seed2-with-negative-seed1",
    /// A first seed group that is not `NORMAL`.
    SimulationFirstDistribution => "simulation/first-distribution",
    /// A seed out of range.
    SimulationSeedRange => "simulation/seed-range",
    /// Two distributions in one seed group.
    SimulationDuplicateDistribution => "simulation/duplicate-distribution",
    /// More than ten random sources.
    SimulationSourceCount => "simulation/source-count",
    /// `OMITTED` with other options.
    SimulationOmittedWithOthers => "simulation/omitted-with-others",
    /// `$SIMULATION` with no random source.
    SimulationMissingSource => "simulation/missing-source",
    /// `CLOCKSEED` without a value.
    SimulationClockseedMissing => "simulation/clockseed-missing",
    /// An option written without its value.
    SimulationOptionRequiresValue => "simulation/option-requires-value",
    /// A flag written with a value.
    SimulationOptionTakesNoValue => "simulation/option-takes-no-value",
    /// `CLOCKSEED` other than 0 or 1.
    SimulationClockseedValue => "simulation/clockseed-value",
    /// `TRUE` other than `INITIAL`, `FINAL` or `PRIOR`.
    SimulationTrueValue => "simulation/true-value",
    /// An option that needs a whole number.
    SimulationIntegerRequired => "simulation/integer-required",
    /// `NONPARAMETRIC` without `$MSFI`.
    SimulationNonparametricWithoutMsfi => "simulation/nonparametric-without-msfi",
    /// `ONLYSIM` with `$ESTIMATION`.
    SimulationOnlysimWithEstimation => "simulation/onlysim-with-estimation",
    /// A first seed of -1 in the first problem.
    SimulationNegativeSeed1OnFirstProblem => "simulation/negative-seed1-on-first-problem",
    /// A parser finding whose code this version does not know. Its message is the
    /// parser's.
    ParserOther => "parser/other",

    // From the catalogue of records and options.
    /// A record name that names no NONMEM record.
    RecordUnknown => "record/unknown",
    /// A word that names no option of its record. Checked in `$COVARIANCE` and
    /// `$SUBROUTINES`, and in `$ESTIMATION` only for a misspelling of a listed option.
    OptionUnknown => "option/unknown",
    /// A value outside an option's documented list: `$ESTIMATION METHOD`, `$COVARIANCE
    /// MATRIX`, and `ADVAN` and `TRANS` in `$SUBROUTINES`.
    OptionValue => "option/value",
    /// `$ABBREVIATED` after abbreviated code.
    RecordAbbrAfterCode => "record/abbr-after-code",
    /// A `$TABLE` item that needs conditional estimates no earlier `$ESTIMATION` gives.
    TableRequiresOption => "table/requires-option",
    /// More `$TABLE` records in one problem than NONMEM allows.
    TableTooManyRecords => "table/too-many-records",
    /// A `$MODEL` compartment with no `DADT` in `$DES`, or a `$DES` with none at all.
    CompartmentNoOde => "compartment/no-ode",
    /// `A(n)` or `DADT(n)` past the model's compartments.
    CompartmentOutOfRange => "compartment/out-of-range",
    /// `MU_n` added to an ETA other than `ETA(n)`.
    MuMismatchedEta => "mu/mismatched-eta",
    /// A name that the record's code may not use.
    SemanticForbiddenName => "semantic/forbidden-name",

    // From the parameters.
    /// `THETA(n)` past the declared THETAs.
    ThetaUndeclared => "theta/undeclared",
    /// `ETA(n)` past the declared OMEGA diagonal.
    EtaUndeclared => "eta/undeclared",
    /// `EPS(n)` or `ERR(n)` past the declared SIGMA diagonal.
    EpsUndeclared => "eps/undeclared",
    /// A THETA no code uses. A hint when it is fixed.
    ThetaUnused => "theta/unused",
    /// An ETA no code uses. A hint when it is fixed.
    EtaUnused => "eta/unused",
    /// An EPS no code uses. A hint when it is fixed.
    EpsUnused => "eps/unused",
    /// One ETA in the assignments of several variables.
    EtaShared => "eta/shared",
    /// `THETA(n)` where the THETA has a label.
    ThetaUseLabelledIndex => "theta/use-labelled-index",

    // From the model and the flow of values.
    /// A basic PK parameter that the chosen ADVAN and TRANS need and `$PK` never assigns.
    ModelRequiredParameter => "model/required-parameter",
    /// `$ERROR` or `$PRED` that never assigns `Y`.
    ModelYUnassigned => "model/y-unassigned",
    /// A variable read before any assignment reaches it.
    SemanticReadBeforeAssignment => "semantic/read-before-assignment",
    /// A variable read where some path reaches it without an assignment.
    SemanticPossiblyUnassigned => "semantic/possibly-unassigned",
    /// A name that is not assigned, a data item, or a name NONMEM provides.
    SemanticUnresolvedName => "semantic/unresolved-name",

    // From the data file.
    /// There is no file at the `$DATA` path.
    DataMissingFile => "data/missing-file",
    /// The `$DATA` path names a directory or a special file.
    DataNotAFile => "data/not-a-file",
    /// The data file exists but cannot be read.
    DataUnreadable => "data/unreadable",
    /// The data file has not been read yet.
    DataPending => "data/pending",
    /// `$INPUT` and the data file's header name the columns in another order.
    DataHeaderMismatch => "data/header-mismatch",
    /// `$INPUT` lists another number of columns than the data file has.
    DataColumnCount => "data/column-count",
}

impl Code {
    /// The code of a parser or lowering finding, by the parser's stable code string.
    pub fn from_parser(code: &str) -> Code {
        Code::ALL
            .iter()
            .take_while(|c| **c != Code::ParserOther)
            .find(|c| c.as_str() == code)
            .copied()
            .unwrap_or(Code::ParserOther)
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
