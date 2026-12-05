//! Error recovery: a recovering parse agrees with strict parsing wherever strict parsing
//! has an answer, and keeps the rest of the text readable where it does not.

use crate::cst::{CstChild, CstNode, NmtranChild, NmtranNode, NodeKind};
use crate::errors::{Diagnostic, Severity};
use crate::parser::{Parser, Recovered};
use crate::test_support::mutations;

fn errors(r: &Recovered) -> Vec<&Diagnostic> {
    r.diagnostics
        .iter()
        .filter(|d| d.severity() == Severity::Error)
        .collect()
}

/// Over every damaged fixture: where strict parsing succeeds, recovery reports no
/// error and builds the same tree; where it fails, recovery's first error is the same
/// error. Recovery never panics, keeps every character, and reports spans inside the
/// text.
#[test]
fn recovery_agrees_with_strict_parsing() {
    let mut inputs = 0;
    for m in mutations() {
        for input in &m.inputs {
            inputs += 1;
            let r = Parser::parse_recovering(input);
            assert_eq!(r.root.text(&r.tokens), r.source, "lossless: {input:?}");
            for d in &r.diagnostics {
                assert!(d.span.end <= r.source.len(), "span of {d:?} in {input:?}");
            }
            match Parser::new(input).parse() {
                Ok((cst, tokens, _)) => {
                    assert_eq!(errors(&r), Vec::<&Diagnostic>::new(), "{input:?}");
                    assert_eq!(cst.debug_tree(&tokens), r.root.debug_tree(&r.tokens));
                }
                Err(e) => assert_eq!(errors(&r).first(), Some(&&e), "{input:?}"),
            }
        }
    }
    assert!(inputs > 30_000);
}

fn records(r: &Recovered) -> Vec<NodeKind> {
    r.root
        .children
        .iter()
        .filter_map(|c| match c {
            CstChild::Node(n) => Some(n.kind),
            _ => None,
        })
        .collect()
}

fn record(r: &Recovered, kind: NodeKind) -> &CstNode {
    r.root
        .children
        .iter()
        .find_map(|c| match c {
            CstChild::Node(n) if n.kind == kind => Some(n),
            _ => None,
        })
        .unwrap()
}

/// The kinds of a record's item nodes, and the text of each `Bogus` one.
fn items(r: &Recovered, kind: NodeKind) -> Vec<String> {
    record(r, kind)
        .children
        .iter()
        .filter_map(|c| match c {
            CstChild::Node(n) if n.kind == NodeKind::Bogus => {
                Some(format!("Bogus({})", n.text(&r.tokens).trim()))
            }
            CstChild::Node(n) => Some(format!("{:?}", n.kind)),
            _ => None,
        })
        .collect()
}

/// The statement structure of a code record, as `Kind[children]`.
fn code(r: &Recovered, kind: NodeKind) -> String {
    fn shape(nodes: &[NmtranChild]) -> String {
        let parts: Vec<String> = nodes
            .iter()
            .filter_map(|c| match c {
                NmtranChild::Node(n) if is_statement(n) => Some(node_shape(n)),
                _ => None,
            })
            .collect();
        parts.join(" ")
    }
    fn is_statement(n: &NmtranNode) -> bool {
        use crate::cst::NmtranNodeKind::*;
        matches!(
            n.kind,
            Assignment | If | Call | Exit | DoWhile | Unknown | Bogus
        )
    }
    fn node_shape(n: &NmtranNode) -> String {
        use crate::cst::NmtranNodeKind::*;
        match n.kind {
            If | DoWhile => format!("{:?}[{}]", n.kind, shape(&n.children)),
            _ => format!("{:?}", n.kind),
        }
    }
    let block = record(r, kind)
        .children
        .iter()
        .find_map(|c| match c {
            CstChild::CodeBlock(b) => Some(b),
            _ => None,
        })
        .unwrap();
    shape(&block.children)
}

fn codes(r: &Recovered) -> Vec<&'static str> {
    r.diagnostics.iter().map(|d| d.code()).collect()
}

#[test]
fn an_unclosed_data_filter_keeps_the_records_after_it() {
    let r = Parser::parse_recovering(
        "$PROBLEM x\n$DATA x.csv IGNORE=(ID.EQ.1\n$THETA 1\n$PK\nCL=THETA(1)\n",
    );
    use NodeKind::*;
    assert_eq!(records(&r), [Problem, Data, Theta, Pk]);
    assert_eq!(codes(&r), ["syntax/unexpected-token"]);
    assert_eq!(items(&r, Data), ["Bogus(IGNORE=(ID.EQ.1)"]);
    assert_eq!(items(&r, Theta), ["Param"]);
}

#[test]
fn a_record_that_breaks_a_rule_of_the_whole_record_is_kept_as_bogus() {
    let r = Parser::parse_recovering("$PROBLEM x\n$OMEGA SAME\n$THETA 1\n$SIGMA 0.1\n");
    use NodeKind::*;
    assert_eq!(records(&r), [Problem, Bogus, Theta, Sigma]);
    assert_eq!(codes(&r), ["syntax/same-without-block"]);
}

#[test]
fn a_damaged_item_keeps_the_items_around_it() {
    let r = Parser::parse_recovering(
        "$PROBLEM x\n$INPUT ID\n 1BAD\n DV\n$DATA x.csv IGNORE=@\n FOO=1\n NULL=.\n\
         $THETA 1\n (0,abc,2)\n 3\n$OMEGA 0.1\n (abc)\n 0.3\n$SIGMA 0.1\n BLOCK(x)\n 0.2\n",
    );
    use NodeKind::*;
    assert_eq!(records(&r), [Problem, Input, Data, Theta, Omega, Sigma]);
    assert_eq!(
        items(&r, Input),
        ["InputColumn", "Bogus(1BAD)", "InputColumn"]
    );
    assert_eq!(items(&r, Data), ["KeyValue", "Bogus(FOO=1)", "KeyValue"]);
    assert_eq!(items(&r, Theta), ["Param", "Bogus((0,abc,2))", "Param"]);
    assert_eq!(items(&r, Omega), ["Param", "Bogus((abc))", "Param"]);
    assert_eq!(items(&r, Sigma), ["Param", "Bogus(BLOCK(x))", "Param"]);
    assert_eq!(r.diagnostics.len(), 5);
}

#[test]
fn a_damaged_statement_is_one_bogus_line() {
    let r = Parser::parse_recovering(
        "$PROBLEM x\n$PK\nCL=THETA(1)\nA(1)=*2\nV=THETA(2)*&\n (1+\nKA=3\n",
    );
    assert_eq!(code(&r, NodeKind::Pk), "Assignment Bogus Bogus Assignment");
    assert_eq!(
        codes(&r),
        ["code/unexpected-token", "code/unexpected-token"]
    );
}

#[test]
fn a_broken_condition_does_not_hide_later_statements() {
    let r = Parser::parse_recovering(
        "$PROBLEM x\n$PK\nIF (X.GT.) THEN\nY=1\nENDIF\nZ=1\n\
         IF (A.EQ.1) THEN\nB=1\nELSEIF () THEN\nB=2\nENDIF\nC=1\n",
    );
    assert_eq!(
        code(&r, NodeKind::Pk),
        "Bogus Assignment Bogus Assignment Bogus Assignment Bogus Assignment"
    );
    assert_eq!(
        codes(&r),
        [
            "code/unexpected-token",
            "code/unexpected-terminator",
            "code/missing-condition",
            "code/unexpected-terminator"
        ]
    );
}

#[test]
fn a_damaged_statement_in_nested_blocks_keeps_the_blocks() {
    let r = Parser::parse_recovering(
        "$PROBLEM x\n$PK\nDO WHILE (I.LT.3)\nIF (X.GT.1) THEN\nY=\nW=2\nENDIF\nENDDO\nZ=1\n",
    );
    assert_eq!(
        code(&r, NodeKind::Pk),
        "DoWhile[If[Bogus Assignment]] Assignment"
    );
    assert_eq!(codes(&r), ["code/missing-value"]);
}

#[test]
fn an_unclosed_block_ends_with_the_code() {
    let r = Parser::parse_recovering("$PROBLEM x\n$PK\nIF (X.GT.1) THEN\nY=1\n$ERROR\nW=1\n");
    assert_eq!(code(&r, NodeKind::Pk), "If[Assignment]");
    assert_eq!(code(&r, NodeKind::ErrorBlock), "Assignment");
    assert_eq!(codes(&r), ["code/unterminated-block"]);
}

#[test]
fn a_terminator_of_an_enclosing_block_closes_the_inner_one() {
    // Both nestings, with the terminator written as one word and as two.
    for (outer, inner, end, shape) in [
        (
            "DO WHILE (I.LT.3)",
            "IF (X.GT.1) THEN",
            "ENDDO",
            "DoWhile[If[Assignment]]",
        ),
        (
            "DO WHILE (I.LT.3)",
            "IF (X.GT.1) THEN",
            "END DO",
            "DoWhile[If[Assignment]]",
        ),
        (
            "IF (X.GT.1) THEN",
            "DO WHILE (I.LT.3)",
            "ENDIF",
            "If[DoWhile[Assignment]]",
        ),
        (
            "IF (X.GT.1) THEN",
            "DO WHILE (I.LT.3)",
            "END IF",
            "If[DoWhile[Assignment]]",
        ),
    ] {
        let text = format!("$PROBLEM x\n$PK\n{outer}\n{inner}\nY=1\n{end}\nZ=1\n");
        let r = Parser::parse_recovering(&text);
        assert_eq!(
            code(&r, NodeKind::Pk),
            format!("{shape} Assignment"),
            "{text:?}"
        );
        assert_eq!(codes(&r), ["code/unexpected-terminator"], "{text:?}");
    }
}

#[test]
fn stray_text_and_unknown_records() {
    let r = Parser::parse_recovering("junk\n$PROBLEM x\n$FOO 1 2\n$\n$THETA 1\n");
    use NodeKind::*;
    assert_eq!(records(&r), [Bogus, Problem, UnknownRecord, Bogus, Theta]);
    assert_eq!(
        codes(&r),
        [
            "syntax/expected-record",
            "syntax/unread-record",
            "syntax/missing-record-name"
        ]
    );
    assert_eq!(r.diagnostics[1].severity(), Severity::Warning);
}
