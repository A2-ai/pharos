use std::ops::Range;

use super::*;
use crate::Encoding;

/// The analysis of `text` without its `$0` marker, and the marker's offset in
/// [`Analysis::text`].
pub(crate) fn cursor(text: &str) -> (Analysis, usize) {
    let at = text.find("$0").expect("a $0 marker");
    let a = Analysis::new(&text.replacen("$0", "", 1));
    let offset = a.parse().to_normalized(at);
    (a, offset)
}

/// Each range as `line:text`, lines from 1.
pub(crate) fn show(a: &Analysis, ranges: &[Range<usize>]) -> Vec<String> {
    ranges
        .iter()
        .map(|r| {
            let line = a.line_index().line_col(r.start, Encoding::Utf8).line + 1;
            format!("{line}:{}", &a.text()[r.clone()])
        })
        .collect()
}

fn def(text: &str) -> Vec<String> {
    let (a, at) = cursor(text);
    show(&a, &definition(&a, at))
}

fn refs(text: &str, include_declaration: bool) -> Vec<String> {
    let (a, at) = cursor(text);
    show(&a, &references(&a, at, include_declaration))
}

const PARAMS: &str = "$PROBLEM x\n$THETA (0, 2) ; first\n  (0,3) FIX\n$THETA NAMES(KA, KE) 1 2\n\
                      $OMEGA 0.1\n$OMEGA BLOCK(2) 0.2 0.01 0.3\n$SIGMA 0.04\n$PK\n";

#[test]
fn a_numbered_parameter_goes_to_its_declaration() {
    // To the initial estimate, which is what is edited.
    assert_eq!(def(&format!("{PARAMS}CL = THE$0TA(2)\n")), ["3:3"]);
    assert_eq!(def(&format!("{PARAMS}CL = THETA(1$0)\n")), ["2:2"]);
    // A value made by `xN` has none of its own, so the jump goes to the whole item.
    let repeated = "$PROBLEM x\n$THETA (0,1)x2\n$PK\nCL = THETA$0(2)\n";
    assert_eq!(def(repeated), ["2:(0,1)x2"]);
    assert_eq!(def(&format!("{PARAMS}CL = EXP(ETA(1)$0)\n")), ["5:0.1"]);
    // ETA(3) is the second diagonal element of the block.
    assert_eq!(def(&format!("{PARAMS}CL = ETA$0(3)\n")), ["6:0.3"]);
    assert_eq!(
        def(&format!("{PARAMS}$ERROR\nY = F + EPS$0(1)\n")),
        ["7:0.04"]
    );
    assert_eq!(
        def(&format!("{PARAMS}$ERROR\nY = F + ERR$0(1)\n")),
        ["7:0.04"]
    );
}

#[test]
fn a_label_goes_to_where_it_is_declared() {
    // On the label, to the label; on the array name, to the value.
    assert_eq!(def(&format!("{PARAMS}K = THETA(K$0E)\n")), ["4:KE"]);
    assert_eq!(def(&format!("{PARAMS}K = THE$0TA(KE)\n")), ["4:2"]);
    let text = "$PROBLEM x\n$THETA CL=(0, 1.5)\n$PK\nCL = THETA(C$0L)\n";
    assert_eq!(def(text), ["2:CL"]);
    // `$ABBR REPLACE` gives the label a number; the element has no label of its own.
    let text = "$PROBLEM x\n$ABBR REPLACE ETA(OCC1)=ETA(2)\n$OMEGA 0.1 0.2\n$PK\nX = ETA(OC$0C1)\n";
    assert_eq!(def(text), ["3:0.2"]);
}

#[test]
fn a_parameter_without_a_certain_declaration_goes_nowhere() {
    assert!(def(&format!("{PARAMS}CL = THETA$0(9)\n")).is_empty());
    // The second value cannot be read, so THETA(2) and later are not numbered.
    let damaged =
        "$PROBLEM x\n$THETA (0, 2)\n$THETA (0, abc) (0, 4)\n$PK\nA = THETA(1)\nB = THETA$0(3)\n";
    assert!(def(damaged).is_empty());
    assert_eq!(
        def(&damaged
            .replace("THETA$0(3)", "THETA(3)")
            .replace("THETA(1)", "THETA$0(1)")),
        ["2:2"]
    );
    // The lowering numbers the first problem's parameters only.
    let two = "$PROBLEM a\n$THETA 1\n$PROBLEM b\n$THETA 2\n$PK\nCL = THETA$0(1)\n";
    assert!(def(two).is_empty());
}

#[test]
fn a_variable_goes_to_the_assignments_that_reach_it() {
    let text =
        "$PROBLEM x\n$PK\nIF (X.GT.0) THEN\n  Z = 1\nELSE\n  Z = 2\nENDIF\nZ0 = Z$0\nZ = 3\n";
    assert_eq!(def(text), ["4:Z", "6:Z"]);
    let text = "$PROBLEM x\n$PK\nZ = 1\nZ = 2\nY = Z$0\n";
    assert_eq!(def(text), ["4:Z"]);
    // $ERROR sees what $PK assigned.
    let text = "$PROBLEM x\n$PK\nCL = 1\n$ERROR\nY = C$0L\n";
    assert_eq!(def(text), ["3:CL"]);
    // Nothing reaches a read before the first assignment, so every visible one is offered.
    let text = "$PROBLEM x\n$PK\nY = Z$0\nZ = 1\nZ = 2\n";
    assert_eq!(def(text), ["4:Z", "5:Z"]);
    // On an assignment, the assignment itself.
    let text = "$PROBLEM x\n$PK\nZ = 1\nZ$0 = 2\n";
    assert_eq!(def(text), ["4:Z"]);
}

#[test]
fn columns_compartments_and_table_items_go_to_their_definitions() {
    let text = "$PROBLEM x\n$INPUT ID TIME DV WT DOSE=AMT\n$PK\nCL = WT$0 * AM$1T\n";
    assert_eq!(def(&text.replace("$1", "")), ["2:WT"]);
    assert_eq!(def(&text.replace("$0", "").replace("$1", "$0")), ["2:AMT"]);
    let text =
        "$PROBLEM x\n$MODEL COMP=(DEPOT DEFDOSE) COMP=CENTRAL\n$DES\nDADT(1) = -A(DEP$0OT)\n";
    assert_eq!(def(text), ["2:DEPOT"]);
    let text = "$PROBLEM x\n$PK\nCL = 1\n$ERROR\nCL = 2\nY = 1\n$TABLE ID C$0L NOPRINT\n";
    assert_eq!(def(text), ["3:CL", "5:CL"]);
    // A column assigned in code still takes its value from the data where no assignment
    // reaches.
    let text = "$PROBLEM x\n$INPUT ID WT\n$PK\nIF (WT.LT.0) WT = 70\nY = W$0T\n";
    assert_eq!(def(text), ["2:WT", "4:WT"]);
}

#[test]
fn references_of_variables_parameters_columns_and_compartments() {
    let text = "$PROBLEM x\n$PK\nCL$0 = 1\nV = CL\n$ERROR\nY = CL\n$TABLE ID CL\n";
    assert_eq!(refs(text, false), ["4:CL", "6:CL", "7:CL"]);
    assert_eq!(refs(text, true), ["3:CL", "4:CL", "6:CL", "7:CL"]);
    let text = format!("{PARAMS}A = THETA(1)\nB = THETA(1)*THETA(2)\n$ERROR\nY = THETA$0(1)\n");
    assert_eq!(
        refs(&text, false),
        ["9:THETA(1)", "10:THETA(1)", "12:THETA(1)"]
    );
    assert_eq!(refs(&text, true)[0], "2:(0, 2)");
    // From the declaration, too.
    let text = format!("{PARAMS}A = THETA(1)\nB = THETA(2)\n").replace("(0,3)", "(0,$03)");
    assert_eq!(refs(&text, false), ["10:THETA(2)"]);
    let text = "$PROBLEM x\n$INPUT ID DOSE=AM$0T\n$PK\nX = AMT\n$TABLE AMT\n";
    assert_eq!(refs(text, true), ["2:AMT", "4:AMT", "5:AMT"]);
    let text = "$PROBLEM x\n$MODEL COMP=(CEN$0TRAL)\n$DES\nDADT(1) = -A(CENTRAL)\n";
    assert_eq!(refs(text, false), ["4:CENTRAL"]);
}

#[test]
fn highlights_mark_definitions_as_writes() {
    let (a, at) = cursor("$PROBLEM x\n$PK\nZ = 1\nY = Z$0 + Z\nZ = Z\n");
    let got: Vec<_> = highlights(&a, at)
        .into_iter()
        .map(|h| (show(&a, &[h.range]).remove(0), h.kind))
        .collect();
    use HighlightKind::*;
    assert_eq!(
        got,
        [
            ("3:Z".to_string(), Write),
            ("4:Z".to_string(), Read),
            ("4:Z".to_string(), Read),
            ("5:Z".to_string(), Write),
            ("5:Z".to_string(), Read),
        ]
    );
    let (a, at) = cursor(&format!("{PARAMS}A = ETA$0(1)\n"));
    let kinds: Vec<_> = highlights(&a, at).into_iter().map(|h| h.kind).collect();
    assert_eq!(kinds, [Write, Read]);
    let (a, at) = cursor("$PROBLEM x ; a comment$0\n");
    assert!(highlights(&a, at).is_empty());
}

fn renamed(text: &str, new_name: &str) -> Result<String, String> {
    let (a, at) = cursor(text);
    let range = prepare_rename(&a, at)?;
    assert!(range.start <= at && at <= range.end);
    let edits = rename(&a, at, new_name)?;
    let mut out = a.text().to_string();
    for e in edits.iter().rev() {
        out.replace_range(e.range.clone(), &e.new_text);
    }
    Ok(out)
}

#[test]
fn rename_edits_assignments_uses_and_table_items() {
    let text = "$PROBLEM x\n$PK\nTVCL = THETA(1)\nCL = TVCL$0*EXP(ETA(1))\n$ERROR\nY = F\n\
                $TABLE ID TVCL NOPRINT\n";
    assert_eq!(
        renamed(text, "TVCLR").unwrap(),
        text.replace("TVCL$0", "TVCL").replace("TVCL", "TVCLR")
    );
    // A change of case only.
    assert!(renamed(text, "tvcl").is_ok());
}

#[test]
fn rename_with_crlf_line_breaks() {
    let text = "$PROBLEM x\r\n$PK\r\nKE = 1\r\nY = K$0E\r\n";
    let (a, at) = cursor(text);
    assert_eq!(&a.text()[prepare_rename(&a, at).unwrap()], "KE");
    let edits = rename(&a, at, "KEL").unwrap();
    let ranges: Vec<_> = edits.iter().map(|e| e.range.clone()).collect();
    assert_eq!(show(&a, &ranges), ["3:KE", "4:KE"]);
    assert_eq!(def(text), ["3:KE"]);
}

#[test]
fn rename_refuses_names_it_cannot_change_safely() {
    let refused = |text: &str| {
        let (a, at) = cursor(text);
        let err = prepare_rename(&a, at).unwrap_err();
        assert_eq!(rename(&a, at, "NEWNAME"), Err(err.clone()));
        err
    };
    let base = "$PROBLEM x\n$INPUT ID WT\n$SUBROUTINES ADVAN1 TRANS2\n$THETA 1\n$PK\n";
    assert!(refused(&format!("{base}CL = THE$0TA(1)\n")).contains("numbered"));
    assert!(refused(&format!("{base}CL = W$0T\n")).contains("$INPUT"));
    assert!(refused(&format!("{base}S1$0 = 1\n")).contains("reserves"));
    assert!(refused(&format!("{base}Y = F\n$TABLE CWRES$0\n")).contains("$TABLE"));
    assert!(refused(&format!("{base}Y = UNSE$0T\n")).contains("not assigned"));
    assert!(refused(&format!("{base}Y = 1 ; no$0te\n")).contains("no name"));
    assert!(refused(&format!("{base}V$0 = 1\n\"PRINT *, V\n")).contains("not read"));
    assert!(refused(&format!("{base}V$0 = 1\nV = V + (\n")).contains("not read"));
    let two = "$PROBLEM a\n$PK\nV$0 = 1\n$PROBLEM b\n$PK\nV = 2\n";
    assert!(refused(two).contains("$PROBLEM"));
    let abbr = "$PROBLEM a\n$ABBR REPLACE THETA(V)=THETA(1)\n$PK\nV$0 = 1\n";
    assert!(refused(abbr).contains("not read"));
    let scatter = format!("{base}V$0 = 1\n$SCATTERPLOT V VS WT\n");
    assert!(refused(&scatter).contains("line 7"));
    assert!(refused(&format!("{base}V$0 = 1\nCALL PASS(V)\n")).contains("not read"));
    let model = "$PROBLEM a\n$MODEL COMP=(CENTRAL)\n$PK\nCENTRAL$0 = 1\n";
    assert!(refused(model).contains("$MODEL"));
}

#[test]
fn rename_checks_the_new_name() {
    let text = "$PROBLEM x\n$INPUT ID WT\n$PK\nV = 1\nCL$0 = 2\n\"PRINT *, KOUT\n";
    let err = |name: &str| renamed(text, name).unwrap_err();
    for bad in ["", "1CL", "C L", "CL-2", "ABCDEFGHIJKLMNOPQRSTU"] {
        assert!(err(bad).contains("not a name"), "{bad}");
    }
    for word in [
        "IF", "endif", "EXP", "THETA", "S2", "DADT", "CWRES", "A00001", "ETA1", "GG",
    ] {
        assert!(!err(word).is_empty(), "{word}");
    }
    assert!(err("v").contains("already"));
    assert!(err("WT").contains("already"));
    assert!(err("KOUT").contains("already"));
    // A new name written in a record the analysis does not read for names would be captured.
    let scatter = "$PROBLEM x\n$INPUT ID WT\n$PK\nCL$0 = 2\n$SCATTERPLOT KA VS WT\n";
    assert!(renamed(scatter, "KA").unwrap_err().contains("already"));
    assert!(renamed(text, "CL_1").is_ok());
}

#[test]
fn a_damaged_statement_elsewhere_leaves_navigation_working() {
    let text = "$PROBLEM x\n$INPUT ID TIME DV\n$THETA (0, 2) (0, 3)\n$OMEGA 0.1\n$PK\n\
                CL = THETA(1) * EXP(ETA(1))\nV = THETA(2) * (1 +\nK = C$0L/V\n$ERROR\nY = F\n";
    assert_eq!(def(text), ["6:CL"]);
    assert_eq!(
        def(&text.replace("C$0L", "CL").replace("THETA(1)", "THE$0TA(1)")),
        ["3:2"]
    );
    assert_eq!(refs(text, true), ["6:CL", "8:CL"]);
}
