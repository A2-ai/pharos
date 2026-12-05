//! Pins what strict parsing does with damaged input.
//!
//! Every fixture is damaged in many small ways (see [`crate::test_support::mutations`]).
//! For each input the strict result is recorded: the tree, or the parse error with its
//! span; then, for a tree, the lowering diagnostics with their spans. The results are
//! folded into one digest per fixture and kind of damage, and the digests are a snapshot.
//!
//! A change to the parser that is meant to leave strict parsing alone (error recovery,
//! typed errors, a syntax API) must leave this snapshot unchanged. A change that is meant
//! to alter strict parsing updates it, and says why.

use crate::lower::Lowerer;
use crate::parser::Parser;
use crate::test_support::{Fnv, mutations};

/// The strict outcome of one input, as text.
fn outcome(input: &str) -> String {
    match Parser::new(input).parse() {
        Err(d) => format!("parse error {:?} {}", d.span, d.kind),
        Ok((cst, tokens, _)) => {
            let (_, diagnostics) = Lowerer::new(&tokens).lower(&cst);
            let mut s = cst.debug_tree(&tokens);
            for d in diagnostics {
                s.push_str(&format!("\nlowering {:?} {}", d.span, d.kind));
                for n in d.notes {
                    s.push_str(&format!("\n  note {:?} {}", n.span, n.message));
                }
            }
            s
        }
    }
}

#[test]
fn strict_results_over_damaged_fixtures() {
    let mut report = String::new();
    for m in mutations() {
        let mut digest = Fnv::new();
        let mut errors = 0;
        for input in &m.inputs {
            let o = outcome(input);
            if o.starts_with("parse error") || o.contains("\nlowering ") {
                errors += 1;
            }
            digest.write(o.as_bytes());
        }
        report.push_str(&format!(
            "{} | {} | {} inputs, {} with errors | {:016x}\n",
            m.fixture,
            m.kind,
            m.inputs.len(),
            errors,
            digest.finish()
        ));
    }
    insta::assert_snapshot!(report);
}
