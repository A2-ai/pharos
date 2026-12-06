//! Line breaks, column encodings and the shapes of locations.

use serde_json::json;

use super::*;

const URI: &str = "file:///nonmem-test/run1.ctl";

fn range_of(p: &PublishDiagnosticsParams) -> (u32, u32, u32, u32) {
    let syntax = |d: &&lsp_types::Diagnostic| matches!(&d.code, Some(lsp_types::NumberOrString::String(c)) if c.starts_with("syntax/") || c.starts_with("code/"));
    let r = p.diagnostics.iter().find(syntax).unwrap().range;
    (r.start.line, r.start.character, r.end.line, r.end.character)
}

#[test]
fn crlf_and_cr_only_texts_give_the_same_ranges_as_lf() {
    let lf = "$PROBLEM x\n$PK\nCL = THETA(1) +\n$THETA 1\n";
    let mut client = Client::start(plain());
    for (i, ending) in ["\n", "\r\n", "\r"].into_iter().enumerate() {
        let uri = format!("file:///nonmem-test/ending{i}.ctl");
        client.open(&uri, 1, &lf.replace('\n', ending));
        let p = client.publication(&uri);
        assert_eq!(codes(&p), ["syntax"], "{ending:?}");
        // At the end of `CL = THETA(1) +`, on the third line.
        assert_eq!(range_of(&p), (2, 15, 2, 15), "{ending:?}");
    }
    client.shutdown();
}

#[test]
fn columns_count_in_the_negotiated_encoding() {
    let text = "$PROBLEM é 🧪\n$PK\nCL = 1\nV = 🧪 + CL\n";
    for (offered, end) in [(json!(["utf-16"]), 6), (json!(["utf-8"]), 8)] {
        let caps = json!({ "general": { "positionEncodings": offered } });
        let mut client = Client::start(caps);
        client.open(URI, 1, text);
        let p = client.publication(URI);
        // The test tube is two UTF-16 units and four UTF-8 bytes.
        assert_eq!(range_of(&p), (3, 4, 3, end));
        client.shutdown();
    }
}

#[test]
fn a_column_past_the_end_of_a_line_clamps_to_it() {
    let mut client = Client::start(plain());
    // The last line has no line break, so the clamped offset is the end of `CL`.
    client.open(URI, 1, "$PROBLEM 🧪\n$PK\nCL = 1\nV = CL");
    let found = client
        .request("textDocument/definition", at(URI, 3, 999))
        .unwrap();
    assert_eq!(found[0]["range"]["start"], pos(2, 0));
    client.shutdown();
}

#[test]
fn definitions_are_locations_unless_the_client_takes_links() {
    let text = "$PROBLEM x\n$PK\nCL = THETA(1)\nV = CL * 2\n$THETA 1\n";
    let mut client = Client::start(plain());
    client.open(URI, 1, text);
    let found = client
        .request("textDocument/definition", at(URI, 3, 4))
        .unwrap();
    assert_eq!(
        found,
        json!([{ "uri": URI, "range": { "start": pos(2, 0), "end": pos(2, 2) } }])
    );
    client.shutdown();

    let caps = json!({ "textDocument": { "definition": { "linkSupport": true } } });
    let mut client = Client::start(caps);
    client.open(URI, 1, text);
    let found = client
        .request("textDocument/definition", at(URI, 3, 4))
        .unwrap();
    let link = &found[0];
    assert_eq!(link["targetUri"], URI);
    assert_eq!(link["targetSelectionRange"]["start"], pos(2, 0));
    assert!(link.get("uri").is_none());
    client.shutdown();
}
