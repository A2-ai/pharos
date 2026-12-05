use std::collections::BTreeSet;

use nonmem_parser::errors::{CodeErrorKind, LoweringErrorKind, ParseErrorKind};

use super::*;
use crate::{DataFacts, DataStatus};

/// A small, complete model that has no findings. Tests change one thing in it.
const BASE: &str = "\
$PROBLEM base
$INPUT ID TIME DV AMT WT
$DATA data.csv IGNORE=@
$SUBROUTINES ADVAN2 TRANS2
$PK
CL = THETA(1)*EXP(ETA(1))
V = THETA(2)*EXP(ETA(2))
KA = THETA(3)
S2 = V
$ERROR
Y = F*(1+EPS(1))
$THETA (0,1) (0,10) (0,1)
$OMEGA 0.1 0.1
$SIGMA 0.1
$ESTIMATION METHOD=1 INTERACTION MAXEVAL=9999
$COVARIANCE
$TABLE ID TIME CWRES NOPRINT FILE=sdtab
";

/// `BASE` with `from` replaced by `to`, which must be there.
fn edit(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "{from:?}");
    BASE.replacen(from, to, 1)
}

fn all(text: &str) -> Vec<Diagnostic> {
    diagnostics(&Analysis::new(text))
}

/// The findings of one code.
fn of(text: &str, code: Code) -> Vec<Diagnostic> {
    all(text).into_iter().filter(|d| d.code == code).collect()
}

/// The one finding of `code`, with the text it covers.
fn one(text: &str, code: Code) -> (Diagnostic, String) {
    let found = of(text, code);
    assert_eq!(found.len(), 1, "{code}: {found:#?}");
    let d = found.into_iter().next().unwrap();
    let covered = Analysis::new(text).text()[d.range.clone()].to_string();
    (d, covered)
}

fn none(text: &str, code: Code) {
    let found = of(text, code);
    assert!(found.is_empty(), "{code}: {found:#?}\n{text}");
}

/// The text after the preferred fix of the one finding of `code`.
fn fixed(text: &str, code: Code) -> String {
    let (d, _) = one(text, code);
    let fix = d
        .fixes
        .iter()
        .find(|f| f.preferred)
        .expect("a preferred fix");
    let mut out = text.to_string();
    let mut edits = fix.edits.clone();
    edits.sort_by_key(|e| std::cmp::Reverse(e.range.start));
    for e in edits {
        out.replace_range(e.range, &e.new_text);
    }
    out
}

#[test]
fn the_base_model_has_no_findings() {
    assert_eq!(all(BASE), []);
}

#[test]
fn codes_are_unique_and_well_formed() {
    let mut seen = BTreeSet::new();
    for c in Code::ALL {
        let s = c.as_str();
        assert!(seen.insert(s), "{s} twice");
        let parts: Vec<&str> = s.split('/').collect();
        assert_eq!(parts.len(), 2, "{s}");
        assert!(
            s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '/'),
            "{s}"
        );
    }
}

// The parser and the lowering

/// Every kind of finding the parser can report has a code of its own here.
#[test]
fn every_parser_code_maps_to_a_code() {
    let s = String::new;
    let parse = [
        ParseErrorKind::UnexpectedEof {
            expected: Vec::new(),
        },
        ParseErrorKind::InvalidLabel { text: s() },
        ParseErrorKind::ExpectedRecord { found: s() },
        ParseErrorKind::MissingRecordName,
        ParseErrorKind::MissingDataFile,
        ParseErrorKind::UnknownDataOption { option: s() },
        ParseErrorKind::UnexpectedInRecord {
            record: "",
            found: s(),
        },
        ParseErrorKind::LabelWithoutValue { found: s() },
        ParseErrorKind::SameWithoutBlock,
    ];
    let code = [
        CodeErrorKind::Expected {
            expected: s(),
            found: None,
        },
        CodeErrorKind::UnexpectedTerminator { terminator: s() },
        CodeErrorKind::TrailingInput,
        CodeErrorKind::UnexpectedEnd,
        CodeErrorKind::MissingCondition { statement: "" },
        CodeErrorKind::MissingValue,
        CodeErrorKind::ExpectedEndOf { construct: "" },
        CodeErrorKind::MissingStatement,
        CodeErrorKind::Unterminated { terminator: s() },
        CodeErrorKind::UnexpectedInExpression { found: s() },
        CodeErrorKind::UnexpectedEndOfExpression,
    ];
    use LoweringErrorKind::*;
    let lowering = [
        InvalidFilter { text: s() },
        RecordsNotInteger { value: s() },
        AcceptWithIgnore,
        ThetaWithoutValue,
        ThetaValueCount { found: 0 },
        ThetaBoundsViolated,
        NamesCountMismatch {
            names: 0,
            parameters: 0,
        },
        DuplicateDiagonalScale,
        DuplicateOffDiagonalScale,
        CholeskyWithScale,
        OffDiagonalScaleOnBlock1,
        BlockSizeNotPositive,
        BlockSizeMissing,
        InvalidSameCount { text: s() },
        NamesRequireBlock,
        FlagNotInline { flag: s() },
        OffDiagonalFlagOnDiagonal { flag: s() },
        ConflictingParametrization { flag: s() },
        ParametrizationInParensInBlock,
        ValuesCount { found: 0 },
        BlockValueCount {
            size: 0,
            expected: 0,
            found: 0,
        },
        FlagOnSame { flag: s() },
        SameWithValues,
        SameWithoutPrecedingBlock { size: 0 },
        SeedGroupTooManyValues { found: 0 },
        SeedMissing,
        Seed2WithNegativeSeed1,
        FirstSourceDistribution { found: s() },
        SeedOutOfRange { text: s() },
        DuplicateDistribution { found: s() },
        TooManySources { found: 0 },
        OmittedWithOthers,
        MissingSource,
        ClockseedMissing,
        OptionRequiresValue { option: s() },
        OptionTakesNoValue { option: s() },
        ClockseedValue { value: s() },
        TrueValue { value: s() },
        IntegerRequired {
            option: s(),
            value: s(),
        },
        NonparametricWithoutMsfi,
        OnlysimWithEstimation,
        NegativeSeed1OnFirstProblem,
        MissingCodeBlock,
    ];
    let strings = parse
        .iter()
        .map(|k| k.code())
        .chain(code.iter().map(|k| k.code()))
        .chain(lowering.iter().map(|k| k.code()));
    for s in strings {
        let c = Code::from_parser(s);
        assert_ne!(c, Code::ParserOther, "{s}");
        assert_eq!(c.as_str(), s);
    }
    assert_eq!(Code::from_parser("syntax/new-kind"), Code::ParserOther);
}

#[test]
fn parser_findings_keep_the_parser_codes() {
    let cases = [
        (
            "$THETA (0,1) (0,10) (0,1)",
            "$THETA (0,1) (0,10) (0,1",
            Code::SyntaxUnexpectedToken,
        ),
        (
            "FILE=sdtab\n",
            "FILE=sdtab\n$THETA (0,",
            Code::SyntaxUnexpectedEnd,
        ),
        ("KA = THETA(3)", "KA = ", Code::CodeMissingValue),
        (
            "S2 = V\n",
            "S2 = V\nIF (V.GT.0) THEN\n",
            Code::CodeUnterminatedBlock,
        ),
        ("$THETA (0,1)", "$THETA (2,1,0)", Code::ThetaBounds),
        (
            "$OMEGA 0.1 0.1",
            "$OMEGA BLOCK(2) 0.1 0.01",
            Code::MatrixBlockValueCount,
        ),
        (
            "$DATA data.csv",
            "$DATA data.csv RECORDS=1.5",
            Code::DataRecordsNotInteger,
        ),
    ];
    for (from, to, code) in cases {
        none(BASE, code);
        let found = of(&edit(from, to), code);
        assert!(!found.is_empty(), "{code}: {:#?}", all(&edit(from, to)));
        assert!(
            found.iter().all(|d| d.severity == Severity::Error),
            "{code}"
        );
    }
}

#[test]
fn valid_nonmem_the_parser_does_not_read_is_information() {
    let info = |text: &str, code: Code| one(text, code).0.severity;
    // RECORDS=label names a data item.
    let label = edit("$DATA data.csv", "$DATA data.csv RECORDS=ID");
    assert_eq!(
        info(&label, Code::DataRecordsNotInteger),
        Severity::Information
    );
    let other = edit("$DATA data.csv", "$DATA data.csv RECORDS=XYZ");
    assert_eq!(info(&other, Code::DataRecordsNotInteger), Severity::Error);
    // IGNORE=c with ACCEPT.
    let character = edit("IGNORE=@", "IGNORE=@ ACCEPT=(DV.GT.0)");
    assert_eq!(
        info(&character, Code::DataAcceptAndIgnore),
        Severity::Information
    );
    let list = edit("IGNORE=@", "IGNORE=(ID.EQ.1) ACCEPT=(DV.GT.0)");
    assert_eq!(info(&list, Code::DataAcceptAndIgnore), Severity::Error);
    // A BLOCK with no values.
    let omitted = edit("$OMEGA 0.1 0.1", "$OMEGA BLOCK(2)");
    assert_eq!(
        info(&omitted, Code::MatrixBlockValueCount),
        Severity::Information
    );
}

#[test]
fn records_the_parser_does_not_read_are_not_reported() {
    let text = edit("$PROBLEM base\n", "$PROBLEM base\n$SIZES PD=-100\n");
    assert_eq!(all(&text), []);
}

// The catalogue

#[test]
fn an_unknown_record_is_offered_the_nearest_name() {
    let text = edit("$TABLE", "$TABEL");
    let (d, covered) = one(&text, Code::RecordUnknown);
    assert_eq!(covered, "$TABEL");
    assert!(d.message.contains("$TABLE"), "{}", d.message);
    assert_eq!(fixed(&text, Code::RecordUnknown), BASE);
    let lower = edit("$TABLE", "$tabel");
    assert!(fixed(&lower, Code::RecordUnknown).contains("$table ID"));
}

#[test]
fn aliases_abbreviations_and_names_being_typed_are_not_unknown_records() {
    for (from, to) in [
        ("$TABLE", "$TABL"),
        ("$TABLE", "$table"),
        ("$ESTIMATION", "$EST"),
        ("$ESTIMATION", "$ESTIMATE"),
        ("$SUBROUTINES", "$SUBS"),
        ("$DATA", "$INFILE"),
        ("$COVARIANCE", "$COVR"),
        ("$PROBLEM base\n", "$PROBLEM base\n$SIZ\n"),
        ("$PROBLEM base\n", "$PROBLEM base\n$ES\n"),
    ] {
        none(&edit(from, to), Code::RecordUnknown);
    }
}

#[test]
fn unknown_options_in_records_whose_list_is_complete() {
    let text = edit("$COVARIANCE", "$COVARIANCE MATRX=R");
    let (_, covered) = one(&text, Code::OptionUnknown);
    assert_eq!(covered, "MATRX");
    assert!(fixed(&text, Code::OptionUnknown).contains("$COVARIANCE MATRIX=R"));
    let text = edit("ADVAN2 TRANS2", "ADVAN2 TRANS2 TOLL=5");
    assert_eq!(one(&text, Code::OptionUnknown).1, "TOLL");
    for (from, to) in [
        ("$COVARIANCE", "$COVARIANCE UNCONDITIONAL PRINT=E MATRIX=S"),
        ("$COVARIANCE", "$COVARIANCE UNCOND COMP"),
        ("ADVAN2 TRANS2", "ADVAN2 TRANS2 TOL=6 OTHER=fn.f90"),
    ] {
        none(&edit(from, to), Code::OptionUnknown);
    }
}

#[test]
fn only_misspellings_of_listed_estimation_options_are_reported() {
    let text = edit("INTERACTION", "INTERACTON");
    assert_eq!(one(&text, Code::OptionUnknown).1, "INTERACTON");
    assert!(fixed(&text, Code::OptionUnknown).contains(" INTERACTION "));
    for (from, to) in [
        // Options the catalogue does not list.
        ("INTERACTION", "INTERACTION NUTS_DELTA=0.8 ISAMPLE_M1=2"),
        ("INTERACTION", "INTERACTION NOTHETABOUNDTEST"),
        // An abbreviation and an alias.
        ("INTERACTION MAXEVAL", "INTER MAXEVALS"),
        // A listed name with a letter added.
        ("INTERACTION", "INTERACTION REPEAT1"),
    ] {
        none(&edit(from, to), Code::OptionUnknown);
    }
}

#[test]
fn values_outside_a_closed_list() {
    let text = edit("METHOD=1", "METHOD=FOCEE");
    let (d, covered) = one(&text, Code::OptionValue);
    assert_eq!(covered, "FOCEE");
    assert!(
        fixed(&text, Code::OptionValue).contains("METHOD=FOCE "),
        "{d:?}"
    );
    let text = edit("$COVARIANCE", "$COVARIANCE MATRIX=Q");
    assert_eq!(one(&text, Code::OptionValue).1, "Q");
    for to in [
        "METHOD=COND",
        "METHOD=0",
        "METHOD=SAEM",
        "METHOD=IMPMAP",
        "METH=CONDITIONAL",
    ] {
        none(&edit("METHOD=1", to), Code::OptionValue);
    }
    none(
        &edit("$COVARIANCE", "$COVARIANCE MATRIX=R"),
        Code::OptionValue,
    );
}

#[test]
fn a_trans_routine_the_advan_does_not_take() {
    let text = edit("ADVAN2 TRANS2", "ADVAN2 TRANS4");
    let (d, covered) = one(&text, Code::OptionValue);
    assert_eq!(covered, "TRANS4");
    assert_eq!(d.related.len(), 1);
    assert_eq!(d.fixes.len(), 2);
    let text = edit("ADVAN2 TRANS2", "ADVAN19");
    assert_eq!(one(&text, Code::OptionValue).1, "ADVAN19");
    // A routine of the user's own is not judged, nor a TRANS the ADVAN takes.
    none(&edit("ADVAN2 TRANS2", "ADVAN2 TRANS9"), Code::OptionValue);
    none(&edit("ADVAN2 TRANS2", "ADVAN2 TRANS1"), Code::OptionValue);
    // Each problem is judged by its own routines.
    let two = "$PROBLEM a\n$SUBROUTINES ADVAN1 TRANS2\n$PROBLEM b\n$SUBROUTINES ADVAN4 TRANS2\n";
    let found: Vec<_> = of(two, Code::OptionValue)
        .iter()
        .map(|d| d.range.start)
        .collect();
    assert_eq!(found, [two.rfind("TRANS2").unwrap()]);
}

// Rules of the catalogue

#[test]
fn abbreviated_must_come_before_code() {
    let text = edit("$ERROR\n", "$ABBR DERIV2=NO\n$ERROR\n");
    let (d, covered) = one(&text, Code::RecordAbbrAfterCode);
    assert_eq!(covered, "$ABBR");
    assert_eq!(d.related.len(), 1);
    none(
        &edit("$PK\n", "$ABBR DERIV2=NO\n$PK\n"),
        Code::RecordAbbrAfterCode,
    );
}

#[test]
fn conditional_table_items_need_an_estimation_before_them() {
    let without = edit("$ESTIMATION METHOD=1 INTERACTION MAXEVAL=9999\n", "");
    assert_eq!(one(&without, Code::TableRequiresOption).1, "CWRES");
    let evaluation = edit("METHOD=1 INTERACTION MAXEVAL=9999", "METHOD=0 MAXEVAL=0");
    assert_eq!(one(&evaluation, Code::TableRequiresOption).1, "CWRES");
    none(
        &edit(
            "METHOD=1 INTERACTION MAXEVAL=9999",
            "METHOD=0 MAXEVAL=0 POSTHOC",
        ),
        Code::TableRequiresOption,
    );
    none(
        &edit("METHOD=1 INTERACTION MAXEVAL=9999", "METHOD=1 MAXEVAL=0"),
        Code::TableRequiresOption,
    );
}

#[test]
fn at_most_ten_tables_in_a_problem() {
    let tables = |n: usize| {
        let extra = "$TABLE ID FILE=t\n".repeat(n - 1);
        format!("{BASE}{extra}")
    };
    let (d, _) = one(&tables(11), Code::TableTooManyRecords);
    assert!(d.message.contains("11"), "{}", d.message);
    none(&tables(10), Code::TableTooManyRecords);
}

const GENERAL: &str = "\
$PROBLEM ode
$INPUT ID TIME DV AMT
$DATA data.csv IGNORE=@
$SUBROUTINES ADVAN13 TOL=6
$MODEL COMP=(DEPOT DEFDOSE) COMP=(CENTRAL DEFOBS)
$PK
KA = THETA(1)
K = THETA(2)
$DES
DADT(1) = -KA*A(1)
DADT(2) = KA*A(1) - K*A(2)
$ERROR
Y = F + EPS(1)
$THETA 1 0.1
$SIGMA 0.1
";

#[test]
fn every_model_compartment_needs_a_derivative() {
    assert_eq!(all(GENERAL), []);
    let text = GENERAL.replace("DADT(2) = KA*A(1) - K*A(2)\n", "");
    let (d, covered) = one(&text, Code::CompartmentNoOde);
    assert_eq!(covered, "CENTRAL");
    assert_eq!(d.severity, Severity::Warning);
    let text = GENERAL.replace(
        "DADT(1) = -KA*A(1)\nDADT(2) = KA*A(1) - K*A(2)\n",
        "X = 1\n",
    );
    let (d, covered) = one(&text, Code::CompartmentNoOde);
    assert_eq!((covered.as_str(), d.severity), ("$DES", Severity::Error));
}

#[test]
fn compartments_past_the_model() {
    // ADVAN2 has three compartments: depot, central and output.
    let text = edit("S2 = V", "S2 = V\nX = A(4)");
    assert_eq!(one(&text, Code::CompartmentOutOfRange).1, "A(4)");
    none(
        &edit("S2 = V", "S2 = V\nX = A(2)"),
        Code::CompartmentOutOfRange,
    );
    // $MODEL's two compartments and the output compartment, which has no DADT.
    let text = GENERAL.replace(
        "DADT(2) = KA*A(1) - K*A(2)",
        "DADT(2) = KA*A(1) - K*A(2)\nDADT(3) = K*A(2)",
    );
    let (d, covered) = one(&text, Code::CompartmentOutOfRange);
    assert_eq!(covered, "DADT(3)");
    assert!(d.message.contains("output"), "{}", d.message);
}

#[test]
fn mu_referencing_pairs_mu_n_with_eta_n() {
    let mu = |eta: &str| {
        edit(
            "CL = THETA(1)*EXP(ETA(1))",
            &format!("MU_1 = LOG(THETA(1))\nCL = EXP(MU_1 + {eta})"),
        )
    };
    let (d, covered) = one(&mu("ETA(2)"), Code::MuMismatchedEta);
    assert_eq!(covered, "ETA(2)");
    assert_eq!(d.related.len(), 1);
    none(&mu("ETA(1)"), Code::MuMismatchedEta);
}

#[test]
fn names_a_record_may_not_use() {
    let text = edit("KA = THETA(3)", "KA = THETA(3) + EPS(1)");
    let (d, covered) = one(&text, Code::SemanticForbiddenName);
    assert_eq!((covered.as_str(), d.severity), ("EPS", Severity::Error));
    let text = edit("Y = F*(1+EPS(1))", "Y = F*(1+EPS(1))\nHH = 1");
    assert_eq!(one(&text, Code::SemanticForbiddenName).1, "HH");
    none(BASE, Code::SemanticForbiddenName);
}

// Parameters

#[test]
fn parameters_past_a_known_list_are_undeclared() {
    let text = edit("KA = THETA(3)", "KA = THETA(4)");
    let (d, covered) = one(&text, Code::ThetaUndeclared);
    assert_eq!(covered, "THETA(4)");
    assert!(d.message.contains("declares 3"), "{}", d.message);
    assert_eq!(
        one(&edit("EXP(ETA(2))", "EXP(ETA(3))"), Code::EtaUndeclared).1,
        "ETA(3)"
    );
    assert_eq!(
        one(&edit("(1+EPS(1))", "(1+ERR(2))"), Code::EpsUndeclared).1,
        "ERR(2)"
    );
    none(BASE, Code::ThetaUndeclared);
    // A list whose numbering is uncertain says nothing about numbers past it.
    let prior = edit("KA = THETA(3)", "KA = THETA(4)") + "$PRIOR NWPRI\n";
    none(&prior, Code::ThetaUndeclared);
}

#[test]
fn uses_in_a_later_problem_never_count() {
    let text = format!("{BASE}$PROBLEM second\n$INPUT ID DV\n$DATA d2.csv\n$PRED\nY = THETA(9)\n");
    none(&text, Code::ThetaUndeclared);
    none(&text, Code::ThetaUnused);
}

#[test]
fn unused_parameters() {
    let text = edit("KA = THETA(3)", "KA = 1");
    let (d, covered) = one(&text, Code::ThetaUnused);
    assert_eq!(covered, "1");
    assert_eq!(d.severity, Severity::Warning);
    assert!(d.unnecessary);
    let fixed = edit("KA = THETA(3)", "KA = 1").replace("(0,10) (0,1)", "(0,10) 1 FIX");
    let (d, _) = one(&fixed, Code::ThetaUnused);
    assert_eq!(d.severity, Severity::Hint);
    let text = edit("V = THETA(2)*EXP(ETA(2))", "V = THETA(2)");
    assert_eq!(one(&text, Code::EtaUnused).1, "0.1");
    let fixed_eta = text.replace("$OMEGA 0.1 0.1", "$OMEGA 0.1 0.1 FIX");
    assert_eq!(one(&fixed_eta, Code::EtaUnused).0.severity, Severity::Hint);
    let text = edit("$SIGMA 0.1", "$SIGMA 0.1 0.2");
    assert_eq!(one(&text, Code::EpsUnused).1, "0.2");
    for code in [Code::ThetaUnused, Code::EtaUnused, Code::EpsUnused] {
        none(BASE, code);
    }
    // A line kept as written may use it.
    let verbatim = edit("KA = THETA(3)", "KA = 1\n\"  KA = THETA(3)");
    none(&verbatim, Code::ThetaUnused);
}

#[test]
fn one_eta_in_several_variables() {
    let text = edit("KA = THETA(3)", "KA = THETA(3)*EXP(ETA(1))");
    let found = of(&text, Code::EtaShared);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found.iter().all(|d| d.related.len() == 1));
    // A copy for a table is not another variable.
    none(
        &edit("KA = THETA(3)", "KA = THETA(3)\nET1 = ETA(1)"),
        Code::EtaShared,
    );
    // Five variables are a modelling choice.
    let many = edit(
        "KA = THETA(3)",
        "KA = THETA(3)*EXP(ETA(1))\nA1 = EXP(ETA(1))\nA2 = EXP(ETA(1))\nA3 = EXP(ETA(1))",
    );
    none(&many, Code::EtaShared);
    none(BASE, Code::EtaShared);
}

#[test]
fn a_numbered_theta_that_has_a_label() {
    let text = edit("$THETA (0,1)", "$THETA CL=(0,1)");
    let (d, covered) = one(&text, Code::ThetaUseLabelledIndex);
    assert_eq!((covered.as_str(), d.severity), ("1", Severity::Hint));
    assert!(fixed(&text, Code::ThetaUseLabelledIndex).contains("CL = THETA(CL)*EXP"));
    let labelled = text.replace("CL = THETA(1)", "CL = THETA(CL)");
    none(&labelled, Code::ThetaUseLabelledIndex);
    none(BASE, Code::ThetaUseLabelledIndex);
}

// The model and the flow of values

#[test]
fn required_pk_parameters() {
    let text = edit("ADVAN2 TRANS2", "ADVAN4 TRANS4")
        .replace(
            "V = THETA(2)*EXP(ETA(2))",
            "V2 = THETA(2)*EXP(ETA(2))\nQ = 1",
        )
        .replace("KA = THETA(3)", "K3 = THETA(3)");
    let (d, covered) = one(&text, Code::ModelRequiredParameter);
    assert_eq!(covered, "$PK");
    assert_eq!(
        d.message,
        "ADVAN4 TRANS4 needs V3 and KA, which $PK never assigns."
    );
    assert_eq!(d.related.len(), 1);
    let complete = edit("ADVAN2 TRANS2", "ADVAN4 TRANS4").replace(
        "V = THETA(2)*EXP(ETA(2))",
        "V2 = THETA(2)*EXP(ETA(2))\nQ = 1\nV3 = 1",
    );
    none(&complete, Code::ModelRequiredParameter);
    none(BASE, Code::ModelRequiredParameter);
}

#[test]
fn y_must_be_assigned() {
    let text = edit("Y = F*(1+EPS(1))", "IPRED = F*(1+EPS(1))");
    assert_eq!(one(&text, Code::ModelYUnassigned).1, "$ERROR");
    none(BASE, Code::ModelYUnassigned);
    // Assigned on some paths only is a case analysis, not a missing Y.
    let some = edit("Y = F*(1+EPS(1))", "IF (F.GT.0) Y = F*(1+EPS(1))");
    none(&some, Code::ModelYUnassigned);
}

#[test]
fn reads_before_assignment() {
    let text = edit("S2 = V", "S2 = V*Z\nZ = 1");
    let (d, covered) = one(&text, Code::SemanticReadBeforeAssignment);
    assert_eq!((covered.as_str(), d.severity), ("Z", Severity::Information));
    assert_eq!(d.related.len(), 1);
    none(
        &edit("S2 = V", "Z = 1\nS2 = V*Z"),
        Code::SemanticReadBeforeAssignment,
    );
}

#[test]
fn reads_that_some_path_reaches_unassigned() {
    let text = edit("S2 = V", "IF (WT.GT.70) Z = 2\nS2 = V*Z");
    let (d, covered) = one(&text, Code::SemanticPossiblyUnassigned);
    assert_eq!((covered.as_str(), d.severity), ("Z", Severity::Information));
    let both = edit(
        "S2 = V",
        "IF (WT.GT.70) THEN\nZ = 2\nELSE\nZ = 1\nENDIF\nS2 = V*Z",
    );
    none(&both, Code::SemanticPossiblyUnassigned);
    let cases = edit(
        "S2 = V",
        "IF (WT.GT.70) Z = 2\nIF (WT.LE.70) Z = 1\nS2 = V*Z",
    );
    none(&cases, Code::SemanticPossiblyUnassigned);
}

#[test]
fn names_nothing_defines() {
    let text = edit("CL = THETA(1)", "CL = THETA(1)*WGT");
    let (d, covered) = one(&text, Code::SemanticUnresolvedName);
    assert_eq!(covered, "WGT");
    assert!(d.message.contains("Did you mean WT?"), "{}", d.message);
    assert!(fixed(&text, Code::SemanticUnresolvedName).contains("THETA(1)*WT*"));
    let parameter = edit("KA = THETA(3)", "KA = THETA3");
    assert!(fixed(&parameter, Code::SemanticUnresolvedName).contains("KA = THETA(3)"));
}

#[test]
fn names_from_data_nonmem_and_hidden_code_resolve() {
    let read_qq = |t: String| t.replace("S2 = V\n", "S2 = V*QQ\n");
    for text in [
        edit("S2 = V", "S2 = V*WT"),
        edit("S2 = V", "S2 = V*TIME + MDV"),
        edit("S2 = V", "IF (NEWIND.NE.2) Z = ICALL\nS2 = V"),
        edit("S2 = V", "S2 = V\nMU_1 = LOG(CL)\nX = MU_1"),
        edit("S2 = V", "\"      CALL SETUP(QQ)\nS2 = V*QQ"),
        edit("S2 = V", "CALL RANDOM(2,QQ)\nS2 = V*QQ"),
        read_qq(edit("$PK\n", "$ABBR DECLARE QQ(2)\n$PK\n")),
        read_qq(edit("$PK\n", "$ABBR REPLACE QQ=THETA(3)\n$PK\n")),
    ] {
        none(&text, Code::SemanticUnresolvedName);
    }
    // A fragment without $INPUT is still being written.
    let fragment =
        edit("$INPUT ID TIME DV AMT WT\n", "").replace("CL = THETA(1)", "CL = THETA(1)*WT");
    none(&fragment, Code::SemanticUnresolvedName);
}

// The data file

fn with_data(text: &str, status: DataStatus, bytes: Option<&[u8]>) -> Vec<Diagnostic> {
    let a = Analysis::new(text);
    let plan = a.data_plan().unwrap().clone();
    let facts = match bytes {
        Some(b) => DataFacts::read(plan, b),
        None => DataFacts::without_file(plan, status),
    };
    diagnostics(&a.with_data(Some(facts)))
}

#[test]
fn a_data_file_that_cannot_be_read() {
    for (status, code, severity) in [
        (
            DataStatus::Pending,
            Code::DataPending,
            Severity::Information,
        ),
        (
            DataStatus::Missing,
            Code::DataMissingFile,
            Severity::Warning,
        ),
        (DataStatus::NotAFile, Code::DataNotAFile, Severity::Warning),
        (
            DataStatus::Unreadable("permission denied".into()),
            Code::DataUnreadable,
            Severity::Warning,
        ),
    ] {
        let found = with_data(BASE, status, None);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!((found[0].code, found[0].severity), (code, severity));
        assert_eq!(&BASE[found[0].range.clone()], "data.csv");
    }
    let read = with_data(
        BASE,
        DataStatus::Read,
        Some(b"ID,TIME,DV,AMT,WT\n1,0,0,100,70\n"),
    );
    assert_eq!(read, []);
}

#[test]
fn input_and_the_header_disagree() {
    let found = with_data(
        BASE,
        DataStatus::Read,
        Some(b"ID,DV,TIME,AMT,WT\n1,0,0,100,70\n"),
    );
    let codes: Vec<Code> = found.iter().map(|d| d.code).collect();
    assert_eq!(codes, [Code::DataHeaderMismatch]);
    assert_eq!(&BASE[found[0].range.clone()], "TIME");
}

#[test]
fn input_and_the_column_count_disagree() {
    // NM-TRAN reads items left out at the end of a record as null.
    let fewer = with_data(BASE, DataStatus::Read, Some(b"1,0,0\n"));
    assert_eq!(fewer.len(), 1);
    assert_eq!(
        (fewer[0].code, fewer[0].severity),
        (Code::DataColumnCount, Severity::Information)
    );
    assert_eq!(&BASE[fewer[0].range.clone()], "AMT WT");
    assert!(fewer[0].message.contains("null"), "{}", fewer[0].message);
    // Blanks and tabs separate items as commas do, and two tabs leave a null between.
    for line in [&b"1,0 0,100 70\n"[..], b"1\t0\t\t100\t70\n"] {
        assert_eq!(with_data(BASE, DataStatus::Read, Some(line)), []);
    }
    let more = with_data(BASE, DataStatus::Read, Some(b"1,0,0,100,70,9\n"));
    assert_eq!(
        (more[0].code, more[0].severity),
        (Code::DataColumnCount, Severity::Information)
    );
    let same = with_data(BASE, DataStatus::Read, Some(b"1,0,0,100,70\n"));
    assert_eq!(same, []);
}

// The whole

#[test]
fn code_actions_are_the_fixes_of_overlapping_findings() {
    let text = edit("$TABLE", "$TABEL");
    let at = text.find("$TABEL").unwrap();
    let a = Analysis::new(&text);
    let actions = code_actions(&a, at + 2..at + 2);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].0.code, Code::RecordUnknown);
    assert_eq!(actions[0].1.title, "Change to $TABLE");
    assert!(code_actions(&a, 0..1).is_empty());
}

#[test]
fn findings_are_sorted_by_range() {
    let text = edit("$TABLE", "$TABEL").replace("$COVARIANCE", "$COVARIANCE MATRX=R");
    let found = all(&text);
    assert!(found.len() >= 2);
    assert!(
        found
            .windows(2)
            .all(|w| w[0].range.start <= w[1].range.start)
    );
}

#[test]
fn every_prefix_of_every_fixture_is_checked_without_panic() {
    let fixtures = glob::glob("../nonmem-parser/test_data/**/*.mod")
        .unwrap()
        .chain(glob::glob("test_data/*.ctl").unwrap());
    for path in fixtures {
        let text = std::fs::read_to_string(path.unwrap()).unwrap();
        let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).step_by(11).collect();
        cuts.push(text.len());
        for cut in cuts {
            let a = Analysis::new(&text[..cut]);
            let len = a.text().len();
            for d in diagnostics(&a) {
                assert!(d.range.start <= d.range.end && d.range.end <= len, "{d:?}");
                for f in &d.fixes {
                    assert!(f.edits.iter().all(|e| e.range.end <= len));
                }
            }
        }
    }
}
