use super::*;
use crate::ide::navigation::tests::{cursor, show};

fn folds(text: &str) -> Vec<(FoldKind, String)> {
    let a = Analysis::new(text);
    folding(&a)
        .into_iter()
        .map(|f| (f.kind, show(&a, &[f.range]).remove(0)))
        .collect()
}

#[test]
fn records_blocks_and_comment_runs_fold() {
    let text = "; header one\n; header two\n$PROBLEM x\n$PK\nIF (A.GT.1) THEN\n  B = 1\nELSE\n  B = 2\n  C = 3\nENDIF\n\
                IF (A.GT.2) D = 1\nDO WHILE (I.LT.3)\n  I = I + 1\nENDDO\n$ERROR\nY = F\n";
    use FoldKind::*;
    assert_eq!(
        folds(text),
        [
            (Comment, "1:; header one\n; header two".to_string()),
            (Record, "4:$PK\nIF (A.GT.1) THEN\n  B = 1\nELSE\n  B = 2\n  C = 3\nENDIF\nIF (A.GT.2) D = 1\nDO WHILE (I.LT.3)\n  I = I + 1\nENDDO".to_string()),
            (Block, "5:IF (A.GT.1) THEN\n  B = 1".to_string()),
            (Block, "7:ELSE\n  B = 2\n  C = 3".to_string()),
            (Block, "12:DO WHILE (I.LT.3)\n  I = I + 1".to_string()),
            (Record, "15:$ERROR\nY = F".to_string()),
        ]
    );
}

#[test]
fn elseif_folds_each_branch_once() {
    let text = "$PROBLEM x\n$PK\nIF (A.EQ.1) THEN\n  B = 1\nELSEIF (A.EQ.2) THEN\n  B = 2\nELSE\n  B = 3\nENDIF\n";
    let blocks: Vec<_> = folds(text)
        .into_iter()
        .filter(|(k, _)| *k == FoldKind::Block)
        .map(|(_, s)| s)
        .collect();
    assert_eq!(
        blocks,
        [
            "3:IF (A.EQ.1) THEN\n  B = 1",
            "5:ELSEIF (A.EQ.2) THEN\n  B = 2",
            "7:ELSE\n  B = 3",
        ]
    );
}

#[test]
fn selection_grows_from_the_token_to_the_whole_text() {
    let text = "$PROBLEM x\n$PK\nIF (A.GT.1) THEN\n  CL = THETA(1) * EXP(ETA(1$0))\nENDIF\n$ERROR\nY = F\n";
    let (a, at) = cursor(text);
    let got = selection_ranges(&a, at);
    for w in got.windows(2) {
        assert!(w[1].start <= w[0].start && w[0].end <= w[1].end && w[0] != w[1]);
    }
    let shown: Vec<_> = got.iter().map(|r| &a.text()[r.clone()]).collect();
    assert_eq!(
        &shown[..6],
        [
            "1",
            "ETA(1)",
            "EXP(ETA(1))",
            "THETA(1) * EXP(ETA(1))",
            "CL = THETA(1) * EXP(ETA(1))",
            "IF (A.GT.1) THEN\n  CL = THETA(1) * EXP(ETA(1))\nENDIF",
        ]
    );
    assert!(shown.contains(&"$PK\nIF (A.GT.1) THEN\n  CL = THETA(1) * EXP(ETA(1))\nENDIF"));
    assert_eq!(*got.last().unwrap(), 0..a.text().len());
    // In a record that is not code, through the items.
    let (a, at) = cursor("$PROBLEM x\n$THETA (0, 2$0) FIX\n");
    let shown: Vec<_> = selection_ranges(&a, at)
        .into_iter()
        .map(|r| a.text()[r].to_string())
        .collect();
    assert_eq!(&shown[..2], ["2", "(0, 2) FIX"]);
}
