//! Request handlers.

use lsp_server::ErrorCode;
use lsp_types as lsp;
use nonmem_analysis::diagnostics;
use nonmem_analysis::ide::completion::{self, CompletionKind};
use nonmem_analysis::ide::folding::{self, FoldKind};
use nonmem_analysis::ide::navigation::{self, HighlightKind};
use nonmem_analysis::ide::outline::{self, OutlineItem, OutlineKind};
use nonmem_analysis::ide::{hints, hover, links, signature, tokens};
use nonmem_analysis::{Analysis, Encoding};

use super::{Context, Error};
use crate::convert;

/// The analysis and offset a position request is about.
fn at<'a>(
    cx: &'a Context,
    p: &lsp::TextDocumentPositionParams,
) -> Result<(&'a Analysis, usize), Error> {
    let (_, a) = cx.document(&p.text_document.uri)?;
    Ok((
        a,
        convert::offset(a.line_index(), cx.state.encoding, p.position),
    ))
}

fn markdown(value: String) -> lsp::MarkupContent {
    lsp::MarkupContent {
        kind: lsp::MarkupKind::Markdown,
        value,
    }
}

pub(super) fn completion(
    cx: &Context,
    p: lsp::CompletionParams,
) -> Result<Option<lsp::CompletionResponse>, Error> {
    let (a, offset) = at(cx, &p.text_document_position)?;
    let encoding = cx.state.encoding;
    let items = completion::completion(a, offset)
        .into_iter()
        .map(|item| {
            let new_text = item
                .insert_text
                .clone()
                .unwrap_or_else(|| item.label.clone());
            let edit = nonmem_analysis::TextEdit {
                range: item.replace.clone(),
                new_text,
            };
            lsp::CompletionItem {
                kind: Some(completion_kind(item.kind)),
                detail: item.detail,
                documentation: item
                    .documentation
                    .map(|d| lsp::Documentation::MarkupContent(markdown(d))),
                sort_text: item.sort_text,
                text_edit: Some(lsp::CompletionTextEdit::Edit(convert::text_edit(
                    a, encoding, &edit,
                ))),
                insert_text_format: Some(lsp::InsertTextFormat::PLAIN_TEXT),
                label: item.label,
                ..Default::default()
            }
        })
        .collect();
    Ok(Some(lsp::CompletionResponse::Array(items)))
}

fn completion_kind(kind: CompletionKind) -> lsp::CompletionItemKind {
    match kind {
        CompletionKind::Record | CompletionKind::Keyword => lsp::CompletionItemKind::KEYWORD,
        CompletionKind::Option => lsp::CompletionItemKind::PROPERTY,
        CompletionKind::Value => lsp::CompletionItemKind::VALUE,
        CompletionKind::Function => lsp::CompletionItemKind::FUNCTION,
        CompletionKind::Variable | CompletionKind::Reserved => lsp::CompletionItemKind::VARIABLE,
        CompletionKind::Parameter => lsp::CompletionItemKind::CONSTANT,
        CompletionKind::Column => lsp::CompletionItemKind::FIELD,
        CompletionKind::Compartment => lsp::CompletionItemKind::ENUM_MEMBER,
        CompletionKind::Routine => lsp::CompletionItemKind::MODULE,
    }
}

pub(super) fn hover(cx: &Context, p: lsp::HoverParams) -> Result<Option<lsp::Hover>, Error> {
    let (a, offset) = at(cx, &p.text_document_position_params)?;
    Ok(hover::hover(a, offset).map(|h| lsp::Hover {
        contents: lsp::HoverContents::Markup(markdown(h.markdown)),
        range: Some(convert::range(a.line_index(), cx.state.encoding, h.range)),
    }))
}

pub(super) fn signature_help(
    cx: &Context,
    p: lsp::SignatureHelpParams,
) -> Result<Option<lsp::SignatureHelp>, Error> {
    let (a, offset) = at(cx, &p.text_document_position_params)?;
    let Some(help) = signature::signature_help(a, offset) else {
        return Ok(None);
    };
    let label = &help.label;
    let parameters = help
        .parameters
        .iter()
        .filter_map(|r| {
            let text = label.get(r.clone())?;
            let label = if cx.state.client.label_offsets {
                let units = |s: &str| match cx.state.encoding {
                    Encoding::Utf8 => s.len() as u32,
                    Encoding::Utf16 => s.encode_utf16().count() as u32,
                };
                let start = units(label.get(..r.start)?);
                lsp::ParameterLabel::LabelOffsets([start, start + units(text)])
            } else {
                lsp::ParameterLabel::Simple(text.to_string())
            };
            Some(lsp::ParameterInformation {
                label,
                documentation: None,
            })
        })
        .collect();
    Ok(Some(lsp::SignatureHelp {
        signatures: vec![lsp::SignatureInformation {
            label: help.label.clone(),
            documentation: help
                .documentation
                .map(|d| lsp::Documentation::MarkupContent(markdown(d))),
            parameters: Some(parameters),
            active_parameter: None,
        }],
        active_signature: Some(0),
        active_parameter: Some(help.active_parameter as u32),
    }))
}

pub(super) fn definition(
    cx: &Context,
    p: lsp::GotoDefinitionParams,
) -> Result<Option<lsp::GotoDefinitionResponse>, Error> {
    let uri = &p.text_document_position_params.text_document.uri;
    let (a, offset) = at(cx, &p.text_document_position_params)?;
    let targets = navigation::definition(a, offset);
    Ok(Some(convert::definition_response(
        a,
        cx.state.encoding,
        uri,
        targets,
        cx.state.client.link_support,
    )))
}

pub(super) fn references(
    cx: &Context,
    p: lsp::ReferenceParams,
) -> Result<Option<Vec<lsp::Location>>, Error> {
    let uri = &p.text_document_position.text_document.uri;
    let (a, offset) = at(cx, &p.text_document_position)?;
    let ranges = navigation::references(a, offset, p.context.include_declaration);
    Ok(Some(convert::locations(a, cx.state.encoding, uri, ranges)))
}

pub(super) fn document_highlight(
    cx: &Context,
    p: lsp::DocumentHighlightParams,
) -> Result<Option<Vec<lsp::DocumentHighlight>>, Error> {
    let (a, offset) = at(cx, &p.text_document_position_params)?;
    let highlights = navigation::highlights(a, offset)
        .into_iter()
        .map(|h| lsp::DocumentHighlight {
            range: convert::range(a.line_index(), cx.state.encoding, h.range),
            kind: Some(match h.kind {
                HighlightKind::Text => lsp::DocumentHighlightKind::TEXT,
                HighlightKind::Read => lsp::DocumentHighlightKind::READ,
                HighlightKind::Write => lsp::DocumentHighlightKind::WRITE,
            }),
        })
        .collect();
    Ok(Some(highlights))
}

pub(super) fn prepare_rename(
    cx: &Context,
    p: lsp::TextDocumentPositionParams,
) -> Result<Option<lsp::PrepareRenameResponse>, Error> {
    let (a, offset) = at(cx, &p)?;
    match navigation::prepare_rename(a, offset) {
        Ok(range) => Ok(Some(lsp::PrepareRenameResponse::Range(convert::range(
            a.line_index(),
            cx.state.encoding,
            range,
        )))),
        // The reason is the error's message, which a client shows.
        Err(reason) => Err(Error::new(ErrorCode::RequestFailed, reason)),
    }
}

pub(super) fn rename(
    cx: &Context,
    p: lsp::RenameParams,
) -> Result<Option<lsp::WorkspaceEdit>, Error> {
    let uri = &p.text_document_position.text_document.uri;
    let (doc, _) = cx.document(uri)?;
    let (a, offset) = at(cx, &p.text_document_position)?;
    let edits = navigation::rename(a, offset, &p.new_name)
        .map_err(|reason| Error::new(ErrorCode::RequestFailed, reason))?;
    Ok(Some(convert::workspace_edit(
        a,
        cx.state.encoding,
        uri,
        doc.version,
        &edits,
        cx.state.client.document_changes,
    )))
}

pub(super) fn code_action(
    cx: &Context,
    p: lsp::CodeActionParams,
) -> Result<Option<lsp::CodeActionResponse>, Error> {
    let uri = &p.text_document.uri;
    let (doc, a) = cx.document(uri)?;
    if let Some(only) = &p.context.only
        && !only.iter().any(|k| {
            lsp::CodeActionKind::QUICKFIX
                .as_str()
                .starts_with(k.as_str())
        })
    {
        return Ok(Some(Vec::new()));
    }
    let encoding = cx.state.encoding;
    let range = convert::text_range(a.line_index(), encoding, p.range);
    let actions = diagnostics::code_actions(a, range)
        .into_iter()
        .map(|(d, fix)| {
            let diagnostic =
                convert::diagnostic(a, encoding, uri, cx.state.client.related_information, &d);
            lsp::CodeActionOrCommand::CodeAction(lsp::CodeAction {
                title: fix.title,
                kind: Some(lsp::CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic]),
                edit: Some(convert::workspace_edit(
                    a,
                    encoding,
                    uri,
                    doc.version,
                    &fix.edits,
                    cx.state.client.document_changes,
                )),
                is_preferred: Some(fix.preferred),
                ..Default::default()
            })
        })
        .collect();
    Ok(Some(actions))
}

pub(super) fn document_symbol(
    cx: &Context,
    p: lsp::DocumentSymbolParams,
) -> Result<Option<lsp::DocumentSymbolResponse>, Error> {
    let uri = &p.text_document.uri;
    let (_, a) = cx.document(uri)?;
    let items = outline::outline(a);
    let encoding = cx.state.encoding;
    if cx.state.client.hierarchical_symbols {
        let symbols = items
            .iter()
            .map(|i| nested_symbol(a, encoding, i))
            .collect();
        Ok(Some(lsp::DocumentSymbolResponse::Nested(symbols)))
    } else {
        let mut flat = Vec::new();
        for item in &items {
            flat_symbols(a, encoding, uri, item, None, &mut flat);
        }
        Ok(Some(lsp::DocumentSymbolResponse::Flat(flat)))
    }
}

fn symbol_kind(kind: OutlineKind) -> lsp::SymbolKind {
    match kind {
        OutlineKind::Record => lsp::SymbolKind::MODULE,
        OutlineKind::Parameter => lsp::SymbolKind::CONSTANT,
        OutlineKind::Variable => lsp::SymbolKind::VARIABLE,
        OutlineKind::Column => lsp::SymbolKind::FIELD,
        OutlineKind::Compartment => lsp::SymbolKind::ENUM_MEMBER,
        OutlineKind::Table => lsp::SymbolKind::OBJECT,
    }
}

#[allow(deprecated)] // `deprecated` is a field every symbol must still carry.
fn nested_symbol(a: &Analysis, encoding: Encoding, item: &OutlineItem) -> lsp::DocumentSymbol {
    let index = a.line_index();
    // Clients reject a symbol whose selection is outside its range.
    let selection =
        if item.range.start <= item.selection.start && item.selection.end <= item.range.end {
            item.selection.clone()
        } else {
            item.range.clone()
        };
    lsp::DocumentSymbol {
        name: item.name.clone(),
        detail: item.detail.clone(),
        kind: symbol_kind(item.kind),
        tags: None,
        deprecated: None,
        range: convert::range(index, encoding, item.range.clone()),
        selection_range: convert::range(index, encoding, selection),
        children: (!item.children.is_empty()).then(|| {
            item.children
                .iter()
                .map(|c| nested_symbol(a, encoding, c))
                .collect()
        }),
    }
}

#[allow(deprecated)] // `deprecated` is a field every symbol must still carry.
fn flat_symbols(
    a: &Analysis,
    encoding: Encoding,
    uri: &lsp::Uri,
    item: &OutlineItem,
    container: Option<&str>,
    out: &mut Vec<lsp::SymbolInformation>,
) {
    out.push(lsp::SymbolInformation {
        name: item.name.clone(),
        kind: symbol_kind(item.kind),
        tags: None,
        deprecated: None,
        location: lsp::Location::new(
            uri.clone(),
            convert::range(a.line_index(), encoding, item.range.clone()),
        ),
        container_name: container.map(str::to_string),
    });
    for child in &item.children {
        flat_symbols(a, encoding, uri, child, Some(&item.name), out);
    }
}

pub(super) fn folding_range(
    cx: &Context,
    p: lsp::FoldingRangeParams,
) -> Result<Option<Vec<lsp::FoldingRange>>, Error> {
    let (_, a) = cx.document(&p.text_document.uri)?;
    let index = a.line_index();
    let encoding = cx.state.encoding;
    let folds = folding::folding(a)
        .into_iter()
        .filter_map(|f| {
            let start = index.line_col(f.range.start, encoding);
            let end = index.line_col(f.range.end, encoding);
            // A range that ends at the start of a line ends on the line before.
            let end_line = if end.col == 0 && end.line > start.line {
                end.line - 1
            } else {
                end.line
            };
            (end_line > start.line).then(|| lsp::FoldingRange {
                start_line: start.line,
                end_line,
                kind: match f.kind {
                    FoldKind::Comment => Some(lsp::FoldingRangeKind::Comment),
                    FoldKind::Record => Some(lsp::FoldingRangeKind::Region),
                    FoldKind::Block => None,
                },
                ..Default::default()
            })
        })
        .collect();
    Ok(Some(folds))
}

pub(super) fn selection_range(
    cx: &Context,
    p: lsp::SelectionRangeParams,
) -> Result<Option<Vec<lsp::SelectionRange>>, Error> {
    let (_, a) = cx.document(&p.text_document.uri)?;
    let index = a.line_index();
    let encoding = cx.state.encoding;
    let ranges = p
        .positions
        .iter()
        .map(|&position| {
            let offset = convert::offset(index, encoding, position);
            let mut nested = folding::selection_ranges(a, offset);
            if nested.is_empty() {
                nested.push(offset..offset);
            }
            // Innermost first: build from the outermost in, so each points at its parent.
            nested
                .into_iter()
                .rev()
                .fold(None, |parent, r| {
                    Some(lsp::SelectionRange {
                        range: convert::range(index, encoding, r),
                        parent: parent.map(Box::new),
                    })
                })
                .unwrap_or_default()
        })
        .collect();
    Ok(Some(ranges))
}

pub(super) fn semantic_tokens_full(
    cx: &Context,
    p: lsp::SemanticTokensParams,
) -> Result<Option<lsp::SemanticTokensResult>, Error> {
    let (_, a) = cx.document(&p.text_document.uri)?;
    let index = a.line_index();
    let encoding = cx.state.encoding;
    let mut data = Vec::new();
    let (mut line, mut col) = (0, 0);
    for token in tokens::semantic_tokens(a) {
        let start = index.line_col(token.range.start, encoding);
        let end = index.line_col(token.range.end, encoding);
        // Tokens are relative to the one before, so one out of order or across lines cannot
        // be sent.
        let ordered = start.line > line || (start.line == line && start.col >= col);
        if end.line != start.line || end.col <= start.col || !ordered {
            continue;
        }
        data.push(lsp::SemanticToken {
            delta_line: start.line - line,
            delta_start: if start.line == line {
                start.col - col
            } else {
                start.col
            },
            length: end.col - start.col,
            token_type: token.token_type,
            token_modifiers_bitset: token.modifiers,
        });
        (line, col) = (start.line, start.col);
    }
    Ok(Some(lsp::SemanticTokensResult::Tokens(
        lsp::SemanticTokens {
            result_id: None,
            data,
        },
    )))
}

pub(super) fn inlay_hint(
    cx: &Context,
    p: lsp::InlayHintParams,
) -> Result<Option<Vec<lsp::InlayHint>>, Error> {
    let (_, a) = cx.document(&p.text_document.uri)?;
    let index = a.line_index();
    let encoding = cx.state.encoding;
    let range = convert::text_range(index, encoding, p.range);
    let hints = hints::inlay_hints(a, range)
        .into_iter()
        .map(|h| lsp::InlayHint {
            position: convert::position(index, encoding, h.offset),
            label: lsp::InlayHintLabel::String(h.label),
            kind: None,
            text_edits: None,
            tooltip: h.tooltip.map(lsp::InlayHintTooltip::String),
            padding_left: Some(h.padding_left),
            padding_right: None,
            data: None,
        })
        .collect();
    Ok(Some(hints))
}

pub(super) fn document_link(
    cx: &Context,
    p: lsp::DocumentLinkParams,
) -> Result<Option<Vec<lsp::DocumentLink>>, Error> {
    let uri = &p.text_document.uri;
    let (doc, a) = cx.document(uri)?;
    // Paths are relative to the document's directory, so a document that is not a file
    // has no links.
    let Some(document) = convert::file_path(uri) else {
        return Ok(Some(Vec::new()));
    };
    let data_path = a.data_plan().map(|p| p.path.as_str());
    let index = a.line_index();
    let links = links::links(a)
        .into_iter()
        .filter_map(|link| {
            // The data file's link goes where the file system takes its path, which the
            // worker found out when the path climbs out of a linked directory.
            let located = doc
                .data_file
                .as_ref()
                .filter(|_| data_path == Some(link.path.as_str()))
                .and_then(|f| f.located.clone());
            let target = located.or_else(|| crate::fs::resolve(&document, &link.path))?;
            Some(lsp::DocumentLink {
                range: convert::range(index, cx.state.encoding, link.range),
                target: Some(convert::file_uri(&target)?),
                tooltip: None,
                data: None,
            })
        })
        .collect();
    Ok(Some(links))
}
