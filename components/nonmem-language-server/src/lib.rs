//! A language server for NONMEM control streams.
//!
//! [`run`] serves the Language Server Protocol over any [`lsp_server::Connection`]: the
//! binary gives it standard input and output, and tests give it an in-memory connection.
//! Every answer comes from `nonmem-analysis`, which reads each revision of a document once;
//! this crate keeps the documents, converts between byte offsets and protocol positions,
//! and does the file-system work the analysis leaves out.

mod caps;
mod convert;
pub mod fs;
mod handlers;
mod main_loop;
mod state;
mod watch;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use lsp_server::{Connection, Message, Response};
use lsp_types::{InitializeParams, InitializeResult};

pub use fs::{FileSystem, Read, RealFileSystem, Stamp};

/// The server's name, as `initialize` reports it.
pub const NAME: &str = env!("CARGO_PKG_NAME");

/// The commit the server was built from, or `unknown`.
pub const COMMIT: &str = env!("NONMEM_LANGUAGE_SERVER_BUILD_COMMIT");

/// The server's version and commit, such as `0.1.0 (1a2b3c4)`, as `initialize` reports it.
/// `--version` prints it after [`NAME`].
pub fn version() -> String {
    format!("{} ({COMMIT})", env!("CARGO_PKG_VERSION"))
}

/// How the server behaves beyond what a client asks for.
#[derive(Debug, Clone)]
pub struct Options {
    /// How long a change waits for its data file to be read before the revision is
    /// published with `data/pending`. The findings follow when the read is done.
    pub data_wait: Duration,
    /// Panics on purpose, so tests can check that the server contains them.
    #[cfg(test)]
    pub(crate) failpoints: Failpoints,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            data_wait: Duration::from_millis(250),
            #[cfg(test)]
            failpoints: Failpoints::default(),
        }
    }
}

/// Texts that make the server panic, in tests only.
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(crate) struct Failpoints {
    /// Analysing a text that contains this panics.
    pub analysis: Option<&'static str>,
    /// Answering a request about a text that contains this panics.
    pub request: Option<&'static str>,
}

/// Serve one client over `connection` until it exits. Data files are read through `fs`.
pub fn run(
    connection: Connection,
    fs: Arc<dyn FileSystem>,
    options: Options,
) -> anyhow::Result<()> {
    let (id, params) = connection
        .initialize_start()
        .context("waiting for initialize")?;
    let params: InitializeParams =
        serde_json::from_value(params).context("reading the initialize parameters")?;
    let negotiated = caps::negotiate(&params);
    let result = InitializeResult {
        capabilities: negotiated.capabilities.clone(),
        server_info: Some(caps::server_info()),
    };
    connection
        .sender
        .send(Message::Response(Response::new_ok(id, result)))
        .context("answering initialize")?;
    log::info!(
        "initialized for {}, columns in {:?}",
        params
            .client_info
            .as_ref()
            .map_or("an unnamed client", |c| c.name.as_str()),
        negotiated.encoding
    );
    let settings =
        state::Settings::from_initialization_options(params.initialization_options.as_ref());
    main_loop::Server::new(connection, fs, options, negotiated, settings)?.run()
}

#[cfg(test)]
mod tests;
