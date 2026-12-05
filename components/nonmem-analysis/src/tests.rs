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
