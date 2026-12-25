//! Skips tests whose outcome is known on the way to them. An inlined `next` ends by making a `Some` or a `None`, and
//! what follows starts by asking which one it is.
use super::{fuse, tail, tidy};
use rustc_public::{
    mir::*,
    ty::{AdtKind, RigidTy, Ty, TyKind},
};
use std::collections::HashMap;

/// A block with more statements than this is not worth having twice.
const SHORT: usize = 4;

/// What is known about a local at some point of a block.
#[derive(Clone, Copy, PartialEq)]
enum Known {
    /// Its variant, as the value `discriminant` gives.
    Variant(u128),
    Number(u128),
}
/// The discriminant of a variant of an enum. Those of the crate may get other variants while the program runs.
fn discriminant(t: Ty, v: rustc_public::ty::VariantIdx) -> Option<u128> {
    match t.kind() {
        TyKind::RigidTy(RigidTy::Adt(d, _)) if d.kind() == AdtKind::Enum && tail::of(t).is_none() => {
            Some(d.discriminant_for_variant(v).val)
        }
        _ => None,
    }
}
fn learn(known: &mut HashMap<Local, Known>, s: &StatementKind, addressed: &[bool], locals: &[LocalDecl]) {
    let new = match s {
        StatementKind::Assign(p, r) if p.projection.is_empty() && !addressed[p.local] => match r {
            Rvalue::Use(o, _) => match tidy::whole(o) {
                Some(l) => known.get(&l).copied(),
                None => fuse::bits(o).map(|n| Known::Number(n as u128)),
            },
            Rvalue::Aggregate(AggregateKind::Adt(_, v, ..), _) => {
                discriminant(locals[p.local].ty, *v).map(Known::Variant)
            }
            Rvalue::Discriminant(q) if q.projection.is_empty() => match known.get(&q.local) {
                Some(Known::Variant(n)) => Some(Known::Number(*n)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    if let Some(l) = tidy::changed(s) {
        known.remove(&l);
        if let Some(n) = new {
            known.insert(l, n);
        }
    }
}
/// Gives each block that leads to a test with a known outcome its own way past the test. Returns whether there was one.
pub fn known_branches(blocks: &mut [BasicBlock], locals: &[LocalDecl]) -> bool {
    let mut found = false;
    let tests = |b: &BasicBlock| {
        b.statements.len() <= SHORT && matches!(b.terminator.kind, TerminatorKind::SwitchInt { .. })
    };
    if !blocks
        .iter()
        .any(|b| matches!(b.terminator.kind, TerminatorKind::Goto { target } if tests(&blocks[target])))
    {
        return false;
    }
    let addressed = tidy::addressed(blocks, locals.len());
    for b in 0..blocks.len() {
        let TerminatorKind::Goto { target } = blocks[b].terminator.kind else {
            continue;
        };
        if target == b || !tests(&blocks[target]) {
            continue;
        }
        let mut known = HashMap::new();
        for s in blocks[b].statements.iter().chain(&blocks[target].statements) {
            learn(&mut known, &s.kind, &addressed, locals)
        }
        let TerminatorKind::SwitchInt { discr, targets } = &blocks[target].terminator.kind else {
            unreachable!("checked above")
        };
        let Some(Known::Number(n)) = tidy::whole(discr).and_then(|l| known.get(&l)) else {
            continue;
        };
        let to = targets.branches().find(|x| x.0 == *n).map_or(targets.otherwise(), |x| x.1);
        let mut more = blocks[target].statements.clone();
        blocks[b].statements.append(&mut more);
        blocks[b].terminator.kind = TerminatorKind::Goto { target: to };
        found = true
    }
    found
}
