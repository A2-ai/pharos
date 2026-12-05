//! The `nonmem-language-server` binary: the language server over standard input and output.

use std::process::ExitCode;
use std::sync::Arc;

use nonmem_language_server::{NAME, Options, RealFileSystem};

const HELP: &str = "\
A language server for NONMEM control streams.

It speaks the Language Server Protocol over standard input and output, and is meant to be
started by an editor. Log messages go to standard error; set RUST_LOG (for example
RUST_LOG=debug) to see more of them.

Usage: nonmem-language-server [--version | --help]

Options:
  -V, --version  Print the version and exit
  -h, --help     Print this help and exit
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {}
        Some("--version" | "-V") => {
            println!("{NAME} {}", nonmem_language_server::version());
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!("{NAME}: unexpected argument `{other}`\n\n{HELP}");
            return ExitCode::from(2);
        }
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
        .target(env_logger::Target::Stderr)
        .init();
    let (connection, io_threads) = lsp_server::Connection::stdio();
    let served =
        nonmem_language_server::run(connection, Arc::new(RealFileSystem), Options::default());
    let joined = io_threads.join();
    match (served, joined) {
        (Ok(()), Ok(())) => ExitCode::SUCCESS,
        (Err(e), _) => {
            log::error!("{e:#}");
            ExitCode::FAILURE
        }
        (_, Err(e)) => {
            log::error!("reading or writing messages failed: {e}");
            ExitCode::FAILURE
        }
    }
}
