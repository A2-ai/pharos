//! NM-TRAN's rule for names: full name, alias, or an unambiguous abbreviation.

/// What a name refers to.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved<'a, T> {
    /// The full name.
    Exact(&'a T),
    /// One of its other names.
    Alias(&'a T),
    /// The start of exactly one name that may be abbreviated, at least as long as the
    /// shortest abbreviation allowed.
    Abbreviation(&'a T),
    /// The start of more than one name. NM-TRAN reads it as none of them.
    Ambiguous(Vec<&'a T>),
    Unknown,
}

impl<'a, T> Resolved<'a, T> {
    /// The entry, if the name refers to exactly one.
    pub fn found(&self) -> Option<&'a T> {
        match self {
            Resolved::Exact(t) | Resolved::Alias(t) | Resolved::Abbreviation(t) => Some(t),
            Resolved::Ambiguous(_) | Resolved::Unknown => None,
        }
    }
}

/// Resolve `word` among `items`. `names` gives each item's name, its aliases, and the
/// shortest abbreviation it allows (`None` when it must be written in full).
pub(crate) fn resolve<'a, T>(
    items: &'a [T],
    word: &str,
    names: impl Fn(&'a T) -> (&'a str, &'a Vec<String>, Option<usize>),
) -> Resolved<'a, T> {
    let word = word.to_ascii_uppercase();
    if word.is_empty() {
        return Resolved::Unknown;
    }
    if let Some(t) = items
        .iter()
        .find(|t| names(t).0.eq_ignore_ascii_case(&word))
    {
        return Resolved::Exact(t);
    }
    if let Some(t) = items
        .iter()
        .find(|t| names(t).1.iter().any(|a| a.eq_ignore_ascii_case(&word)))
    {
        return Resolved::Alias(t);
    }
    let hits: Vec<&T> = items
        .iter()
        .filter(|t| {
            let (name, aliases, min) = names(t);
            min.is_some_and(|min| {
                word.len() >= min
                    && std::iter::once(name)
                        .chain(aliases.iter().map(String::as_str))
                        .any(|n| n.to_ascii_uppercase().starts_with(&word))
            })
        })
        .collect();
    match hits.as_slice() {
        [] => Resolved::Unknown,
        [one] => Resolved::Abbreviation(one),
        _ => Resolved::Ambiguous(hits),
    }
}
