use super::*;

/// The tokens of one line, as `text:type` with `+modifier` for each modifier.
fn line_tokens(text: &str, line: usize) -> Vec<String> {
    let a = Analysis::new(text);
    let start: usize = a
        .text()
        .split_inclusive('\n')
        .take(line - 1)
        .map(str::len)
        .sum();
    let end = start
        + a.text()[start..]
            .find('\n')
            .unwrap_or(a.text().len() - start);
    semantic_tokens(&a)
        .into_iter()
        .filter(|t| start <= t.range.start && t.range.end <= end)
        .map(|t| {
            let mut s = format!(
                "{}:{}",
                &a.text()[t.range],
                TOKEN_TYPES[t.token_type as usize]
            );
            for (bit, m) in TOKEN_MODIFIERS.iter().enumerate() {
                if t.modifiers & (1 << bit) != 0 {
                    s.push('+');
                    s.push_str(m);
                }
            }
            s
        })
        .collect()
}

const TEXT: &str = "$PROBLEM x\n$INPUT ID WT DATE=DROP\n$MODEL COMP=(DEPOT DEFDOSE)\n\
                    $THETA CL=(0, 1) FIX\n$PK ; code\nCL = THETA(CL) * EXP(ETA(1)) * WT\n\
                    IF (CL.GT.1) CL = 1\nS1 = V\n\"PRINT *, CL\n$DES\nDADT(1) = -A(1)\n\
                    $TABLE ID CL CWRES NOPRINT\n";

#[test]
fn tokens_follow_what_names_refer_to() {
    assert_eq!(line_tokens(TEXT, 1), ["$PROBLEM:namespace"]);
    assert_eq!(
        line_tokens(TEXT, 2),
        [
            "$INPUT:namespace",
            "ID:property+declaration",
            "WT:property+declaration",
            "DATE:property+declaration",
            "DROP:keyword"
        ]
    );
    assert_eq!(
        line_tokens(TEXT, 3),
        [
            "$MODEL:namespace",
            "COMP:keyword",
            "DEPOT:enumMember+declaration",
            "DEFDOSE:keyword"
        ]
    );
    assert_eq!(
        line_tokens(TEXT, 4),
        [
            "$THETA:namespace",
            "CL:parameter+declaration",
            "0:number",
            "1:number",
            "FIX:keyword"
        ]
    );
    assert_eq!(line_tokens(TEXT, 5), ["$PK:namespace", "; code:comment"]);
    assert_eq!(
        line_tokens(TEXT, 6),
        [
            "CL:variable+declaration",
            "THETA:parameter+readonly+defaultLibrary",
            "CL:parameter+readonly",
            "*:operator",
            "EXP:function+defaultLibrary",
            "ETA:parameter+readonly+defaultLibrary",
            "1:number",
            "*:operator",
            "WT:property+readonly",
        ]
    );
    assert_eq!(
        line_tokens(TEXT, 7),
        [
            "IF:keyword",
            "CL:variable",
            ".GT.:operator",
            "1:number",
            "CL:variable+modification",
            "1:number"
        ]
    );
    assert_eq!(
        line_tokens(TEXT, 8),
        ["S1:variable+declaration+defaultLibrary", "V:variable"]
    );
    assert_eq!(line_tokens(TEXT, 9), ["\"PRINT *, CL:macro"]);
    assert_eq!(
        line_tokens(TEXT, 11),
        [
            "DADT:variable+declaration+defaultLibrary",
            "1:number",
            "-:operator",
            "A:variable+defaultLibrary",
            "1:number"
        ]
    );
    assert_eq!(
        line_tokens(TEXT, 12),
        [
            "$TABLE:namespace",
            "ID:property+readonly",
            "CL:variable",
            "CWRES:variable+readonly+defaultLibrary",
            "NOPRINT:keyword"
        ]
    );
}

#[test]
fn tokens_are_ordered_single_line_and_disjoint() {
    for text in [TEXT.to_string(), TEXT.replace('\n', "\r\n")] {
        let a = Analysis::new(&text);
        let tokens = semantic_tokens(&a);
        for t in &tokens {
            assert!(!a.text()[t.range.clone()].contains('\n') && !t.range.is_empty());
        }
        for w in tokens.windows(2) {
            assert!(w[0].range.end <= w[1].range.start);
        }
    }
    assert_eq!(lines("ab\ncd\n\ne", 1..8), [1..2, 3..5, 7..8]);
}
