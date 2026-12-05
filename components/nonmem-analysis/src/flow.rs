//! Which assignments can reach each read of a variable, across `IF`, `ELSE` and
//! `DO WHILE`, and across records: `$PK` runs before `$DES`, `$AES` and `$ERROR`.

use std::collections::BTreeMap;

use nonmem_parser::syntax::RecordKind;

use crate::model::{Body, Model, StatementKind};

/// An assignment: the body and the statement.
pub type Site = (usize, usize);

/// What can reach a point for one variable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    /// The assignments that may have given the variable its value.
    pub defs: Vec<Site>,
    /// Some path reaches the point without any assignment.
    pub unassigned: bool,
}

/// Whether a variable is assigned by the end of a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assigned {
    Always,
    Sometimes,
    Never,
}

/// Reaching assignments for every read, and the state at the end of every body.
#[derive(Debug, Clone, Default)]
pub struct Flow {
    /// For each body and statement, one entry per name in its `reads`.
    reads: Vec<Vec<Vec<Reach>>>,
    exits: Vec<State>,
    /// While the flow is built: what each loop body assigns, by its `DO WHILE` statement.
    loops: BTreeMap<Site, State>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct State {
    vars: BTreeMap<String, Reach>,
    /// A line the parser could not read, or a verbatim line, may assign anything, so a
    /// variable not assigned on a path through it is not known to be unassigned.
    opaque: bool,
}

impl State {
    fn read(&self, name: &str) -> Reach {
        match self.vars.get(name) {
            Some(r) => Reach {
                defs: r.defs.clone(),
                unassigned: r.unassigned && !self.opaque,
            },
            None => Reach {
                defs: Vec::new(),
                unassigned: !self.opaque,
            },
        }
    }

    fn join(&self, other: &State) -> State {
        let mut vars = BTreeMap::new();
        for name in self.vars.keys().chain(other.vars.keys()) {
            let (a, b) = (self.read_raw(name), other.read_raw(name));
            let mut defs = a.defs.clone();
            for d in b.defs {
                if !defs.contains(&d) {
                    defs.push(d);
                }
            }
            defs.sort();
            vars.insert(
                name.clone(),
                Reach {
                    defs,
                    unassigned: a.unassigned || b.unassigned,
                },
            );
        }
        State {
            vars,
            opaque: self.opaque || other.opaque,
        }
    }

    /// This state with the assignments of `other` added as possible, as when a loop
    /// body may already have run. Whether a variable may be unassigned is unchanged.
    fn with_defs_of(&self, other: &State) -> State {
        let mut out = self.clone();
        for (name, r) in &other.vars {
            let entry = out.vars.entry(name.clone()).or_insert(Reach {
                defs: Vec::new(),
                unassigned: true,
            });
            for &d in &r.defs {
                if !entry.defs.contains(&d) {
                    entry.defs.push(d);
                }
            }
            entry.defs.sort();
        }
        out.opaque |= other.opaque;
        out
    }

    fn read_raw(&self, name: &str) -> Reach {
        self.vars.get(name).cloned().unwrap_or(Reach {
            defs: Vec::new(),
            unassigned: true,
        })
    }
}

/// The bodies whose assignments a body sees when it starts, in order.
pub fn sees(model: &Model, body: usize) -> Vec<usize> {
    let b = &model.bodies[body];
    let problem = model.records[b.record].problem;
    let earlier = |kinds: &[RecordKind]| -> Vec<usize> {
        model.bodies[..body]
            .iter()
            .enumerate()
            .filter(|(_, o)| model.records[o.record].problem == problem && kinds.contains(&o.kind))
            .map(|(i, _)| i)
            .collect()
    };
    match b.kind {
        RecordKind::Des | RecordKind::Error => earlier(&[RecordKind::Pk]),
        _ => Vec::new(),
    }
}

impl Flow {
    pub(crate) fn new(model: &Model) -> Flow {
        let mut flow = Flow {
            reads: model
                .bodies
                .iter()
                .map(|b| b.statements.iter().map(|_| Vec::new()).collect())
                .collect(),
            exits: Vec::new(),
            loops: BTreeMap::new(),
        };
        for (i, body) in model.bodies.iter().enumerate() {
            let mut start = State::default();
            for (k, &seen) in sees(model, i).iter().enumerate() {
                start = if k == 0 {
                    flow.exits[seen].clone()
                } else {
                    start.join(&flow.exits[seen])
                };
            }
            let children = children(body);
            let exit = flow.block(i, body, &children, &children[0], start);
            flow.exits.push(exit);
        }
        flow.loops.clear();
        flow
    }

    /// What reaches the `n`-th read of a statement.
    pub fn reach(&self, body: usize, statement: usize, n: usize) -> Option<&Reach> {
        self.reads.get(body)?.get(statement)?.get(n)
    }

    /// Whether `name` is assigned by the end of a body.
    pub fn assigned_at_exit(&self, body: usize, name: &str) -> Assigned {
        let Some(exit) = self.exits.get(body) else {
            return Assigned::Never;
        };
        match exit.vars.get(name) {
            None => Assigned::Never,
            Some(r) if r.defs.is_empty() => Assigned::Never,
            Some(r) if r.unassigned => Assigned::Sometimes,
            Some(_) => Assigned::Always,
        }
    }

    /// Whether a line that may assign anything comes before the end of a body.
    pub fn opaque_at_exit(&self, body: usize) -> bool {
        self.exits.get(body).is_some_and(|e| e.opaque)
    }

    fn block(
        &mut self,
        b: usize,
        body: &Body,
        children: &[Vec<usize>],
        list: &[usize],
        mut state: State,
    ) -> State {
        let mut k = 0;
        while k < list.len() {
            let s = list[k];
            let stmt = &body.statements[s];
            self.reads[b][s] = stmt.reads.iter().map(|r| state.read(&r.text)).collect();
            match stmt.kind {
                StatementKind::Assign => {
                    if let Some(t) = &stmt.target {
                        let entry = state.vars.entry(t.text.clone()).or_insert(Reach {
                            defs: Vec::new(),
                            unassigned: true,
                        });
                        // An array element leaves the other elements as they were.
                        if stmt.target_index.is_some() {
                            if !entry.defs.contains(&(b, s)) {
                                entry.defs.push((b, s));
                            }
                        } else {
                            *entry = Reach {
                                defs: vec![(b, s)],
                                unassigned: false,
                            };
                        }
                    }
                }
                StatementKind::If => {
                    let then = self.block(b, body, children, &children[s + 1], state.clone());
                    let other = match list.get(k + 1) {
                        Some(&e) if body.statements[e].kind == StatementKind::Else => {
                            k += 1;
                            self.block(b, body, children, &children[e + 1], state.clone())
                        }
                        _ => state.clone(),
                    };
                    state = then.join(&other);
                }
                StatementKind::DoWhile => {
                    // The body runs zero or more times, so every read in it can also see
                    // what the body itself assigns on an earlier pass. Those assignments do
                    // not depend on the state the loop starts in, so they are found once
                    // per loop. Walking the body twice instead would cost twice per level
                    // of nesting.
                    let inner = &children[s + 1];
                    let assigns = match self.loops.get(&(b, s)) {
                        Some(a) => a.clone(),
                        None => {
                            let a = self.block(b, body, children, inner, State::default());
                            self.loops.insert((b, s), a.clone());
                            a
                        }
                    };
                    let after = self.block(b, body, children, inner, state.with_defs_of(&assigns));
                    state = state.join(&after);
                    // The condition is read before every pass and after the last.
                    self.reads[b][s] = stmt.reads.iter().map(|r| state.read(&r.text)).collect();
                }
                StatementKind::Verbatim | StatementKind::Damaged => state.opaque = true,
                StatementKind::Else | StatementKind::Call | StatementKind::Exit => {}
            }
            k += 1;
        }
        state
    }
}

/// The children of each statement, at index `statement + 1`, and the top level at 0.
fn children(body: &Body) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); body.statements.len() + 1];
    for (i, s) in body.statements.iter().enumerate() {
        out[s.parent.map_or(0, |p| p + 1)].push(i);
    }
    out
}
