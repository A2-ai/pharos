//! Records the commit the server is built from, for `--version` and `initialize`.
//!
//! From `git rev-parse --short HEAD` when the source is a git checkout, else from the
//! `NONMEM_LANGUAGE_SERVER_COMMIT` variable at build time (a source tarball has no `.git`),
//! else `unknown`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn main() {
    println!("cargo:rerun-if-env-changed=NONMEM_LANGUAGE_SERVER_COMMIT");
    println!("cargo:rerun-if-env-changed=GIT_DIR");
    let commit = git(&["rev-parse", "--short", "HEAD"])
        .or_else(|| {
            std::env::var("NONMEM_LANGUAGE_SERVER_COMMIT")
                .ok()
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    // Build again when HEAD moves: a checkout changes HEAD, and a commit changes the
    // branch it points to.
    let mut watched = vec![git(&["rev-parse", "--git-path", "HEAD"])];
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watched.push(git(&["rev-parse", "--git-path", &branch]));
        watched.push(git(&["rev-parse", "--git-path", "packed-refs"]));
    }
    for path in watched.into_iter().flatten() {
        if std::path::Path::new(&path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rustc-env=NONMEM_LANGUAGE_SERVER_BUILD_COMMIT={commit}");
}
