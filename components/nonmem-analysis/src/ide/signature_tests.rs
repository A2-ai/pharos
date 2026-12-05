use super::cursor::marked;
use super::signature::{SignatureHelp, signature_help};

fn help(text: &str) -> Option<SignatureHelp> {
    let (a, offset) = marked(text);
    signature_help(&a, offset)
}

/// The label and the active parameter's text in it.
fn active(text: &str) -> (String, String) {
    let h = help(text).unwrap_or_else(|| panic!("no signature in {text}"));
    let p = h.parameters[h.active_parameter].clone();
    (h.label.clone(), h.label[p].to_string())
}

#[test]
fn the_active_parameter_moves_at_each_comma() {
    let h = help("$PROBLEM x\n$PK\nX = EXP($0\n").unwrap();
    assert_eq!(h.label, "EXP(x)");
    assert_eq!(h.parameters, vec![4..5]);
    assert_eq!(h.active_parameter, 0);
    assert!(h.documentation.unwrap().contains("Exponential"));
    assert_eq!(active("$PROBLEM x\n$PK\nX = MOD(I, $0)\n").1, "j");
    // Past the last named parameter of a function with any number of them.
    assert_eq!(active("$PROBLEM x\n$PK\nX = MAX(1, 2, 3, $0\n").1, "a2");
}

#[test]
fn nested_calls_use_the_innermost_function() {
    assert_eq!(
        active("$PROBLEM x\n$PK\nX = MAX(EXP(1), $0\n"),
        ("MAX(a1, a2, ...)".into(), "a2".into())
    );
    assert_eq!(active("$PROBLEM x\n$PK\nX = MAX(1, EXP($0\n").0, "EXP(x)");
    // A parenthesis that groups is skipped.
    assert_eq!(active("$PROBLEM x\n$PK\nX = LOG((A + $0\n").0, "LOG(x)");
    // Across a continued line.
    assert_eq!(active("$PROBLEM x\n$PK\nX = MOD(I, &\n $0\n").1, "j");
}

#[test]
fn nothing_outside_a_function_call() {
    assert_eq!(help("$PROBLEM x\n$PK\nX = A($0\n"), None);
    assert_eq!(help("$PROBLEM x\n$PK\nX = EXP(1) + $0\n"), None);
    assert_eq!(help("$PROBLEM x\n$PK\nX = 1 ; EXP($0\n"), None);
    assert_eq!(help("$PROBLEM x\n$ESTIMATION EXP($0\n"), None);
}
