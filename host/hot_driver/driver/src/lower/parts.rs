//! Reads the parts of a value from where they came from. `next` packs its result in a `Some`, and a loop takes it out
//! again at once. Often nobody needs the `Some` after that.
use super::{Code, tail, tidy};
use rustc_public::{
    mir::*,
    ty::{AdtKind, VariantIdx},
};
use std::collections::HashMap;

/// A value that was put together in this block, while all its parts are still where they came from.
#[derive(Clone)]
struct Made {
    /// The variant, for an enum.
    variant: Option<VariantIdx>,
    parts: Vec<Operand>,
}
fn made(k: &AggregateKind, os: &[Operand], shared: &[bool]) -> Option<Made> {
    let variant = match k {
        AggregateKind::Tuple | AggregateKind::Closure(..) => None,
        AggregateKind::Adt(d, v, ..) => match d.kind() {
            AdtKind::Struct => None,
            AdtKind::Enum => Some(*v),
            AdtKind::Union => return None,
        },
        _ => return None,
    };
    // What a pointer leads to may change unseen, and so may a local whose address is known.
    let stays = |o: &Operand| tidy::place_of(o).is_none_or(|p| !shared[p.local] && !tidy::depends(p));
    let copy = |o: &Operand| match o {
        Operand::Move(p) => Operand::Copy(p.clone()),
        o => o.clone(),
    };
    os.iter().all(stays).then(|| Made {
        variant,
        parts: os.iter().map(copy).collect(),
    })
}
/// The operand to read in place of `p`, which is a part of a value in `known`.
fn source(known: &HashMap<Local, Made>, p: &Place) -> Option<Operand> {
    let m = known.get(&p.local)?;
    let (n, rest) = match (&p.projection[..], m.variant) {
        ([ProjectionElem::Field(n, _), rest @ ..], None) => (*n, rest),
        ([ProjectionElem::Downcast(v), ProjectionElem::Field(n, _), rest @ ..], Some(w)) if *v == w => (*n, rest),
        _ => return None,
    };
    let mut o = m.parts.get(n)?.clone();
    if !rest.is_empty() {
        // Only a place has parts that can be named.
        let Operand::Copy(q) = &mut o else { return None };
        q.projection.extend(rest.iter().cloned())
    }
    Some(o)
}
/// Rewrites one read. `overwritten` is what the same operation writes, maybe before it has read everything.
fn read(known: &HashMap<Local, Made>, overwritten: Option<Local>, t: tidy::Touch, found: &mut bool) {
    if let tidy::Touch::Read(o) = t
        && let Some(from) = tidy::place_of(o).and_then(|p| source(known, p))
        && tidy::place_of(&from).is_none_or(|p| Some(p.local) != overwritten)
    {
        *o = from;
        *found = true
    }
}
/// Returns whether it changed anything.
pub fn parts(c: &mut Code) -> bool {
    let makes = |s: &Statement| matches!(&s.kind, StatementKind::Assign(_, Rvalue::Aggregate(..)));
    if !c.blocks.iter().any(|b| b.statements.iter().any(makes)) {
        return false;
    }
    let mut found = false;
    let shared = tidy::addressed(&mut c.blocks, c.locals.len());
    for b in &mut c.blocks {
        let mut known: HashMap<Local, Made> = HashMap::new();
        for s in &mut b.statements {
            let written = tidy::changed(&s.kind);
            tidy::in_statement(&mut s.kind, &mut |t| read(&known, written, t, &mut found));
            let new = match &s.kind {
                StatementKind::Assign(p, r) if p.projection.is_empty() && !shared[p.local] => match r {
                    Rvalue::Aggregate(k, os) if tail::of(c.locals[p.local].ty).is_none() => made(k, os, &shared),
                    Rvalue::Use(o, _) => tidy::whole(o).and_then(|l| known.get(&l).cloned()),
                    _ => None,
                },
                _ => None,
            };
            let Some(w) = written else { continue };
            let from = |o: &Operand| tidy::place_of(o).is_some_and(|p| p.local == w);
            known.retain(|l, m| *l != w && !m.parts.iter().any(from));
            if let Some(m) = new.filter(|m| !m.parts.iter().any(from)) {
                known.insert(w, m);
            }
        }
        let k = &mut b.terminator.kind;
        let written = match k {
            TerminatorKind::Call { destination, .. } => Some(destination.local),
            _ => None,
        };
        tidy::in_terminator(k, &mut |t| read(&known, written, t, &mut found))
    }
    found
}
