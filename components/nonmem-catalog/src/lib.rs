//! What NONMEM's control records, options, functions and PREDPP routines are, as typed
//! data, for tools that read control streams: completion, hover, and checks that need to
//! know the language rather than one file.
//!
//! The data lives in TOML files under `data/`, embedded at build time and read once. Each
//! entry has a short description in our own words and a [`Cite`] naming where the NONMEM
//! guides (version 7.5 unless the citation says otherwise) document it.
//!
//! Names resolve as NM-TRAN resolves them: in any case, by full name, by alias, or by an
//! unambiguous abbreviation where abbreviating is allowed. See [`Resolved`].

mod model;
mod resolve;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::LazyLock;

pub use model::*;
pub use resolve::Resolved;

/// Every part of the catalogue.
#[derive(Debug)]
pub struct Catalog {
    pub records: Vec<Record>,
    pub functions: Vec<Function>,
    pub advans: Vec<Advan>,
    pub trans: Vec<Trans>,
    /// Compartment parameters such as `S1`, `F2` and `ALAG1`.
    pub compartment_parameters: Vec<Variable>,
    /// Names PREDPP reserves, such as `A(n)` and `T`.
    pub reserved: Vec<Variable>,
    pub table_items: Vec<TableItem>,
    /// The columns `$TABLE` appends unless told not to.
    pub appended: Appended,
    pub rules: Rules,
    /// The guides that [`Cite::source`] refers to, by key.
    pub sources: BTreeMap<String, Source>,
}

/// The version of the catalogue's data.
pub const CATALOG_VERSION: &str = "1.0.0";

/// The NONMEM version the data describes.
pub const REFERENCE_VERSION: &str = "7.5";

static CATALOG: LazyLock<Catalog> = LazyLock::new(model::load);

/// The catalogue, read on first use.
pub fn catalog() -> &'static Catalog {
    &CATALOG
}

/// The record a name refers to, with or without its `$`.
pub fn record(name: &str) -> Resolved<'static, Record> {
    let name = name.strip_prefix('$').unwrap_or(name);
    resolve::resolve(&catalog().records, name, |r| {
        (r.name.as_str(), &r.aliases, r.min_length.map(usize::from))
    })
}

/// The functions of abbreviated code, and the parameter arrays `THETA`, `ETA`, `EPS`
/// and `ERR`, by name or alias, in any case.
pub fn function(name: &str) -> Option<&'static Function> {
    catalog()
        .functions
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case(name) || has(&f.aliases, name))
}

/// `ADVANn`.
pub fn advan(number: u32) -> Option<&'static Advan> {
    catalog().advans.iter().find(|a| a.number == number)
}

/// A TRANS routine, by name such as `TRANS2`.
pub fn trans(name: &str) -> Option<&'static Trans> {
    catalog()
        .trans
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
}

/// A `$TABLE` item, by name.
pub fn table_item(name: &str) -> Option<&'static TableItem> {
    catalog()
        .table_items
        .iter()
        .find(|i| i.name.eq_ignore_ascii_case(name))
}

/// A name PREDPP reserves or a compartment parameter, as written in code: `T`, `S2`,
/// `A(1)`. Indexed names such as `A(n)` match `A(1)`, `A(2)` and so on.
pub fn reserved(name: &str) -> Option<&'static Variable> {
    let c = catalog();
    c.reserved
        .iter()
        .chain(&c.compartment_parameters)
        .find(|v| v.matches(name))
}

fn has(names: &[String], name: &str) -> bool {
    names.iter().any(|n| n.eq_ignore_ascii_case(name))
}
