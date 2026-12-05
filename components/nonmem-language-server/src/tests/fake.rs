//! A file system in memory that answers slowly or fails when a test says so.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::{FileSystem, Read, Stamp};

#[derive(Debug, Clone)]
enum Entry {
    File(Vec<u8>),
    Unreadable(String),
}

#[derive(Default)]
struct Inner {
    /// What is at each path, with a count of its changes for its stamp.
    entries: HashMap<PathBuf, (Entry, i64)>,
    changes: i64,
    /// Reads of these paths wait until the path is released.
    held: HashSet<PathBuf>,
    /// How many reads of each path have begun.
    begun: HashMap<PathBuf, usize>,
}

/// A file system in memory. A read sees the path as it was when the read began, so a test
/// can hold a read, change the file, and know which content each answer carries.
#[derive(Default)]
pub(crate) struct FakeFs {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl FakeFs {
    pub fn new() -> Arc<FakeFs> {
        Arc::new(FakeFs::default())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn put(&self, path: &str, entry: Entry) {
        let mut inner = self.lock();
        inner.changes += 1;
        let stamp = inner.changes;
        inner.entries.insert(PathBuf::from(path), (entry, stamp));
    }

    pub fn write(&self, path: &str, bytes: &str) {
        self.put(path, Entry::File(bytes.as_bytes().to_vec()));
    }

    pub fn fail(&self, path: &str, why: &str) {
        self.put(path, Entry::Unreadable(why.into()));
    }

    /// Reads of `path` wait from now until it is released.
    pub fn hold(&self, path: &str) {
        self.lock().held.insert(PathBuf::from(path));
    }

    pub fn release(&self, path: &str) {
        self.lock().held.remove(Path::new(path));
        self.changed.notify_all();
    }

    pub fn reads_begun(&self, path: &str) -> usize {
        self.lock().begun.get(Path::new(path)).copied().unwrap_or(0)
    }

    /// Wait until `n` reads of `path` have begun.
    pub fn wait_for_reads(&self, path: &str, n: usize) {
        let inner = self.lock();
        let (_inner, timeout) = self
            .changed
            .wait_timeout_while(inner, Duration::from_secs(10), |inner| {
                inner.begun.get(Path::new(path)).copied().unwrap_or(0) < n
            })
            .unwrap();
        assert!(!timeout.timed_out(), "{n} reads of {path} begin in time");
    }
}

impl FileSystem for FakeFs {
    fn is_file(&self, path: &Path) -> bool {
        matches!(self.lock().entries.get(path), Some((Entry::File(_), _)))
    }

    fn read(&self, path: &Path, limit: usize, _enough: &mut dyn FnMut(&[u8]) -> bool) -> Read {
        let mut inner = self.lock();
        let seen = inner.entries.get(path).map(|(e, _)| e.clone());
        *inner.begun.entry(path.to_path_buf()).or_default() += 1;
        self.changed.notify_all();
        let _released = self
            .changed
            .wait_while(inner, |inner| inner.held.contains(path))
            .unwrap();
        match seen {
            None => Read::Missing,
            Some(Entry::Unreadable(why)) => Read::Unreadable(why),
            Some(Entry::File(mut bytes)) => {
                bytes.truncate(limit);
                Read::Bytes(bytes)
            }
        }
    }

    fn stamp(&self, path: &Path) -> Stamp {
        match self.lock().entries.get(path) {
            None => Stamp::Absent(ErrorKind::NotFound),
            Some((_, changes)) => Stamp::Present {
                len: 0,
                modified: None,
                identity: [*changes, 0, 0, 0],
            },
        }
    }

    fn locate(&self, _: &Path) -> Option<PathBuf> {
        None
    }
}
