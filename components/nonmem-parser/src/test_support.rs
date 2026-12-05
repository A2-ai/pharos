//! Inputs shared by tests that compare parser behaviour across many damaged texts.

use std::path::PathBuf;

/// A fixture and the damaged variants generated from it.
pub(crate) struct Mutations {
    pub(crate) fixture: String,
    pub(crate) kind: &'static str,
    pub(crate) inputs: Vec<String>,
}

/// Characters inserted into fixtures: the ones that open or close structure.
const INSERTED: &[char] = &['$', '(', ')', '=', ',', '\'', '"'];

/// About this many insertion points per fixture, spread evenly over its text.
const INSERTION_POINTS: usize = 120;

/// Every `.mod` fixture of this crate, sorted by path.
pub(crate) fn fixtures() -> Vec<(String, String)> {
    let mut paths: Vec<PathBuf> = ["test_data/*.mod", "test_data/*/*.mod"]
        .iter()
        .flat_map(|pattern| glob::glob(pattern).unwrap())
        .map(Result::unwrap)
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            // Git may check fixtures out with CRLF line endings (Windows). The
            // inputs are generated from the LF text so they are the same everywhere.
            let text = fs_err::read_to_string(&path).unwrap().replace("\r\n", "\n");
            (path.display().to_string().replace('\\', "/"), text)
        })
        .collect()
}

/// For each fixture: every line deleted, every line duplicated, and each of
/// [`INSERTED`] inserted at evenly spaced character boundaries.
pub(crate) fn mutations() -> Vec<Mutations> {
    let mut out = Vec::new();
    for (fixture, text) in fixtures() {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let without = |skip: usize| -> String {
            let kept = lines.iter().enumerate().filter(|(i, _)| *i != skip);
            kept.map(|(_, l)| *l).collect()
        };
        let doubled = |twice: usize| -> String {
            let mut s = String::new();
            for (i, l) in lines.iter().enumerate() {
                s.push_str(l);
                if i == twice {
                    s.push_str(l);
                }
            }
            s
        };
        let boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let step = (boundaries.len() / INSERTION_POINTS).max(1);
        let mut inserted = Vec::new();
        for &offset in boundaries.iter().step_by(step) {
            for &c in INSERTED {
                let mut s = text.clone();
                s.insert(offset, c);
                inserted.push(s);
            }
        }
        out.push(Mutations {
            fixture: fixture.clone(),
            kind: "line deleted",
            inputs: (0..lines.len()).map(without).collect(),
        });
        out.push(Mutations {
            fixture: fixture.clone(),
            kind: "line doubled",
            inputs: (0..lines.len()).map(doubled).collect(),
        });
        out.push(Mutations {
            fixture,
            kind: "character inserted",
            inputs: inserted,
        });
    }
    out
}

/// 64-bit FNV-1a, a hash whose value does not depend on the Rust release.
#[derive(Clone, Copy)]
pub(crate) struct Fnv(u64);

impl Fnv {
    pub(crate) fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // Separate consecutive writes, so ("ab", "c") and ("a", "bc") differ.
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }

    pub(crate) fn finish(self) -> u64 {
        self.0
    }
}
