//! Initialization, document sync, publication and failure containment.

use lsp_server::ErrorCode;
use serde_json::{Value, json};

use super::*;
use crate::Failpoints;

const URI: &str = "file:///nonmem-test/run1.ctl";
const MODEL: &str = "$PROBLEM x\n$PK\nCL = THETA(1)\nV = CL * 2\n$THETA 1\n";
const BROKEN: &str = "$PROBLEM x\n$PK\nCL = THETA(1) +\n$THETA 1\n";

#[test]
fn initialize_declares_what_the_server_offers() {
    let client = Client::start(plain());
    let caps = &client.initialized["capabilities"];
    assert_eq!(caps["positionEncoding"], "utf-16");
    let sync = &caps["textDocumentSync"];
    assert_eq!(sync["openClose"], true);
    assert_eq!(sync["change"], 1, "whole texts only");
    assert!(sync["save"].is_object());
    assert_eq!(
        caps["completionProvider"]["triggerCharacters"],
        json!(["$", "=", "(", ","])
    );
    assert_eq!(
        caps["signatureHelpProvider"]["triggerCharacters"],
        json!(["(", ","])
    );
    for provider in [
        "hoverProvider",
        "definitionProvider",
        "referencesProvider",
        "documentHighlightProvider",
        "documentSymbolProvider",
        "codeActionProvider",
        "renameProvider",
        "foldingRangeProvider",
        "selectionRangeProvider",
        "semanticTokensProvider",
        "inlayHintProvider",
        "documentLinkProvider",
    ] {
        assert!(!caps[provider].is_null(), "{provider}");
    }
    assert_eq!(caps["renameProvider"]["prepareProvider"], true);
    assert!(caps.get("experimental").is_none());
    let info = &client.initialized["serverInfo"];
    assert_eq!(info["name"], "nonmem-language-server");
    assert_eq!(info["version"], format!("0.1.0 ({})", crate::COMMIT));
    client.shutdown();

    let offered = json!({ "general": { "positionEncodings": ["utf-16", "utf-8"] } });
    let client = Client::start(offered);
    assert_eq!(
        client.initialized["capabilities"]["positionEncoding"],
        "utf-8"
    );
    client.shutdown();
}

#[test]
fn every_open_and_change_publishes_one_complete_set_with_its_version() {
    let mut client = Client::start(plain());
    client.open(URI, 1, BROKEN);
    client.change(URI, 2, MODEL);
    client.change(URI, 3, BROKEN);
    let published = client.publications(URI);
    let versions: Vec<_> = published.iter().map(|p| p.version).collect();
    assert_eq!(versions, [Some(1), Some(2), Some(3)]);
    assert_eq!(codes(&published[0]), ["syntax"]);
    assert!(
        codes(&published[1]).is_empty(),
        "a later set replaces the earlier one"
    );
    assert_eq!(codes(&published[2]), ["syntax"]);
    client.shutdown();
}

fn hover(client: &mut Client) -> Result<Value, lsp_server::ResponseError> {
    client.request("textDocument/hover", at(URI, 2, 0))
}

#[test]
fn a_version_that_does_not_increase_stops_requests_until_a_newer_text() {
    let mut client = Client::start(plain());
    client.open(URI, 5, MODEL);
    client.change(URI, 5, BROKEN);
    let p = &client.publications(URI)[1];
    assert_eq!(
        (codes(p), p.version),
        (vec!["sync/version".to_string()], Some(5))
    );
    let refused = hover(&mut client).unwrap_err();
    assert_eq!(refused.code, ErrorCode::ContentModified as i32);
    // A lower version still does not bring it back.
    client.change(URI, 4, MODEL);
    assert_eq!(codes(&client.publication(URI)), ["sync/version"]);
    assert!(hover(&mut client).is_err());
    client.change(URI, 6, BROKEN);
    let p = client.publication(URI);
    assert_eq!(
        (codes(&p), p.version),
        (vec!["syntax".to_string()], Some(6))
    );
    assert!(hover(&mut client).is_ok());
    client.shutdown();
}

#[test]
fn text_older_than_a_refused_change_is_not_taken() {
    let incremental = |client: &mut Client, version: i32| {
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": URI, "version": version },
                "contentChanges": [{ "range": { "start": pos(0, 0), "end": pos(0, 1) }, "text": "x" }],
            }),
        );
    };
    let mut client = Client::start(plain());
    client.open(URI, 1, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());
    incremental(&mut client, 10);
    assert_eq!(codes(&client.publication(URI)), ["sync/full"]);
    // Version 2 is newer than the text taken, but older than the change refused.
    client.change(URI, 2, BROKEN);
    assert_eq!(codes(&client.publication(URI)), ["sync/version"]);
    assert!(hover(&mut client).is_err());
    client.change(URI, 11, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());

    // The same holds after a duplicate open and after a text over the limit.
    client.open(URI, 20, MODEL);
    assert_eq!(codes(&client.publication(URI)), ["sync/duplicate-open"]);
    client.change(URI, 12, MODEL);
    assert_eq!(codes(&client.publication(URI)), ["sync/version"]);
    let huge = format!("$PROBLEM x\n;{}\n", "x".repeat(16 * 1024 * 1024));
    client.change(URI, 30, &huge);
    assert_eq!(codes(&client.publication(URI)), ["document/limit"]);
    client.change(URI, 21, MODEL);
    assert_eq!(codes(&client.publication(URI)), ["sync/version"]);
    client.change(URI, 31, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());
    assert!(hover(&mut client).is_ok());
    client.shutdown();
}

#[test]
fn incremental_changes_duplicate_opens_and_limits_are_refused() {
    let mut client = Client::start(plain());
    client.open(URI, 1, MODEL);
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": URI, "version": 2 },
            "contentChanges": [{ "range": { "start": pos(0, 0), "end": pos(0, 1) }, "text": "x" }],
        }),
    );
    let published = client.publications(URI);
    assert_eq!(codes(&published[1]), ["sync/full"]);
    assert!(hover(&mut client).is_err());
    client.change(URI, 3, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());

    client.open(URI, 4, MODEL);
    let p = client.publication(URI);
    assert_eq!(
        (codes(&p), p.version),
        (vec!["sync/duplicate-open".to_string()], Some(4))
    );
    assert!(hover(&mut client).is_err());
    client.change(URI, 5, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());

    let huge = format!("$PROBLEM x\n;{}\n", "x".repeat(16 * 1024 * 1024));
    client.change(URI, 6, &huge);
    assert_eq!(codes(&client.publication(URI)), ["document/limit"]);
    client.change(URI, 7, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());
    let big = "file:///nonmem-test/big.ctl";
    client.open(big, 1, &huge);
    assert_eq!(codes(&client.publication(big)), ["document/limit"]);
    let not_kept = client
        .request("textDocument/hover", at(big, 0, 0))
        .unwrap_err();
    assert_eq!(not_kept.code, ErrorCode::InvalidParams as i32);

    // 64 documents may be open, and the 65th is refused.
    for i in 1..64 {
        client.open(&format!("file:///nonmem-test/m{i}.ctl"), 1, MODEL);
    }
    let last = "file:///nonmem-test/m64.ctl";
    client.open(last, 1, MODEL);
    assert_eq!(codes(&client.publication(last)), ["document/limit"]);
    client.shutdown();
}

#[test]
fn closing_a_document_publishes_an_empty_set() {
    let mut client = Client::start(plain());
    client.open(URI, 1, BROKEN);
    client.close(URI);
    let published = client.publications(URI);
    assert_eq!(published.len(), 2);
    assert!(published[1].diagnostics.is_empty());
    assert_eq!(published[1].version, None);
    assert!(
        hover(&mut client).is_err(),
        "a closed document has no answers"
    );
    client.shutdown();
}

#[test]
fn cancellations_are_accepted() {
    let mut client = Client::start(plain());
    client.open(URI, 1, MODEL);
    client.notify("$/cancelRequest", json!({ "id": 1 }));
    assert!(hover(&mut client).is_ok());
    // Nothing is sent back for the cancellation itself.
    let messages = client.settle();
    assert!(
        messages
            .iter()
            .all(|m| matches!(m, Message::Notification(_)))
    );
    client.shutdown();
}

#[test]
fn a_failure_keeps_the_server_up_and_is_reported_once() {
    let options = Options {
        failpoints: Failpoints {
            analysis: Some("FAIL-IN-ANALYSIS"),
            request: Some("FAIL-IN-REQUEST"),
        },
        ..Options::default()
    };
    let mut client = Client::with(plain(), Value::Null, Arc::new(RealFileSystem), options);

    client.open(URI, 1, &format!("{MODEL}; FAIL-IN-ANALYSIS\n"));
    let p = client.publication(URI);
    assert_eq!(
        (codes(&p), p.version),
        (vec!["internal/panic".to_string()], Some(1))
    );
    assert_eq!(
        hover(&mut client).unwrap_err().code,
        ErrorCode::RequestFailed as i32
    );
    client.change(URI, 2, MODEL);
    assert!(codes(&client.publication(URI)).is_empty());
    assert!(hover(&mut client).is_ok());

    let other = "file:///nonmem-test/other.ctl";
    client.open(other, 1, &format!("{BROKEN}; FAIL-IN-REQUEST\n"));
    assert_eq!(codes(&client.publication(other)), ["syntax"]);
    let failed = client
        .request("textDocument/hover", at(other, 2, 0))
        .unwrap_err();
    assert_eq!(failed.code, ErrorCode::InternalError as i32);
    let published = client.publications(other);
    assert_eq!(published.len(), 1);
    assert_eq!(codes(&published[0]), ["syntax", "internal/panic"]);
    // Failing again on the same revision is not reported again.
    assert!(
        client
            .request("textDocument/hover", at(other, 2, 0))
            .is_err()
    );
    assert!(client.publications(other).is_empty());
    // The first document still works.
    assert!(hover(&mut client).is_ok());
    client.shutdown();
}
