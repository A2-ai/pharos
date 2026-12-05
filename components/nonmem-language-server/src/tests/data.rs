//! Data files: reading, waiting, watching, and answers that come too late.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fake::FakeFs;
use super::*;
use crate::convert::file_uri;

// Absolute paths on the system the tests run on, with the URI and watcher pattern a client
// would use for them.
#[cfg(not(windows))]
mod paths {
    pub const DOC: &str = "/models/run1.ctl";
    pub const DOC_URI: &str = "file:///models/run1.ctl";
    pub const DATA: &str = "/models/data.csv";
    pub const DATA_GLOB: &str = "/models/data.csv";
    pub const OTHER: &str = "/models/other.csv";
}
#[cfg(windows)]
mod paths {
    pub const DOC: &str = r"C:\models\run1.ctl";
    pub const DOC_URI: &str = "file:///C:/models/run1.ctl";
    pub const DATA: &str = r"C:\models\data.csv";
    pub const DATA_GLOB: &str = "C:/models/data.csv";
    pub const OTHER: &str = r"C:\models\other.csv";
}
use paths::*;
const GOOD: &str = "ID,TIME,DV\n1,0,0\n1,1,3.2\n";

/// A control stream that reads `path`.
fn model(path: &str) -> String {
    format!("$PROBLEM x\n$INPUT ID TIME DV\n$DATA {path} IGNORE=@\n$PK\nCL = THETA(1)\n$THETA 1\n")
}

fn data_codes(p: &PublishDiagnosticsParams) -> Vec<String> {
    codes(p)
        .into_iter()
        .filter(|c| c.starts_with("data/"))
        .collect()
}

fn options(wait_ms: u64) -> Options {
    Options {
        data_wait: Duration::from_millis(wait_ms),
        ..Options::default()
    }
}

fn polling(ms: u64) -> Value {
    json!({ "nonmem": { "dataPollIntervalMs": ms } })
}

/// A client of a server over the fake file system, with the document saved.
fn fake_client(fs: &Arc<FakeFs>, poll_ms: u64, wait_ms: u64, capabilities: Value) -> Client {
    fs.write(DOC, "saved");
    Client::with(capabilities, polling(poll_ms), fs.clone(), options(wait_ms))
}

/// A saved control stream in a new directory, with its URI.
fn saved_document(dir: &Path) -> String {
    let doc = dir.join("run1.ctl");
    std::fs::write(&doc, "saved").unwrap();
    file_uri(&doc).unwrap().as_str().to_string()
}

#[test]
fn missing_files_directories_pipes_and_unreadable_files_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let uri = saved_document(dir.path());
    std::fs::create_dir(dir.path().join("folder.csv")).unwrap();
    let locked = dir.path().join("locked.csv");
    std::fs::write(&locked, GOOD).unwrap();
    let mut client = Client::with(plain(), polling(0), Arc::new(RealFileSystem), options(5000));
    let mut version = 0;
    let mut check = |client: &mut Client, path: &str, expected: &[&str]| {
        version += 1;
        if version == 1 {
            client.open(&uri, version, &model(path));
        } else {
            client.change(&uri, version, &model(path));
        }
        let p = client.publication(&uri);
        assert_eq!(
            (data_codes(&p), p.version),
            (to_strings(expected), Some(version)),
            "{path}"
        );
    };
    check(&mut client, "missing.csv", &["data/missing-file"]);
    check(&mut client, "folder.csv", &["data/not-a-file"]);
    check(&mut client, "locked.csv", &[]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fifo = dir.path().join("pipe.csv");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // A pipe with no writer would hold the server if it were opened.
        check(&mut client, "pipe.csv", &["data/not-a-file"]);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // An account that may read anything (root) reads it anyway.
        let expected: &[&str] = if std::fs::File::open(&locked).is_ok() {
            &[]
        } else {
            &["data/unreadable"]
        };
        check(&mut client, "locked.csv", expected);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    client.shutdown();
}

fn to_strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_save_reads_the_data_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let uri = saved_document(dir.path());
    let mut client = Client::with(plain(), polling(0), Arc::new(RealFileSystem), options(5000));
    client.open(&uri, 1, &model("data.csv"));
    assert_eq!(data_codes(&client.publication(&uri)), ["data/missing-file"]);
    std::fs::write(dir.path().join("data.csv"), GOOD).unwrap();
    // With polling off, nothing notices the new file until the save.
    assert!(client.publications(&uri).is_empty());
    client.notify(
        "textDocument/didSave",
        json!({ "textDocument": { "uri": uri } }),
    );
    let p = client.publication(&uri);
    assert_eq!((data_codes(&p), p.version), (vec![], Some(1)));
    client.shutdown();
}

#[test]
fn polling_notices_a_changed_data_file() {
    let dir = tempfile::tempdir().unwrap();
    let uri = saved_document(dir.path());
    let mut client = Client::with(
        plain(),
        polling(20),
        Arc::new(RealFileSystem),
        options(5000),
    );
    client.open(&uri, 1, &model("data.csv"));
    assert_eq!(data_codes(&client.publication(&uri)), ["data/missing-file"]);
    std::fs::write(dir.path().join("data.csv"), GOOD).unwrap();
    let p = client.publication(&uri);
    assert_eq!((data_codes(&p), p.version), (vec![], Some(1)));
    client.shutdown();
}

fn watching() -> Value {
    json!({ "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } } })
}

#[test]
fn watchers_are_registered_for_the_data_files_after_initialized() {
    let fs = FakeFs::new();
    fs.write(DOC, "saved");
    let mut client = Client::begin(watching(), polling(0), fs.clone(), options(1000));
    client.open(DOC_URI, 1, &model("data.csv"));
    assert!(
        client.server_requests().is_empty(),
        "nothing before initialized"
    );
    client.notify("initialized", json!({}));
    let requests = client.server_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "client/registerCapability");
    let registration = &requests[0].params["registrations"][0];
    assert_eq!(registration["method"], "workspace/didChangeWatchedFiles");
    assert_eq!(
        registration["registerOptions"]["watchers"],
        json!([{ "globPattern": DATA_GLOB }])
    );
    // Closing the document leaves nothing to watch.
    client.close(DOC_URI);
    let requests = client.server_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "client/unregisterCapability");
    client.shutdown();

    // A client that cannot register watchers is sent nothing.
    let mut client = fake_client(&fs, 0, 1000, plain());
    client.open(DOC_URI, 1, &model("data.csv"));
    assert!(client.server_requests().is_empty());
    client.shutdown();
}

#[test]
fn a_watched_file_event_reads_that_data_file_again() {
    let fs = FakeFs::new();
    let mut client = fake_client(&fs, 0, 1000, watching());
    client.open(DOC_URI, 1, &model("data.csv"));
    assert_eq!(
        data_codes(&client.publication(DOC_URI)),
        ["data/missing-file"]
    );
    assert_eq!(fs.reads_begun(DATA), 1);
    fs.write(DATA, GOOD);
    let event = |path: &str| {
        let uri = file_uri(Path::new(path)).unwrap();
        json!({ "changes": [{ "uri": uri.as_str(), "type": 1 }] })
    };
    // An event for another file is ignored.
    client.notify("workspace/didChangeWatchedFiles", event(OTHER));
    assert!(client.publications(DOC_URI).is_empty());
    assert_eq!(fs.reads_begun(DATA), 1);
    client.notify("workspace/didChangeWatchedFiles", event(DATA));
    let p = client.publication(DOC_URI);
    assert_eq!((data_codes(&p), p.version), (vec![], Some(1)));
    assert_eq!(fs.reads_begun(DATA), 2);
    client.shutdown();
}

#[test]
fn a_slow_file_system_gives_pending_first_and_the_findings_later() {
    let fs = FakeFs::new();
    fs.hold(DATA);
    let mut client = fake_client(&fs, 0, 50, plain());
    client.open(DOC_URI, 1, &model("data.csv"));
    let p = client.publication(DOC_URI);
    assert_eq!(
        (data_codes(&p), p.version),
        (to_strings(&["data/pending"]), Some(1))
    );
    // Requests are answered while the read is held.
    assert!(
        client
            .request("textDocument/hover", at(DOC_URI, 4, 0))
            .is_ok()
    );
    fs.release(DATA);
    let p = client.publication(DOC_URI);
    assert_eq!(
        (data_codes(&p), p.version),
        (to_strings(&["data/missing-file"]), Some(1))
    );
    client.shutdown();
}

#[test]
fn input_completion_offers_the_data_header_without_changing_diagnostics() {
    let fs = FakeFs::new();
    fs.write(DATA, GOOD);
    let mut client = fake_client(&fs, 0, 1000, plain());
    client.open(DOC_URI, 1, "$PROBLEM x\n$INPUT \n$DATA data.csv IGNORE=@\n");
    assert!(codes(&client.publication(DOC_URI)).is_empty());
    let items = client
        .request("textDocument/completion", at(DOC_URI, 1, 7))
        .unwrap();
    let labels: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap().to_string())
        .collect();
    for column in ["ID", "TIME", "DV"] {
        assert!(labels.iter().any(|l| l == column), "{column} in {labels:?}");
    }
    client.shutdown();
}

#[test]
fn data_ranges_count_in_the_negotiated_encoding() {
    let fs = FakeFs::new();
    for (offered, end) in [("utf-16", 14), ("utf-8", 17)] {
        let caps = json!({ "general": { "positionEncodings": [offered] } });
        let mut client = fake_client(&fs, 0, 1000, caps);
        client.open(DOC_URI, 1, &model("dä🧪.csv"));
        let p = client.publication(DOC_URI);
        assert_eq!(data_codes(&p), ["data/missing-file"]);
        let d = p
            .diagnostics
            .iter()
            .find(|d| {
                d.code
                    == Some(lsp_types::NumberOrString::String(
                        "data/missing-file".into(),
                    ))
            })
            .unwrap();
        assert_eq!((d.range.start.line, d.range.start.character), (2, 6));
        assert_eq!(
            (d.range.end.line, d.range.end.character),
            (2, end),
            "{offered}"
        );
        client.shutdown();
    }
}

#[test]
fn an_answer_for_a_closed_and_reopened_document_is_dropped() {
    let fs = FakeFs::new();
    fs.hold(DATA);
    let mut client = fake_client(&fs, 0, 50, plain());
    client.open(DOC_URI, 1, &model("data.csv"));
    assert_eq!(data_codes(&client.publication(DOC_URI)), ["data/pending"]);
    fs.wait_for_reads(DATA, 1);
    client.close(DOC_URI);
    assert!(client.publication(DOC_URI).diagnostics.is_empty());
    // The held read saw no file. The file is there for the reopened document.
    fs.write(DATA, GOOD);
    client.open(DOC_URI, 1, &model("data.csv"));
    assert_eq!(data_codes(&client.publication(DOC_URI)), ["data/pending"]);
    fs.release(DATA);
    let p = client.publication(DOC_URI);
    assert_eq!((data_codes(&p), p.version), (vec![], Some(1)));
    client.shutdown();
}

#[test]
fn a_poll_answer_older_than_a_save_is_dropped() {
    let fs = FakeFs::new();
    let mut client = fake_client(&fs, 20, 100, plain());
    client.open(DOC_URI, 1, &model("data.csv"));
    assert_eq!(
        data_codes(&client.publication(DOC_URI)),
        ["data/missing-file"]
    );
    // A poll notices the new file and begins a read, which is held.
    fs.hold(DATA);
    fs.write(DATA, GOOD);
    fs.wait_for_reads(DATA, 2);
    // Then the file becomes unreadable and the document is saved: the save's read is the
    // latest, within the same version.
    fs.fail(DATA, "permission denied");
    client.notify(
        "textDocument/didSave",
        json!({ "textDocument": { "uri": DOC_URI } }),
    );
    assert!(client.publications(DOC_URI).is_empty());
    fs.release(DATA);
    let p = client.publication(DOC_URI);
    assert_eq!(
        (data_codes(&p), p.version),
        (to_strings(&["data/unreadable"]), Some(1))
    );
    client.shutdown();
}

#[test]
fn a_slow_answer_for_an_older_version_never_follows_a_newer_one() {
    let fs = FakeFs::new();
    fs.hold(DATA);
    let mut client = fake_client(&fs, 0, 50, plain());
    client.open(DOC_URI, 1, &model("data.csv"));
    assert_eq!(data_codes(&client.publication(DOC_URI)), ["data/pending"]);
    fs.wait_for_reads(DATA, 1);
    client.change(DOC_URI, 2, &model("data.csv"));
    let p = client.publication(DOC_URI);
    assert_eq!(
        (data_codes(&p), p.version),
        (to_strings(&["data/pending"]), Some(2))
    );
    fs.write(DATA, GOOD);
    fs.release(DATA);
    // The held read for version 1 saw no file; its answer is dropped.
    let p = client.publication(DOC_URI);
    assert_eq!((data_codes(&p), p.version), (vec![], Some(2)));
    client.shutdown();
}
