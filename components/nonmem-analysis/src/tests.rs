use std::fmt::Write;

use crate::model::{ParamKind, StatementKind};
use crate::*;

/// A readable account of what the analysis read, for snapshots.
pub(crate) fn dump(a: &Analysis) -> String {
    let text = a.text();
    let at = |r: &std::ops::Range<usize>| {
        let p = a.line_index().line_col(r.start, Encoding::Utf8);
        format!("{}:{}", p.line + 1, p.col + 1)
    };
    let mut out = String::new();
    let m = a.model();
    writeln!(out, "records:").unwrap();
    for r in &m.records {
        let mut flags = String::new();
        if r.damaged {
            flags.push_str(" damaged");
        }
        if r.damaged_items {
            flags.push_str(" damaged-items");
        }
        writeln!(
            out,
            "  {} {} problem={}{}",
            at(&r.span),
            r.canonical_name().unwrap_or("?"),
            r.problem,
            flags
        )
        .unwrap();
    }
    let l = a.lowered();
    writeln!(
        out,
        "thetas: {:?}",
        l.thetas().uncertain().map(|u| &text[u.span()])
    )
    .unwrap();
    for t in l.thetas().known() {
        let p = &t.parameter;
        writeln!(
            out,
            "  THETA({}) {} init={} lower={:?} upper={:?} fixed={} name={:?}",
            t.number,
            at(&t.source.decl()),
            p.init,
            p.lower,
            p.upper,
            p.fixed,
            p.name
        )
        .unwrap();
    }
    for (kind, params) in [("OMEGA", l.omegas()), ("SIGMA", l.sigmas())] {
        writeln!(
            out,
            "{}: {:?}",
            kind.to_lowercase(),
            params.uncertain().map(|u| &text[u.span()])
        )
        .unwrap();
        for e in params.known() {
            writeln!(
                out,
                "  {kind}({},{}) {} value={} name={:?}",
                e.row,
                e.col,
                at(&e.source.decl()),
                e.parameter.value,
                e.parameter.name
            )
            .unwrap();
        }
    }
    writeln!(out, "bodies:").unwrap();
    for b in &m.bodies {
        writeln!(out, "  {:?} at {}", b.kind, at(&b.span)).unwrap();
        for s in &b.statements {
            let depth = std::iter::successors(s.parent, |p| b.statements[*p].parent).count();
            let what = match s.kind {
                StatementKind::Assign => format!(
                    "{}{} =",
                    s.target.as_ref().map_or("?", |t| t.text.as_str()),
                    s.target_index.map(|i| format!("({i})")).unwrap_or_default()
                ),
                k => format!("{k:?}"),
            };
            let reads: Vec<_> = s.reads.iter().map(|r| r.text.as_str()).collect();
            writeln!(
                out,
                "    {}{} {} reads={reads:?}{}",
                "  ".repeat(depth),
                at(&s.span),
                what,
                if s.conditional { " conditional" } else { "" }
            )
            .unwrap();
        }
    }
    writeln!(out, "uses:").unwrap();
    for r in &m.parameters.refs {
        writeln!(
            out,
            "  {} {} {:?}",
            at(&r.span),
            &text[r.span.clone()],
            r.index.number()
        )
        .unwrap();
    }
    for t in &m.tables {
        let cols: Vec<_> = t.columns.iter().map(|c| c.text.as_str()).collect();
        let opts: Vec<_> = t.options.iter().map(|o| o.name).collect();
        writeln!(
            out,
            "table: {cols:?} {opts:?} file={:?}",
            t.file.as_ref().map(|f| &f.0)
        )
        .unwrap();
    }
    writeln!(
        out,
        "routines: advan={:?} trans={:?}",
        m.routines(0).advan.as_ref().map(|a| a.0),
        m.routines(0).trans.as_ref().map(|t| t.0)
    )
    .unwrap();
    for c in &m.compartments {
        writeln!(
            out,
            "compartment {} {} {:?}",
            c.number, c.name.text, c.attributes
        )
        .unwrap();
    }
    if let Some(p) = a.data_plan() {
        writeln!(out, "data: {} ignore={:?}", p.path, p.ignore).unwrap();
    }
    writeln!(out, "symbols:").unwrap();
    let mut symbols: Vec<_> = a.symbols().all().iter().collect();
    symbols.sort_by(|x, y| (x.problem, &x.name).cmp(&(y.problem, &y.name)));
    for sym in symbols {
        let line =
            |r: &std::ops::Range<usize>| a.line_index().line_col(r.start, Encoding::Utf8).line + 1;
        let defs: Vec<_> = sym.defs.iter().map(|d| line(&d.span)).collect();
        let refs: Vec<_> = sym.refs.iter().map(|r| line(&r.span)).collect();
        writeln!(
            out,
            "  {}{} {:?} defs={defs:?} refs={refs:?}",
            if sym.problem > 0 {
                format!("p{} ", sym.problem)
            } else {
                String::new()
            },
            sym.name,
            sym.kind()
        )
        .unwrap();
    }
    writeln!(out, "flow:").unwrap();
    for (b, body) in m.bodies.iter().enumerate() {
        for (st, stmt) in body.statements.iter().enumerate() {
            for (n, read) in stmt.reads.iter().enumerate() {
                let Some(reach) = a.flow().reach(b, st, n) else {
                    continue;
                };
                let defs: Vec<_> = reach
                    .defs
                    .iter()
                    .map(|&(db, ds)| at(&m.bodies[db].statements[ds].span))
                    .collect();
                writeln!(
                    out,
                    "  {} {} <- {defs:?}{}",
                    at(&read.span),
                    read.text,
                    if reach.unassigned {
                        " or unassigned"
                    } else {
                        ""
                    }
                )
                .unwrap();
            }
        }
    }
    out
}

#[test]
fn snapshots_of_each_fixture() {
    insta::glob!("../test_data", "*.ctl", |path| {
        let text = std::fs::read_to_string(path).unwrap();
        insta::assert_snapshot!(dump(&Analysis::new(&text)));
    });
}

#[test]
fn every_parser_fixture_and_every_prefix_is_read_without_panic() {
    for path in glob::glob("../nonmem-parser/test_data/**/*.mod").unwrap() {
        let text = std::fs::read_to_string(path.unwrap())
            .unwrap()
            .replace("\r\n", "\n");
        let mut cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).step_by(7).collect();
        cuts.push(text.len());
        for cut in cuts {
            let a = Analysis::new(&text[..cut]);
            let len = a.text().len();
            let m = a.model();
            for r in &m.records {
                assert!(r.region.end <= len && r.span.end <= len);
            }
            for b in &m.bodies {
                for s in &b.statements {
                    assert!(s.span.end <= len, "{:?}", &text[..cut]);
                    for n in s.reads.iter().chain(s.target.iter()) {
                        assert!(a.text().is_char_boundary(n.span.start) && n.span.end <= len);
                    }
                }
            }
        }
    }
}

#[test]
fn line_endings_do_not_change_what_is_read() {
    let lf = "$PROBLEM x\n$THETA 1 ; a\n$PK\nCL = THETA(1)\n$ERROR\nY = F\n";
    let base = dump(&Analysis::new(lf));
    for ending in ["\r\n", "\r"] {
        let text = lf.replace('\n', ending);
        let a = Analysis::new(&text);
        assert_eq!(dump(&a), base);
        assert_eq!(a.line_ending().as_str(), ending);
    }
}

#[test]
fn compartments_of_model_and_labels_resolve() {
    let a = Analysis::new(
        "$PROBLEM x\n$SUBROUTINES ADVAN13 TOL=6\n$MODEL COMP=(DEPOT DEFDOSE) COMP=(CENTRAL DEFOBS)\n\
         $ABBR REPLACE ETA(CL)=ETA(1)\n$THETA CL=1 (0,2)\n$OMEGA 0.1\n\
         $PK\nCL = THETA(CL)*EXP(ETA(CL))\nV = THETA(2)\n$DES\nDADT(1) = -A(1)\n",
    );
    let m = a.model();
    assert_eq!(m.routines(0).advan.as_ref().map(|a| a.0), Some(13));
    let names: Vec<_> = m
        .compartments
        .iter()
        .map(|c| (c.number, c.name.text.as_str()))
        .collect();
    assert_eq!(names, [(1, "DEPOT"), (2, "CENTRAL")]);
    let uses: Vec<_> = m
        .parameters
        .refs
        .iter()
        .map(|r| (r.kind, r.index.number()))
        .collect();
    assert_eq!(
        uses,
        [
            (ParamKind::Theta, Some(1)),
            (ParamKind::Eta, Some(1)),
            (ParamKind::Theta, Some(2)),
        ]
    );
}

#[test]
fn data_facts_belong_to_their_plan() {
    let a = Analysis::new("$PROBLEM x\n$INPUT ID DV\n$DATA run.csv IGNORE=@\n");
    let plan = a.data_plan().unwrap().clone();
    assert_eq!(plan.path, "run.csv");
    let other = DataPlan {
        path: "old.csv".into(),
        ..plan.clone()
    };
    assert!(
        a.with_data(Some(DataFacts::read(other, b"ID,DV\n")))
            .data()
            .is_none()
    );
    let b = a.with_data(Some(DataFacts::read(plan, b"ID,DV\n1,2\n")));
    assert_eq!(b.data().unwrap().columns, Some(2));
}

fn reach(text: &str, name: &str) -> Vec<(Vec<usize>, bool)> {
    let a = Analysis::new(text);
    let m = a.model();
    let mut out = Vec::new();
    for (b, body) in m.bodies.iter().enumerate() {
        for (st, stmt) in body.statements.iter().enumerate() {
            for (n, read) in stmt.reads.iter().enumerate() {
                if read.text == name {
                    let r = a.flow().reach(b, st, n).unwrap();
                    let lines = r
                        .defs
                        .iter()
                        .map(|&(db, ds)| {
                            let s = &m.bodies[db].statements[ds].span;
                            a.line_index().line_col(s.start, Encoding::Utf8).line as usize + 1
                        })
                        .collect();
                    out.push((lines, r.unassigned));
                }
            }
        }
    }
    out
}

#[test]
fn assignments_reach_across_branches_loops_and_records() {
    let pk = |code: &str| format!("$PROBLEM x\n$PK\n{code}");
    // Lines count from 1, and the code starts on line 3.
    assert_eq!(
        reach(
            &pk("IF (X.GT.0) THEN\nZ = 1\nELSE\nZ = 2\nENDIF\nY = Z\n"),
            "Z"
        ),
        [(vec![4, 6], false)]
    );
    assert_eq!(
        reach(&pk("IF (X.GT.0) Z = 1\nY = Z\n"), "Z"),
        [(vec![3], true)]
    );
    assert_eq!(reach(&pk("Z = 0\nZ = 1\nY = Z\n"), "Z"), [(vec![4], false)]);
    // The condition of a loop sees the assignment before it and the one in its body.
    assert_eq!(
        reach(&pk("I = 0\nDO WHILE (I.LT.3)\nI = I + 1\nENDDO\n"), "I"),
        [(vec![3, 5], false), (vec![3, 5], false)]
    );
    // $ERROR sees what $PK assigned.
    assert_eq!(
        reach("$PROBLEM x\n$PK\nCL = 1\n$ERROR\nY = CL\n", "CL"),
        [(vec![3], false)]
    );
    // A line kept as written may assign anything.
    assert_eq!(
        reach(&pk("IF (X.GT.0) Z = 1\n\"CALL SET(Z)\nY = Z\n"), "Z"),
        [(vec![3], false)]
    );
}

#[test]
fn nested_loops_see_what_outer_loops_assign() {
    let pk = |code: &str| format!("$PROBLEM x\n$PK\n{code}");
    // J = A reads the A that the outer body assigns after the inner loop, on a later pass.
    assert_eq!(
        reach(
            &pk("A = 0\nDO WHILE (A.LT.3)\nDO WHILE (A.LT.2)\nJ = A\nENDDO\nA = A + 1\nENDDO\n"),
            "A"
        ),
        [
            (vec![3, 8], false),
            (vec![3, 8], false),
            (vec![3, 8], false),
            (vec![3, 8], false),
        ]
    );
}

#[test]
fn deeply_nested_loops_take_time_in_proportion_to_their_depth() {
    // Thirty levels would take about 2^30 passes if each level walked its body twice.
    let depth = 30;
    let text = format!(
        "$PRED\n{}Y=1\n{}Z=Y\n",
        "DO WHILE (0.EQ.1)\n".repeat(depth),
        "ENDDO\n".repeat(depth)
    );
    let start = std::time::Instant::now();
    assert_eq!(reach(&text, "Y"), [(vec![2 + depth], true)]);
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn whether_a_variable_is_assigned_at_the_end() {
    use crate::flow::Assigned;
    let at_exit = |code: &str| {
        let a = Analysis::new(&format!("$PROBLEM x\n$ERROR\n{code}"));
        a.flow().assigned_at_exit(0, "Y")
    };
    assert_eq!(at_exit("Y = F\n"), Assigned::Always);
    assert_eq!(at_exit("IF (F.GT.0) Y = F\n"), Assigned::Sometimes);
    assert_eq!(at_exit("IPRED = F\n"), Assigned::Never);
}

#[test]
fn a_name_written_where_it_is_not_read_is_not_safe_to_rename() {
    use crate::symbols::rename_safe;
    let safe = |text: &str, name: &str| {
        let a = Analysis::new(text);
        rename_safe(&a, a.symbols().get(0, name).unwrap())
    };
    let base = "$PROBLEM X model\n$INPUT ID TIME DV\n$PRED\nX=1\nY=X ; X again\n";
    // The title and comments do not count.
    assert!(safe(base, "X"));
    assert!(!safe(&format!("{base}$SCATTERPLOT X VS TIME\n"), "X"));
    assert!(!safe(&format!("{base}CALL PASS(X)\n"), "X"));
    assert!(!safe(&format!("{base}$MIX\nP(1)=X\n"), "X"));
    let a = Analysis::new(&format!("{base}$SCATTERPLOT X VS TIME\n"));
    assert_eq!(a.symbols().elsewhere("X"), std::slice::from_ref(&(72..73)));
    assert_eq!(
        a.symbols().elsewhere("TIME"),
        std::slice::from_ref(&(77..81))
    );
}

#[test]
fn names_resolve_to_their_definitions() {
    use crate::symbols::{SymbolKind, rename_safe};
    let text = "$PROBLEM x\n$INPUT ID TIME DV WT DOSE=AMT\n$SUBROUTINES ADVAN1 TRANS2\n\
                $PK\nCL = THETA(1)*WT\nV = THETA(2)\nS1 = V\n\"PRINT *, V\n\
                $ERROR\nY = F*CL + AMT\n$TABLE ID CL CWRES NOPRINT\n";
    let a = Analysis::new(text);
    let kind = |n: &str| a.symbols().get(0, n).map(|s| s.kind());
    assert_eq!(kind("CL"), Some(SymbolKind::Variable));
    assert_eq!(kind("WT"), Some(SymbolKind::Input));
    assert_eq!(kind("AMT"), Some(SymbolKind::Input));
    assert_eq!(kind("DOSE"), Some(SymbolKind::Input));
    assert_eq!(kind("F"), Some(SymbolKind::Reserved));
    assert_eq!(kind("CWRES"), Some(SymbolKind::TableItem));
    let cl = a.symbols().get(0, "CL").unwrap();
    assert_eq!(cl.refs.len(), 2, "{:?}", cl.refs);
    assert!(rename_safe(&a, cl));
    // V is named in a verbatim line, where its uses cannot be found.
    assert!(!rename_safe(&a, a.symbols().get(0, "V").unwrap()));
    assert!(!rename_safe(&a, a.symbols().get(0, "WT").unwrap()));
    // S1 is reserved.
    assert!(!rename_safe(&a, a.symbols().get(0, "S1").unwrap()));
}
