use super::*;

fn hints(text: &str) -> Vec<String> {
    let a = Analysis::new(text);
    inlay_hints(&a, 0..a.text().len())
        .into_iter()
        .map(|h| {
            let line = a.line_index().line_col(h.offset, Encoding::Utf8).line + 1;
            let before = &a.text()[a.text()[..h.offset]
                .rfind([' ', '\n', '*'])
                .map_or(0, |i| i + 1)..h.offset];
            format!("{line}:{before} {}", h.label)
        })
        .collect()
}

#[test]
fn values_show_at_parameter_uses() {
    let text = "$PROBLEM x\n$THETA NAMES(CL, KE) (0, 0.5, 1) FIX 3\n$THETA V=(0,30) (2)x2\n\
                $OMEGA 0.1 FIX\n$SIGMA (0.04)\n$PK\nCL = THETA(1)*THETA(2)\nV = THETA(V)\nK = THETA(5)\n\
                E = ETA(1)\n$ERROR\nY = F + EPS(1)\nZ = THETA(9) + ETA(3)\n";
    assert_eq!(
        hints(text),
        [
            "7:THETA(1) CL (0,0.5,1) FIX",
            "7:THETA(2) KE = 3",
            "8:THETA(V) (0,30)",
            "9:THETA(5) = 2",
            "10:ETA(1) = 0.1 FIX",
            "12:EPS(1) = 0.04",
        ]
    );
}

#[test]
fn a_numbered_use_shows_its_label() {
    let text =
        "$PROBLEM x\n$THETA CL=(0, 2)\n$OMEGA ETA_CL=0.1\n$PK\nCL = THETA(1) * EXP(ETA(1))\n";
    let got = hints(text);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[0], "5:THETA(1) CL (0,2)");
    assert!(
        got[1].contains("ETA(1)") && got[1].ends_with("= 0.1"),
        "{got:?}"
    );
}

#[test]
fn block_same_says_what_it_copies() {
    let text = "$PROBLEM x\n$OMEGA BLOCK(2) 0.2 0.01 0.3\n$OMEGA BLOCK(2) SAME\n$PK\nA = ETA(4)\n";
    assert_eq!(
        hints(text),
        [
            "3:SAME ETA(3)-ETA(4) same as ETA(1)-ETA(2)",
            "5:ETA(4) = 0.3 (SAME as ETA(2))"
        ]
    );
}

#[test]
fn hints_are_limited_to_the_range_and_survive_damage() {
    let text = "$PROBLEM x\n$THETA 1 2\n$PK\nA = THETA(1)\nB = (\nC = THETA(2)\n";
    assert_eq!(hints(text), ["4:THETA(1) = 1", "6:THETA(2) = 2"]);
    let a = Analysis::new(text);
    let line6 = a.text().find("C =").unwrap();
    let got = inlay_hints(&a, line6..a.text().len());
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].offset, a.text().rfind(')').unwrap() + 1);
    // CRLF text gives offsets into the text with uniform line breaks.
    let crlf = Analysis::new(&text.replace('\n', "\r\n"));
    let offsets = |a: &Analysis| {
        inlay_hints(a, 0..usize::MAX)
            .into_iter()
            .map(|h| h.offset)
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(&crlf), offsets(&a));
}
