//! The server's loop: it reads client messages, keeps the documents, and publishes.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types as lsp;
use lsp_types::Uri;
use lsp_types::notification::Notification as _;
use nonmem_analysis::Analysis;
use serde::de::DeserializeOwned;

use crate::caps::Negotiated;
use crate::handlers::{self, Context, notifications};
use crate::state::{Failure, State, SyncProblem};
use crate::{FileSystem, Options, convert};

/// The code of the diagnostic that reports a failure of the server.
const PANIC_CODE: &str = "internal/panic";

/// The server between `initialize` and `exit`.
pub(crate) struct Server {
    connection: Connection,
    pub state: State,
    _fs: Arc<dyn FileSystem>,
    #[cfg(test)]
    failpoints: crate::Failpoints,
}

impl Server {
    pub fn new(
        connection: Connection,
        fs: Arc<dyn FileSystem>,
        #[cfg_attr(not(test), allow(unused_variables))] options: Options,
        negotiated: Negotiated,
    ) -> Server {
        Server {
            connection,
            state: State::new(negotiated.encoding, negotiated.client),
            _fs: fs,
            #[cfg(test)]
            failpoints: options.failpoints,
        }
    }

    /// Serve until the client exits or goes away.
    pub fn run(mut self) -> anyhow::Result<()> {
        while let Ok(message) = self.connection.receiver.recv() {
            if self.on_message(message)? {
                break;
            }
        }
        log::info!("exiting");
        Ok(())
    }

    /// Handle one client message. True when the server should exit.
    fn on_message(&mut self, message: Message) -> anyhow::Result<bool> {
        match message {
            Message::Request(req) => {
                if self.connection.handle_shutdown(&req)? {
                    return Ok(true);
                }
                self.on_request(req);
            }
            Message::Notification(n) => {
                if n.method == lsp::notification::Exit::METHOD {
                    return Ok(true);
                }
                self.on_notification(n);
            }
            Message::Response(r) => {
                if let Err(error) = r.response_result {
                    log::warn!("the client refused request {}: {}", r.id, error.message);
                }
            }
        }
        Ok(false)
    }

    fn on_request(&mut self, req: Request) {
        let id = req.id.clone();
        let method = req.method.clone();
        let uri = handlers::document_of(&req);
        let cx = Context {
            state: &self.state,
            #[cfg(test)]
            failpoints: &self.failpoints,
        };
        // One containment point per request: a bug answering one request fails that request,
        // and the server goes on.
        match catch_unwind(AssertUnwindSafe(|| handlers::dispatch(&cx, req))) {
            Ok(response) => self.send(response.into()),
            Err(panic) => {
                log::error!("answering {method} failed: {}", panic_message(&*panic));
                let message = format!("the server failed while answering {method}");
                self.send(Response::new_err(id, ErrorCode::InternalError as i32, message).into());
                self.report_failure(uri, Failure::Request);
            }
        }
    }

    /// Report a failure on a document's diagnostics, once per revision.
    fn report_failure(&mut self, uri: Option<Uri>, failure: Failure) {
        let Some(uri) = uri else { return };
        let Some(doc) = self.state.documents.get_mut(&uri) else {
            return;
        };
        if doc.failure.is_none() {
            doc.failure = Some(failure);
            self.publish(&uri);
        }
    }

    fn on_notification(&mut self, n: Notification) {
        use lsp::notification::*;
        match n.method.as_str() {
            DidOpenTextDocument::METHOD => self.with(n, notifications::did_open),
            DidChangeTextDocument::METHOD => self.with(n, notifications::did_change),
            DidCloseTextDocument::METHOD => self.with(n, notifications::did_close),
            // Requests are answered in the order they come, so by the time a cancellation is
            // read its request has been answered. There is nothing to stop.
            Cancel::METHOD => {}
            Initialized::METHOD => {}
            method => log::debug!("ignoring {method}"),
        }
    }

    fn with<P: DeserializeOwned>(&mut self, n: Notification, handler: fn(&mut Server, P)) {
        match serde_json::from_value(n.params) {
            Ok(params) => handler(self, params),
            Err(e) => log::warn!("ignoring {} with parameters that do not fit: {e}", n.method),
        }
    }

    pub fn send(&self, message: Message) {
        if self.connection.sender.send(message).is_err() {
            log::warn!("the client is gone; a message was not sent");
        }
    }

    /// Analyse a text, containing any failure. `None` when the analysis failed.
    fn analyse(&self, text: &str) -> Option<Analysis> {
        #[cfg(test)]
        let failpoint = self.failpoints.analysis;
        let result = catch_unwind(AssertUnwindSafe(|| {
            #[cfg(test)]
            if failpoint.is_some_and(|marker| text.contains(marker)) {
                panic!("analysis failpoint");
            }
            Analysis::new(text)
        }));
        match result {
            Ok(analysis) => Some(analysis),
            Err(panic) => {
                log::error!("analysing a text failed: {}", panic_message(&*panic));
                None
            }
        }
    }

    /// Take a new whole text for an open document, and publish it.
    pub fn take_text(&mut self, uri: &Uri, version: i32, text: &str) {
        let analysis = self.analyse(text);
        let Some(doc) = self.state.documents.get_mut(uri) else {
            return;
        };
        log::debug!(
            "analysed {} version {version} (open {})",
            uri.as_str(),
            doc.open_generation
        );
        doc.version = version;
        doc.out_of_sync = None;
        doc.failure = analysis.is_none().then_some(Failure::Analysis);
        doc.analysis = analysis;
        self.publish(uri);
    }

    /// Publish the complete set of diagnostics of an open document, with its version.
    pub fn publish(&mut self, uri: &Uri) {
        let encoding = self.state.encoding;
        let related = self.state.client.related_information;
        let Some(doc) = self.state.documents.get_mut(uri) else {
            return;
        };
        if let Some(problem) = doc.out_of_sync {
            let diagnostic = sync_diagnostic(problem.problem);
            self.send_diagnostics(uri.clone(), vec![diagnostic], Some(problem.version));
            return;
        }
        let mut diagnostics = Vec::new();
        if let Some(a) = &doc.analysis {
            // One containment point per analysis: the diagnostics are where every check
            // runs.
            let computed = catch_unwind(AssertUnwindSafe(|| {
                nonmem_analysis::diagnostics::diagnostics(a)
                    .iter()
                    .map(|d| convert::diagnostic(a, encoding, uri, related, d))
                    .collect::<Vec<_>>()
            }));
            match computed {
                Ok(computed) => diagnostics = computed,
                Err(panic) => {
                    log::error!("checking a text failed: {}", panic_message(&*panic));
                    doc.failure.get_or_insert(Failure::Diagnostics);
                }
            }
        }
        if let Some(failure) = doc.failure {
            diagnostics.push(failure_diagnostic(failure));
        }
        let version = doc.version;
        self.send_diagnostics(uri.clone(), diagnostics, Some(version));
    }

    /// Publish a sync problem for a document the server does not keep.
    pub fn publish_problem(&self, uri: &Uri, problem: SyncProblem, version: i32) {
        self.send_diagnostics(uri.clone(), vec![sync_diagnostic(problem)], Some(version));
    }

    pub fn send_diagnostics(
        &self,
        uri: Uri,
        diagnostics: Vec<lsp::Diagnostic>,
        version: Option<i32>,
    ) {
        let params = lsp::PublishDiagnosticsParams {
            uri,
            diagnostics,
            version,
        };
        self.send(
            Notification::new(lsp::notification::PublishDiagnostics::METHOD.into(), params).into(),
        );
    }
}

fn sync_diagnostic(problem: SyncProblem) -> lsp::Diagnostic {
    convert::document_diagnostic(
        problem.code(),
        lsp::DiagnosticSeverity::ERROR,
        problem.message(),
    )
}

fn failure_diagnostic(failure: Failure) -> lsp::Diagnostic {
    let (severity, message) = match failure {
        Failure::Analysis => (
            lsp::DiagnosticSeverity::ERROR,
            "the language server failed while reading this text, so it has no results for it; this is a bug in the server",
        ),
        Failure::Diagnostics => (
            lsp::DiagnosticSeverity::ERROR,
            "the language server failed while checking this text, so its diagnostics are missing; this is a bug in the server",
        ),
        Failure::Request => (
            lsp::DiagnosticSeverity::WARNING,
            "the language server failed while answering a request about this text; other features still work; this is a bug in the server",
        ),
    };
    convert::document_diagnostic(PANIC_CODE, severity, message)
}

/// The message a panic carried, when it is text.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic without a message")
}
