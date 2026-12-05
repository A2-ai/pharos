//! The server's loop: it reads client messages, keeps the documents, and publishes.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use anyhow::Context as _;
use crossbeam_channel::select;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types as lsp;
use lsp_types::Uri;
use lsp_types::notification::Notification as _;
use nonmem_analysis::{Analysis, DataFacts, DataStatus};
use serde::de::DeserializeOwned;

use crate::caps::Negotiated;
use crate::fs::worker::{Answer, DataWorker, Identity, Job};
use crate::handlers::{self, Context, notifications};
use crate::state::{DataFile, Failure, Settings, State, SyncProblem};
use crate::watch::Watches;
use crate::{FileSystem, Options, convert, fs};

/// The code of the diagnostic that reports a failure of the server.
const PANIC_CODE: &str = "internal/panic";

/// Why a document's data file is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataReason {
    /// The document has a new text. Until the answer comes, the data file is pending.
    NewText,
    /// The document was saved. What is known stays until the answer comes.
    Saved,
    /// The client reported a change to the data file. What is known stays meanwhile.
    Watched,
}

/// The server between `initialize` and `exit`.
pub(crate) struct Server {
    connection: Connection,
    pub state: State,
    options: Options,
    worker: DataWorker,
    watches: Watches,
    /// Counts the requests the server sends the client.
    sent_requests: u64,
}

impl Server {
    pub fn new(
        connection: Connection,
        fs: Arc<dyn FileSystem>,
        options: Options,
        negotiated: Negotiated,
        settings: Settings,
    ) -> anyhow::Result<Server> {
        let worker = DataWorker::start(fs, settings.data_poll)
            .context("starting the thread that reads data files")?;
        Ok(Server {
            connection,
            state: State::new(negotiated.encoding, negotiated.client),
            options,
            worker,
            watches: Watches::default(),
            sent_requests: 0,
        })
    }

    /// Serve until the client exits or goes away.
    pub fn run(mut self) -> anyhow::Result<()> {
        let messages = self.connection.receiver.clone();
        let answers = self.worker.answers();
        loop {
            select! {
                recv(messages) -> message => {
                    let Ok(message) = message else { break };
                    if self.on_message(message)? {
                        break;
                    }
                }
                recv(answers) -> answer => {
                    let Ok(answer) = answer else { break };
                    self.on_answer(answer);
                }
            }
            self.update_watches();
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
            failpoints: &self.options.failpoints,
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
            DidSaveTextDocument::METHOD => self.with(n, notifications::did_save),
            DidChangeWatchedFiles::METHOD => self.with(n, notifications::did_change_watched_files),
            // Requests are answered in the order they come, so by the time a cancellation is
            // read its request has been answered. There is nothing to stop.
            Cancel::METHOD => {}
            // From now on the server may send the client requests, such as watchers.
            Initialized::METHOD => self.state.initialized = true,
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
        let failpoint = self.options.failpoints.analysis;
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

    /// Take a new whole text for an open document, read its data file, and publish.
    pub fn take_text(&mut self, uri: &Uri, version: i32, text: &str) {
        let analysis = self.analyse(text);
        let Some(doc) = self.state.documents.get_mut(uri) else {
            return;
        };
        let known = doc.analysis.as_ref().and_then(|a| a.data().cloned());
        log::debug!(
            "analysed {} version {version} (open {})",
            uri.as_str(),
            doc.open_generation
        );
        doc.version = version;
        doc.out_of_sync = None;
        doc.failure = analysis.is_none().then_some(Failure::Analysis);
        doc.analysis = analysis;
        let mut changed = self.read_data(uri, DataReason::NewText, known);
        changed.retain(|u| u != uri);
        self.publish(uri);
        for other in changed {
            self.publish(&other);
        }
    }

    /// Read the data files of these documents again, and publish those that changed.
    pub fn read_data_again(&mut self, uris: &[Uri], reason: DataReason) {
        let mut changed = Vec::new();
        for uri in uris {
            changed.extend(self.read_data(uri, reason, None));
        }
        changed.sort();
        changed.dedup();
        for uri in changed {
            self.publish(&uri);
        }
    }

    /// Ask the worker to read a document's data file, and wait briefly for the answer.
    /// `known` is what was known of the file before a new text. Gives the documents whose
    /// facts changed meanwhile.
    fn read_data(&mut self, uri: &Uri, reason: DataReason, known: Option<DataFacts>) -> Vec<Uri> {
        let data_generation = self.state.next_data_generation();
        let Some(doc) = self.state.documents.get_mut(uri) else {
            return Vec::new();
        };
        if doc.out_of_sync.is_some() {
            return Vec::new();
        }
        let planned = doc.analysis.as_ref().and_then(|a| {
            let plan = a.data_plan()?.clone();
            let document = convert::file_path(uri)?;
            let target = fs::resolve(&document, &plan.path)?;
            Some((plan, document, target))
        });
        let Some((plan, document, target)) = planned else {
            doc.data_file = None;
            self.worker.forget(uri);
            return Vec::new();
        };
        if doc.data_file.as_ref().is_none_or(|f| f.target != target) {
            // Where the text puts the file is known at once, so it can be watched before
            // the read is done.
            doc.data_file = Some(DataFile {
                target: target.clone(),
                located: None,
            });
        }
        doc.data_generation = data_generation;
        let identity = Identity {
            open_generation: doc.open_generation,
            version: doc.version,
            data_generation,
        };
        let job = Job {
            identity,
            plan: plan.clone(),
            document,
            target,
        };
        let arrived = self.worker.ask(uri.clone(), job, self.options.data_wait);
        let mut answered = false;
        let mut changed = Vec::new();
        for answer in arrived {
            answered |= answer.uri == *uri && answer.identity == identity;
            let from = answer.uri.clone();
            if self.apply(answer) {
                changed.push(from);
            }
        }
        if !answered
            && reason == DataReason::NewText
            && let Some(doc) = self.state.documents.get_mut(uri)
            && let Some(a) = &doc.analysis
        {
            // What was read for the same file and the same IGNORE stays until the answer
            // comes, so typing does not make data findings flicker. Otherwise the file is
            // pending.
            let facts = match known {
                Some(known)
                    if known.status != DataStatus::Pending
                        && known.plan.path == plan.path
                        && known.plan.ignore == plan.ignore =>
                {
                    DataFacts { plan, ..known }
                }
                _ => DataFacts::without_file(plan, DataStatus::Pending),
            };
            doc.analysis = Some(a.with_data(Some(facts)));
        }
        changed
    }

    /// An answer that came after the wait.
    fn on_answer(&mut self, answer: Answer) {
        self.worker.received(&answer);
        let uri = answer.uri.clone();
        if self.apply(answer) {
            self.publish(&uri);
        }
    }

    /// Apply a data answer if it still matches its document: the same open, the same
    /// version and the same read. True when the document's facts changed.
    fn apply(&mut self, answer: Answer) -> bool {
        let Some(doc) = self.state.documents.get_mut(&answer.uri) else {
            return false;
        };
        let current = Identity {
            open_generation: doc.open_generation,
            version: doc.version,
            data_generation: doc.data_generation,
        };
        if doc.out_of_sync.is_some() || answer.identity != current {
            log::debug!(
                "dropping a data answer for {} that is out of date",
                answer.uri.as_str()
            );
            return false;
        }
        if let Some(file) = &mut doc.data_file {
            file.located = answer.located;
        }
        let Some(a) = &doc.analysis else {
            return false;
        };
        if a.data() == answer.facts.as_ref() {
            return false;
        }
        doc.analysis = Some(a.with_data(answer.facts));
        true
    }

    /// Nothing more is wanted for a closed document.
    pub fn forget(&mut self, uri: &Uri) {
        self.worker.forget(uri);
    }

    /// Bring the client's file watchers in line with the open documents' data files.
    fn update_watches(&mut self) {
        if !self.state.initialized || !self.state.client.watch_registration {
            return;
        }
        let paths = self.state.watched_paths();
        for (method, params) in self
            .watches
            .update(paths, self.state.client.relative_patterns)
        {
            self.sent_requests += 1;
            let id = RequestId::from(format!("nonmem-language-server-{}", self.sent_requests));
            self.send(Request::new(id, method.into(), params).into());
        }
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
