//! The catalogue's types, and reading them from the embedded data.

use std::collections::BTreeMap;

use regex::Regex;
use serde::Deserialize;

use crate::resolve::{Resolved, resolve};
use crate::{CATALOG_VERSION, Catalog, REFERENCE_VERSION};

/// Where the NONMEM guides document an entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cite {
    /// A key of [`Catalog::sources`].
    pub source: String,
    /// The section, entry or page.
    pub at: String,
    /// The guides imply this rather than say it.
    #[serde(default)]
    pub inferred: bool,
}

/// A guide that citations refer to.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    pub version: String,
}

/// A control record.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// The full name, without the `$`.
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The shortest abbreviation NM-TRAN accepts. `None`: write it in full.
    pub min_length: Option<u8>,
    /// The record holds abbreviated code, like `$PK`.
    #[serde(default)]
    pub abbreviated_code: bool,
    pub repeatable: Option<Repeatable>,
    /// The first NONMEM version with the record, if later than 7.0.
    pub min_version: Option<String>,
    /// What must be in use for the record to mean anything, such as `PREDPP`.
    #[serde(default)]
    pub requires: Vec<String>,
    pub description: String,
    pub cite: Cite,
    /// Rules of the record's syntax and meaning.
    #[serde(default, rename = "rule")]
    pub rules: Vec<Rule>,
    /// Data items with a meaning of their own, for `$INPUT`.
    #[serde(default, rename = "data_item")]
    pub data_items: Vec<DataItem>,
    #[serde(default, rename = "option")]
    pub options: Vec<RecordOption>,
}

/// How several records of one kind combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Repeatable {
    /// They read as one record.
    Merged,
    /// Each is separate, like `$TABLE`.
    Separate,
    /// The guides do not say.
    Unknown,
}

impl Record {
    /// The option a word names. Options may be abbreviated to three characters or more
    /// unless [`RecordOption::no_abbreviation`] says otherwise.
    pub fn option(&self, word: &str) -> Resolved<'_, RecordOption> {
        resolve(&self.options, word, |o| {
            let min = (!o.no_abbreviation).then_some(3);
            (o.name.as_str(), &o.aliases, min)
        })
    }

    /// A data item of `$INPUT` with a meaning of its own, by name.
    pub fn data_item(&self, name: &str) -> Option<&DataItem> {
        self.data_items.iter().find(|d| d.matches(name))
    }

    /// A rule of the record, by its id.
    pub fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }
}

/// A rule, with where it is documented.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub text: String,
    pub cite: Cite,
}

/// An option of a record.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordOption {
    pub name: String,
    pub kind: OptionKind,
    pub value_type: Option<ValueType>,
    /// The value when the option is not given, as written.
    pub default: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The option must be written in full.
    #[serde(default)]
    pub no_abbreviation: bool,
    /// Options of a family, such as the options of one estimation method.
    pub group: Option<String>,
    pub min_version: Option<String>,
    pub description: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub cite: Cite,
    /// The values it documents, when they form a closed list.
    #[serde(default, rename = "value")]
    pub values: Vec<OptionValue>,
}

impl RecordOption {
    /// The documented value a word names, in full or abbreviated to three characters or
    /// more.
    pub fn value(&self, word: &str) -> Resolved<'_, OptionValue> {
        resolve(&self.values, word, |v| {
            (v.name.as_str(), &v.aliases, Some(3))
        })
    }
}

/// How an option is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OptionKind {
    /// On its own: `NOPRINT`.
    Flag,
    /// With a value: `METHOD=1`.
    Value,
    /// With a list: `ETAS(1:3)`.
    List,
    /// Either way.
    FlagOrValue,
}

/// What an option's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ValueType {
    Integer,
    Number,
    Filename,
    Label,
    Keyword,
    String,
    Format,
    List,
}

/// A documented value of an option.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionValue {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub description: Option<String>,
    pub cite: Cite,
}

/// A data item of `$INPUT` with a meaning of its own, such as `ID`, `DV` or `AMT`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataItem {
    pub name: String,
    /// For a family of names, such as `XVID1` to `XVID5`.
    pub pattern: Option<String>,
    pub category: Option<String>,
    pub min_version: Option<String>,
    /// It means something only with PREDPP.
    #[serde(default)]
    pub requires_predpp: bool,
    pub description: String,
    pub cite: Cite,
    #[serde(skip)]
    regex: Option<Regex>,
}

impl DataItem {
    fn matches(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self
                .regex
                .as_ref()
                .is_some_and(|r| r.is_match(&name.to_ascii_uppercase()))
    }
}

/// A function of abbreviated code.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Function {
    pub name: String,
    pub category: String,
    pub min_args: Option<u32>,
    /// `None`: any number.
    pub max_args: Option<u32>,
    #[serde(default)]
    pub arguments: Vec<String>,
    pub returns: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The records it may be used in, if not all.
    pub records: Option<Vec<String>>,
    pub min_version: Option<String>,
    pub description: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub cite: Cite,
}

/// A PREDPP model routine, `ADVANn`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advan {
    pub number: u32,
    pub name: String,
    pub family: String,
    /// Whether the model needs `$MODEL`.
    pub model_record: Option<Requirement>,
    /// Whether the model needs `$DES`.
    pub des_record: Option<Requirement>,
    #[serde(default)]
    pub tol_required: bool,
    pub description: String,
    pub cite: Cite,
    /// The compartments of an ADVAN with a fixed structure. Empty when `$MODEL`
    /// defines them.
    #[serde(default, rename = "compartment")]
    pub compartments: Vec<Compartment>,
    /// The TRANS routines it accepts, with the parameters each requires.
    #[serde(default, rename = "trans")]
    pub trans: Vec<AdvanTrans>,
}

impl Advan {
    /// A TRANS routine this ADVAN accepts, by name such as `TRANS2`.
    pub fn trans(&self, name: &str) -> Option<&AdvanTrans> {
        self.trans
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// The TRANS used when `$SUBROUTINES` names none.
    pub fn default_trans(&self) -> Option<&AdvanTrans> {
        self.trans.iter().find(|t| t.default)
    }
}

/// Whether a model needs a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Requirement {
    Required,
    NotUsed,
    /// It depends on how the model is set up.
    Conditional,
}

/// A compartment of an ADVAN with a fixed structure.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compartment {
    pub number: u32,
    pub name: String,
    pub default_dose: bool,
    pub default_observation: bool,
    pub initially_on: bool,
    pub on_off_allowed: bool,
    pub dose_allowed: bool,
    /// The output compartment.
    pub output: bool,
}

/// A TRANS routine as one ADVAN uses it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdvanTrans {
    pub name: String,
    /// Used when `$SUBROUTINES` names no TRANS.
    pub default: bool,
    #[serde(default)]
    pub notes: Vec<String>,
    pub cite: Cite,
    /// The parameters `$PK` must assign.
    #[serde(default)]
    pub required: Vec<RequiredParameter>,
}

/// A parameter that `$PK` must assign.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredParameter {
    pub name: String,
    pub description: String,
}

/// A TRANS routine.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trans {
    pub name: String,
    pub category: String,
    pub description: String,
    pub cite: Cite,
}

/// A name that PREDPP reserves, or a compartment parameter.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    /// As documented: `T`, `A(n)`, `Sn`.
    pub name: String,
    /// For an indexed name, the names it covers.
    pub pattern: Option<String>,
    pub default: Option<String>,
    /// The records whose code may read it.
    #[serde(default)]
    pub read: Vec<String>,
    /// The records whose code may assign it.
    #[serde(default)]
    pub write: Vec<String>,
    /// The ADVANs it applies to, if not all.
    pub advans: Option<Vec<String>>,
    pub description: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub cite: Cite,
    #[serde(skip)]
    regex: Option<Regex>,
}

impl Variable {
    /// Whether `name`, as written in code, is this variable.
    pub fn matches(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self
                .regex
                .as_ref()
                .is_some_and(|r| r.is_match(&name.to_ascii_uppercase()))
    }
}

/// An item `$TABLE` can write.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableItem {
    pub name: String,
    pub category: String,
    pub requires_records: Option<Vec<String>>,
    /// What the item needs to have a value, in words.
    pub requires_note: Option<String>,
    pub description: String,
    pub cite: Cite,
}

/// The columns `$TABLE` appends.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Appended {
    pub columns: Vec<String>,
    pub description: String,
    pub cite: Cite,
}

/// Rules of NONMEM that checks need as data.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    catalog_version: String,
    reference_version: String,
    /// The attributes a `$MODEL` compartment may have.
    pub model_attributes: Vec<String>,
    pub model_attributes_cite: Cite,
    /// The most `$TABLE` records one problem may have.
    pub max_tables: usize,
    pub max_tables_cite: Cite,
    /// `$TABLE` items that need empirical Bayes estimates from an earlier `$ESTIMATION`.
    pub conditional_items: Vec<String>,
    pub conditional_items_cite: Cite,
    /// Names each kind of abbreviated code may not use.
    pub forbidden: Vec<Forbidden>,
}

/// Names abbreviated code in one record may not use.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forbidden {
    pub record: String,
    pub names: Vec<String>,
    /// Names that may not be used with an index, such as `DADT(n)`.
    pub indexed: Vec<String>,
    /// The parameter arrays, `ETA`, `EPS` or `ERR`, that may not be used.
    pub parameters: Vec<String>,
    pub cite: Cite,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File<T> {
    catalog_version: String,
    reference_version: String,
    #[serde(flatten)]
    body: T,
}

#[derive(Deserialize)]
struct Records {
    record: Vec<Record>,
}

#[derive(Deserialize)]
struct Functions {
    function: Vec<Function>,
}

#[derive(Deserialize)]
struct Predpp {
    advan: Vec<Advan>,
    trans: Vec<Trans>,
    compartment_parameter: Vec<Variable>,
    reserved: Vec<Variable>,
}

#[derive(Deserialize)]
struct Tables {
    item: Vec<TableItem>,
    appended: Vec<Appended>,
}

fn read<T: for<'de> Deserialize<'de>>(name: &str, text: &str) -> T {
    let file: File<T> =
        toml::from_str(text).unwrap_or_else(|e| panic!("catalogue file {name}: {e}"));
    assert_eq!(file.catalog_version, CATALOG_VERSION, "{name}");
    assert_eq!(file.reference_version, REFERENCE_VERSION, "{name}");
    file.body
}

fn pattern(p: &Option<String>) -> Option<Regex> {
    p.as_deref()
        .map(|p| Regex::new(p).unwrap_or_else(|e| panic!("catalogue pattern {p}: {e}")))
}

pub(crate) fn load() -> Catalog {
    let mut records: Records = read("records.toml", include_str!("../data/records.toml"));
    let functions: Functions = read("functions.toml", include_str!("../data/functions.toml"));
    let mut predpp: Predpp = read("predpp.toml", include_str!("../data/predpp.toml"));
    let mut tables: Tables = read("tables.toml", include_str!("../data/tables.toml"));
    let rules: Rules = toml::from_str(include_str!("../data/rules.toml"))
        .unwrap_or_else(|e| panic!("catalogue file rules.toml: {e}"));
    assert_eq!(rules.catalog_version, CATALOG_VERSION);
    assert_eq!(rules.reference_version, REFERENCE_VERSION);
    let sources: BTreeMap<String, Source> = toml::from_str(include_str!("../data/sources.toml"))
        .unwrap_or_else(|e| panic!("catalogue file sources.toml: {e}"));

    for record in &mut records.record {
        for item in &mut record.data_items {
            item.regex = pattern(&item.pattern);
        }
    }
    for v in predpp
        .reserved
        .iter_mut()
        .chain(&mut predpp.compartment_parameter)
    {
        v.regex = pattern(&v.pattern);
    }
    Catalog {
        records: records.record,
        functions: functions.function,
        advans: predpp.advan,
        trans: predpp.trans,
        compartment_parameters: predpp.compartment_parameter,
        reserved: predpp.reserved,
        table_items: tables.item,
        appended: tables.appended.remove(0),
        rules,
        sources,
    }
}
