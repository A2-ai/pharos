//! Every feature of this module, at sampled offsets of every fixture, stays in bounds and
//! never panics.

use std::ops::Range;

use crate::Analysis;
use crate::ide::outline::OutlineItem;
use crate::ide::{folding, hints, links, navigation, outline, tokens};

fn fixtures() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pattern in ["test_data/*.ctl", "../nonmem-parser/test_data/*.mod"] {
        for path in glob::glob(pattern).unwrap() {
            let path = path.unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            out.push((path.display().to_string(), text));
        }
    }
    assert!(out.len() >= 8, "{out:?}");
    out
}

/// Offsets every few characters, the ends of the text and one past it.
fn offsets(text: &str) -> Vec<usize> {
    let mut out: Vec<usize> = text.char_indices().map(|(i, _)| i).step_by(3).collect();
    out.extend([text.len(), text.len() + 1]);
    out
}

fn check(name: &str, a: &Analysis, r: &Range<usize>) {
    let text = a.text();
    assert!(
        r.start <= r.end
            && r.end <= text.len()
            && text.is_char_boundary(r.start)
            && text.is_char_boundary(r.end),
        "{name}: {r:?}"
    );
}

#[test]
fn every_feature_on_every_fixture_stays_in_bounds() {
    for (name, original) in fixtures() {
        // Each fixture as written, with CRLF line breaks, and with its last line cut.
        let cut = original.trim_end().rfind('\n').unwrap_or(0);
        for text in [
            original.clone(),
            original.replace('\n', "\r\n"),
            original[..cut].to_string(),
        ] {
            let a = Analysis::new(&text);
            for offset in offsets(a.text()) {
                for r in navigation::definition(&a, offset) {
                    check(&name, &a, &r);
                }
                for r in navigation::references(&a, offset, true) {
                    check(&name, &a, &r);
                }
                for h in navigation::highlights(&a, offset) {
                    check(&name, &a, &h.range);
                }
                if let Ok(r) = navigation::prepare_rename(&a, offset) {
                    check(&name, &a, &r);
                }
                if let Ok(edits) = navigation::rename(&a, offset, "RENAMED") {
                    for e in edits {
                        check(&name, &a, &e.range);
                    }
                }
                let grown = folding::selection_ranges(&a, offset);
                for r in &grown {
                    check(&name, &a, r);
                }
                for w in grown.windows(2) {
                    assert!(w[1].start <= w[0].start && w[0].end <= w[1].end, "{name}");
                }
                for h in hints::inlay_hints(&a, offset..offset + 40) {
                    check(&name, &a, &(h.offset..h.offset));
                }
            }
            whole_document(&name, &a);
        }
    }
}

/// The features that answer for the whole text.
fn whole_document(name: &str, a: &Analysis) {
    let text = a.text();
    fn items(name: &str, a: &Analysis, list: &[OutlineItem]) {
        for i in list {
            check(name, a, &i.range);
            check(name, a, &i.selection);
            assert!(
                i.range.start <= i.selection.start && i.selection.end <= i.range.end,
                "{name}: {i:?}"
            );
            items(name, a, &i.children);
        }
    }
    items(name, a, &outline::outline(a));
    for f in folding::folding(a) {
        check(name, a, &f.range);
        assert!(text[f.range].contains('\n'), "{name}");
    }
    let toks = tokens::semantic_tokens(a);
    for t in &toks {
        check(name, a, &t.range);
        assert!(
            !t.range.is_empty() && !text[t.range.clone()].contains('\n'),
            "{name}"
        );
        assert!((t.token_type as usize) < tokens::TOKEN_TYPES.len());
        assert!(t.modifiers < 1 << tokens::TOKEN_MODIFIERS.len());
    }
    for w in toks.windows(2) {
        assert!(w[0].range.end <= w[1].range.start, "{name}");
    }
    for h in hints::inlay_hints(a, 0..text.len()) {
        check(name, a, &(h.offset..h.offset));
    }
    for l in links::links(a) {
        check(name, a, &l.range);
        assert_eq!(text[l.range], l.path, "{name}");
    }
}
