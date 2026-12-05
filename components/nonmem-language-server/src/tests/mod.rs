//! Protocol tests: a client drives the whole server through an in-memory connection.

mod data;
mod fake;
mod lifecycle;
mod positions;

use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use lsp_server::{Connection, Message, Notification, Request, RequestId, ResponseError};
use lsp_types::PublishDiagnosticsParams;
use serde_json::{Value, json};

use crate::{FileSystem, Options, RealFileSystem};

/// How long a test waits for a message before it fails.
const PATIENCE: Duration = Duration::from_secs(10);

/// A client of a server running on another thread.
pub(crate) struct Client {
    connection: Connection,
    server: Option<JoinHandle<anyhow::Result<()>>>,
    next_id: i32,
    /// Messages read while waiting for another one.
    queue: VecDeque<Message>,
    /// What the server answered to `initialize`.
    pub initialized: Value,
}

/// Client capabilities with nothing optional.
pub(crate) fn plain() -> Value {
    json!({})
}

impl Client {
    pub fn start(capabilities: Value) -> Client {
        Client::with(
            capabilities,
            Value::Null,
            Arc::new(RealFileSystem),
            Options::default(),
        )
    }

    pub fn with(
        capabilities: Value,
        initialization_options: Value,
        fs: Arc<dyn FileSystem>,
        options: Options,
    ) -> Client {
        let mut client = Client::begin(capabilities, initialization_options, fs, options);
        client.notify("initialized", json!({}));
        client
    }

    /// A client that has had its answer to `initialize` and not yet sent `initialized`.
    pub fn begin(
        capabilities: Value,
        initialization_options: Value,
        fs: Arc<dyn FileSystem>,
        options: Options,
    ) -> Client {
        let (server_side, connection) = Connection::memory();
        let server = std::thread::spawn(move || crate::run(server_side, fs, options));
        let mut client = Client {
            connection,
            server: Some(server),
            next_id: 0,
            queue: VecDeque::new(),
            initialized: Value::Null,
        };
        let mut params = json!({ "capabilities": capabilities, "processId": null });
        if !initialization_options.is_null() {
            params["initializationOptions"] = initialization_options;
        }
        client.initialized = client
            .request("initialize", params)
            .expect("initialize succeeds");
        client
    }

    fn recv(&mut self) -> Message {
        self.connection
            .receiver
            .recv_timeout(PATIENCE)
            .expect("the server sends a message in time")
    }

    /// Send a request and wait for its answer. Other messages are kept for later.
    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, ResponseError> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.connection
            .sender
            .send(Request::new(id.clone(), method.into(), params).into())
            .unwrap();
        loop {
            match self.recv() {
                Message::Response(r) if r.id == id => return r.response_result,
                other => self.queue.push_back(other),
            }
        }
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.connection
            .sender
            .send(Notification::new(method.into(), params).into())
            .unwrap();
    }

    pub fn open(&mut self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri, "languageId": "nonmem", "version": version, "text": text } }),
        );
    }

    pub fn change(&mut self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }),
        );
    }

    pub fn close(&mut self, uri: &str) {
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
    }

    /// The next diagnostics published for `uri`. Other messages are kept for later.
    pub fn publication(&mut self, uri: &str) -> PublishDiagnosticsParams {
        if let Some(i) = self
            .queue
            .iter()
            .position(|m| publication_for(m, uri).is_some())
        {
            let m = self.queue.remove(i).unwrap();
            return publication_for(&m, uri).unwrap();
        }
        loop {
            let m = self.recv();
            match publication_for(&m, uri) {
                Some(p) => return p,
                None => self.queue.push_back(m),
            }
        }
    }

    /// Every message the server sent before it read the messages sent so far, with those
    /// already kept. A request it does not know is the marker: it is answered in order.
    pub fn settle(&mut self) -> Vec<Message> {
        let _ = self.request("test/marker", Value::Null);
        self.queue.drain(..).collect()
    }

    /// The diagnostics published for `uri` by the time the server read the messages sent so far.
    pub fn publications(&mut self, uri: &str) -> Vec<PublishDiagnosticsParams> {
        let messages = self.settle();
        messages
            .iter()
            .filter_map(|m| publication_for(m, uri))
            .collect()
    }

    /// The requests the server sent the client, by the time it read the messages sent so far.
    pub fn server_requests(&mut self) -> Vec<Request> {
        let messages = self.settle();
        messages
            .into_iter()
            .filter_map(|m| match m {
                Message::Request(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    /// Shut the server down as a client would, and check that it ended well.
    pub fn shutdown(mut self) {
        self.request("shutdown", Value::Null)
            .expect("shutdown succeeds");
        self.notify("exit", Value::Null);
        let server = self.server.take().unwrap();
        server
            .join()
            .expect("the server thread ends")
            .expect("the server ends well");
    }
}

fn publication_for(m: &Message, uri: &str) -> Option<PublishDiagnosticsParams> {
    match m {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            let p: PublishDiagnosticsParams = serde_json::from_value(n.params.clone()).ok()?;
            (p.uri.as_str() == uri).then_some(p)
        }
        _ => None,
    }
}

/// The codes of a publication that these tests are about: the server's own, data files,
/// and syntax, with any `syntax/*` code counted as `syntax`. Other findings of the
/// analysis are left out, so the tests hold whatever else it checks.
pub(crate) fn codes(p: &PublishDiagnosticsParams) -> Vec<String> {
    p.diagnostics
        .iter()
        .filter_map(|d| match &d.code {
            Some(lsp_types::NumberOrString::String(s)) => family(s),
            _ => None,
        })
        .collect()
}

fn family(code: &str) -> Option<String> {
    // The parser's families: the structure of records, and abbreviated code.
    if code.starts_with("syntax/") || code.starts_with("code/") {
        return Some("syntax".into());
    }
    ["sync/", "document/", "internal/", "data/"]
        .iter()
        .any(|f| code.starts_with(f))
        .then(|| code.to_string())
}

/// A position as JSON.
pub(crate) fn pos(line: u32, character: u32) -> Value {
    json!({ "line": line, "character": character })
}

/// Parameters for a request at a position.
pub(crate) fn at(uri: &str, line: u32, character: u32) -> Value {
    json!({ "textDocument": { "uri": uri }, "position": pos(line, character) })
}
