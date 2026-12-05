use super::*;
use crate::test_support::{fixtures, mutations};

fn kinds(parse: &Parse) -> Vec<Option<RecordKind>> {
    parse.records().map(|r| r.kind()).collect()
}

fn texts<'p>(tokens: impl IntoIterator<Item = Token<'p>>) -> Vec<&'p str> {
    tokens.into_iter().map(|t| t.text).collect()
}

/// Touch every accessor of every view, and check that each span lies in the text.
fn walk(parse: &Parse) {
    let len = parse.text().len();
    let check = |span: Range<usize>| assert!(span.start <= span.end && span.end <= len);
    fn expr(e: &Expr<'_>, check: &dyn Fn(Range<usize>)) {
        check(e.span());
        match e {
            Expr::Number(_) | Expr::Name(_) => {}
            Expr::Call(c) => {
                c.name().unwrap();
                c.args().for_each(|a| expr(&a, check));
            }
            Expr::Unary(u) => {
                u.op().unwrap();
                expr(&u.operand().unwrap(), check);
            }
            Expr::Binary(b) => {
                b.op().unwrap();
                expr(&b.lhs().unwrap(), check);
                expr(&b.rhs().unwrap(), check);
            }
            Expr::Paren(p) => expr(&p.inner().unwrap(), check),
        }
    }
    fn stmt(s: Stmt<'_>, check: &dyn Fn(Range<usize>)) {
        check(s.span());
        assert_eq!(s.text().is_empty(), s.tokens().is_empty());
        match s {
            Stmt::Assign(a) => {
                a.target().unwrap();
                a.indices().for_each(|e| expr(&e, check));
                expr(&a.value().unwrap(), check);
            }
            Stmt::If(i) => {
                i.keyword().unwrap();
                expr(&i.condition().unwrap(), check);
                i.then_branch().for_each(|s| stmt(s, check));
                i.else_branch().for_each(|s| stmt(s, check));
            }
            Stmt::DoWhile(d) => {
                expr(&d.condition().unwrap(), check);
                d.body().for_each(|s| stmt(s, check));
            }
            _ => {}
        }
    }
    fn item(i: Item<'_>, check: &dyn Fn(Range<usize>)) {
        check(i.span());
        let _ = (i.kind(), i.key(), i.values(), i.text());
        assert_eq!(texts(i.tokens()).concat(), i.text());
        i.items().into_iter().for_each(|i| item(i, check));
    }
    for r in parse.records() {
        check(r.span());
        let _ = (r.kind(), r.name(), r.header(), r.is_damaged(), r.text());
        r.items().for_each(|i| item(i, &check));
        if let Some(code) = r.code() {
            check(code.span());
            code.statements().for_each(|s| stmt(s, &check));
        }
    }
}

#[test]
fn every_view_reads_every_damaged_fixture() {
    for m in mutations() {
        for input in &m.inputs {
            let parse = parse(input);
            assert_eq!(texts(parse.tokens()).concat(), parse.text(), "{input:?}");
            let regions: Vec<_> = parse.records().map(|r| r.region()).collect();
            if let (Some(first), Some(last)) = (regions.first(), regions.last()) {
                assert_eq!(last.end, parse.text().len());
                let rest = &parse.text()[..first.start];
                assert!(
                    rest.lines()
                        .all(|l| l.trim().is_empty() || l.trim().starts_with(';'))
                );
                assert!(regions.windows(2).all(|w| w[0].end == w[1].start));
            }
            walk(&parse);
        }
    }
}

#[test]
fn a_valid_fixture_has_no_diagnostics_and_no_damage() {
    for (name, text) in fixtures() {
        if name.contains("errors") {
            continue;
        }
        let parse = parse(&text);
        let warnings: Vec<_> = parse
            .diagnostics()
            .iter()
            .filter(|d| d.code() != "syntax/unread-record")
            .collect();
        assert_eq!(warnings, Vec::<&Diagnostic>::new(), "{name}");
        for r in parse.records() {
            assert!(!r.is_damaged(), "{name}");
            if let Some(code) = r.code() {
                assert!(
                    code.statements().all(|s| !matches!(s, Stmt::Damaged(_))),
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn newlines_become_lf_and_offsets_map_back() {
    let input = "$PROBLEM 🦀\r\n\r\n$THETA 1\r$PK\nCL=1 ; é\r\n🦀\r\n";
    let parse = parse(input);
    assert_eq!(parse.text(), "$PROBLEM 🦀\n\n$THETA 1\n$PK\nCL=1 ; é\n🦀\n");
    let text = parse.text();
    for (n, c) in text.char_indices().chain([(text.len(), '\0')]) {
        let o = parse.to_original(n);
        assert_eq!(parse.to_normalized(o), n);
        match c {
            '\0' => assert_eq!(o, input.len()),
            '\n' => assert!(matches!(input.as_bytes()[o], b'\r' | b'\n')),
            c => assert_eq!(input[o..].chars().next(), Some(c)),
        }
    }
    // Both bytes of a CRLF map to its LF; a range that ends at a line end leaves the
    // CRLF out.
    let cr = input.find("\r\n").unwrap();
    assert_eq!(parse.to_normalized(cr), parse.to_normalized(cr + 1));
    let theta = parse.record(RecordKind::Theta).unwrap();
    let span = theta.items().next().unwrap().span();
    let original = parse.to_original(span.start)..parse.to_original(span.end);
    assert_eq!(&input[original], "1");
    let line_end = parse.text().find('\n').unwrap();
    assert_eq!(parse.to_original(line_end), cr);
    let problem = parse.records().next().unwrap();
    let span = problem.span();
    assert_eq!(
        &input[parse.to_original(span.start)..parse.to_original(span.end)],
        "$PROBLEM 🦀"
    );
    let region = problem.region();
    assert_eq!(
        &input[parse.to_original(region.start)..parse.to_original(region.end)],
        "$PROBLEM 🦀\r\n\r\n"
    );
}

#[test]
fn records_and_their_names() {
    let parse = parse("junk\n$PROB x\n$THE 1\n$MODEL COMP=(CENTRAL)\n$\n$PK\nCL=1\n");
    assert_eq!(
        kinds(&parse),
        [
            None,
            Some(RecordKind::Problem),
            Some(RecordKind::Theta),
            None,
            None,
            Some(RecordKind::Pk)
        ]
    );
    let names: Vec<_> = parse.records().map(|r| r.name()).collect();
    assert_eq!(
        names,
        [
            None,
            Some("PROB"),
            Some("THE"),
            Some("MODEL"),
            None,
            Some("PK")
        ]
    );
    let damaged: Vec<_> = parse.records().map(|r| r.is_damaged()).collect();
    assert_eq!(damaged, [true, false, false, false, true, false]);
    let model = parse.records().nth(3).unwrap();
    assert_eq!(
        texts(model.items().map(|i| i.key().unwrap())),
        ["COMP", "=", "(", "CENTRAL", ")"]
    );
    assert_eq!(
        RecordKind::resolve("$ESTIMATES"),
        Some(RecordKind::Estimation)
    );
    assert_eq!(RecordKind::resolve("SI"), None);
}

#[test]
fn items_of_each_record() {
    let parse = parse(
        "$PROBLEM x\n$INPUT ID DOSE=AMT DATE=DROP\n\
         $DATA \"my data.csv\" IGNORE=@ IGNORE=(ID.EQ.1, AGE.GT.3)\n\
         $SUBROUTINES ADVAN4 TRANS4\n$TABLE ID ETAS(1:LAST) FILE=sdtab NOPRINT\n\
         $THETA (0,1,2) FIX CL=(0,3) (1)x2\n$OMEGA BLOCK(2) 0.1 0.01 0.1\n$OMEGA BLOCK SAME\n",
    );
    let items = |kind| -> Vec<(ItemKind, Option<String>, Vec<String>)> {
        parse
            .record(kind)
            .unwrap()
            .items()
            .map(|i| {
                let values = i.values().iter().map(|t| t.text.to_string()).collect();
                (i.kind(), i.key().map(|t| t.text.to_string()), values)
            })
            .collect()
    };
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let k = |s: &str| Some(s.to_string());
    use ItemKind::{Block, Column, Filter, Param, Repeat, Same, Word};
    assert_eq!(
        items(RecordKind::Input),
        [
            (Column, k("ID"), s(&[])),
            (Column, k("DOSE"), s(&["AMT"])),
            (Column, k("DATE"), s(&["DROP"])),
        ]
    );
    let data = items(RecordKind::Data);
    assert_eq!(data[0], (Word, k("\"my data.csv\""), s(&[])));
    assert_eq!(data[1], (ItemKind::Option, k("IGNORE"), s(&["@"])));
    assert_eq!(data[2], (ItemKind::Option, k("IGNORE"), s(&[])));
    let filters = parse
        .record(RecordKind::Data)
        .unwrap()
        .items()
        .nth(2)
        .unwrap()
        .items();
    assert_eq!(
        filters
            .iter()
            .map(|f| (f.kind(), f.text()))
            .collect::<Vec<_>>(),
        [(Filter, "ID.EQ.1"), (Filter, "AGE.GT.3")]
    );
    assert_eq!(
        items(RecordKind::Table),
        [
            (Word, k("ID"), s(&[])),
            (Word, k("ETAS"), s(&["1:LAST"])),
            (ItemKind::Option, k("FILE"), s(&["sdtab"])),
            (Word, k("NOPRINT"), s(&[])),
        ]
    );
    assert_eq!(
        items(RecordKind::Theta),
        [
            (Param, None, s(&["0", "1", "2"])),
            (Param, k("CL"), s(&["0", "3"])),
            (Param, None, s(&["1"])),
        ]
    );
    let theta = parse.record(RecordKind::Theta).unwrap();
    let nested: Vec<_> = theta
        .items()
        .flat_map(|i| i.items())
        .map(|i| (i.kind(), i.key().unwrap().text))
        .collect();
    assert_eq!(nested, [(Word, "FIX"), (Repeat, "x2")]);
    let omegas: Vec<_> = parse
        .records()
        .filter(|r| r.kind() == Some(RecordKind::Omega))
        .map(|r| r.items().map(|i| i.kind()).collect::<Vec<_>>())
        .collect();
    assert_eq!(
        omegas,
        [vec![Block, Param, Param, Param], vec![Block, Same]]
    );
}

fn code(text: &str) -> Parse {
    parse(&format!("$PROBLEM x\n$PK\n{text}"))
}

fn statements(parse: &Parse) -> Vec<Stmt<'_>> {
    parse
        .record(RecordKind::Pk)
        .unwrap()
        .code()
        .unwrap()
        .statements()
        .collect()
}

#[test]
fn assignments_and_expressions() {
    let parse = code("  CL = THETA(1) * EXP(ETA(1)) ; clearance\nA(2) = -(X + 1)\n");
    let s = statements(&parse);
    let Stmt::Assign(cl) = s[0] else { panic!() };
    assert_eq!(cl.target().unwrap().text, "CL");
    assert_eq!(&parse.text()[cl.span()], "CL = THETA(1) * EXP(ETA(1))");
    let Some(Expr::Binary(times)) = cl.value() else {
        panic!()
    };
    assert_eq!(times.op().unwrap().text, "*");
    let Some(Expr::Call(theta)) = times.lhs() else {
        panic!()
    };
    assert_eq!(theta.name().unwrap().text, "THETA");
    let args: Vec<_> = theta.args().map(|a| a.span()).collect();
    assert_eq!(&parse.text()[args[0].clone()], "1");
    let Stmt::Assign(a) = s[1] else { panic!() };
    assert_eq!(a.indices().count(), 1);
    let Some(Expr::Unary(minus)) = a.value() else {
        panic!()
    };
    assert_eq!(minus.op().unwrap().text, "-");
    assert!(matches!(minus.operand(), Some(Expr::Paren(_))));
}

#[test]
fn branches_of_if_and_do_while() {
    let parse = code(
        "IF (A.EQ.1) THEN\nB=1\nC=1\nELSEIF (A.EQ.2) THEN\nB=2\nELSE\nB=3\nENDIF\n\
         IF (X.GT.0) Y=1\nDO WHILE (I.LT.3)\nI=I+1\nENDDO\nCALL PASS(MODE)\nEXIT 1 2\n\"  WRITE(*,*) X\n",
    );
    let s = statements(&parse);
    assert_eq!(s.len(), 6);
    let Stmt::If(chain) = s[0] else { panic!() };
    assert!(chain.is_block());
    assert_eq!(chain.keyword().unwrap().text, "IF");
    assert_eq!(chain.then_branch().count(), 2);
    let otherwise: Vec<_> = chain.else_branch().collect();
    assert_eq!(otherwise.len(), 1);
    let Stmt::If(elseif) = otherwise[0] else {
        panic!()
    };
    assert_eq!(elseif.keyword().unwrap().text, "ELSEIF");
    assert_eq!(elseif.then_branch().count(), 1);
    assert_eq!(elseif.else_branch().count(), 1);
    let Stmt::If(one_line) = s[1] else { panic!() };
    assert!(!one_line.is_block());
    assert_eq!(one_line.then_branch().count(), 1);
    assert_eq!(one_line.else_branch().count(), 0);
    let Stmt::DoWhile(dw) = s[2] else { panic!() };
    assert_eq!(dw.body().count(), 1);
    assert!(matches!(dw.condition(), Some(Expr::Binary(_))));
    assert!(matches!(s[3], Stmt::Call(_)));
    assert!(matches!(s[4], Stmt::Exit(_)));
    let Stmt::Verbatim(line) = s[5] else { panic!() };
    assert_eq!(line.text(), "\"  WRITE(*,*) X");
}

#[test]
fn else_then_if_on_the_same_line() {
    let parse = code("IF (A.EQ.1) THEN\nB=1\nELSE IF (A.EQ.2) THEN\nB=2\nENDIF\n");
    let s = statements(&parse);
    let Stmt::If(outer) = s[0] else { panic!() };
    let otherwise: Vec<_> = outer.else_branch().collect();
    let Stmt::If(inner) = otherwise[0] else {
        panic!()
    };
    assert_eq!(inner.keyword().unwrap().text, "IF");
    assert_eq!(inner.then_branch().count(), 1);
}

#[test]
fn damage_stays_where_it_is() {
    let parse = parse("$PROBLEM x\n$THETA 1 (0,abc) 2\n$PK\nCL=1\nV=(\nKA=1\n");
    let theta: Vec<_> = parse
        .record(RecordKind::Theta)
        .unwrap()
        .items()
        .map(|i| (i.kind(), i.text()))
        .collect();
    use ItemKind::{Damaged, Param};
    assert_eq!(theta, [(Param, "1"), (Damaged, "(0,abc) 2")]);
    let s = statements(&parse);
    assert!(matches!(s[0], Stmt::Assign(_)));
    let Stmt::Damaged(line) = s[1] else { panic!() };
    assert_eq!(line.text(), "V=(");
    assert!(matches!(s[2], Stmt::Assign(_)));
    let codes: Vec<_> = parse.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes.len(), 2);
}

#[test]
fn the_token_at_an_offset() {
    let parse = code("CL=THETA(1)\n");
    let at = |s: &str| parse.text().find(s).unwrap();
    assert_eq!(parse.token_at(at("THETA")).unwrap().text, "THETA");
    assert_eq!(
        parse.token_at(at("THETA") + 2).unwrap().kind,
        TokenKind::Name
    );
    assert_eq!(
        parse.token_at(at("(1)")).unwrap().kind,
        TokenKind::LeftParen
    );
    assert_eq!(
        parse.token_at(parse.text().len()).unwrap().kind,
        TokenKind::Newline
    );
    let kinds: Vec<_> = parse.tokens().map(|t| t.kind).collect();
    assert!(kinds.contains(&TokenKind::RecordName) && kinds.contains(&TokenKind::Word));
}

#[test]
fn empty_code_sits_after_its_header() {
    for (text, at) in [
        ("$PROBLEM x\n$PK", 14),
        ("$PROBLEM x\n$PK\n", 14),
        ("$PROBLEM x\n$PK ; nothing\n$ERROR\nY=1\n", 14),
    ] {
        let parse = parse(text);
        let code = parse.record(RecordKind::Pk).unwrap().code().unwrap();
        let span = code.span();
        assert!(
            span.start >= at && span.end <= parse.text().len(),
            "{text:?} {span:?}"
        );
        assert!(
            parse.text()[at..span.start].trim().is_empty(),
            "{text:?} {span:?}"
        );
    }
    let parse = parse("$PROBLEM x\n$PK");
    let code = parse.record(RecordKind::Pk).unwrap().code().unwrap();
    assert_eq!(code.span(), 14..14);
}
