//! The release binary over standard input and output.

use std::io::BufReader;
use std::process::{Command, Stdio};

use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::json;

const BINARY: &str = env!("CARGO_BIN_EXE_nonmem-language-server");

#[test]
fn version_names_the_crate_version_and_commit() {
    let out = Command::new(BINARY).arg("--version").output().unwrap();
    assert!(out.status.success());
    let printed = String::from_utf8(out.stdout).unwrap();
    let commit = nonmem_language_server::COMMIT;
    assert_eq!(
        printed,
        format!("nonmem-language-server 0.1.0 ({commit})\n")
    );
    assert!(
        commit == "unknown" || commit.chars().all(|c| c.is_ascii_hexdigit()),
        "{commit}"
    );
    let help = Command::new(BINARY).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("Usage"));
    let wrong = Command::new(BINARY).arg("--nonsense").output().unwrap();
    assert_eq!(wrong.status.code(), Some(2));
}

#[test]
fn a_session_over_stdio_agrees_with_the_version_and_publishes() {
    let version = Command::new(BINARY).arg("--version").output().unwrap();
    let version = String::from_utf8(version.stdout).unwrap();
    let mut server = Command::new(BINARY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    let mut output = BufReader::new(server.stdout.take().unwrap());
    let mut send = |m: Message| m.write(&mut input).unwrap();
    let mut read = || Message::read(&mut output).unwrap().expect("a message");

    send(
        Request::new(
            RequestId::from(1),
            "initialize".into(),
            json!({ "capabilities": {} }),
        )
        .into(),
    );
    let Message::Response(initialized) = read() else {
        panic!("expected the answer to initialize");
    };
    let info = initialized.response_result.unwrap()["serverInfo"].clone();
    assert_eq!(
        format!(
            "{} {}\n",
            info["name"].as_str().unwrap(),
            info["version"].as_str().unwrap()
        ),
        version
    );
    send(Notification::new("initialized".into(), json!({})).into());
    let uri = "file:///nonmem-test/run1.ctl";
    send(
        Notification::new(
            "textDocument/didOpen".into(),
            json!({ "textDocument": {
                "uri": uri, "languageId": "nonmem", "version": 1,
                "text": "$PROBLEM x\n$PK\nCL = THETA(1) +\n$THETA 1\n",
            } }),
        )
        .into(),
    );
    let Message::Notification(published) = read() else {
        panic!("expected diagnostics");
    };
    assert_eq!(published.method, "textDocument/publishDiagnostics");
    assert_eq!(published.params["uri"], uri);
    assert_eq!(published.params["version"], 1);
    assert!(
        !published.params["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    send(Request::new(RequestId::from(2), "shutdown".into(), json!(null)).into());
    let Message::Response(shut) = read() else {
        panic!("expected the answer to shutdown");
    };
    assert!(shut.response_result.is_ok());
    send(Notification::new("exit".into(), json!(null)).into());
    drop(input);
    assert!(server.wait().unwrap().success());
}
