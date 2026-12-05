use super::*;
use crate::model::Model;
use crate::model::parameters::ParameterOrdering;
use crate::test_support::{fixtures, mutations};

fn matrix_names(entries: &[MatrixEntry], prefix: &str) -> Vec<(String, f64)> {
    entries
        .iter()
        .map(|e| (format!("{prefix}({},{})", e.row, e.col), e.parameter.value))
        .collect()
}

/// Check what `lowered` says against the model that strict parsing reads from the same
/// text: the same values, in the same order and with the same numbers, as far as the
/// numbering is certain.
fn agrees(lowered: &Lowered, model: &Model, input: &str) {
    let thetas = lowered.thetas().known();
    let expected = &model.thetas[..thetas.len()];
    assert!(
        thetas.iter().map(|t| &t.parameter).eq(expected),
        "{input:?}"
    );
    for (known, blocks, prefix) in [
        (
            lowered.omegas().known(),
            model.get_omega_parameters(ParameterOrdering::RowMajor),
            "OMEGA",
        ),
        (
            lowered.sigmas().known(),
            model.get_sigma_parameters(ParameterOrdering::RowMajor),
            "SIGMA",
        ),
    ] {
        let expected: Vec<_> = blocks
            .unwrap()
            .into_iter()
            .map(|e| (e.param_name, e.parameter.value))
            .take(known.len())
            .collect();
        assert_eq!(matrix_names(known, prefix), expected, "{input:?}");
    }
}

#[test]
fn lowering_reads_every_damaged_fixture() {
    for m in mutations() {
        for input in &m.inputs {
            let parse = parse(input);
            let lowered = parse.lower();
            let len = parse.text().len();
            for (i, t) in lowered.thetas().known().iter().enumerate() {
                assert_eq!(t.number, i + 1, "{input:?}");
                assert!(t.source.decl().end <= len);
            }
            for e in lowered
                .omegas()
                .known()
                .iter()
                .chain(lowered.sigmas().known())
            {
                assert!(e.source.decl().end <= len);
            }
            if let Ok(model) = Model::inner_parse(input) {
                assert_eq!(lowered.diagnostics(), &[], "{input:?}");
                agrees(&lowered, &model, input);
            }
        }
    }
}

#[test]
fn a_whole_fixture_lowers_as_the_model_does() {
    for (name, text) in fixtures() {
        let Ok(model) = Model::inner_parse(&text) else {
            continue;
        };
        let lowered = parse(&text).lower();
        agrees(&lowered, &model, &name);
        // Only a second problem, an MSFI file or a prior makes a whole fixture's
        // numbering uncertain.
        for reason in [
            lowered.thetas().uncertain(),
            lowered.omegas().uncertain(),
            lowered.sigmas().uncertain(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(
                matches!(
                    reason,
                    Uncertain::Problem { .. } | Uncertain::Msfi { .. } | Uncertain::Unread { .. }
                ),
                "{name}: {reason:?}"
            );
        }
        if lowered.thetas().uncertain().is_none() {
            assert_eq!(lowered.thetas().known().len(), model.thetas.len(), "{name}");
        }
    }
}

fn spans<'t>(text: &'t str, source: &ThetaSource) -> Vec<&'t str> {
    match source {
        ThetaSource::Explicit {
            decl,
            init,
            lower,
            upper,
            fix,
            label,
        } => [
            Some(decl),
            Some(init),
            lower.as_ref(),
            upper.as_ref(),
            fix.as_ref(),
            label.as_ref(),
        ]
        .into_iter()
        .map(|s| s.map_or("-", |s| &text[s.clone()]))
        .collect(),
        ThetaSource::Repeated { decl, of } => vec![&text[decl.clone()], ["", "1", "2", "3"][*of]],
    }
}

#[test]
fn where_each_theta_is_written() {
    let parse = parse("$PROBLEM x\n$THETA (0,1,2) FIX CL=(0,3)\n (1)x2 ; repeated\n");
    let lowered = parse.lower();
    let Params::Known(thetas) = lowered.thetas() else {
        panic!()
    };
    let text = parse.text();
    let got: Vec<_> = thetas
        .iter()
        .map(|t| (t.number, spans(text, &t.source)))
        .collect();
    assert_eq!(
        got,
        [
            (1, vec!["(0,1,2) FIX", "1", "0", "2", "FIX", "-"]),
            (2, vec!["CL=(0,3)", "3", "0", "-", "-", "CL"]),
            (3, vec!["(1)x2", "1", "-", "-", "-", "-"]),
            (4, vec!["(1)x2", "3"]),
        ]
    );
}

#[test]
fn where_each_matrix_element_is_written() {
    let parse = parse(
        "$PROBLEM x\n$OMEGA 0.1 CL=0.2\n$OMEGA BLOCK(2) VALUES(0.3,0.01)\n$OMEGA BLOCK(2) SAME(2)\n",
    );
    let lowered = parse.lower();
    let Params::Known(omegas) = lowered.omegas() else {
        panic!(
            "{:?} {:?}",
            lowered.omegas().uncertain(),
            lowered.diagnostics()
        )
    };
    let text = parse.text();
    let got: Vec<_> = omegas
        .iter()
        .map(|e| {
            let what = match &e.source {
                MatrixSource::Explicit { decl, value, label } => format!(
                    "{} {} {}",
                    &text[decl.clone()],
                    &text[value.clone()],
                    label.as_ref().map_or("-", |l| &text[l.clone()])
                ),
                MatrixSource::Values { decl } => text[decl.clone()].to_string(),
                MatrixSource::Same { decl, of } => format!("{} {of}", &text[decl.clone()]),
            };
            (e.row, e.col, e.parameter.value, what)
        })
        .collect();
    let row = |r, c, v, w: &str| (r, c, v, w.to_string());
    assert_eq!(
        got,
        [
            row(1, 1, 0.1, "0.1 0.1 -"),
            row(2, 2, 0.2, "CL=0.2 0.2 CL"),
            row(3, 3, 0.3, "VALUES(0.3,0.01)"),
            row(4, 3, 0.01, "VALUES(0.3,0.01)"),
            row(4, 4, 0.3, "VALUES(0.3,0.01)"),
            row(5, 5, 0.3, "SAME(2) 2"),
            row(6, 5, 0.01, "SAME(2) 3"),
            row(6, 6, 0.3, "SAME(2) 4"),
            row(7, 7, 0.3, "SAME(2) 2"),
            row(8, 7, 0.01, "SAME(2) 3"),
            row(8, 8, 0.3, "SAME(2) 4"),
        ]
    );
}

/// The numbers of the THETAs listed, and the text where the list stops.
fn thetas(text: &str) -> (Vec<usize>, Option<String>) {
    let parse = parse(text);
    let lowered = parse.lower();
    let params = lowered.thetas();
    let numbers = params.known().iter().map(|t| t.number).collect();
    let reason = params
        .uncertain()
        .map(|r| parse.text()[r.span()].to_string());
    (numbers, reason)
}

#[test]
fn numbering_stops_at_damage() {
    // The damaged value could have been an option that changes the whole record, so
    // none of its values is listed.
    assert_eq!(
        thetas("$PROBLEM x\n$THETA 1\n$THETA 2 (0,abc) 3\n$THETA 4\n"),
        (vec![1], Some("(0,abc) 3".into()))
    );
    // Damage to another kind of record does not matter.
    assert_eq!(
        thetas("$PROBLEM x\n$THETA 1\n$OMEGA (abc)\n$THETA 2\n"),
        (vec![1, 2], None)
    );
    // A `$` alone could have been any record.
    assert_eq!(
        thetas("$PROBLEM x\n$THETA 1\n$\n$THETA 2\n"),
        (vec![1], Some("$".into()))
    );
}

#[test]
fn numbering_stops_where_a_record_could_add_parameters() {
    assert_eq!(
        thetas("$PROBLEM a\n$THETA 1\n$PROBLEM b\n$THETA 2\n"),
        (vec![1], Some("$PROBLEM b".into()))
    );
    assert_eq!(
        thetas("$PROBLEM x\n$THETA 1\n$THETAP 2 FIX\n$THETA 3\n"),
        (vec![1], Some("$THETAP 2 FIX".into()))
    );
    assert_eq!(
        thetas("$PROBLEM x\n$THETA 1\n$PK\nINCLUDE more.inc\n$THETA 2\n"),
        (vec![1], Some("INCLUDE more.inc".into()))
    );
    let (known, reason) = thetas("$PROBLEM x\n$MSFI run1.msf\n$THETA 1\n");
    assert_eq!((known, reason.as_deref()), (vec![], Some("$MSFI run1.msf")));
}

#[test]
fn a_damaged_block_does_not_lend_its_place_to_a_later_same() {
    // Without the damaged block, the SAME would seem to copy the first BLOCK(2).
    let parse = parse(
        "$PROBLEM x\n$OMEGA BLOCK(2) 0.1 0.01 0.1\n$OMEGA BLOCK(2) 0.1 (abc) 0.1\n\
         $OMEGA BLOCK(2) SAME\n",
    );
    let lowered = parse.lower();
    let Params::Prefix { known, reason } = lowered.omegas() else {
        panic!()
    };
    assert_eq!(known.len(), 3);
    assert!(matches!(reason, Uncertain::Damaged { .. }));
    assert_eq!(&parse.text()[reason.span()], "(abc) 0.1");
    // The wrong count in the damaged block is the damage's doing, not a second problem.
    assert_eq!(lowered.diagnostics(), &[]);
}

#[test]
fn a_declaration_that_does_not_lower_stops_the_numbering() {
    let parse = parse("$PROBLEM x\n$OMEGA 0.1\n$OMEGA BLOCK(2) 0.1 0.2\n$OMEGA 0.3\n");
    let lowered = parse.lower();
    let Params::Prefix { known, reason } = lowered.omegas() else {
        panic!()
    };
    assert_eq!(known.len(), 1);
    assert!(matches!(reason, Uncertain::NotLowered { .. }));
    assert_eq!(&parse.text()[reason.span()], "$OMEGA BLOCK(2) 0.1 0.2");
    let codes: Vec<_> = lowered.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["matrix/block-value-count"]);
}

#[test]
fn a_huge_declaration_is_not_expanded() {
    for (text, known) in [
        ("$PROBLEM x\n$OMEGA BLOCK(1000000)\n", 0),
        (
            "$PROBLEM x\n$OMEGA 0.1\n$OMEGA BLOCK(100000) VALUES(0.1,0)\n$OMEGA 0.2\n",
            1,
        ),
        (
            "$PROBLEM x\n$OMEGA BLOCK(2) 0.1 0.01 0.1\n$OMEGA BLOCK(2) SAME(100000)\n",
            3,
        ),
        ("$PROBLEM x\n$OMEGA (0.1)x100001\n", 0),
    ] {
        let parse = parse(text);
        let lowered = parse.lower();
        let omegas = lowered.omegas();
        assert_eq!(omegas.known().len(), known, "{text:?}");
        assert!(
            matches!(omegas.uncertain(), Some(Uncertain::NotLowered { .. })),
            "{text:?}"
        );
    }
    let (known, reason) = thetas("$PROBLEM x\n$THETA 1\n$THETA (2)x100000\n");
    assert_eq!(
        (known, reason.as_deref()),
        (vec![1], Some("$THETA (2)x100000"))
    );
}

#[test]
fn a_repeat_count_that_cannot_be_read_stops_the_numbering() {
    for text in [
        "$PROBLEM x\n$THETA 1\n$THETA (1)x 2\n",
        "$PROBLEM x\n$THETA 1\n$THETA (1)xBAD 2\n",
        "$PROBLEM x\n$THETA 1\n$THETA (1)x99999999999999999999 2\n",
    ] {
        let (known, reason) = thetas(text);
        assert_eq!(known, [1], "{text:?}");
        assert!(reason.unwrap().starts_with("$THETA (1)x"), "{text:?}");
    }
}

#[test]
fn damage_in_a_record_with_values_withholds_the_record() {
    // Repairing `(abc)` into a value would turn VALUES off, so VALUES says nothing here.
    let parse = parse("$PROBLEM x\n$OMEGA 0.1\n$OMEGA BLOCK(1) VALUES(1,0)\n(abc)\n");
    let lowered = parse.lower();
    let Params::Prefix { known, reason } = lowered.omegas() else {
        panic!()
    };
    assert_eq!(known.len(), 1);
    assert_eq!(&parse.text()[reason.span()], "(abc)");
}

#[test]
fn values_that_values_makes_point_at_values() {
    let parse = parse("$PROBLEM x\n$OMEGA BLOCK(1) VALUES(0.3,0) (2)x0\n");
    let lowered = parse.lower();
    let Params::Known([entry]) = lowered.omegas() else {
        panic!()
    };
    let MatrixSource::Values { decl } = &entry.source else {
        panic!("{:?}", entry.source)
    };
    assert_eq!(&parse.text()[decl.clone()], "VALUES(0.3,0)");
}

#[test]
fn theta_transforms_withhold_every_theta() {
    for record in ["$THETAI", "$THI", "$THETAR", "$THR"] {
        let text = format!("$PROBLEM x\n$THETA 10\n{record}\nTHETA=THETAI/10.\n");
        let (known, reason) = thetas(&text);
        assert_eq!(known, Vec::<usize>::new(), "{text:?}");
        assert!(reason.unwrap().starts_with(record), "{text:?}");
    }
}

#[test]
fn a_theta_name_points_where_it_is_written() {
    let parse = parse("$PROBLEM x\n$THETA NAMES(A,C) B=1 2\n$THETA D=(3)x2 4\n");
    let lowered = parse.lower();
    let text = parse.text();
    let got: Vec<_> = lowered
        .thetas()
        .known()
        .iter()
        .map(|t| {
            let at = t.name.as_ref().map(|n| &text[n.clone()]);
            (t.parameter.name.as_deref(), at)
        })
        .collect();
    assert_eq!(
        got,
        [
            (Some("A"), Some("A")),
            (Some("C"), Some("C")),
            (Some("D"), Some("D")),
            (Some("D"), Some("D")),
            (None, None),
        ]
    );
    let ThetaSource::Explicit { label, .. } = &lowered.thetas().known()[0].source else {
        panic!()
    };
    assert_eq!(label.as_ref().map(|l| &text[l.clone()]), Some("B"));
}

#[test]
fn the_dataset_is_the_last_data_record_when_it_can_be_read() {
    let data = |text: &str| {
        let parse = parse(text);
        let lowered = parse.lower();
        lowered.data().map(|d| {
            let path = d.path.map(|p| parse.text()[p.clone()].to_string());
            (
                d.data.path.clone(),
                path,
                parse.text()[d.decl.clone()].to_string(),
            )
        })
    };
    assert_eq!(data("$PROBLEM x\n"), None);
    assert_eq!(
        data("$PROBLEM x\n$DATA old.csv\n$DATA 'new.csv' IGNORE=@\n"),
        Some((
            "new.csv".into(),
            Some("'new.csv'".into()),
            "$DATA 'new.csv' IGNORE=@".into()
        ))
    );
    assert_eq!(data("$PROBLEM x\n$DATA old.csv\n$DATA\n"), None);
    assert_eq!(data("$PROBLEM x\n$DATA old.csv\n$\n"), None);
    assert_eq!(data("$PROBLEM x\n$DATA old.csv IGNORE=(\n$THETA 1\n"), None);
}

#[test]
fn input_columns_stop_at_damage() {
    let parse = parse("$PROBLEM x\n$INPUT ID TIME DOSE=AMT DATE=DROP\n$INPUT DV\n");
    let lowered = parse.lower();
    let Params::Known(columns) = lowered.input_columns() else {
        panic!()
    };
    let got: Vec<_> = columns
        .iter()
        .map(|c| (c.number, &parse.text()[c.decl.clone()]))
        .collect();
    assert_eq!(
        got,
        [
            (1, "ID"),
            (2, "TIME"),
            (3, "DOSE=AMT"),
            (4, "DATE=DROP"),
            (5, "DV")
        ]
    );
    let damaged = super::parse("$PROBLEM x\n$INPUT ID TIME=( DV\n");
    let lowered = damaged.lower();
    let columns = lowered.input_columns();
    assert_eq!(columns.known().len(), 1, "{:?}", damaged.diagnostics());
    // Damage that cannot start a column may belong to the one before it.
    for text in [
        "$PROBLEM x\n$INPUT ID DOSE(=AMT TIME\n",
        "$PROBLEM x\n$INPUT ID DOSE,=AMT TIME\n",
    ] {
        let damaged = super::parse(text);
        assert_eq!(damaged.lower().input_columns().known().len(), 1, "{text:?}");
    }
    assert!(matches!(
        columns.uncertain(),
        Some(Uncertain::Damaged { .. })
    ));
}

/// What a list of facts says, without token positions, which an inserted character
/// shifts.
fn facts(lowered: &Lowered) -> [Vec<String>; 4] {
    let matrix = |known: &[MatrixEntry]| {
        known
            .iter()
            .map(|e| {
                let p = &e.parameter;
                format!(
                    "{} {} {} {} {:?}",
                    e.row, e.col, p.value, e.block_fixed, p.name
                )
            })
            .collect()
    };
    [
        lowered
            .thetas()
            .known()
            .iter()
            .map(|t| {
                let p = &t.parameter;
                format!(
                    "{:?} {:?} {} {:?} {}",
                    p.name, p.lower, p.init, p.upper, p.fixed
                )
            })
            .collect(),
        matrix(lowered.omegas().known()),
        matrix(lowered.sigmas().known()),
        lowered
            .input_columns()
            .known()
            .iter()
            .map(|c| format!("{:?}", c.column.kind))
            .collect(),
    ]
}

/// An inserted character is damage that deleting it repairs. Whatever the damaged text
/// says it knows must hold for that repair too.
#[test]
fn what_damage_leaves_known_holds_after_the_repair() {
    let mut checked = 0;
    for m in mutations() {
        if m.kind != "character inserted" {
            continue;
        }
        let original = fixtures()
            .into_iter()
            .find(|(name, _)| *name == m.fixture)
            .unwrap()
            .1;
        if Model::inner_parse(&original).is_err() {
            continue;
        }
        let whole = parse(&original);
        let repaired = facts(&whole.lower());
        for input in &m.inputs {
            let damaged = parse(input);
            // Without new diagnostics the character made another valid text, not damage.
            if damaged.diagnostics().len() == whole.diagnostics().len() {
                continue;
            }
            checked += 1;
            let lowered = damaged.lower();
            let data = lowered.data().map(|d| d.data.path.clone());
            for (known, all) in facts(&lowered).iter().zip(&repaired) {
                assert!(all.starts_with(known), "{input:?}\n{known:#?}\n{all:#?}");
            }
            if let Some(path) = data {
                assert_eq!(
                    Some(path),
                    parse(&original).lower().data().map(|d| d.data.path.clone()),
                    "{input:?}"
                );
            }
        }
    }
    assert!(checked > 1000, "{checked}");
}
