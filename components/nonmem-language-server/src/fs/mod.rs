//! The file system, as the server uses it: data files that `$DATA` names.

use std::path::{Path, PathBuf};

/// Where the server reads files from. The server reads through this trait only, so tests
/// can give it a file system that is slow or fails on purpose.
pub trait FileSystem: Send + Sync {}

/// The machine's own file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFileSystem;

impl FileSystem for RealFileSystem {}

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
        assert_eq!(resolve(doc, ""), None);
        assert_eq!(resolve(doc, "'d.csv"), None);
        if !cfg!(windows) {
            assert_eq!(resolve(doc, r"..\data\d.csv"), None);
        }
    }
}
