//! Conversions between the analysis's byte offsets and plain types, and the protocol's.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use lsp_types as lsp;
use nonmem_analysis::diagnostics::{Diagnostic, Severity};
use nonmem_analysis::{Analysis, Encoding, LineCol, LineIndex, TextEdit};

/// The protocol position of `offset`.
pub(crate) fn position(index: &LineIndex, encoding: Encoding, offset: usize) -> lsp::Position {
    let LineCol { line, col } = index.line_col(offset, encoding);
    lsp::Position::new(line, col)
}

/// The protocol range of `range`.
pub(crate) fn range(index: &LineIndex, encoding: Encoding, range: Range<usize>) -> lsp::Range {
    lsp::Range::new(
        position(index, encoding, range.start),
        position(index, encoding, range.end),
    )
}

/// The offset of a protocol position. Positions past the end of a line or of the text
/// clamp to it.
pub(crate) fn offset(index: &LineIndex, encoding: Encoding, position: lsp::Position) -> usize {
    index.offset(
        LineCol {
            line: position.line,
            col: position.character,
        },
        encoding,
    )
}

/// The offsets of a protocol range, in order even if the client sent them reversed.
pub(crate) fn text_range(index: &LineIndex, encoding: Encoding, range: lsp::Range) -> Range<usize> {
    let a = offset(index, encoding, range.start);
    let b = offset(index, encoding, range.end);
    a.min(b)..a.max(b)
}

/// An edit for the client. The analysis writes line breaks as LF; the client gets the
/// document's own line breaks, so an edit does not mix CRLF and LF.
pub(crate) fn text_edit(a: &Analysis, encoding: Encoding, edit: &TextEdit) -> lsp::TextEdit {
    let ending = a.line_ending().as_str();
    let new_text = if ending == "\n" {
        edit.new_text.clone()
    } else {
        edit.new_text.replace('\n', ending)
    };
    lsp::TextEdit {
        range: range(a.line_index(), encoding, edit.range.clone()),
        new_text,
    }
}

pub(crate) fn severity(severity: Severity) -> lsp::DiagnosticSeverity {
    match severity {
        Severity::Error => lsp::DiagnosticSeverity::ERROR,
        Severity::Warning => lsp::DiagnosticSeverity::WARNING,
        Severity::Information => lsp::DiagnosticSeverity::INFORMATION,
        Severity::Hint => lsp::DiagnosticSeverity::HINT,
    }
}

/// The `source` of every diagnostic the server publishes.
pub(crate) const SOURCE: &str = "nonmem";

/// A diagnostic with no place in the text, such as a sync problem.
pub(crate) fn document_diagnostic(
    code: &str,
    severity: lsp::DiagnosticSeverity,
    message: &str,
) -> lsp::Diagnostic {
    lsp::Diagnostic {
        range: lsp::Range::default(),
        severity: Some(severity),
        code: Some(lsp::NumberOrString::String(code.to_string())),
        source: Some(SOURCE.to_string()),
        message: message.to_string(),
        ..Default::default()
    }
}

/// An analysis diagnostic for the client.
pub(crate) fn diagnostic(
    a: &Analysis,
    encoding: Encoding,
    uri: &lsp::Uri,
    related_information: bool,
    d: &Diagnostic,
) -> lsp::Diagnostic {
    let index = a.line_index();
    let related = (related_information && !d.related.is_empty()).then(|| {
        d.related
            .iter()
            .map(|r| lsp::DiagnosticRelatedInformation {
                location: lsp::Location::new(uri.clone(), range(index, encoding, r.range.clone())),
                message: r.message.clone(),
            })
            .collect()
    });
    lsp::Diagnostic {
        range: range(index, encoding, d.range.clone()),
        severity: Some(severity(d.severity)),
        code: Some(lsp::NumberOrString::String(d.code.as_str().to_string())),
        source: Some(SOURCE.to_string()),
        message: d.message.clone(),
        related_information: related,
        tags: d.unnecessary.then(|| vec![lsp::DiagnosticTag::UNNECESSARY]),
        ..Default::default()
    }
}

/// Targets in the document as the client takes them: `LocationLink`s when it says it can,
/// else `Location`s.
pub(crate) fn definition_response(
    a: &Analysis,
    encoding: Encoding,
    uri: &lsp::Uri,
    targets: Vec<Range<usize>>,
    link_support: bool,
) -> lsp::GotoDefinitionResponse {
    let index = a.line_index();
    if link_support {
        lsp::GotoDefinitionResponse::Link(
            targets
                .into_iter()
                .map(|t| {
                    let r = range(index, encoding, t);
                    lsp::LocationLink {
                        origin_selection_range: None,
                        target_uri: uri.clone(),
                        target_range: r,
                        target_selection_range: r,
                    }
                })
                .collect(),
        )
    } else {
        lsp::GotoDefinitionResponse::Array(locations(a, encoding, uri, targets))
    }
}

pub(crate) fn locations(
    a: &Analysis,
    encoding: Encoding,
    uri: &lsp::Uri,
    ranges: Vec<Range<usize>>,
) -> Vec<lsp::Location> {
    ranges
        .into_iter()
        .map(|r| lsp::Location::new(uri.clone(), range(a.line_index(), encoding, r)))
        .collect()
}

/// Edits to one document as the client takes them: `documentChanges` with the version when
/// it says it can, else `changes`.
pub(crate) fn workspace_edit(
    a: &Analysis,
    encoding: Encoding,
    uri: &lsp::Uri,
    version: i32,
    edits: &[TextEdit],
    document_changes: bool,
) -> lsp::WorkspaceEdit {
    let edits: Vec<lsp::TextEdit> = edits.iter().map(|e| text_edit(a, encoding, e)).collect();
    if document_changes {
        lsp::WorkspaceEdit {
            document_changes: Some(lsp::DocumentChanges::Edits(vec![lsp::TextDocumentEdit {
                text_document: lsp::OptionalVersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: Some(version),
                },
                edits: edits.into_iter().map(lsp::OneOf::Left).collect(),
            }])),
            ..Default::default()
        }
    } else {
        lsp::WorkspaceEdit {
            changes: Some(HashMap::from([(uri.clone(), edits)])),
            ..Default::default()
        }
    }
}

/// The local path of a `file:` URI.
pub(crate) fn file_path(uri: &lsp::Uri) -> Option<PathBuf> {
    let url = url::Url::parse(uri.as_str()).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

/// The `file:` URI of an absolute path.
pub(crate) fn file_uri(path: &Path) -> Option<lsp::Uri> {
    let url = url::Url::from_file_path(path).ok()?;
    url.as_str().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> lsp::Uri {
        "file:///models/run1.ctl".parse().unwrap()
    }

    #[test]
    fn edits_keep_the_documents_line_breaks() {
        let edit = TextEdit {
            range: 8..8,
            new_text: "\n$THETA 1\n".into(),
        };
        for (text, ending) in [
            ("$PROB a\n$PK\n", "\n"),
            ("$PROB a\r\n$PK\r\n", "\r\n"),
            ("$PROB a\r$PK\r", "\r"),
        ] {
            let a = Analysis::new(text);
            let e = text_edit(&a, Encoding::Utf16, &edit);
            assert_eq!(e.new_text, format!("{ending}$THETA 1{ending}"));
            // Offset 8 is the start of the second line, whatever its line breaks.
            assert_eq!(e.range.start, lsp::Position::new(1, 0));
        }
    }

    #[test]
    fn columns_follow_the_negotiated_encoding() {
        let a = Analysis::new("$PROBLEM 🧪 x\n");
        let index = a.line_index();
        // The `x` is at byte 14: the test tube is four bytes and two UTF-16 units.
        assert_eq!(
            position(index, Encoding::Utf16, 14),
            lsp::Position::new(0, 12)
        );
        assert_eq!(
            position(index, Encoding::Utf8, 14),
            lsp::Position::new(0, 14)
        );
        assert_eq!(
            offset(index, Encoding::Utf16, lsp::Position::new(0, 12)),
            14
        );
        // A column past the end of the line clamps to it, and a line past the end to the end.
        assert_eq!(
            offset(index, Encoding::Utf16, lsp::Position::new(0, 999)),
            15
        );
        assert_eq!(offset(index, Encoding::Utf16, lsp::Position::new(9, 0)), 16);
        let reversed = lsp::Range::new(lsp::Position::new(0, 12), lsp::Position::new(0, 9));
        assert_eq!(text_range(index, Encoding::Utf16, reversed), 9..14);
    }

    #[test]
    fn definitions_are_links_only_when_the_client_takes_them() {
        let a = Analysis::new("$PK\nCL = 1\nV = CL\n");
        let targets: Vec<Range<usize>> = std::iter::once(4..6).collect();
        let plain = definition_response(&a, Encoding::Utf16, &uri(), targets.clone(), false);
        let lsp::GotoDefinitionResponse::Array(locations) = plain else {
            panic!("expected locations");
        };
        assert_eq!(locations[0].range.start, lsp::Position::new(1, 0));
        let linked = definition_response(&a, Encoding::Utf16, &uri(), targets, true);
        let lsp::GotoDefinitionResponse::Link(links) = linked else {
            panic!("expected links");
        };
        assert_eq!(links[0].target_uri, uri());
        assert_eq!(
            links[0].target_selection_range.end,
            lsp::Position::new(1, 2)
        );
    }

    #[test]
    fn workspace_edits_use_document_changes_only_when_the_client_takes_them() {
        let a = Analysis::new("$PK\r\nCL = 1\r\n");
        let edits = [TextEdit {
            range: 5..7,
            new_text: "CLR".into(),
        }];
        let plain = workspace_edit(&a, Encoding::Utf16, &uri(), 3, &edits, false);
        assert!(plain.document_changes.is_none());
        assert_eq!(plain.changes.unwrap()[&uri()][0].new_text, "CLR");
        let versioned = workspace_edit(&a, Encoding::Utf16, &uri(), 3, &edits, true);
        assert!(versioned.changes.is_none());
        let Some(lsp::DocumentChanges::Edits(changes)) = versioned.document_changes else {
            panic!("expected document edits");
        };
        assert_eq!(changes[0].text_document.version, Some(3));
    }

    #[test]
    fn file_uris_and_paths() {
        #[cfg(not(windows))]
        let (uri, expected) = ("file:///models/a%20b/run1.ctl", "/models/a b/run1.ctl");
        #[cfg(windows)]
        let (uri, expected) = (
            "file:///C:/models/a%20b/run1.ctl",
            r"C:\models\a b\run1.ctl",
        );
        let path = file_path(&uri.parse().unwrap()).unwrap();
        assert_eq!(path, Path::new(expected));
        assert_eq!(file_uri(&path).unwrap().as_str(), uri);
        assert_eq!(file_path(&"untitled:Untitled-1".parse().unwrap()), None);
    }
}
