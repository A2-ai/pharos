# nonmem-language-server

A language server for NONMEM control streams. It speaks the
[Language Server Protocol](https://microsoft.github.io/language-server-protocol/) over
standard input and output, so any editor with an LSP client can use it.

The server is a thin layer over `nonmem-analysis`, which reads each revision of a
control stream once (parse, recovery, lowering, semantic model) and answers every
feature from that one reading. The server keeps the open documents, converts between
byte offsets and protocol positions, reads data files, and publishes diagnostics. The
`pharos` binary does not depend on it.

## Running

Build it from the repository root:

```bash
cargo build --release -p nonmem-language-server
target/release/nonmem-language-server --version
```

Then point an editor's LSP client at the binary, with no arguments, for files of
control streams (`.ctl`, `.mod`). The server reads messages on standard input and writes
them on standard output.

```text
nonmem-language-server --version   # nonmem-language-server 0.1.0 (<commit>)
nonmem-language-server --help
```

Log messages go to standard error through `env_logger`. They are off below warnings by
default; set `RUST_LOG` to see more, for example `RUST_LOG=nonmem_language_server=debug`.

Release builds attach a Linux x86_64 tarball,
`nonmem-language-server_<version>_linux_amd64.tar.gz`, next to the `pharos` one, with its
SHA-256 sum in `checksums.txt`.

### Version

The crate has its own version. The build records the commit from
`git rev-parse --short HEAD`; when the source is not a git checkout (a source tarball),
it takes the `NONMEM_LANGUAGE_SERVER_COMMIT` variable at build time, and otherwise
`unknown`. `--version` prints `nonmem-language-server <version> (<commit>)`, and
`initialize` returns the same name and `<version> (<commit>)` in `serverInfo`.

## Capabilities

| Method | What it gives |
| --- | --- |
| `textDocument/publishDiagnostics` | Every diagnostic of the revision, as one complete set with the document's version |
| `textDocument/completion` | Record names after `$`, options and their values, `$SUBROUTINES` routines, functions, PREDPP names, compartments, parameter indices, and `$INPUT` columns from the data file's header. Triggered by `$ = ( ,` |
| `textDocument/hover` | Parameter values, bounds and labels; variables and their definitions; records, options, values, routines, functions and `$TABLE` items from the catalogue |
| `textDocument/signatureHelp` | The parameters of catalogue functions. Triggered by `( ,` |
| `textDocument/definition` | Parameters to their declarations, variables to their assignments, compartments to `$MODEL`. `LocationLink`s when the client supports them, else `Location`s |
| `textDocument/references`, `textDocument/documentHighlight` | Uses of variables, parameters and compartments |
| `textDocument/prepareRename`, `textDocument/rename` | Variables, `$TABLE` items included; refused, with the reason, where renaming is not safe. `documentChanges` when the client supports them, else `changes` |
| `textDocument/codeAction` | The quick fixes attached to diagnostics |
| `textDocument/documentSymbol` | Records, parameters, assignments and `$INPUT` columns, nested when the client supports it |
| `textDocument/foldingRange`, `textDocument/selectionRange` | Records, comments, `IF` and `DO` blocks |
| `textDocument/semanticTokens/full` | Tokens from the parser and the kinds of names |
| `textDocument/inlayHint` | Parameter values at their uses, and labels |
| `textDocument/documentLink` | The `$DATA` and `$TABLE FILE=` paths, resolved from the document's directory |

Positions are in UTF-8 when the client offers it (`general.positionEncodings`), else in
UTF-16. Documents may break lines with LF, CRLF or CR; ranges hold for the text as the
client has it, and edits use the document's own line breaks.

The server takes whole texts only (`TextDocumentSyncKind.Full`) and wants to be told of
saves. It sends no custom requests or notifications, and declares no `experimental`
capabilities.

### Keeping in step with the client

The server's copy of a document must match the client's:

- each change must have a higher version than any sent before it, refused or not;
- each change must be a whole text;
- a document is opened once until it is closed;
- a text may be at most 16 MiB, and at most 64 documents may be open.

When one of these is broken the server publishes a single diagnostic saying which (see
the codes below), and requests about that document fail with `ContentModified` until a
whole text with a higher version than any sent before arrives. Closing a document publishes an empty set.

Requests are answered in order on one thread; control streams are small, and every
answer reads the revision's one analysis. `$/cancelRequest` is accepted.

A failure inside the server while analysing a text or answering a request is contained
there: the request fails, the server goes on, and the document gets one `internal/panic`
diagnostic for that revision.

## Settings

Settings are read once, from `initializationOptions` in `initialize`:

```json
{ "nonmem": { "dataPollIntervalMs": 2000 } }
```

| Setting | Default | Meaning |
| --- | --- | --- |
| `nonmem.dataPollIntervalMs` | `2000` | How often, in milliseconds, the server checks whether the data files it has read have changed (size, times, identity). `0` turns the checks off; saves and watched-file events still cause reads |

The server reads no other environment variables than `RUST_LOG`.

## Data files

When a control stream has one `$PROBLEM` and a `$DATA` path, the server reads the start
of that file to check `$INPUT` against it and to complete `$INPUT` from its header. The
path is taken relative to the control stream's directory unless it is absolute. A
document that is not a saved file has no directory, so its data file is not read.

**The server reads as the user it runs as.** It adds no access rule of its own: what that
user may read is the operating system's decision (permissions, ACLs), and a refusal is
reported as `data/unreadable` with the system's reason. Anyone who can make the server
open a control stream can make it read the start of any file that user can read, and see
whether it exists and how its first lines split into columns.

What it does add is care about what it opens:

- it looks before opening, and never opens a directory, a pipe, a socket or a device
  (`data/not-a-file`);
- it opens without waiting and without taking a terminal (`O_NONBLOCK | O_NOCTTY` on
  Unix), and checks again what it opened, in case something else was put at the path
  meanwhile;
- it reads at most 1 MiB, and stops as soon as the first data line is known;
- a `..` after a linked directory is followed as the file system follows it, out of the
  link's target.

All reading happens on one worker thread, so a slow or hung network file system never
holds up answers. The latest revision of each document wins: a read that a newer
revision replaced before it began is never made. After a change the server waits up to
250 ms for the read; if it is slower, the revision is published with `data/pending` and
again when the read is done. Each answer is tied to the document's open, its version and
the read it answers, so an answer that comes too late is dropped.

The data file is read again when the document changes, when it is saved, when the
client reports a change to the file, and when polling finds it changed. A client that
supports dynamic registration of `workspace/didChangeWatchedFiles` is asked to watch the
open documents' data files, and only those; events for other paths are ignored.

## Catalogue citations

Descriptions of records, options, values, routines, functions and `$TABLE` items come
from `nonmem-catalog`. They are short, in our own words, and quote no guide. Each ends
with a citation of where the NONMEM guides document it: the guide, its version, and the
section, entry or page, for example
`NONMEM Users Guide Part VIII: Help Guide 7.5, $TABLE, DISCUSSION, p. 259`. The guides
are version 7.5 unless the citation names another. A citation marked *inferred* means
the guides imply the statement rather than say it.

## Diagnostic codes

Every diagnostic has a stable `code` string and `source` `nonmem`. The codes are the
contract for clients; their messages may change.

### From the server

| Code | Severity | Meaning |
| --- | --- | --- |
| `sync/version` | Error | A change did not have a higher version than the last one |
| `sync/full` | Error | A change was incremental; the server takes whole texts only |
| `sync/duplicate-open` | Error | The document was opened again without being closed |
| `document/limit` | Error | The text is over 16 MiB, or more than 64 documents are open |
| `internal/panic` | Error or Warning | The server failed on this revision: Error when it has no results for it, Warning when only a request failed |

### From the analysis

<!-- BEGIN analysis codes: generated from nonmem_analysis::diagnostics::Code::ALL -->

| Code | Meaning |
| --- | --- |
| `syntax/unexpected-token` | A token that does not fit where it stands |
| `syntax/unexpected-end` | The text ends where more was expected |
| `syntax/invalid-label` | A label that is not a valid name |
| `syntax/expected-record` | Text where a record should start |
| `syntax/missing-record-name` | A `$` with no record name |
| `syntax/missing-data-file` | `$DATA` without a file name |
| `syntax/unknown-data-option` | An option `$DATA` does not have |
| `syntax/label-without-value` | `NAME=` with no number after it |
| `syntax/same-without-block` | `SAME` without `BLOCK` |
| `code/unexpected-token` | A token that does not fit in abbreviated code |
| `code/unexpected-terminator` | `ELSE`, `ENDIF` or `ENDDO` with nothing to close |
| `code/trailing-input` | Text left over after a statement |
| `code/unexpected-end` | Abbreviated code that ends too early |
| `code/missing-condition` | `IF ()` or `DO WHILE ()` |
| `code/missing-value` | `X =` with nothing after it |
| `code/expected-end-of-line` | More text on a line that should end |
| `code/missing-statement` | `IF (...)` with neither `THEN` nor a statement |
| `code/unterminated-block` | An `IF` or `DO` block that is never closed |
| `code/missing-block` | A code record with no code |
| `data/invalid-filter` | An `IGNORE` or `ACCEPT` filter that cannot be read |
| `data/records-not-integer` | `RECORDS=` with a value that is not a number. Information when it names a data item, which NONMEM accepts |
| `data/accept-and-ignore` | `IGNORE` and `ACCEPT` together. Information when `IGNORE` is a character, which NONMEM accepts |
| `theta/no-value` | A THETA with no value |
| `theta/value-count` | A THETA with more than three numbers |
| `theta/bounds` | A THETA whose initial value is outside its bounds |
| `theta/names-count` | `NAMES(...)` with another count than the values |
| `matrix/duplicate-diagonal-scale` | `SD` and `VAR` together |
| `matrix/duplicate-off-diagonal-scale` | `CORR` and `COV` together |
| `matrix/cholesky-with-scale` | `CHOLESKY` with `SD`, `VAR`, `CORR` or `COV` |
| `matrix/off-diagonal-scale-on-block-1` | `CORR` or `COV` on `BLOCK(1)` |
| `matrix/block-size` | A `BLOCK` size that is not a positive whole number |
| `matrix/block-size-missing` | `BLOCK` without a size |
| `matrix/same-count` | A `SAME(n)` count that cannot be read |
| `matrix/names-without-block` | `NAMES` on a record without `BLOCK` |
| `matrix/flag-position` | A value flag at record level |
| `matrix/off-diagonal-flag-on-diagonal` | An off-diagonal flag on a diagonal value |
| `matrix/conflicting-parametrization` | Two of `CHOLESKY`, `SD` and `VAR` on one value |
| `matrix/parametrization-in-block` | A flag in parentheses inside a `BLOCK` |
| `matrix/values-count` | `VALUES` without exactly two numbers |
| `matrix/block-value-count` | A `BLOCK(n)` with another count of values than its lower triangle. Information when no value is written, which NONMEM accepts |
| `matrix/flag-on-same` | A flag on a `SAME` block |
| `matrix/same-with-values` | A `SAME` block with values |
| `matrix/same-without-block` | `SAME` that follows no `BLOCK` |
| `simulation/seed-count` | A seed group with more than two seeds |
| `simulation/seed-missing` | A seed group without a seed |
| `simulation/seed2-with-negative-seed1` | A second seed after a first seed of -1 |
| `simulation/first-distribution` | A first seed group that is not `NORMAL` |
| `simulation/seed-range` | A seed out of range |
| `simulation/duplicate-distribution` | Two distributions in one seed group |
| `simulation/source-count` | More than ten random sources |
| `simulation/omitted-with-others` | `OMITTED` with other options |
| `simulation/missing-source` | `$SIMULATION` with no random source |
| `simulation/clockseed-missing` | `CLOCKSEED` without a value |
| `simulation/option-requires-value` | An option written without its value |
| `simulation/option-takes-no-value` | A flag written with a value |
| `simulation/clockseed-value` | `CLOCKSEED` other than 0 or 1 |
| `simulation/true-value` | `TRUE` other than `INITIAL`, `FINAL` or `PRIOR` |
| `simulation/integer-required` | An option that needs a whole number |
| `simulation/nonparametric-without-msfi` | `NONPARAMETRIC` without `$MSFI` |
| `simulation/onlysim-with-estimation` | `ONLYSIM` with `$ESTIMATION` |
| `simulation/negative-seed1-on-first-problem` | A first seed of -1 in the first problem |
| `parser/other` | A parser finding whose code this version does not know. Its message is the parser's |
| `record/unknown` | A record name that names no NONMEM record |
| `option/unknown` | A word that names no option of its record. Checked in `$COVARIANCE` and `$SUBROUTINES`, and in `$ESTIMATION` only for a misspelling of a listed option |
| `option/value` | A value outside an option's documented list: `$ESTIMATION METHOD`, `$COVARIANCE MATRIX`, and `ADVAN` and `TRANS` in `$SUBROUTINES` |
| `record/abbr-after-code` | `$ABBREVIATED` after abbreviated code |
| `table/requires-option` | A `$TABLE` item that needs conditional estimates no earlier `$ESTIMATION` gives |
| `table/too-many-records` | More `$TABLE` records in one problem than NONMEM allows |
| `compartment/no-ode` | A `$MODEL` compartment with no `DADT` in `$DES`, or a `$DES` with none at all |
| `compartment/out-of-range` | `A(n)` or `DADT(n)` past the model's compartments |
| `mu/mismatched-eta` | `MU_n` added to an ETA other than `ETA(n)` |
| `semantic/forbidden-name` | A name that the record's code may not use |
| `theta/undeclared` | `THETA(n)` past the declared THETAs |
| `eta/undeclared` | `ETA(n)` past the declared OMEGA diagonal |
| `eps/undeclared` | `EPS(n)` or `ERR(n)` past the declared SIGMA diagonal |
| `theta/unused` | A THETA no code uses. A hint when it is fixed |
| `eta/unused` | An ETA no code uses. A hint when it is fixed |
| `eps/unused` | An EPS no code uses. A hint when it is fixed |
| `eta/shared` | One ETA in the assignments of several variables |
| `theta/use-labelled-index` | `THETA(n)` where the THETA has a label |
| `model/required-parameter` | A basic PK parameter that the chosen ADVAN and TRANS need and `$PK` never assigns |
| `model/y-unassigned` | `$ERROR` or `$PRED` that never assigns `Y` |
| `semantic/read-before-assignment` | A variable read before any assignment reaches it |
| `semantic/possibly-unassigned` | A variable read where some path reaches it without an assignment |
| `semantic/unresolved-name` | A name that is not assigned, a data item, or a name NONMEM provides |
| `data/missing-file` | There is no file at the `$DATA` path |
| `data/not-a-file` | The `$DATA` path names a directory or a special file |
| `data/unreadable` | The data file exists but cannot be read |
| `data/pending` | The data file has not been read yet |
| `data/header-mismatch` | `$INPUT` and the data file's header name the columns in another order |
| `data/column-count` | `$INPUT` lists another number of columns than the data file has |

<!-- END analysis codes -->
