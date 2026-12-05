//! The semantic model: what a control stream says, read once per revision.

pub mod body;
pub mod facts;
pub mod params;
pub mod records;

use std::ops::Range;

use nonmem_parser::syntax::{Lowered, Parse};

pub use body::{Body, Call, Name, Statement, StatementKind};
pub use facts::{Compartment, Routines, TableInfo, TableOption};
pub use params::{Effect, Index, ParamKind, ParamRef, Parameters};
pub use records::RecordInfo;

/// Everything read from one revision of a control stream.
#[derive(Debug, Clone)]
pub struct Model {
    pub records: Vec<RecordInfo>,
    /// One per record of abbreviated code, in order.
    pub bodies: Vec<Body>,
    pub parameters: Parameters,
    pub tables: Vec<TableInfo>,
    /// One per problem, by problem index: see [`Model::routines`].
    pub routines_by_problem: Vec<Routines>,
    /// Every problem's, in order: see [`Model::compartments_of`].
    pub compartments: Vec<Compartment>,
}

impl Model {
    pub(crate) fn new(parse: &Parse, lowered: &Lowered) -> Model {
        let records = RecordInfo::all(parse);
        let bodies: Vec<Body> = parse
            .records()
            .enumerate()
            .filter_map(|(i, r)| {
                let kind = r.kind()?;
                let code = r.code()?;
                records[i].is_code().then(|| Body::new(i, kind, &code))
            })
            .collect();
        let parameters = Parameters::new(lowered, &bodies, &records);
        Model {
            tables: facts::tables(parse),
            routines_by_problem: facts::routines(parse, &records),
            compartments: facts::compartments(parse, &records),
            records,
            bodies,
            parameters,
        }
    }

    /// The record whose region contains `offset`.
    pub fn record_at(&self, offset: usize) -> Option<(usize, &RecordInfo)> {
        let i = self.records.partition_point(|r| r.region.start <= offset);
        let i = i.checked_sub(1)?;
        let r = &self.records[i];
        (offset <= r.region.end).then_some((i, r))
    }

    /// The body of the record at `index`.
    pub fn body_of(&self, record: usize) -> Option<(usize, &Body)> {
        self.bodies
            .iter()
            .enumerate()
            .find(|(_, b)| b.record == record)
    }

    /// The text the analysis does not read for names: lines kept as written, lines it
    /// could not read, `CALL` statements, `$ABBREVIATED`, damaged records, and records of
    /// abbreviated code that are not read as code, such as `$MIX` and `$INFN`. A name
    /// written there may be assigned or used there, and those uses are not known.
    pub fn unread(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = self
            .bodies
            .iter()
            .flat_map(|b| &b.statements)
            .filter(|s| {
                matches!(
                    s.kind,
                    StatementKind::Verbatim | StatementKind::Damaged | StatementKind::Call
                )
            })
            .map(|s| s.span.clone())
            .collect();
        for (i, r) in self.records.iter().enumerate() {
            let code = r.catalog.is_some_and(|c| c.abbreviated_code);
            let abbr = r.canonical_name() == Some("ABBREVIATED");
            if (code && self.body_of(i).is_none()) || abbr || r.damaged {
                out.push(r.span.clone());
            }
        }
        out.sort_by_key(|r| (r.start, r.end));
        out
    }

    /// The `ADVAN` and `TRANS` that a problem's `$SUBROUTINES` choose.
    pub fn routines(&self, problem: usize) -> &Routines {
        static NONE: Routines = Routines {
            advan: None,
            trans: None,
        };
        self.routines_by_problem.get(problem).unwrap_or(&NONE)
    }

    /// The compartments a problem's `$MODEL` lists.
    pub fn compartments_of(&self, problem: usize) -> impl Iterator<Item = &Compartment> {
        self.compartments
            .iter()
            .filter(move |c| c.problem == problem)
    }

    /// The number of `$PROBLEM` records.
    pub fn problems(&self) -> usize {
        self.records
            .iter()
            .filter(|r| r.kind == Some(nonmem_parser::syntax::RecordKind::Problem))
            .count()
    }
}
