//! Names the catalogue does not know: a record (`record/unknown`), an option
//! (`option/unknown`), and a value outside a documented list (`option/value`).
//!
//! Each stays silent where the catalogue cannot decide. A name resolves as NM-TRAN
//! resolves it: in full, by alias, or by three or more initial letters. The start of a
//! name, such as `$ES`, is a name being typed and is not reported.

use nonmem_catalog::{self as catalog, RecordOption, Resolved};
use nonmem_parser::syntax::{Item, ItemKind, Record};

use super::{
    Code, Context, Diagnostic, Severity, cased, did_you_mean, distance, name_shaped, nearest,
    or_list,
};

/// How far the catalogue's option list for a record can be trusted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Options {
    /// The list is complete: a word it does not name is not an option.
    Complete,
    /// The list is a subset, as for `$ESTIMATION`: only a word one letter from a listed
    /// option, and from no other, is reported.
    Partial,
}

/// The records whose option words are checked, and how.
fn checked(name: &str) -> Option<Options> {
    match name {
        "COVARIANCE" | "SUBROUTINES" => Some(Options::Complete),
        "ESTIMATION" => Some(Options::Partial),
        _ => None,
    }
}

pub(super) fn check(cx: &Context, out: &mut Vec<Diagnostic>) {
    let model = cx.a.model();
    for (i, info) in model.records.iter().enumerate() {
        let Some(record) = cx.records.get(i) else {
            continue;
        };
        if info.kind.is_none() && info.catalog.is_none() {
            unknown_record(record, out);
            continue;
        }
        let Some(entry) = info.catalog else { continue };
        if info.damaged {
            continue;
        }
        if let Some(how) = checked(&entry.name) {
            for item in record.items() {
                unknown_option(entry, &item, how, out);
            }
        }
        match entry.name.as_str() {
            "ESTIMATION" | "COVARIANCE" => values(entry, record, out),
            _ => {}
        }
    }
    routines(cx, out);
}

// record/unknown

fn record_spellings() -> impl Iterator<Item = (&'static str, &'static str)> {
    catalog::catalog().records.iter().flat_map(|r| {
        std::iter::once(r.name.as_str())
            .chain(r.aliases.iter().map(String::as_str))
            .map(move |n| (n, r.name.as_str()))
    })
}

fn unknown_record(record: &Record, out: &mut Vec<Diagnostic>) {
    let (Some(name), Some(header)) = (record.name(), record.header()) else {
        return;
    };
    let upper = name.to_ascii_uppercase();
    if !name_shaped(name) || record_spellings().any(|(n, _)| n.starts_with(&upper)) {
        return;
    }
    let message = match catalog::record(&upper) {
        Resolved::Ambiguous(hits) => {
            let names: Vec<String> = hits.iter().map(|r| format!("${}", r.name)).collect();
            format!(
                "{} could be the start of {}. Write more of the name.",
                header.text,
                or_list(&names)
            )
        }
        _ => format!("{} is not a NONMEM record.", header.text),
    };
    let mut suggestions: Vec<String> = Vec::new();
    let spellings: Vec<(&str, &str)> = record_spellings().collect();
    for n in nearest(&upper, spellings.iter().map(|(n, _)| *n)) {
        let canonical = spellings
            .iter()
            .find(|(s, _)| *s == n)
            .map_or(n, |(_, c)| *c);
        let s = format!("${}", cased(name, canonical));
        if !suggestions.contains(&s) {
            suggestions.push(s);
        }
    }
    out.push(
        Diagnostic::new(
            Code::RecordUnknown,
            Severity::Warning,
            header.span.clone(),
            format!("{message}{}", did_you_mean(&suggestions)),
        )
        .replacements(&suggestions),
    );
}

// option/unknown

fn option_spellings(options: &[RecordOption]) -> impl Iterator<Item = (&str, &RecordOption)> {
    options.iter().flat_map(|o| {
        std::iter::once(o.name.as_str())
            .chain(o.aliases.iter().map(String::as_str))
            .map(move |n| (n, o))
    })
}

/// Whether a word is a documented value of one of the record's keyword options, such as
/// `ADVAN4` in `$SUBROUTINES`, which stands alone in the record.
fn standalone_value(entry: &catalog::Record, word: &str) -> bool {
    entry
        .options
        .iter()
        .any(|o| o.values.iter().any(|v| v.name.eq_ignore_ascii_case(word)))
        || ["ADVAN", "TRANS", "SS"].iter().any(|p| {
            word.len() > p.len()
                && word[..p.len()].eq_ignore_ascii_case(p)
                && word[p.len()..].bytes().all(|b| b.is_ascii_digit())
        })
}

fn unknown_option(entry: &catalog::Record, item: &Item, how: Options, out: &mut Vec<Diagnostic>) {
    if !matches!(item.kind(), ItemKind::Option | ItemKind::Word) {
        return;
    }
    let Some(key) = item.key() else { return };
    let word = key.text;
    let upper = word.to_ascii_uppercase();
    if !name_shaped(word)
        || !matches!(entry.option(word), Resolved::Unknown)
        || standalone_value(entry, word)
        || option_spellings(&entry.options).any(|(n, _)| n.starts_with(&upper))
    {
        return;
    }
    let (message, suggestions) = match how {
        Options::Complete => {
            let spellings: Vec<(&str, &RecordOption)> = option_spellings(&entry.options).collect();
            let mut suggestions: Vec<String> = Vec::new();
            for n in nearest(&upper, spellings.iter().map(|(n, _)| *n)) {
                let s = cased(word, n);
                if !suggestions.contains(&s) {
                    suggestions.push(s);
                }
            }
            (
                format!("{word} is not an option of ${}.", entry.name),
                suggestions,
            )
        }
        Options::Partial => {
            let Some(name) = misspelt(entry, &upper) else {
                return;
            };
            (
                format!(
                    "{word} is not an option of ${}; it is one letter from {name}.",
                    entry.name
                ),
                vec![cased(word, name)],
            )
        }
    };
    out.push(
        Diagnostic::new(
            Code::OptionUnknown,
            Severity::Warning,
            key.span.clone(),
            format!("{message}{}", did_you_mean(&suggestions)),
        )
        .replacements(&suggestions),
    );
}

/// Whether a word names an option of another record. An option the partial list lacks
/// often has the name of another record's.
fn option_elsewhere(entry: &catalog::Record, word: &str) -> bool {
    catalog::catalog().records.iter().any(|r| {
        r.name != entry.name
            && option_spellings(&r.options).any(|(n, _)| n.eq_ignore_ascii_case(word))
    })
}

/// In a record whose option list is partial: the one listed option a word misspells.
///
/// The word is one edit from a name or alias of four or more letters, with the same first
/// letter, and from no other option's. It is not reported when it may be an option the
/// list lacks: the name of another record's option; a listed name with letters added
/// (`REPEAT1`) or taken off the end; or one edit from a name that is itself one edit from
/// another option's, since such a family of names may have more members.
fn misspelt(entry: &catalog::Record, word: &str) -> Option<&'static str> {
    if word.len() < 4 || option_elsewhere(entry, word) {
        return None;
    }
    let spellings: Vec<(String, &str)> = option_spellings(&entry.options)
        .filter(|(n, _)| n.len() >= 4)
        .map(|(n, o)| (n.to_ascii_uppercase(), o.name.as_str()))
        .collect();
    let first = word.as_bytes()[0];
    let hits: Vec<&(String, &str)> = spellings
        .iter()
        .filter(|(n, _)| {
            n.as_bytes()[0] == first
                && !n.starts_with(word)
                && !word.starts_with(n.as_str())
                && distance(word, n) == 1
        })
        .collect();
    let (_, option) = hits.first()?;
    if hits.iter().any(|(_, o)| o != option) {
        return None;
    }
    let family = hits.iter().any(|(n, _)| {
        spellings
            .iter()
            .any(|(m, o)| o != option && distance(n, m) <= 1)
    });
    let option: &'static str = catalog::record(&entry.name)
        .found()?
        .options
        .iter()
        .find(|o| o.name == *option)?
        .name
        .as_str();
    (!family).then_some(option)
}

// option/value

/// The options whose documented values form a closed list worth checking.
fn closed(record: &str, option: &str) -> bool {
    matches!(
        (record, option),
        ("ESTIMATION", "METHOD") | ("COVARIANCE", "MATRIX")
    )
}

fn values(entry: &catalog::Record, record: &Record, out: &mut Vec<Diagnostic>) {
    for item in record.items() {
        if item.kind() != ItemKind::Option {
            continue;
        }
        let Some(key) = item.key() else { continue };
        let Some(option) = entry.option(key.text).found() else {
            continue;
        };
        if !closed(&entry.name, &option.name) {
            continue;
        }
        let values = item.values();
        let [value] = values.as_slice() else { continue };
        let word = value.text;
        let upper = word.to_ascii_uppercase();
        let spellings: Vec<&str> = option
            .values
            .iter()
            .flat_map(|v| {
                std::iter::once(v.name.as_str()).chain(v.aliases.iter().map(String::as_str))
            })
            .collect();
        if !word.chars().all(|c| c.is_ascii_alphanumeric())
            || !matches!(option.value(word), Resolved::Unknown)
            || spellings
                .iter()
                .any(|s| s.starts_with(&upper) && s.len() > upper.len())
        {
            continue;
        }
        let documented: Vec<String> = option
            .values
            .iter()
            .map(|v| match v.aliases.as_slice() {
                [] => v.name.clone(),
                aliases => format!("{} ({})", v.name, aliases.join(", ")),
            })
            .collect();
        let suggestions: Vec<String> = nearest(&upper, spellings.iter().copied())
            .into_iter()
            .map(|s| cased(word, s))
            .collect();
        out.push(
            Diagnostic::new(
                Code::OptionValue,
                Severity::Warning,
                value.span.clone(),
                format!(
                    "{word} is not a value of {}, which takes {}.{}",
                    option.name,
                    or_list(&documented),
                    did_you_mean(&suggestions)
                ),
            )
            .replacements(&suggestions),
        );
    }
}

/// `$SUBROUTINES`: an `ADVANn` PREDPP does not have, and a library `TRANSn` the chosen
/// ADVAN does not take. A TRANS routine of the user's own has another name and is not
/// judged. Each problem is judged by its own `$SUBROUTINES`.
fn routines(cx: &Context, out: &mut Vec<Diagnostic>) {
    for routines in &cx.a.model().routines_by_problem {
        problem_routines(cx, routines, out);
    }
}

fn problem_routines(cx: &Context, routines: &crate::model::Routines, out: &mut Vec<Diagnostic>) {
    let Some((advan, advan_span)) = &routines.advan else {
        return;
    };
    let Some(entry) = catalog::advan(*advan) else {
        let written = &cx.text()[advan_span.clone()];
        out.push(Diagnostic::new(
            Code::OptionValue,
            Severity::Warning,
            advan_span.clone(),
            format!("{written} is not a PREDPP routine. PREDPP has ADVAN1 to ADVAN18."),
        ));
        return;
    };
    let Some((trans, span)) = &routines.trans else {
        return;
    };
    let name = format!("TRANS{trans}");
    if catalog::trans(&name).is_none() || entry.trans(&name).is_some() {
        return;
    }
    let written = &cx.text()[span.clone()];
    // `TRANS=4` keeps its form: the number alone.
    let bare = written.contains('=');
    let listed: Vec<String> = entry.trans.iter().map(|t| t.name.clone()).collect();
    let suggestions: Vec<String> = listed
        .iter()
        .map(|t| {
            if bare {
                format!("TRANS={}", t.trim_start_matches("TRANS"))
            } else {
                cased(written, t)
            }
        })
        .collect();
    let mut d = Diagnostic::new(
        Code::OptionValue,
        Severity::Warning,
        span.clone(),
        format!(
            "{name} is not a TRANS routine of {}, which takes {}.",
            entry.name,
            or_list(&listed)
        ),
    )
    .related(advan_span.clone(), format!("{} is chosen here", entry.name));
    d = d.replacements(&suggestions);
    out.push(d);
}
