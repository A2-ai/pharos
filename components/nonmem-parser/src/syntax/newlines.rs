//! Uniform newlines, and the offset mapping back to the text as written.

/// Where the CRs of CRLF pairs were removed. A lone CR becomes an LF in place and needs
/// no record.
#[derive(Debug, Default)]
pub(super) struct Newlines {
    /// The offset in the original text of each removed CR, in order.
    removed: Vec<usize>,
    /// The offset in the normalised text of the LF that each removed CR preceded.
    lf: Vec<usize>,
}

impl Newlines {
    pub(super) fn normalize(text: &str) -> (String, Newlines) {
        let mut out = String::with_capacity(text.len());
        let mut removed = Vec::new();
        let bytes = text.as_bytes();
        let mut copied = 0;
        for (i, &b) in bytes.iter().enumerate() {
            if b != b'\r' {
                continue;
            }
            out.push_str(&text[copied..i]);
            if bytes.get(i + 1) == Some(&b'\n') {
                removed.push(i);
            } else {
                out.push('\n');
            }
            copied = i + 1;
        }
        out.push_str(&text[copied..]);
        let lf = removed.iter().enumerate().map(|(k, cr)| cr - k).collect();
        (out, Newlines { removed, lf })
    }

    pub(super) fn to_original(&self, offset: usize) -> usize {
        offset + self.lf.partition_point(|&lf| lf < offset)
    }

    pub(super) fn to_normalized(&self, offset: usize) -> usize {
        offset - self.removed.partition_point(|&cr| cr < offset)
    }
}
