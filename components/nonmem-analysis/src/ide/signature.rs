//! Signature help: the parameters of the catalogue function whose parentheses hold the
//! cursor, and which one it is in.

use std::ops::Range;

use super::cursor::{self, Place};
use super::hover;
use crate::Analysis;

/// One signature, with the parameter the cursor is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureHelp {
    /// Such as `MAX(a, b, ...)`.
    pub label: String,
    /// The byte range of each parameter in `label`.
    pub parameters: Vec<Range<usize>>,
    /// The parameter the cursor is in, from 0.
    pub active_parameter: usize,
    /// Markdown.
    pub documentation: Option<String>,
}

/// The signature of the innermost function call open at `offset` in abbreviated code.
/// Parentheses that only group are skipped; an array such as `A(` or a name the catalogue
/// does not know gives nothing.
pub fn signature_help(a: &Analysis, offset: usize) -> Option<SignatureHelp> {
    let site = cursor::site(a, offset)?;
    if site.place != Place::Code {
        return None;
    }
    let (_, record) = site.record?;
    let floor = record
        .header
        .as_ref()
        .map_or(record.region.start, |h| h.end);
    let calls = cursor::open_calls(a.text(), floor, site.offset);
    let call = calls.iter().rev().find(|c| !c.name.is_empty())?;
    let f = nonmem_catalog::function(&call.name)?;
    let (label, parameters) = hover::signature(f);
    // A function with any number of arguments ends with `...`, which stands for the
    // arguments after the last one named.
    let last = match f.arguments.last() {
        Some(a) if a == "..." => parameters.len().saturating_sub(2),
        _ => parameters.len().saturating_sub(1),
    };
    Some(SignatureHelp {
        label,
        parameters,
        active_parameter: call.arg.min(last),
        documentation: Some(hover::function_about(f)),
    })
}
