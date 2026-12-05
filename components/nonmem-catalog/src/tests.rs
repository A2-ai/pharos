use std::collections::BTreeSet;

use crate::*;

fn unique<'a>(what: &str, names: impl IntoIterator<Item = &'a str>) {
    let mut seen = BTreeSet::new();
    for name in names {
        assert!(
            seen.insert(name.to_ascii_uppercase()),
            "{what}: {name} twice"
        );
    }
}

fn all_cites() -> Vec<(&'static str, &'static Cite)> {
    let c = catalog();
    let mut out: Vec<(&str, &Cite)> = Vec::new();
    for r in &c.records {
        out.push((&r.name, &r.cite));
        out.extend(r.rules.iter().map(|x| (x.id.as_str(), &x.cite)));
        out.extend(r.data_items.iter().map(|x| (x.name.as_str(), &x.cite)));
        for o in &r.options {
            out.push((&o.name, &o.cite));
            out.extend(o.values.iter().map(|v| (v.name.as_str(), &v.cite)));
        }
    }
    out.extend(c.functions.iter().map(|f| (f.name.as_str(), &f.cite)));
    for a in &c.advans {
        out.push((&a.name, &a.cite));
        out.extend(a.trans.iter().map(|t| (t.name.as_str(), &t.cite)));
    }
    out.extend(c.trans.iter().map(|t| (t.name.as_str(), &t.cite)));
    out.extend(
        c.reserved
            .iter()
            .chain(&c.compartment_parameters)
            .map(|v| (v.name.as_str(), &v.cite)),
    );
    out.extend(c.table_items.iter().map(|i| (i.name.as_str(), &i.cite)));
    out.push(("appended", &c.appended.cite));
    out.extend(
        c.rules
            .forbidden
            .iter()
            .map(|f| (f.record.as_str(), &f.cite)),
    );
    out
}

#[test]
fn the_catalogue_loads() {
    let c = catalog();
    assert_eq!(c.records.len(), 57);
    assert_eq!(c.advans.len(), 18);
    assert!(c.functions.len() > 80);
    assert!(c.records.iter().map(|r| r.options.len()).sum::<usize>() > 450);
}

#[test]
fn names_are_unique() {
    let c = catalog();
    unique(
        "records",
        c.records.iter().flat_map(|r| {
            std::iter::once(&r.name)
                .chain(&r.aliases)
                .map(String::as_str)
        }),
    );
    for r in &c.records {
        unique(
            &r.name,
            r.options.iter().flat_map(|o| {
                std::iter::once(&o.name)
                    .chain(&o.aliases)
                    .map(String::as_str)
            }),
        );
        for o in &r.options {
            unique(&o.name, o.values.iter().map(|v| v.name.as_str()));
        }
    }
    unique(
        "functions",
        c.functions.iter().flat_map(|f| {
            std::iter::once(&f.name)
                .chain(&f.aliases)
                .map(String::as_str)
        }),
    );
    unique("advans", c.advans.iter().map(|a| a.name.as_str()));
    unique("table items", c.table_items.iter().map(|i| i.name.as_str()));
}

#[test]
fn every_entry_is_described_and_cited() {
    let c = catalog();
    for (name, cite) in all_cites() {
        assert!(
            c.sources.contains_key(&cite.source),
            "{name}: {}",
            cite.source
        );
        assert!(!cite.at.trim().is_empty(), "{name}");
    }
    let descriptions = c
        .records
        .iter()
        .map(|r| &r.description)
        .chain(
            c.records
                .iter()
                .flat_map(|r| r.options.iter().map(|o| &o.description)),
        )
        .chain(c.functions.iter().map(|f| &f.description))
        .chain(c.advans.iter().map(|a| &a.description))
        .chain(c.table_items.iter().map(|i| &i.description));
    for d in descriptions {
        assert!(!d.trim().is_empty());
    }
}

#[test]
fn predpp_entries_refer_to_each_other() {
    let c = catalog();
    for a in &c.advans {
        assert_eq!(a.name, format!("ADVAN{}", a.number));
        if !a.trans.is_empty() {
            assert_eq!(
                a.trans.iter().filter(|t| t.default).count(),
                1,
                "{}",
                a.name
            );
        }
        for t in &a.trans {
            assert!(trans(&t.name).is_some(), "{} {}", a.name, t.name);
        }
        let numbers: Vec<u32> = a.compartments.iter().map(|c| c.number).collect();
        assert!(
            numbers.iter().copied().eq(1..=numbers.len() as u32),
            "{}",
            a.name
        );
        assert!(a.compartments.iter().filter(|c| c.output).count() <= 1);
    }
    for v in c.reserved.iter().chain(&c.compartment_parameters) {
        for name in v.advans.iter().flatten() {
            let n: u32 = name.strip_prefix("ADVAN").unwrap().parse().unwrap();
            assert!(advan(n).is_some(), "{} {name}", v.name);
        }
    }
    for f in &c.rules.forbidden {
        assert!(record(&f.record).found().is_some(), "{}", f.record);
    }
}

#[test]
fn record_names_resolve_as_nm_tran_resolves_them() {
    let name = |word| record(word).found().map(|r| r.name.as_str());
    assert!(matches!(record("$THETA"), Resolved::Exact(_)));
    assert!(matches!(record("thta"), Resolved::Alias(_)));
    assert!(matches!(record("$EST"), Resolved::Abbreviation(_)));
    assert_eq!(name("$EST"), Some("ESTIMATION"));
    // THETAI and the like must be written in full, so THE abbreviates only THETA.
    assert_eq!(name("$THE"), Some("THETA"));
    assert_eq!(name("$THETAP"), Some("THETAP"));
    assert_eq!(name("$SIG"), Some("SIGMA"));
    assert_eq!(name("$SIM"), Some("SIMULATION"));
    assert_eq!(name("$MODEL"), Some("MODEL"));
    assert!(matches!(record("$SI"), Resolved::Unknown));
    assert!(matches!(record("$FOO"), Resolved::Unknown));
    assert!(matches!(record("$"), Resolved::Unknown));
}

#[test]
fn options_and_values_resolve() {
    let est = record("ESTIMATION").found().unwrap();
    let name = |word| est.option(word).found().map(|o| o.name.as_str());
    assert_eq!(name("METHOD"), Some("METHOD"));
    assert_eq!(name("meth"), Some("METHOD"));
    assert_eq!(name("MAX"), Some("MAXEVALS"));
    assert_eq!(name("INTER"), Some("INTERACTION"));
    assert!(matches!(est.option("NOS"), Resolved::Ambiguous(_)));
    assert!(matches!(est.option("ME"), Resolved::Unknown));
    // An option that must be written in full.
    let theta = record("THETA").found().unwrap();
    assert!(theta.option("NOABORTFIRST").found().is_some());
    assert!(theta.option("NOABORTF").found().is_none());
    let method = est.option("METHOD").found().unwrap();
    assert!(method.value("COND").found().is_some());
    let subs = record("SUBROUTINES").found().unwrap();
    let advans = subs.option("ADVAN").found().unwrap();
    assert!(advans.value("ADVAN13").found().is_some());
}

#[test]
fn functions_predpp_and_tables() {
    assert_eq!(function("dexp").unwrap().name, "EXP");
    assert_eq!(function("THETA").unwrap().category, "parameter");
    assert!(function("NOSUCH").is_none());
    let four = advan(4).unwrap();
    assert_eq!(four.default_trans().unwrap().name, "TRANS1");
    let required: Vec<_> = four
        .trans("TRANS4")
        .unwrap()
        .required
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert!(required.contains(&"CL") && required.contains(&"KA"));
    assert_eq!(four.compartments.len(), 4);
    assert_eq!(reserved("A(2)").unwrap().name, "A(n)");
    assert_eq!(reserved("S2").unwrap().name, "Sn");
    assert!(reserved("CL").is_none());
    assert!(table_item("CWRES").is_some());
    let input = record("INPUT").found().unwrap();
    assert!(input.data_item("dv").is_some());
    assert!(input.data_item("XVID3").is_some());
    assert!(catalog().rules.forbidden.iter().any(|f| f.record == "DES"));
}
