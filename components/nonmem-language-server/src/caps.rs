//! What the server offers, worked out from what the client says it supports.

use lsp_types::{
    ClientCapabilities, CodeActionKind, CodeActionOptions, CodeActionProviderCapability,
    CompletionOptions, DocumentLinkOptions, FoldingRangeProviderCapability,
    HoverProviderCapability, InitializeParams, OneOf, PositionEncodingKind, RenameOptions,
    SaveOptions, SelectionRangeProviderCapability, SemanticTokenModifier, SemanticTokenType,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SignatureHelpOptions,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions,
    TextDocumentSyncSaveOptions, WorkDoneProgressOptions,
};
use nonmem_analysis::Encoding;
use nonmem_analysis::ide::tokens::{TOKEN_MODIFIERS, TOKEN_TYPES};

/// What the client can take, beyond the basics. Kept in the server's state, so that two
/// servers in one process (as in tests) do not share it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ClientShape {
    /// Definitions may be `LocationLink`s.
    pub link_support: bool,
    /// Workspace edits may be `documentChanges`.
    pub document_changes: bool,
    /// The server may register file watchers.
    pub watch_registration: bool,
    /// File watchers may use a base URI and a relative pattern.
    pub relative_patterns: bool,
    /// Document symbols may be nested.
    pub hierarchical_symbols: bool,
    /// Signature parameters may be given as offsets into the label.
    pub label_offsets: bool,
    /// Diagnostics may point at other places.
    pub related_information: bool,
}

/// The outcome of `initialize`.
#[derive(Debug, Clone)]
pub(crate) struct Negotiated {
    pub capabilities: ServerCapabilities,
    pub encoding: Encoding,
    pub client: ClientShape,
}

/// The completion trigger characters.
const COMPLETION_TRIGGERS: &[&str] = &["$", "=", "(", ","];
/// The signature help trigger characters.
const SIGNATURE_TRIGGERS: &[&str] = &["(", ","];

pub(crate) fn negotiate(params: &InitializeParams) -> Negotiated {
    let caps = &params.capabilities;
    let encoding = encoding(caps);
    Negotiated {
        capabilities: capabilities(encoding),
        encoding,
        client: client_shape(caps),
    }
}

/// UTF-8 when the client offers it: no conversion is then needed. Else UTF-16, which every
/// client supports.
fn encoding(caps: &ClientCapabilities) -> Encoding {
    let offered = caps
        .general
        .as_ref()
        .and_then(|g| g.position_encodings.as_deref())
        .unwrap_or_default();
    if offered.contains(&PositionEncodingKind::UTF8) {
        Encoding::Utf8
    } else {
        Encoding::Utf16
    }
}

fn client_shape(caps: &ClientCapabilities) -> ClientShape {
    let text = caps.text_document.as_ref();
    let workspace = caps.workspace.as_ref();
    let watched = workspace.and_then(|w| w.did_change_watched_files.as_ref());
    ClientShape {
        link_support: text
            .and_then(|t| t.definition.as_ref())
            .and_then(|d| d.link_support)
            .unwrap_or(false),
        document_changes: workspace
            .and_then(|w| w.workspace_edit.as_ref())
            .and_then(|e| e.document_changes)
            .unwrap_or(false),
        watch_registration: watched
            .and_then(|w| w.dynamic_registration)
            .unwrap_or(false),
        relative_patterns: watched
            .and_then(|w| w.relative_pattern_support)
            .unwrap_or(false),
        hierarchical_symbols: text
            .and_then(|t| t.document_symbol.as_ref())
            .and_then(|s| s.hierarchical_document_symbol_support)
            .unwrap_or(false),
        label_offsets: text
            .and_then(|t| t.signature_help.as_ref())
            .and_then(|s| s.signature_information.as_ref())
            .and_then(|s| s.parameter_information.as_ref())
            .and_then(|p| p.label_offset_support)
            .unwrap_or(false),
        related_information: text
            .and_then(|t| t.publish_diagnostics.as_ref())
            .and_then(|p| p.related_information)
            .unwrap_or(false),
    }
}

fn strings(items: &[&str]) -> Option<Vec<String>> {
    Some(items.iter().map(|s| s.to_string()).collect())
}

fn capabilities(encoding: Encoding) -> ServerCapabilities {
    ServerCapabilities {
        position_encoding: Some(match encoding {
            Encoding::Utf8 => PositionEncodingKind::UTF8,
            Encoding::Utf16 => PositionEncodingKind::UTF16,
        }),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(false),
                })),
                ..Default::default()
            },
        )),
        completion_provider: Some(CompletionOptions {
            trigger_characters: strings(COMPLETION_TRIGGERS),
            resolve_provider: Some(false),
            ..Default::default()
        }),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: strings(SIGNATURE_TRIGGERS),
            retrigger_characters: None,
            work_done_progress_options: WorkDoneProgressOptions::default(),
        }),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
            resolve_provider: Some(false),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                legend: SemanticTokensLegend {
                    token_types: TOKEN_TYPES
                        .iter()
                        .map(|t| SemanticTokenType::new(t))
                        .collect(),
                    token_modifiers: TOKEN_MODIFIERS
                        .iter()
                        .map(|m| SemanticTokenModifier::new(m))
                        .collect(),
                },
                full: Some(SemanticTokensFullOptions::Bool(true)),
                range: Some(false),
                work_done_progress_options: WorkDoneProgressOptions::default(),
            },
        )),
        inlay_hint_provider: Some(OneOf::Left(true)),
        document_link_provider: Some(DocumentLinkOptions {
            resolve_provider: Some(false),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        }),
        experimental: None,
        ..Default::default()
    }
}

/// The name and version `initialize` reports.
pub(crate) fn server_info() -> ServerInfo {
    ServerInfo {
        name: crate::NAME.to_string(),
        version: Some(crate::version()),
    }
}
