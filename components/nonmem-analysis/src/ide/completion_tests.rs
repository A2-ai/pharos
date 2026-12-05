use super::completion::{CompletionItem, CompletionKind, completion};
use super::cursor::marked;
use crate::{Analysis, DataFacts};

/// The items at the `$0` marker, in the order `sort_text` gives.
fn complete(text: &str) -> Vec<CompletionItem> {
    let (a, offset) = marked(text);
    sorted(completion(&a, offset))
}

fn sorted(mut items: Vec<CompletionItem>) -> Vec<CompletionItem> {
    items.sort_by(|x, y| x.sort_text.cmp(&y.sort_text));
    items
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|i| i.label.as_str()).collect()
}

fn item<'a>(items: &'a [CompletionItem], label: &str) -> &'a CompletionItem {
    items
        .iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("no item {label} in {:?}", labels(items)))
}

fn has(items: &[CompletionItem], label: &str) -> bool {
    items.iter().any(|i| i.label == label)
}

#[test]
fn record_names_after_a_dollar() {
    let text = "$PROBLEM x\n$ES$0\n";
    let items = complete(text);
    let est = item(&items, "$ESTIMATION");
    assert_eq!(est.kind, CompletionKind::Record);
    assert!(est.detail.is_some());
    assert!(est.documentation.as_ref().unwrap().contains("Part VIII"));
    // The item replaces the `$` and the word typed after it.
    assert_eq!(est.replace, 11..14);
    // Canonical names only, not aliases.
    assert!(!has(&items, "$ESTM"));
    assert!(has(&complete("$$0"), "$PROBLEM"));
    assert!(has(&complete("$PROBLEM x\n$$0"), "$PK"));
}

#[test]
fn options_of_a_record_and_values_after_name_equals() {
    let items = complete("$PROBLEM x\n$ESTIMATION MAX$0\n");
    assert_eq!(item(&items, "MAXEVALS").kind, CompletionKind::Option);
    assert!(has(&items, "INTERACTION"));
    let text = "$PROBLEM x\n$ESTIMATION METHOD=CO$0 MAXEVAL=9999\n";
    let items = complete(text);
    let one = item(&items, "1");
    assert_eq!(one.kind, CompletionKind::Value);
    assert_eq!(&text[one.replace.clone()], "CO");
    assert!(has(&items, "SAEM"));
    assert!(!has(&items, "MAXEVALS"));
    // Blanks around `=` are allowed.
    assert!(has(&complete("$PROBLEM x\n$EST METH = $0\n"), "SAEM"));
    // An option the record does not have offers nothing.
    assert!(complete("$PROBLEM x\n$EST NOSUCH=$0\n").is_empty());
}

#[test]
fn subroutines_offer_advans_then_the_trans_of_the_chosen_advan() {
    let items = complete("$PROBLEM x\n$SUBROUTINES $0\n");
    assert_eq!(item(&items, "ADVAN4").kind, CompletionKind::Routine);
    assert!(has(&items, "ADVAN13"));
    assert!(!has(&items, "TRANS2"));
    assert!(
        !has(&items, "ADVAN"),
        "the option is offered by its routines"
    );
    assert!(has(&items, "TOL"));
    let items = complete("$PROBLEM x\n$SUBROUTINES ADVAN4 $0\n");
    assert!(!has(&items, "ADVAN2"));
    let trans: Vec<_> = labels(&items)
        .into_iter()
        .filter(|l| l.starts_with("TRANS"))
        .collect();
    assert_eq!(trans, ["TRANS1", "TRANS3", "TRANS4", "TRANS5", "TRANS6"]);
    assert!(
        item(&items, "TRANS4")
            .detail
            .as_ref()
            .unwrap()
            .contains("CL, V2, Q, V3, KA")
    );
    // Once both are chosen, neither is offered; the routine being typed does not count.
    let items = complete("$PROBLEM x\n$SUBROUTINES ADVAN4 TRANS4 $0\n");
    assert!(!has(&items, "TRANS1") && !has(&items, "ADVAN1"));
    assert!(has(
        &complete("$PROBLEM x\n$SUBROUTINES ADVAN4$0\n"),
        "ADVAN2"
    ));
}

#[test]
fn functions_in_code_replace_the_word_typed() {
    let text = "$PROBLEM x\n$PK\nCL = EX$0\n";
    let items = complete(text);
    let exp = item(&items, "EXP");
    assert_eq!(exp.kind, CompletionKind::Function);
    assert_eq!(exp.detail.as_deref(), Some("EXP(x)"));
    assert_eq!(&text[exp.replace.clone()], "EX");
    assert!(has(&items, "THETA"));
    // A subroutine only after CALL, and only in the records that may call it.
    assert!(!has(&items, "SIMETA"));
    let items = complete("$PROBLEM x\n$PK\nCALL $0\n");
    assert!(has(&items, "SIMETA") && !has(&items, "EXP") && !has(&items, "PASS"));
}

#[test]
fn missing_required_parameters_come_first() {
    let text = "$PROBLEM x\n$SUBROUTINES ADVAN4 TRANS4\n$PK\nCL = THETA(1)\n$0\n";
    let items = complete(text);
    assert_eq!(labels(&items)[..4], ["V2", "Q", "V3", "KA"]);
    assert!(
        item(&items, "KA")
            .detail
            .as_ref()
            .unwrap()
            .contains("ADVAN4 TRANS4, not yet assigned")
    );
    // CL is assigned: a variable now, not a missing parameter.
    assert_eq!(item(&items, "CL").kind, CompletionKind::Variable);
    // The default TRANS when none is named.
    let items = complete("$PROBLEM x\n$SUBROUTINES ADVAN2\n$PK\n$0\n");
    assert_eq!(labels(&items)[..2], ["K", "KA"]);
}

#[test]
fn compartment_parameters_of_the_advan_or_model() {
    let items = complete("$PROBLEM x\n$SUBROUTINES ADVAN4 TRANS4\n$PK\nS$0\n");
    for name in ["S2", "S4", "ALAG1", "F1", "SC"] {
        assert!(has(&items, name), "{name}");
    }
    // ADVAN4 has four compartments, and doses do not enter the output.
    assert!(!has(&items, "S5") && !has(&items, "ALAG4"));
    let items = complete(
        "$PROBLEM x\n$SUBROUTINES ADVAN13 TOL=6\n\
         $MODEL COMP=(DEPOT DEFDOSE) COMP=(CENTRAL NODOSE)\n$PK\n$0\n",
    );
    assert!(has(&items, "S3") && has(&items, "ALAG1") && has(&items, "F3"));
    assert!(!has(&items, "ALAG2"), "CENTRAL takes no dose");
    assert!(
        item(&items, "S2")
            .detail
            .as_ref()
            .unwrap()
            .contains("CENTRAL")
    );
}

#[test]
fn y_in_error_until_it_is_assigned() {
    let items = complete("$PROBLEM x\n$PK\nCL = 1\n$ERROR\n$0\n");
    assert_eq!(labels(&items)[0], "Y");
    assert!(
        item(&items, "Y")
            .detail
            .as_ref()
            .unwrap()
            .contains("not yet assigned")
    );
    let items = complete("$PROBLEM x\n$PK\nCL = 1\n$ERROR\nY = F\n$0\n");
    assert_eq!(item(&items, "Y").kind, CompletionKind::Variable);
}

#[test]
fn compartment_numbers_inside_dadt_and_a() {
    let text = "$PROBLEM x\n$SUBROUTINES ADVAN13 TOL=6\n\
                $MODEL COMP=(DEPOT DEFDOSE) COMP=(CENTRAL)\n$DES\nDADT($0\n";
    let items = complete(text);
    assert_eq!(labels(&items), ["1", "2"]);
    assert_eq!(items[1].detail.as_deref(), Some("CENTRAL"));
    assert_eq!(items[0].kind, CompletionKind::Compartment);
    let items = complete(&text.replace("DADT($0", "DADT(1) = -A($0"));
    assert_eq!(labels(&items), ["1", "2"]);
    // $ERROR sees the output compartment; a library ADVAN names its own.
    let items = complete("$PROBLEM x\n$SUBROUTINES ADVAN2\n$ERROR\nX = A($0\n");
    assert_eq!(labels(&items), ["1", "2", "3"]);
    assert_eq!(items[0].detail.as_deref(), Some("DEPOT"));
    // Each problem has its own compartments and routines.
    let two = format!(
        "{}$PROBLEM y\n$SUBROUTINES ADVAN1\n$ERROR\nX = A($0\n",
        text.replace("DADT($0", "DADT(1) = 0")
    );
    let items = complete(&two);
    assert_eq!(labels(&items), ["1", "2"]);
    assert_eq!(items[0].detail.as_deref(), Some("CENTRAL"));
}

#[test]
fn declared_indices_inside_theta_eta_and_eps() {
    let text = "$PROBLEM x\n$THETA (0,5) ; clearance\nV=20\n$OMEGA 0.1 0.2\n$SIGMA 1\n\
                $PK\nCL = THETA($0\n";
    let items = complete(text);
    assert_eq!(labels(&items), ["1", "2"]);
    assert_eq!(items[0].kind, CompletionKind::Parameter);
    assert_eq!(items[0].detail.as_deref(), Some("THETA(1) = 5"));
    assert_eq!(items[1].detail.as_deref(), Some("THETA(2) = 20 · V"));
    assert!(
        items[0]
            .documentation
            .as_ref()
            .unwrap()
            .contains("clearance")
    );
    let items = complete(&text.replace("THETA($0", "EXP(ETA($0"));
    assert_eq!(labels(&items), ["1", "2"]);
    assert_eq!(items[1].detail.as_deref(), Some("ETA(2) = 0.2"));
    assert_eq!(
        labels(&complete(&text.replace("THETA($0", "EPS($0"))),
        ["1"]
    );
}

#[test]
fn visible_variables_and_input_columns() {
    let text = "$PROBLEM x\n$INPUT ID TIME WT DOSE=AMT DATE=DROP\n$PK\nTVCL = 1\n\
                $ERROR\nIPRED = F\nY = TV$0\n";
    let items = complete(text);
    let tvcl = item(&items, "TVCL");
    assert_eq!(tvcl.kind, CompletionKind::Variable);
    assert_eq!(tvcl.detail.as_deref(), Some("assigned on line 4"));
    assert_eq!(item(&items, "WT").kind, CompletionKind::Column);
    assert!(has(&items, "AMT") && has(&items, "DOSE") && !has(&items, "DATE"));
    // $PK does not see what $ERROR assigns.
    let items = complete(&text.replace("TVCL = 1", "TVCL = I$0").replace("TV$0", "1"));
    assert!(!has(&items, "IPRED"));
}

#[test]
fn input_columns_from_the_data_header_while_input_is_empty() {
    let with_data = |text: &str| {
        let (a, offset) = marked(text);
        let plan = a.data_plan().unwrap().clone();
        let a = a.with_data(Some(DataFacts::read(plan, b"ID,TIME,DV\n1,0,0\n")));
        sorted(completion(&a, offset))
    };
    let items = with_data("$PROBLEM x\n$INPUT $0\n$DATA d.csv IGNORE=@\n");
    assert_eq!(labels(&items)[..4], ["ID TIME DV", "ID", "TIME", "DV"]);
    assert_eq!(items[2].detail.as_deref(), Some("column 2 of d.csv"));
    // Being typed, a first column does not count as written.
    assert!(has(
        &with_data("$PROBLEM x\n$INPUT I$0\n$DATA d.csv IGNORE=@\n"),
        "ID"
    ));
    assert!(!has(
        &with_data("$PROBLEM x\n$INPUT ID $0\n$DATA d.csv IGNORE=@\n"),
        "TIME"
    ));
    // Without facts about the data, nothing.
    assert!(!has(
        &complete("$PROBLEM x\n$INPUT $0\n$DATA d.csv IGNORE=@\n"),
        "ID"
    ));
}

#[test]
fn nothing_in_comments_or_strings() {
    for text in [
        "$PROBLEM x\n$PK\nCL = 1 ; EX$0\n",
        "$PROBLEM x\n$ESTIMATION ; MET$0\n",
        "$PROBLEM x\n$DATA 'my fi$0'\n",
        "$PROBLEM x\n$PK\n\"PRINT *, C$0\n",
        "; $ES$0\n",
    ] {
        assert!(complete(text).is_empty(), "{text}");
    }
}

/// Every offset of every fixture, for the features that read the cursor.
#[test]
fn completion_hover_and_signature_help_never_panic() {
    let fixtures = glob::glob("test_data/*.ctl")
        .unwrap()
        .chain(glob::glob("../nonmem-parser/test_data/**/*.mod").unwrap());
    let mut count = 0;
    for path in fixtures {
        let text = std::fs::read_to_string(path.unwrap()).unwrap();
        let a = Analysis::new(&text);
        let len = a.text().len();
        for offset in 0..=len + 1 {
            for i in completion(&a, offset) {
                assert!(i.replace.start <= i.replace.end && i.replace.end <= len);
            }
            if let Some(h) = super::hover::hover(&a, offset) {
                assert!(h.range.start <= h.range.end && h.range.end <= len);
            }
            if let Some(s) = super::signature::signature_help(&a, offset) {
                assert!(s.parameters.iter().all(|p| p.end <= s.label.len()));
            }
        }
        count += 1;
    }
    assert!(count > 8, "{count} fixtures");
}
