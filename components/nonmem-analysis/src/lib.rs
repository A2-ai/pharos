//! Editor analysis of NONMEM control streams.
//!
//! [`Analysis::new`] reads one revision of a control stream once: it parses it,
//! recovering from errors, lowers what can be read, and builds a semantic [`Model`].
//! Editor features are plain functions over an [`Analysis`] and a byte offset, and
//! return plain types with byte ranges. Nothing here knows a protocol, does I/O, or
//! starts a thread.
//!
//! Offsets are byte offsets into [`Analysis::text`], the text with its line breaks made
//! uniform. Lines and columns computed from it with [`LineIndex`] hold for the original
//! text too.

pub mod data;
pub mod diagnostics;
pub mod flow;
pub mod ide;
pub mod line_index;
pub mod model;
pub mod symbols;

use std::sync::Arc;

use nonmem_parser::syntax::{self, Lowered, Parse};

pub use data::{DataFacts, DataPlan, DataStatus};
pub use flow::Flow;
pub use line_index::{Encoding, LineCol, LineIndex};
pub use model::Model;
pub use symbols::Symbols;

/// A replacement of `range` by `new_text`. A line break in `new_text` is an LF; a client
/// writes it as [`Analysis::line_ending`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: std::ops::Range<usize>,
    pub new_text: String,
}

/// How the original text breaks lines. Edits that insert line breaks use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    fn of(text: &str) -> LineEnding {
        match text.find(['\r', '\n']) {
            Some(i) if text[i..].starts_with("\r\n") => LineEnding::CrLf,
            Some(i) if text[i..].starts_with('\r') => LineEnding::Cr,
            _ => LineEnding::Lf,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }
}

/// One revision of a control stream, read. Cheap to clone.
#[derive(Clone)]
pub struct Analysis {
    core: Arc<Core>,
    data: Option<Arc<DataFacts>>,
}

struct Core {
    parse: Parse,
    lowered: Lowered,
    model: Model,
    symbols: Symbols,
    flow: Flow,
    index: LineIndex,
    line_ending: LineEnding,
    data_plan: Option<DataPlan>,
}

impl Analysis {
    pub fn new(text: &str) -> Analysis {
        let parse = syntax::parse(text);
        let lowered = parse.lower();
        let model = Model::new(&parse, &lowered);
        let symbols = Symbols::new(&model, &lowered, parse.text());
        let flow = Flow::new(&model);
        let index = LineIndex::new(parse.text());
        // Each problem has its own data and columns. With more than one, which data file
        // goes with which `$INPUT` is not checked.
        let data_plan = (model.problems() <= 1)
            .then(|| DataPlan::new(&lowered))
            .flatten();
        Analysis {
            core: Arc::new(Core {
                line_ending: LineEnding::of(text),
                parse,
                lowered,
                model,
                symbols,
                flow,
                index,
                data_plan,
            }),
            data: None,
        }
    }

    /// The same revision with facts about its data file. Facts for another plan than
    /// [`Analysis::data_plan`] are dropped, so a late answer for an older `$DATA` changes
    /// nothing.
    pub fn with_data(&self, facts: Option<DataFacts>) -> Analysis {
        let facts = facts.filter(|f| Some(&f.plan) == self.data_plan());
        Analysis {
            core: self.core.clone(),
            data: facts.map(Arc::new),
        }
    }

    /// The text, with each line break a single LF.
    pub fn text(&self) -> &str {
        self.core.parse.text()
    }

    pub fn parse(&self) -> &Parse {
        &self.core.parse
    }

    pub fn lowered(&self) -> &Lowered {
        &self.core.lowered
    }

    pub fn model(&self) -> &Model {
        &self.core.model
    }

    pub fn symbols(&self) -> &Symbols {
        &self.core.symbols
    }

    pub fn flow(&self) -> &Flow {
        &self.core.flow
    }

    pub fn line_index(&self) -> &LineIndex {
        &self.core.index
    }

    pub fn line_ending(&self) -> LineEnding {
        self.core.line_ending
    }

    /// What a client should read for `$DATA`, if anything. `None` when there is no
    /// readable `$DATA`, or more than one `$PROBLEM`.
    pub fn data_plan(&self) -> Option<&DataPlan> {
        self.core.data_plan.as_ref()
    }

    /// What is known about the data file.
    pub fn data(&self) -> Option<&DataFacts> {
        self.data.as_deref()
    }
}

#[cfg(test)]
mod tests;
