//! The file system, as the server uses it: the data files that `$DATA` names.
//!
//! The analysis does no I/O. It says which file to read ([`nonmem_analysis::DataPlan`])
//! and turns bytes into facts. Here a worker thread does the reading, so a slow or hung
//! network file system never holds up the server's answers, and the reading goes through
//! the [`FileSystem`] trait, so tests can make it slow or fail on purpose.

mod real;
pub(crate) mod worker;

use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub use real::RealFileSystem;

/// The most bytes read from a data file. The facts come from its first lines, and reading
/// stops as soon as they are known.
pub const MAX_READ_BYTES: usize = 1024 * 1024;

/// Where the server reads files from.
pub trait FileSystem: Send + Sync {
    /// Whether a regular file is at `path`. A control stream that is not saved as a file
    /// has no directory to read its data from.
    fn is_file(&self, path: &Path) -> bool;

    /// The start of the data file at `path`. Reading stops once `enough` is true of the
    /// bytes read so far, or at `limit` bytes. Implementations must never block on
    /// something that is not a regular file: they report it as [`Read::NotAFile`] without
    /// opening it.
    fn read(&self, path: &Path, limit: usize, enough: &mut dyn FnMut(&[u8]) -> bool) -> Read;

    /// What changes when the file at `path` changes, found without opening it.
    fn stamp(&self, path: &Path) -> Stamp;

    /// Where the file system takes a path that has `..` in it. The directory before a `..`
    /// may be a link, and then `..` leads out of the link's target, not back to where the
    /// text of the path suggests. `None` when that is not known.
    fn locate(&self, path: &Path) -> Option<PathBuf>;
}

/// What reading a data file gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// Nothing is at the path.
    Missing,
    /// A directory, a pipe, a socket or a device is at the path. It was not opened.
    NotAFile,
    /// The file could not be read, with the operating system's reason.
    Unreadable(String),
    /// The first bytes of the file.
    Bytes(Vec<u8>),
}

/// What changes when a file changes: its size, times and identity. Two equal stamps mean
/// the file is very likely unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stamp {
    /// Nothing could be found at the path, for this reason.
    Absent(std::io::ErrorKind),
    /// Something is there.
    Present {
        len: u64,
        modified: Option<SystemTime>,
        /// Device, inode and status-change time: a replaced file or a changed permission
        /// shows here when the size and modification time do not.
        identity: [i64; 4],
    },
}

/// The file a path written in `document` names: relative to the document's directory
/// unless absolute. `None` for a path that cannot be read here as NONMEM would: empty,
/// quoted, or a Windows path on another system.
pub(crate) fn resolve(document: &Path, written: &str) -> Option<PathBuf> {
    if written.is_empty()
        || written.contains(['"', '\''])
        || (!cfg!(windows) && written.contains('\\'))
    {
        return None;
    }
    let written = Path::new(written);
    if written.is_absolute() {
        return Some(written.to_path_buf());
    }
    Some(document.parent()?.join(written))
}

/// `path` with `.` dropped and each `..` taking away the step before it. That is where the
/// path leads unless a directory before a `..` is a link, which only the file system knows.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Whether `path` has a `..` step.
pub(crate) fn climbs(path: &Path) -> bool {
    path.components().any(|c| c == Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_from_the_documents_directory() {
        let doc = Path::new("/models/run1/run1.ctl");
        assert_eq!(
            resolve(doc, "data.csv").unwrap(),
            Path::new("/models/run1/data.csv")
        );
        assert_eq!(
            resolve(doc, "/shared/d.csv").unwrap(),
            Path::new("/shared/d.csv")
        );
        let up = resolve(doc, "../data/./d.csv").unwrap();
        assert!(climbs(&up));
        assert_eq!(lexical(&up), Path::new("/models/data/d.csv"));
        assert_eq!(resolve(doc, ""), None);
        assert_eq!(resolve(doc, "'d.csv"), None);
        if !cfg!(windows) {
            assert_eq!(resolve(doc, r"..\data\d.csv"), None);
        }
    }
}
