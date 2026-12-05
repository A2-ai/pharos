//! The machine's own file system, read with care.
//!
//! A data file may be anywhere the control stream points, including shared network file
//! systems. The server reads as the user it runs as and adds no rule of its own: what that
//! user may read is the operating system's decision, reported as it gives it. What it does
//! add is care about what it opens: nothing but a regular file is opened, and opening never
//! waits.

use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path, PathBuf};

use super::{FileSystem, Read, Stamp};

/// The machine's own file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFileSystem;

/// How much is read at a time.
const CHUNK: usize = 64 * 1024;

/// More `..` steps than this in a path, or more steps of any kind, and where it leads is
/// not worked out. Each `..` asks the file system about everything before it, so a long
/// path could otherwise ask for thousands of lookups.
const PARENT_STEPS_FOLLOWED: usize = 16;
const STEPS_FOLLOWED: usize = 128;

impl FileSystem for RealFileSystem {
    fn is_file(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.is_file())
    }

    fn read(&self, path: &Path, limit: usize, enough: &mut dyn FnMut(&[u8]) -> bool) -> Read {
        // Look before opening: a directory, a pipe or a device is never opened, because
        // opening some of them has effects or never returns.
        match std::fs::metadata(path) {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Read::Missing;
            }
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                return Read::Unreadable(
                    "a directory on the way to the file may not be searched".into(),
                );
            }
            Err(e) => return Read::Unreadable(e.to_string()),
            Ok(m) if !m.is_file() => return Read::NotAFile,
            Ok(_) => {}
        }
        read_opened(path, limit, enough)
    }

    fn stamp(&self, path: &Path) -> Stamp {
        match std::fs::metadata(path) {
            Err(e) => Stamp::Absent(e.kind()),
            Ok(m) => Stamp::Present {
                len: m.len(),
                modified: m.modified().ok(),
                identity: identity(&m),
            },
        }
    }

    fn locate(&self, path: &Path) -> Option<PathBuf> {
        let parents = path
            .components()
            .filter(|c| *c == Component::ParentDir)
            .count();
        if parents > PARENT_STEPS_FOLLOWED || path.components().count() > STEPS_FOLLOWED {
            return None;
        }
        let mut at = PathBuf::new();
        for c in path.components() {
            match c {
                Component::ParentDir => {
                    // Ask for the step itself: the file system takes `..` only from a
                    // directory that exists and may be searched. Then take it from the real
                    // directory, which is not the one written when that is a link.
                    std::fs::metadata(at.join("..")).ok()?;
                    at = std::fs::canonicalize(&at).ok()?;
                    at.pop();
                }
                Component::CurDir => {}
                other => at.push(other.as_os_str()),
            }
        }
        Some(at)
    }
}

/// Open the path and read it: the second half of [`RealFileSystem::read`], after the look.
/// Whatever is at the path by now, opening does not wait, and only a regular file is read.
fn read_opened(path: &Path, limit: usize, enough: &mut dyn FnMut(&[u8]) -> bool) -> Read {
    let mut file = match open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Read::Missing,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            return Read::Unreadable("permission to read the file is denied".into());
        }
        Err(e) => return Read::Unreadable(e.to_string()),
        Ok(file) => file,
    };
    // Ask what was opened: something else may have been put at the path between the
    // look and the open.
    match file.metadata() {
        Err(e) => return Read::Unreadable(e.to_string()),
        Ok(m) if !m.is_file() => return Read::NotAFile,
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    let mut chunk = vec![0; CHUNK];
    while bytes.len() < limit {
        let want = CHUNK.min(limit - bytes.len());
        match file.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Read::Unreadable(e.to_string()),
        }
        if enough(&bytes) {
            break;
        }
    }
    Read::Bytes(bytes)
}

/// Open for reading without waiting and without taking a terminal: should the path have
/// become a pipe or a terminal since it was looked at, the open must not hold the worker.
#[cfg(unix)]
fn open(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(not(unix))]
fn open(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

#[cfg(unix)]
fn identity(m: &std::fs::Metadata) -> [i64; 4] {
    use std::os::unix::fs::MetadataExt;
    [m.dev() as i64, m.ino() as i64, m.ctime(), m.ctime_nsec()]
}

#[cfg(not(unix))]
fn identity(_: &std::fs::Metadata) -> [i64; 4] {
    [0; 4]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(path: &Path) -> Read {
        RealFileSystem.read(path, 1 << 20, &mut |_| false)
    }

    #[test]
    fn only_regular_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("d.csv");
        assert_eq!(read_all(&file), Read::Missing);
        assert_eq!(read_all(&file.join("below")), Read::Missing);
        std::fs::write(&file, "ID,TIME\n1,0\n").unwrap();
        assert_eq!(read_all(&file), Read::Bytes(b"ID,TIME\n1,0\n".to_vec()));
        assert_eq!(read_all(dir.path()), Read::NotAFile);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.csv");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // With no writer, opening a pipe for reading without O_NONBLOCK would wait forever.
        assert_eq!(read_all(&fifo), Read::NotAFile);
    }

    /// A path that was a regular file when looked at may be a pipe by the time it is
    /// opened. The open must not wait for a writer, and what was opened is refused.
    #[cfg(unix)]
    #[test]
    fn a_pipe_put_at_the_path_after_the_look_is_refused_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.csv");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tx.send(read_opened(&fifo, 1 << 20, &mut |_| false)).ok();
        });
        let read = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(read, Ok(Read::NotAFile), "the open waited for a writer");
    }

    #[test]
    fn reading_stops_when_enough_is_known_or_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("d.csv");
        std::fs::write(&file, vec![b'1'; 3 * CHUNK]).unwrap();
        let Read::Bytes(bytes) = RealFileSystem.read(&file, 1 << 20, &mut |_| true) else {
            panic!("expected bytes");
        };
        assert_eq!(bytes.len(), CHUNK);
        let Read::Bytes(bytes) = RealFileSystem.read(&file, 100, &mut |_| false) else {
            panic!("expected bytes");
        };
        assert_eq!(bytes.len(), 100);
    }

    #[test]
    fn stamps_change_with_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("d.csv");
        let missing = RealFileSystem.stamp(&file);
        assert!(matches!(missing, Stamp::Absent(ErrorKind::NotFound)));
        std::fs::write(&file, "1").unwrap();
        let one = RealFileSystem.stamp(&file);
        std::fs::write(&file, "1,2").unwrap();
        assert_ne!(one, RealFileSystem.stamp(&file));
    }

    #[cfg(unix)]
    #[test]
    fn a_parent_step_is_taken_from_a_links_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("shared/runs")).unwrap();
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::os::unix::fs::symlink(root.join("shared/runs"), root.join("project/runs")).unwrap();
        // project/runs/../d.csv is shared/d.csv to the file system, not project/d.csv.
        let written = root.join("project/runs/../d.csv");
        assert_eq!(
            RealFileSystem.locate(&written).unwrap(),
            root.join("shared/d.csv")
        );
        assert_eq!(
            RealFileSystem.locate(&root.join("project/./x/../d.csv")),
            None,
            "a `..` after a directory that is not there leads nowhere"
        );
        let deep = format!("{}/{}d.csv", root.display(), "a/../".repeat(17));
        assert_eq!(RealFileSystem.locate(Path::new(&deep)), None);
    }
}
