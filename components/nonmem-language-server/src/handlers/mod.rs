//! Handlers: one function per protocol method, from the protocol to `nonmem-analysis` and
//! back.

pub(crate) mod notifications;
mod requests;

use lsp_server::{ErrorCode, Request, Response};
use lsp_types as lsp;
use lsp_types::Uri;
use nonmem_analysis::Analysis;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::state::{Document, State};

/// Why a request was not answered.
#[derive(Debug)]
pub(crate) struct Error {
    pub code: ErrorCode,
    pub message: String,
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
        }
    }
}

/// What a request handler reads.
pub(crate) struct Context<'a> {
    pub state: &'a State,
    #[cfg(test)]
    pub failpoints: &'a crate::Failpoints,
}

impl Context<'_> {
    /// The document a request is about, with its analysis. Fails while the server's copy
    /// does not match the client's, so no answer is given for a text the client no longer
    /// has.
    pub fn document(&self, uri: &Uri) -> Result<(&Document, &Analysis), Error> {
        let doc = self
            .state
            .documents
            .get(uri)
            .ok_or_else(|| Error::new(ErrorCode::InvalidParams, "the document is not open"))?;
        if let Some(problem) = doc.out_of_sync {
            return Err(Error::new(
                ErrorCode::ContentModified,
                format!(
                    "the server's copy of the document is out of date ({}); send the whole text with a higher version",
                    problem.problem.code()
                ),
            ));
        }
        let analysis = doc.analysis.as_ref().ok_or_else(|| {
            Error::new(
                ErrorCode::RequestFailed,
                "the server could not analyse this text",
            )
        })?;
        #[cfg(test)]
        if let Some(marker) = self.failpoints.request
            && analysis.text().contains(marker)
        {
            panic!("request failpoint");
        }
        Ok((doc, analysis))
    }
}

/// The document a request is about, read from its parameters without knowing the method.
pub(crate) fn document_of(req: &Request) -> Option<Uri> {
    let uri = req.params.pointer("/textDocument/uri")?.as_str()?;
    uri.parse().ok()
}

/// Answer one request.
pub(crate) fn dispatch(cx: &Context, req: Request) -> Response {
    use lsp::request::*;
    Dispatch::Unanswered(req)
        .on::<Completion>(cx, requests::completion)
        .on::<HoverRequest>(cx, requests::hover)
        .on::<SignatureHelpRequest>(cx, requests::signature_help)
        .on::<GotoDefinition>(cx, requests::definition)
        .on::<References>(cx, requests::references)
        .on::<DocumentHighlightRequest>(cx, requests::document_highlight)
        .on::<PrepareRenameRequest>(cx, requests::prepare_rename)
        .on::<Rename>(cx, requests::rename)
        .on::<CodeActionRequest>(cx, requests::code_action)
        .on::<DocumentSymbolRequest>(cx, requests::document_symbol)
        .on::<FoldingRangeRequest>(cx, requests::folding_range)
        .on::<SelectionRangeRequest>(cx, requests::selection_range)
        .on::<SemanticTokensFullRequest>(cx, requests::semantic_tokens_full)
        .on::<InlayHintRequest>(cx, requests::inlay_hint)
        .on::<DocumentLinkRequest>(cx, requests::document_link)
        .finish()
}

/// A request on its way through the handlers.
enum Dispatch {
    Unanswered(Request),
    Answered(Response),
}

impl Dispatch {
    /// Answer the request with `handler` if it is for method `R`.
    fn on<R>(
        self,
        cx: &Context,
        handler: fn(&Context, R::Params) -> Result<R::Result, Error>,
    ) -> Dispatch
    where
        R: lsp::request::Request,
        R::Params: DeserializeOwned,
        R::Result: Serialize,
    {
        let req = match self {
            Dispatch::Unanswered(req) if req.method == R::METHOD => req,
            other => return other,
        };
        let id = req.id;
        Dispatch::Answered(match serde_json::from_value::<R::Params>(req.params) {
            Err(e) => Response::new_err(id, ErrorCode::InvalidParams as i32, e.to_string()),
            Ok(params) => match handler(cx, params) {
                Ok(result) => Response::new_ok(id, result),
                Err(e) => Response::new_err(id, e.code as i32, e.message),
            },
        })
    }

    fn finish(self) -> Response {
        match self {
            Dispatch::Answered(response) => response,
            Dispatch::Unanswered(req) => Response::new_err(
                req.id,
                ErrorCode::MethodNotFound as i32,
                format!("{} is not supported", req.method),
            ),
        }
    }
}
