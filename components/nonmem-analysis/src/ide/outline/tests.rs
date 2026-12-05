use super::*;

/// The outline as indented lines: name, detail, kind and selected text.
fn render(a: &Analysis) -> Vec<String> {
    fn walk(a: &Analysis, items: &[OutlineItem], depth: usize, out: &mut Vec<String>) {
        for i in items {
            assert!(i.range.start <= i.selection.start && i.selection.end <= i.range.end);
            let detail = i
                .detail
                .as_deref()
                .map(|d| format!(" [{d}]"))
                .unwrap_or_default();
            let selected = &a.text()[i.selection.clone()];
            out.push(format!(
                "{}{}{detail} {:?} {selected}",
                "  ".repeat(depth),
                i.name,
                i.kind
            ));
            walk(a, &i.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(a, &outline(a), 0, &mut out);
    out
}

#[test]
fn records_hold_what_they_declare() {
    let a = Analysis::new(
        "$PROBLEM Two compartments\n$INPUT ID DOSE=AMT DATE=DROP\n$MODEL COMP=(DEPOT DEFDOSE)\n\
         $THETA CL=(0, 1)\n$THETA NAMES(V) 30\n$OMEGA 0.1 ; IIV\n$PK\nCL = THETA(1)\nV = THETA(2)\n\
         $ERROR\nCL = CL\nY = F\n$TABLE ID CL FILE=sdtab1\n$EST METHOD=1\n",
    );
    assert_eq!(
        render(&a),
        [
            "$PROBLEM [Two compartments] Record $PROBLEM",
            "$INPUT Record $INPUT",
            "  ID [column 1] Column ID",
            "  DOSE=AMT [column 2] Column DOSE=AMT",
            "  DATE=DROP [column 3] Column DATE=DROP",
            "$MODEL Record $MODEL",
            "  DEPOT [compartment 1 DEFDOSE] Compartment DEPOT",
            "$THETA Record $THETA",
            "  THETA(1) [CL] Parameter CL",
            "$THETA Record $THETA",
            "  THETA(2) [V] Parameter 30",
            "$OMEGA Record $OMEGA",
            "  OMEGA(1,1) Parameter 0.1",
            "$PK Record $PK",
            "  CL Variable CL",
            "  V Variable V",
            "$ERROR Record $ERROR",
            "  Y Variable Y",
            "$TABLE [sdtab1] Table $TABLE",
            "$EST [ESTIMATION] Record $EST",
        ]
    );
}

#[test]
fn damage_leaves_the_rest_of_the_outline() {
    let a = Analysis::new(
        "$PROBLEM x\n$THETA (0, 2)\n$THETA (0, abc)\n$PK\nCL = THETA(1) * (\nV = 2\n",
    );
    let lines = render(&a);
    assert!(
        lines.contains(&"  THETA(1) Parameter (0, 2)".to_string()),
        "{lines:?}"
    );
    assert!(lines.contains(&"  V Variable V".to_string()), "{lines:?}");
}
