/// The control records the parser reads.
///
/// A record header is written as `$` plus a name. NM-TRAN accepts the full name, a few
/// historical aliases, and any unambiguous prefix of at least three letters. NONMEM has
/// more records than these (`$MODEL`, `$SIZES`, `$PRIOR` and others); the parser keeps
/// those as written without reading them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RecordKind {
    Problem,
    Input,
    Data,
    Subroutines,
    Theta,
    Omega,
    Sigma,
    Estimation,
    Table,
    Simulation,
    Covariance,
    Abbreviated,
    Pk,
    Error,
    Des,
    Pred,
    Msfi,
}

impl RecordKind {
    /// Every kind, in a fixed order.
    pub const ALL: &'static [RecordKind] = &[
        RecordKind::Problem,
        RecordKind::Input,
        RecordKind::Data,
        RecordKind::Subroutines,
        RecordKind::Theta,
        RecordKind::Omega,
        RecordKind::Sigma,
        RecordKind::Estimation,
        RecordKind::Table,
        RecordKind::Simulation,
        RecordKind::Covariance,
        RecordKind::Abbreviated,
        RecordKind::Pk,
        RecordKind::Error,
        RecordKind::Des,
        RecordKind::Pred,
        RecordKind::Msfi,
    ];

    /// The full name, without the `$`.
    pub fn name(self) -> &'static str {
        match self {
            RecordKind::Problem => "PROBLEM",
            RecordKind::Input => "INPUT",
            RecordKind::Data => "DATA",
            RecordKind::Subroutines => "SUBROUTINES",
            RecordKind::Theta => "THETA",
            RecordKind::Omega => "OMEGA",
            RecordKind::Sigma => "SIGMA",
            RecordKind::Estimation => "ESTIMATION",
            RecordKind::Table => "TABLE",
            RecordKind::Simulation => "SIMULATION",
            RecordKind::Covariance => "COVARIANCE",
            RecordKind::Abbreviated => "ABBREVIATED",
            RecordKind::Pk => "PK",
            RecordKind::Error => "ERROR",
            RecordKind::Des => "DES",
            RecordKind::Pred => "PRED",
            RecordKind::Msfi => "MSFI",
        }
    }

    /// Names that are not prefixes of the full name but mean the same record.
    fn aliases(self) -> &'static [&'static str] {
        match self {
            RecordKind::Input => &["INPT"],
            RecordKind::Theta => &["THTA"],
            RecordKind::Estimation => &["ESTIMATE", "ESTIMATES"],
            RecordKind::Covariance => &["COVR"],
            _ => &[],
        }
    }

    /// Resolve a record name as written (with or without the `$`, any case) to its kind.
    /// Returns `None` for unknown and ambiguous names.
    pub fn resolve(name: &str) -> Option<RecordKind> {
        let name = name.trim_start_matches('$').to_ascii_uppercase();

        if let Some(&kind) = Self::ALL
            .iter()
            .find(|k| k.name() == name || k.aliases().contains(&name.as_str()))
        {
            return Some(kind);
        }

        if name.len() >= 3 {
            let mut hits = Self::ALL.iter().filter(|k| k.name().starts_with(&name));
            if let (Some(&kind), None) = (hits.next(), hits.next()) {
                return Some(kind);
            }
        }

        None
    }
}
