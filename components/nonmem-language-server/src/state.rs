//! The open documents and what the server knows about the client.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use lsp_types::Uri;
use nonmem_analysis::{Analysis, Encoding};
use serde_json::Value;

use crate::caps::ClientShape;
use crate::fs::lexical;

/// The largest text the server analyses, in bytes.
pub(crate) const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// The most documents the server keeps open at once.
pub(crate) const MAX_DOCUMENTS: usize = 64;

/// Settings a client gives in `initializationOptions.nonmem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// How often data files are checked for changes. Zero turns the checks off.
    pub data_poll: Duration,
}

impl Settings {
    pub fn from_initialization_options(options: Option<&Value>) -> Settings {
        let poll = options
            .and_then(|o| o.pointer("/nonmem/dataPollIntervalMs"))
            .and_then(Value::as_u64)
            .unwrap_or(2000);
        Settings {
            data_poll: Duration::from_millis(poll),
        }
    }
}

/// Why the server's copy of a document no longer matches the client's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncProblem {
    /// A change did not have a higher version than every one sent before it.
    Version,
    /// A change was incremental; the server takes whole texts only.
    Full,
    /// The document was opened again without being closed.
    DuplicateOpen,
    /// The text is too large, or too many documents are open.
    Limit,
}

impl SyncProblem {
    /// The diagnostic code published for the problem.
    pub fn code(self) -> &'static str {
        match self {
            SyncProblem::Version => "sync/version",
            SyncProblem::Full => "sync/full",
            SyncProblem::DuplicateOpen => "sync/duplicate-open",
            SyncProblem::Limit => "document/limit",
        }
    }

    /// What the problem is and how the client can recover.
    pub fn message(self) -> &'static str {
        match self {
            SyncProblem::Version => {
                "the change does not have a higher version than the last one; send the whole text with a higher version"
            }
            SyncProblem::Full => {
                "this server takes whole texts only; send the whole text with a higher version"
            }
            SyncProblem::DuplicateOpen => {
                "the document is already open; close it before opening it again, or send the whole text with a higher version"
            }
            SyncProblem::Limit => {
                "the text is larger than 16 MiB or more than 64 documents are open, so it is not analysed"
            }
        }
    }
}

/// A document the server's copy no longer matches, and the version the client sent then.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OutOfSync {
    pub problem: SyncProblem,
    pub version: i32,
}

/// Where the server failed on a revision. It is published once with the revision's
/// diagnostics, however often the failure repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Analysing the text failed, so nothing is known about it.
    Analysis,
    /// Computing diagnostics failed.
    Diagnostics,
    /// Answering a request failed. Other answers may still work.
    Request,
}

/// One open document.
pub(crate) struct Document {
    /// Counts opens across the server, so that closing a document and opening it again at
    /// the same version still makes a new document.
    pub open_generation: u64,
    /// The version of the last text the server took.
    pub version: i32,
    /// The highest version the client has sent, taken or not. A change must have a
    /// higher one, so that text older than a refused change is never taken after it.
    pub seen: i32,
    /// Set while the server's copy does not match the client's.
    pub out_of_sync: Option<OutOfSync>,
    /// The analysis of the last text taken, with what is known of its data file. `None`
    /// when analysing the text failed. Cloning it is cheap.
    pub analysis: Option<Analysis>,
    /// The failure to report for this revision, if any.
    pub failure: Option<Failure>,
    /// The generation of the last data read asked for.
    pub data_generation: u64,
    /// The data file the document's `$DATA` names, if it is read.
    pub data_file: Option<DataFile>,
}

impl Document {
    /// A document just opened, before its text is analysed.
    pub fn new(open_generation: u64, version: i32) -> Document {
        Document {
            open_generation,
            version,
            seen: version,
            out_of_sync: None,
            analysis: None,
            failure: None,
            data_generation: 0,
            data_file: None,
        }
    }
}

/// Where a document's data file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DataFile {
    /// The path as written, joined to the document's directory.
    pub target: PathBuf,
    /// Where the file system takes it, when the path has `..` and that is not where its
    /// text says.
    pub located: Option<PathBuf>,
}

impl DataFile {
    /// The paths at which a change to the file may be reported.
    pub fn watched(&self) -> impl Iterator<Item = PathBuf> + '_ {
        std::iter::once(lexical(&self.target)).chain(self.located.clone())
    }
}

/// Everything the server keeps between messages.
pub(crate) struct State {
    pub documents: HashMap<Uri, Document>,
    pub encoding: Encoding,
    pub client: ClientShape,
    /// The client has sent `initialized`, so the server may send it requests.
    pub initialized: bool,
    next_open_generation: u64,
    next_data_generation: u64,
}

impl State {
    pub fn new(encoding: Encoding, client: ClientShape) -> State {
        State {
            documents: HashMap::new(),
            encoding,
            client,
            initialized: false,
            next_open_generation: 0,
            next_data_generation: 0,
        }
    }

    /// A new open generation.
    pub fn next_open_generation(&mut self) -> u64 {
        self.next_open_generation += 1;
        self.next_open_generation
    }

    /// A new data-request generation.
    pub fn next_data_generation(&mut self) -> u64 {
        self.next_data_generation += 1;
        self.next_data_generation
    }

    /// Every path at which a change to an open document's data file may be reported.
    pub fn watched_paths(&self) -> BTreeSet<PathBuf> {
        self.documents
            .values()
            .filter_map(|d| d.data_file.as_ref())
            .flat_map(DataFile::watched)
            .collect()
    }
}
