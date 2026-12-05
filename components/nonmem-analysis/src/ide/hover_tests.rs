use super::cursor::marked;
use super::hover::hover;

/// The hover at the `$0` marker, with the text it covers.
fn at(text: &str) -> Option<(String, String)> {
    let (a, offset) = marked(text);
    let h = hover(&a, offset)?;
    Some((a.text()[h.range].to_string(), h.markdown))
}

fn markdown(text: &str) -> String {
    at(text).unwrap_or_else(|| panic!("no hover in {text}")).1
}

#[test]
fn theta_value_bounds_fix_label_and_comment() {
    let text = "$PROBLEM x\n$THETA (0, 5, 10) FIX ; clearance\nV=(0,20)\n\
                $PK\nCL = THE$0TA(1)\nV = THETA(V)\n";
    let (range, md) = at(text).unwrap();
    assert_eq!(range, "THETA(1)");
    assert_eq!(
        md,
        "**THETA(1)**\n\nLower bound `0`, initial estimate `5`, upper bound `10`, FIX.\n\n_clearance_\n\n\
         Declared on line 2."
    );
    // By label.
    let md = markdown(
        &text
            .replace("THE$0TA(1)", "1")
            .replace("THETA(V)", "THETA($0V)"),
    );
    assert!(
        md.starts_with("**THETA(2)** V\n\nLower bound `0`, initial estimate `20`."),
        "{md}"
    );
    // Undeclared: the catalogue's THETA.
    let md = markdown(&text.replace("THE$0TA(1)", "THE$0TA(9)"));
    assert!(md.starts_with("**THETA(index)**"), "{md}");
}

#[test]
fn eta_in_a_block_and_a_fixed_eps() {
    let text = "$PROBLEM x\n$OMEGA BLOCK(2)\n0.1\n0.01 0.2\n$OMEGA 0.3 FIX\n$SIGMA 1 FIX\n\
                $PK\nCL = EXP(ETA($02))\nV = ETA(3)\n$ERROR\nY = F + EPS(1)\n";
    let md = markdown(text);
    assert!(
        md.starts_with("**ETA(2)**\n\nOMEGA(2,2) `0.2`, in BLOCK(2) of rows 1 to 2."),
        "{md}"
    );
    let md = markdown(
        &text
            .replace("ETA($02)", "ETA(2)")
            .replace("ETA(3)", "E$0TA(3)"),
    );
    assert!(md.contains("OMEGA(3,3) `0.3`, FIX."), "{md}");
    let md = markdown(
        &text
            .replace("ETA($02)", "ETA(2)")
            .replace("EPS(1)", "EPS($01)"),
    );
    assert!(md.contains("SIGMA(1,1) `1`, FIX."), "{md}");
}

#[test]
fn a_variable_its_kind_and_where_it_is_assigned() {
    let text = "$PROBLEM x\n$SUBROUTINES ADVAN1 TRANS2\n$PK\nCL = THETA(1)\n\
                IF (X.GT.1) CL = 2\nV = 2\n$ERROR\nY = C$0L\n";
    let (range, md) = at(text).unwrap();
    assert_eq!(range, "CL");
    assert!(
        md.starts_with(
            "**CL** · variable\n\nAssigned on line 4 (`$PK`), line 5 (`$PK`, conditional)."
        ),
        "{md}"
    );
    assert!(md.contains("Required by ADVAN1 TRANS2: Clearance."), "{md}");
    // A variable with a reserved name is still the variable.
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADVAN1\n$PK\nS$01 = 2\n");
    assert!(
        md.starts_with("**S1** · variable") && md.contains("PREDPP: Scale"),
        "{md}"
    );
}

#[test]
fn an_input_column_and_its_position() {
    let text = "$PROBLEM x\n$INPUT ID TIME AMT W$0T\n$PK\nCL = WT\n";
    let (range, md) = at(text).unwrap();
    assert_eq!(
        (range.as_str(), md.as_str()),
        ("WT", "**WT** · `$INPUT` column 4 of 4")
    );
    let md = markdown(&text.replace("W$0T", "WT").replace("= WT", "= W$0T"));
    assert_eq!(md, "**WT** · `$INPUT` column 4 of 4");
    // A data item with a meaning of its own says what it is.
    let md = markdown(&text.replace("W$0T", "WT").replace("AMT", "A$0MT"));
    assert!(
        md.starts_with("**AMT** · `$INPUT` column 3 of 4\n\n"),
        "{md}"
    );
}

#[test]
fn records_with_their_canonical_name_and_citation() {
    let (range, md) = at("$PROBLEM x\n$E$0ST METHOD=1\n").unwrap();
    assert_eq!(range, "$EST");
    assert!(
        md.starts_with("**$ESTIMATION** `EST` abbreviates it.\n\n"),
        "{md}"
    );
    assert!(
        md.ends_with("_NONMEM Users Guide Part VIII: Help Guide (7.5), $ESTIMATION,$ESTM, MEANING and DISCUSSION, p. 171-173_"),
        "{md}"
    );
}

#[test]
fn options_and_their_values() {
    let md = markdown("$PROBLEM x\n$ESTIMATION ME$0TH=COND\n");
    assert!(
        md.starts_with("**METHOD** · `$ESTIMATION` option, `METHOD=value`"),
        "{md}"
    );
    assert!(md.contains("`METH` is another name for it."), "{md}");
    assert!(md.contains("`1` (CONDITIONAL, COND, FOCE)"), "{md}");
    let (range, md) = at("$PROBLEM x\n$ESTIMATION METH=CO$0ND\n").unwrap();
    assert_eq!(range, "COND");
    assert!(md.starts_with("**METHOD=1** · value of the `$ESTIMATION` option METHOD. `COND` is another name for it."), "{md}");
    // A number that is not a documented value is nothing.
    assert_eq!(at("$PROBLEM x\n$ESTIMATION MAXEVAL=99$099\n"), None);
}

#[test]
fn advan_and_trans_from_the_catalogue() {
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADV$0AN4 TRANS4\n");
    assert!(md.starts_with("**ADVAN4** · PREDPP model routine"), "{md}");
    assert!(
        md.contains("Compartments: 1 DEPOT, 2 CENTRAL, 3 PERIPHERAL, 4 OUTPUT."),
        "{md}"
    );
    assert!(
        md.contains("Required with TRANS4: CL, V2, Q, V3, KA."),
        "{md}"
    );
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADVAN=ADV$0AN2\n");
    assert!(
        md.contains("Required with TRANS1 (the default): K, KA."),
        "{md}"
    );
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADVAN4 TRA$0NS4\n");
    assert!(
        md.contains("With ADVAN4, `$PK` must assign:\n- `CL`: Clearance."),
        "{md}"
    );
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADVAN2 TRA$0NS4\n");
    assert!(
        md.contains("ADVAN2 does not take TRANS4; it takes TRANS1, TRANS2."),
        "{md}"
    );
    // Each problem has its own routines.
    let md = markdown(
        "$PROBLEM a\n$SUBROUTINES ADVAN1 TRA$0NS2\n$PROBLEM b\n$SUBROUTINES ADVAN4 TRANS4\n",
    );
    assert!(md.contains("With ADVAN1"), "{md}");
    assert!(!md.contains("ADVAN4"), "{md}");
}

#[test]
fn functions_reserved_names_and_table_items() {
    let (range, md) = at("$PROBLEM x\n$PK\nCL = E$0XP(THETA(1))\n").unwrap();
    assert_eq!(range, "EXP");
    assert!(md.starts_with("**EXP(x)**\n\nExponential function"), "{md}");
    let md = markdown("$PROBLEM x\n$SUBROUTINES ADVAN2\n$ERROR\nY = $0F\n");
    assert!(md.starts_with("**F** · PREDPP name"), "{md}");
    let md = markdown("$PROBLEM x\n$TABLE ID CWR$0ES NOPRINT\n");
    assert!(md.starts_with("**CWRES** · `$TABLE` item"), "{md}");
    // In a table, a name of the control stream wins.
    let md = markdown("$PROBLEM x\n$PK\nCWRES = 1\n$TABLE ID CWR$0ES\n");
    assert!(md.starts_with("**CWRES** · variable"), "{md}");
    let md = markdown("$PROBLEM x\n$TABLE ID NOPR$0INT\n");
    assert!(md.starts_with("**NOPRINT** · `$TABLE` option"), "{md}");
}

#[test]
fn nothing_in_comments_or_strings() {
    assert_eq!(at("$PROBLEM x\n$PK\nCL = 1 ; E$0XP(1)\n"), None);
    assert_eq!(at("$PROBLEM x\n$ESTIMATION ; METH$0OD\n"), None);
    assert_eq!(at("$PROBLEM x\n$DATA 'ME$0THOD'\n"), None);
}
