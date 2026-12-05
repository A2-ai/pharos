//! Notification handlers: they change the documents and publish.

use lsp_types as lsp;
use lsp_types::Uri;

use crate::convert;
use crate::fs::lexical;
use crate::main_loop::{DataReason, Server};
use crate::state::{Document, MAX_DOCUMENTS, MAX_TEXT_BYTES, OutOfSync, SyncProblem};

pub(crate) fn did_open(server: &mut Server, p: lsp::DidOpenTextDocumentParams) {
    let doc = p.text_document;
    if let Some(open) = server.state.documents.get_mut(&doc.uri) {
        open.seen = open.seen.max(doc.version);
        open.out_of_sync = Some(OutOfSync {
            problem: SyncProblem::DuplicateOpen,
            version: doc.version,
        });
        server.publish(&doc.uri);
        return;
    }
    if doc.text.len() > MAX_TEXT_BYTES || server.state.documents.len() >= MAX_DOCUMENTS {
        // The document is not kept, so this is published on its own.
        server.publish_problem(&doc.uri, SyncProblem::Limit, doc.version);
        return;
    }
    let open_generation = server.state.next_open_generation();
    server
        .state
        .documents
        .insert(doc.uri.clone(), Document::new(open_generation, doc.version));
    server.take_text(&doc.uri, doc.version, &doc.text);
}

pub(crate) fn did_change(server: &mut Server, mut p: lsp::DidChangeTextDocumentParams) {
    let lsp::VersionedTextDocumentIdentifier { uri, version } = p.text_document;
    let Some(doc) = server.state.documents.get_mut(&uri) else {
        log::warn!("a change to {} came while it is not open", uri.as_str());
        return;
    };
    let problem = if version <= doc.seen {
        Some(SyncProblem::Version)
    } else if p.content_changes.is_empty() || p.content_changes.iter().any(|c| c.range.is_some()) {
        Some(SyncProblem::Full)
    } else if p
        .content_changes
        .last()
        .is_some_and(|c| c.text.len() > MAX_TEXT_BYTES)
    {
        Some(SyncProblem::Limit)
    } else {
        None
    };
    doc.seen = doc.seen.max(version);
    if let Some(problem) = problem {
        // The last text taken stays, with its version, so that a later whole text with a
        // higher version brings the document back.
        doc.out_of_sync = Some(OutOfSync { problem, version });
        server.publish(&uri);
        return;
    }
    let text = p.content_changes.pop().map(|c| c.text).unwrap_or_default();
    server.take_text(&uri, version, &text);
}

pub(crate) fn did_close(server: &mut Server, p: lsp::DidCloseTextDocumentParams) {
    let uri = p.text_document.uri;
    server.state.documents.remove(&uri);
    server.forget(&uri);
    server.send_diagnostics(uri, Vec::new(), None);
}

/// A save is a moment the data file may have been written too, so it is read again.
pub(crate) fn did_save(server: &mut Server, p: lsp::DidSaveTextDocumentParams) {
    server.read_data_again(&[p.text_document.uri], DataReason::Saved);
}

/// Read again the data files of the documents an event names. Events for other paths
/// are ignored.
pub(crate) fn did_change_watched_files(server: &mut Server, p: lsp::DidChangeWatchedFilesParams) {
    let changed: Vec<_> = p
        .changes
        .iter()
        .filter_map(|event| convert::file_path(&event.uri))
        .map(|path| lexical(&path))
        .collect();
    let mut uris: Vec<Uri> = server
        .state
        .documents
        .iter()
        .filter(|(_, doc)| {
            doc.data_file
                .as_ref()
                .is_some_and(|file| file.watched().any(|w| changed.contains(&w)))
        })
        .map(|(uri, _)| uri.clone())
        .collect();
    uris.sort();
    server.read_data_again(&uris, DataReason::Watched);
}
