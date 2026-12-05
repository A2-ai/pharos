//! File watchers for the data files of open documents.
//!
//! When the client can register watchers dynamically, the server asks it to watch exactly
//! the data files it has planned to read, not the whole workspace, and re-registers when
//! that set changes. Events for other paths are ignored. A client that cannot watch
//! still gets changes through polling and saves.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lsp_types as lsp;
use lsp_types::notification::{DidChangeWatchedFiles, Notification as _};
use serde_json::Value;

use crate::convert;

/// The watchers registered with the client.
#[derive(Debug, Default)]
pub(crate) struct Watches {
    registered: Option<Registered>,
    registrations: u64,
}

#[derive(Debug)]
struct Registered {
    id: String,
    paths: BTreeSet<PathBuf>,
}

impl Watches {
    /// The client requests (method and parameters) that make its watchers cover exactly
    /// `paths`.
    pub fn update(
        &mut self,
        paths: BTreeSet<PathBuf>,
        relative: bool,
    ) -> Vec<(&'static str, Value)> {
        let current = self.registered.as_ref().map(|r| &r.paths);
        if current == Some(&paths) || (current.is_none() && paths.is_empty()) {
            return Vec::new();
        }
        let mut requests = Vec::new();
        if let Some(old) = self.registered.take() {
            let params = lsp::UnregistrationParams {
                unregisterations: vec![lsp::Unregistration {
                    id: old.id,
                    method: DidChangeWatchedFiles::METHOD.into(),
                }],
            };
            requests.push(("client/unregisterCapability", to_value(params)));
        }
        if !paths.is_empty() {
            self.registrations += 1;
            let id = format!("nonmem-data-files-{}", self.registrations);
            let options = lsp::DidChangeWatchedFilesRegistrationOptions {
                watchers: paths.iter().filter_map(|p| watcher(p, relative)).collect(),
            };
            let params = lsp::RegistrationParams {
                registrations: vec![lsp::Registration {
                    id: id.clone(),
                    method: DidChangeWatchedFiles::METHOD.into(),
                    register_options: Some(to_value(options)),
                }],
            };
            requests.push(("client/registerCapability", to_value(params)));
            self.registered = Some(Registered { id, paths });
        }
        requests
    }
}

fn to_value(params: impl serde::Serialize) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

/// Characters that mean something in a glob pattern.
fn has_glob_characters(s: &str) -> bool {
    s.contains(['*', '?', '[', ']', '{', '}'])
}

/// A watcher for one file. `None` when it cannot be written as a pattern; polling still
/// notices changes to such a file.
fn watcher(path: &Path, relative: bool) -> Option<lsp::FileSystemWatcher> {
    let glob_pattern = if relative {
        let name = path.file_name()?.to_str()?;
        let base = convert::file_uri(path.parent()?)?;
        // A name with glob characters cannot be written as a pattern: watch the files of
        // its directory, and let the event filter pick it out.
        let pattern = if has_glob_characters(name) {
            "*".to_string()
        } else {
            name.to_string()
        };
        lsp::GlobPattern::Relative(lsp::RelativePattern {
            base_uri: lsp::OneOf::Right(base),
            pattern,
        })
    } else {
        // Patterns separate steps with forward slashes on every system.
        let full = path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
        if has_glob_characters(&full) {
            return None;
        }
        lsp::GlobPattern::String(full)
    };
    // The default kinds: created, changed and deleted.
    Some(lsp::FileSystemWatcher {
        glob_pattern,
        kind: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn registrations_follow_the_set_of_paths() {
        let mut watches = Watches::default();
        assert!(watches.update(set(&[]), false).is_empty());
        let first = watches.update(set(&["/m/d.csv"]), false);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, "client/registerCapability");
        let watchers = &first[0].1["registrations"][0]["registerOptions"]["watchers"];
        assert_eq!(watchers[0]["globPattern"], "/m/d.csv");
        assert!(watches.update(set(&["/m/d.csv"]), false).is_empty());
        let second = watches.update(set(&["/m/d.csv", "/m/e.csv"]), false);
        let methods: Vec<_> = second.iter().map(|r| r.0).collect();
        assert_eq!(
            methods,
            ["client/unregisterCapability", "client/registerCapability"]
        );
        assert_eq!(
            second[0].1["unregisterations"][0]["id"],
            first[0].1["registrations"][0]["id"]
        );
        let last = watches.update(set(&[]), false);
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].0, "client/unregisterCapability");
    }

    #[test]
    fn relative_patterns_name_the_file_in_its_directory() {
        #[cfg(not(windows))]
        let (dir, base_uri) = ("/m/data", "file:///m/data");
        #[cfg(windows)]
        let (dir, base_uri) = (r"C:\m\data", "file:///C:/m/data");
        let dir = Path::new(dir);
        let w = watcher(&dir.join("d.csv"), true).unwrap();
        let lsp::GlobPattern::Relative(p) = w.glob_pattern else {
            panic!("expected a relative pattern");
        };
        assert_eq!(p.pattern, "d.csv");
        let lsp::OneOf::Right(base) = p.base_uri else {
            panic!("expected a base URI");
        };
        assert_eq!(base.as_str(), base_uri);
        let odd = watcher(&dir.join("d[1].csv"), true).unwrap();
        let lsp::GlobPattern::Relative(p) = odd.glob_pattern else {
            panic!("expected a relative pattern");
        };
        assert_eq!(p.pattern, "*");
        assert!(watcher(&dir.join("d[1].csv"), false).is_none());
    }
}
