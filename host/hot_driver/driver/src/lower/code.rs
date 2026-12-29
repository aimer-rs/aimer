//! The code of one function on its way from rustc's MIR to bytecode: small library functions are put in the place of
//! their calls, and what that leaves behind is cleared away.
//!
//! Calling a function costs the interpreter far more than what `Cell::get` or `Range::next` does. rustc would inline
//! those too, but only into functions of the crate it compiles, and most calls are in library functions made for the
//! crate's types. A function of the crate itself is never inlined: an edit replaces functions one by one, and a loop
//! that already runs reaches the new version only through a call.
//!
//! What a function becomes depends on it and on library code alone, never on what was lowered before it. The caches
//! rely on that.
use super::{fold, parts, thread, tidy};
use crate::G;
use rustc_public::{
    CrateDef,
    mir::mono::{Instance, InstanceKind},
    mir::*,
    ty::{Abi, MirConst, RigidTy, TyKind},
};
use std::rc::Rc;

/// Statements and terminators a function may have to be inlined.
const SMALL: usize = 12;
/// Calls among them. One with more is a function that organizes others, and those take the time.
const CALLS: usize = 3;
/// How deep calls may lead from the function that is lowered, and how many blocks they may add to it.
const DEPTH: usize = 8;
const GROWTH: usize = 160;
/// How often the code of a function is simplified at most.
const ROUNDS: usize = 8;

#[derive(Clone)]
pub struct Code {
    pub blocks: Vec<BasicBlock>,
    pub locals: Vec<LocalDecl>,
    pub parameters: usize,
    /// The parameter that callers pass in pieces, by `extern "rust-call"`.
    pub spread: Option<Local>,
    /// The body each terminator comes from, which knows its place in the source.
    origin: Vec<Origin>,
}
#[derive(Clone)]
struct Origin {
    body: Rc<Body>,
    caller: Caller,
}
/// What a function that asks for its caller is told.
#[derive(Clone)]
pub enum Caller {
    /// The function does not ask. What it calls is told where in the function that is.
    Unasked,
    /// This place in the source, because it was inlined there.
    Here(MirConst),
    /// What its own caller passed.
    Passed,
}
/// Checks that rustc adds where a pointer is used, in a debug build. They only fail when unsafe code is wrong.
fn about_pointers(m: &AssertMessage) -> bool {
    use AssertMessage::*;
    matches!(
        m,
        MisalignedPointerDereference { .. }
            | NullPointerDereference
            | NullReferenceConstructed
            | InvalidEnumConstruction(_)
    )
}
impl Code {
    /// `own` tells functions of the crate from library functions, whose unsafe code is taken to be right. The standard
    /// library's checks of it are off as well, see `fuse::bits`.
    /// `asks` is for a function that asks for its caller.
    pub fn new(mut body: Body, own: bool, asks: bool) -> Code {
        let mut blocks = std::mem::take(&mut body.blocks);
        for b in &mut blocks {
            b.statements.retain(|s| tidy::is_lowered(&s.kind));
            for s in &mut b.statements {
                if let StatementKind::Assign(_, r) = &mut s.kind
                    && let Rvalue::CopyForDeref(p) | Rvalue::Reborrow(_, _, p) = r
                {
                    *r = Rvalue::Use(Operand::Copy(p.clone()), WithRetag::No)
                }
            }
            if !own
                && let TerminatorKind::Assert { msg, target, .. } = &b.terminator.kind
                && about_pointers(msg)
            {
                b.terminator.kind = TerminatorKind::Goto { target: *target }
            }
            if let TerminatorKind::Drop { place, target, .. } = &b.terminator.kind
                && let Ok(t) = place.ty(body.locals())
                && Instance::resolve_drop_in_place(t).is_empty_shim()
            {
                b.terminator.kind = TerminatorKind::Goto { target: *target }
            }
        }
        let mut c = Code {
            locals: body.locals().to_vec(),
            parameters: body.arg_locals().len(),
            spread: body.spread_arg(),
            origin: vec![],
            blocks,
        };
        let caller = if asks { Caller::Passed } else { Caller::Unasked };
        let body = Rc::new(body);
        c.origin = vec![Origin { body, caller }; c.blocks.len()];
        c
    }
    /// The place that a function called at the end of block `b` is told if it asks, and that a failed check there names.
    /// It is one in the source, or else the one the function itself was told.
    pub fn caller_location(&self, b: usize, end: &Terminator) -> Option<MirConst> {
        let Origin { body, caller } = &self.origin[b];
        match caller {
            Caller::Unasked => Some(body.caller_location(end, None)),
            Caller::Here(c) => Some(body.caller_location(end, Some(c.clone()))),
            Caller::Passed => {
                // rustc gives this back where the caller's place belongs, and no place is a truth value.
                let mark = MirConst::from_bool(true);
                Some(body.caller_location(end, Some(mark.clone()))).filter(|c| *c != mark)
            }
        }
    }
    /// Joins blocks that always follow each other, and settles branches and checks whose outcome is known.
    fn join(&mut self) {
        for b in &mut self.blocks {
            if let TerminatorKind::Assert { cond, expected, target, .. } = &b.terminator.kind
                && super::fuse::bits(cond) == Some(*expected as u64)
            {
                b.terminator.kind = TerminatorKind::Goto { target: *target }
            }
            if let TerminatorKind::SwitchInt { discr, targets } = &b.terminator.kind
                && let Some(v) = super::fuse::bits(discr)
            {
                let to = targets.branches().find(|x| x.0 == v as u128);
                b.terminator.kind = TerminatorKind::Goto {
                    target: to.map_or(targets.otherwise(), |x| x.1),
                }
            }
        }
        let (seen, mut before) = self.reached();
        for b in 0..self.blocks.len() {
            if !seen[b] {
                continue;
            }
            while let TerminatorKind::Goto { target } = self.blocks[b].terminator.kind
                && target != b
                && before[target] == 1
                && target != 0
            {
                // The empty block that stays behind is not reached any more.
                let mut next = std::mem::take(&mut self.blocks[target].statements);
                let end = TerminatorKind::Unreachable;
                let end = std::mem::replace(&mut self.blocks[target].terminator.kind, end);
                let info = self.blocks[target].terminator.source_info.clone();
                self.blocks[b].statements.append(&mut next);
                self.blocks[b].terminator = Terminator {
                    kind: end,
                    source_info: info,
                };
                self.origin[b] = self.origin[target].clone();
                before[target] = 0
            }
        }
    }
    /// Which blocks can run, and from how many places each is reached.
    fn reached(&self) -> (Vec<bool>, Vec<u32>) {
        let mut seen = vec![false; self.blocks.len()];
        let mut before = vec![0; self.blocks.len()];
        let mut todo = vec![0];
        while let Some(b) = todo.pop() {
            if std::mem::replace(&mut seen[b], true) {
                continue;
            }
            for s in self.blocks[b].terminator.successors() {
                before[s] += 1;
                todo.push(s)
            }
        }
        (seen, before)
    }
    /// Empties what cannot run, so that it does not count as a use of anything.
    fn clear(&mut self) {
        let (seen, _) = self.reached();
        for (b, _) in self.blocks.iter_mut().zip(seen).filter(|x| !x.1) {
            b.statements.clear();
            b.terminator.kind = TerminatorKind::Unreachable
        }
    }
    /// One step makes room for the next one, so they are repeated for as long as that helps.
    fn simplify(&mut self) {
        for _ in 0..ROUNDS {
            tidy::copies(self);
            let read = parts::parts(self);
            let folded = fold::constants(self);
            let skipped = thread::known_branches(&mut self.blocks, &self.locals);
            self.join();
            self.clear();
            if !(read || folded || skipped) {
                break;
            }
        }
        tidy::copies(self)
    }
    /// Statements, terminators that do something, and calls.
    fn size(&self) -> (usize, usize) {
        let (seen, _) = self.reached();
        let (mut all, mut calls) = (0, 0);
        for (b, _) in self.blocks.iter().zip(seen).filter(|x| x.1) {
            all += b.statements.len();
            match b.terminator.kind {
                TerminatorKind::Goto { .. } | TerminatorKind::Return | TerminatorKind::Unreachable => {}
                TerminatorKind::Call { .. } | TerminatorKind::Drop { .. } => {
                    all += 1;
                    calls += 1
                }
                _ => all += 1,
            }
        }
        (all, calls)
    }
}
/// The code of a function. In each method call, the place is that of the method's name: `Location::caller()` gives that
/// one, and in a chain over several lines it is on another line than where the expression starts.
pub fn body(i: Instance) -> Option<Body> {
    let mut b = i.body()?;
    // rustc has the code of these under another name, and they do not call methods.
    if i.kind == InstanceKind::Intrinsic {
        return Some(b);
    }
    rustc_middle::ty::tls::with(|tcx| {
        use rustc_public::rustc_internal::{internal, stable};
        let known = &tcx.instance_mir(internal(tcx, i).def).basic_blocks;
        for (b, known) in b.blocks.iter_mut().zip(known.iter()) {
            if let rustc_middle::mir::TerminatorKind::Call { fn_span, .. } = &known.terminator().kind
                && *fn_span != known.terminator().source_info.span
            {
                b.terminator.source_info.span = stable(*fn_span)
            }
        }
    });
    Some(b)
}
/// Whether a function has far too many blocks to become small. Most library functions do, and rustc knows it without
/// making their code for the types they are used with, which takes long.
fn large(i: Instance) -> bool {
    rustc_middle::ty::tls::with(|tcx| {
        let def = rustc_public::rustc_internal::internal(tcx, i).def;
        tcx.is_mir_available(def.def_id()) && tcx.instance_mir(def).basic_blocks.len() > 4 * SMALL
    })
}
impl G {
    /// The body of a library function that is small enough to be inlined.
    fn small(&mut self, i: Instance) -> Option<Rc<Code>> {
        if let Some(c) = self.small.get(&i) {
            return c.clone();
        }
        let c = self.small_body(i).map(Rc::new);
        self.small.insert(i, c.clone());
        c
    }
    fn small_body(&mut self, i: Instance) -> Option<Code> {
        if i.kind != InstanceKind::Item
            || crate::own::has(i.def.def_id())
            || i.is_foreign_item()
            || super::constructor(i).is_some()
            || matches!(i.ty().kind(), TyKind::RigidTy(RigidTy::Coroutine(..)))
            || large(i)
            || self.elsewhere(i).ok()?.is_some()
        {
            return None;
        }
        let b = body(i)?;
        let mut c = Code::new(b, false, i.requires_caller_location());
        c.simplify();
        let (all, calls) = c.size();
        (all <= SMALL && calls <= CALLS).then_some(c)
    }
    /// Makes the code ready to be lowered. Inlines what is worth it, if `inline` says so.
    pub fn prepare(&mut self, body: Body, own: bool, asks: bool, inline: bool) -> Code {
        let mut c = Code::new(body, own, asks);
        if !inline {
            c.simplify();
            return c;
        }
        // Blocks to look at, with the functions they were inlined through.
        let none: Rc<Vec<Instance>> = Rc::default();
        let mut todo: Vec<_> = (0..c.blocks.len()).rev().map(|b| (b, none.clone())).collect();
        let most = c.blocks.len() + GROWTH;
        let mut cleanup = cleanup_blocks(&c);
        while let Some((b, through)) = todo.pop() {
            // What runs during a panic is rare, and its panics have no way out.
            if cleanup[b] || through.len() >= DEPTH || c.blocks.len() > most {
                continue;
            }
            let Some(found) = self.inlined(&c, b, &through) else {
                continue;
            };
            let first = c.blocks.len();
            splice(&mut c, b, &found, &mut cleanup);
            let through = Rc::new([&through[..], &[found.function]].concat());
            todo.extend((first..c.blocks.len()).rev().map(|b| (b, through.clone())))
        }
        c.simplify();
        c
    }
    /// What to put in the place of the call at the end of block `b`.
    fn inlined(&mut self, c: &Code, b: usize, through: &[Instance]) -> Option<Found> {
        let TerminatorKind::Call {
            func,
            args,
            destination,
            target: Some(_),
            ..
        } = &c.blocks[b].terminator.kind
        else {
            return None;
        };
        // The place of the result is worked out before a call, but the inlined code gives it at its end.
        if tidy::depends(destination) {
            return None;
        }
        let t = func.ty(&c.locals).ok()?;
        let TyKind::RigidTy(RigidTy::FnDef(d, a)) = t.kind() else {
            return None;
        };
        let function = Instance::resolve(d, &a).ok()?;
        if through.contains(&function) {
            return None;
        }
        let code = self.small(function)?;
        let sized = |o: &Operand| {
            o.ty(&c.locals)
                .is_ok_and(|t| super::shape(t).is_ok_and(|s| s.is_sized()))
        };
        if !args.iter().all(sized) {
            return None;
        }
        let mut given = args.clone();
        if t.kind().fn_sig()?.skip_binder().abi == Abi::RustCall && code.spread.is_none() {
            let tuple = given.pop()?;
            let TyKind::RigidTy(RigidTy::Tuple(ts)) = tuple.ty(&c.locals).ok()?.kind() else {
                return None;
            };
            for (n, t) in ts.iter().enumerate() {
                let mut o = tuple.clone();
                let (Operand::Copy(p) | Operand::Move(p)) = &mut o else {
                    return None;
                };
                p.projection.push(ProjectionElem::Field(n, *t));
                given.push(o)
            }
        }
        (given.len() == code.parameters).then_some(Found {
            function,
            code,
            given,
        })
    }
}
/// A function to be inlined, with a value for each of its parameters.
struct Found {
    function: Instance,
    code: Rc<Code>,
    given: Vec<Operand>,
}

/// Puts the function in the place of the call at the end of block `b`.
fn splice(c: &mut Code, b: usize, found: &Found, cleanup: &mut Vec<bool>) {
    let callee = &found.code;
    let info = c.blocks[b].terminator.source_info.clone();
    let caller = match callee.origin[0].caller {
        Caller::Unasked => Caller::Unasked,
        _ => c.caller_location(b, &c.blocks[b].terminator).map_or(Caller::Passed, Caller::Here),
    };
    let (first, base) = (c.blocks.len(), c.locals.len());
    let call = std::mem::replace(
        &mut c.blocks[b].terminator.kind,
        TerminatorKind::Goto { target: first },
    );
    let TerminatorKind::Call {
        destination,
        target: Some(target),
        unwind,
        ..
    } = call
    else {
        unreachable!("`inlined` found a call that returns")
    };
    let set = |p: Place, o: Operand| Statement {
        kind: StatementKind::Assign(p, Rvalue::Use(o, WithRetag::No)),
        source_info: info.clone(),
    };
    c.locals.extend(callee.locals.iter().cloned());
    for (n, o) in found.given.iter().enumerate() {
        let s = set(Place::from(base + 1 + n), o.clone());
        c.blocks[b].statements.push(s)
    }
    let theirs = cleanup_blocks(callee);
    for (n, block) in callee.blocks.iter().enumerate() {
        let mut block = block.clone();
        tidy::renumber(&mut block, base);
        let k = &mut block.terminator.kind;
        redirect(k, first, if theirs[n] { None } else { Some(&unwind) });
        match k {
            TerminatorKind::Return => {
                let result = Operand::Move(Place::from(base));
                block.statements.push(set(destination.clone(), result));
                *k = TerminatorKind::Goto { target }
            }
            TerminatorKind::Resume => match unwind {
                UnwindAction::Cleanup(target) => *k = TerminatorKind::Goto { target },
                UnwindAction::Terminate => *k = TerminatorKind::Abort,
                _ => {}
            },
            _ => {}
        }
        c.blocks.push(block);
        c.origin.push(Origin {
            body: callee.origin[n].body.clone(),
            caller: caller.clone(),
        })
    }
    cleanup.extend(theirs)
}
/// Moves the targets of a terminator up by `by`. A panic that would have left the function goes where the call says.
fn redirect(k: &mut TerminatorKind, by: usize, out: Option<&UnwindAction>) {
    use TerminatorKind::*;
    match k {
        Goto { target } | Drop { target, .. } | Assert { target, .. } => *target += by,
        Call { target, .. } | InlineAsm { destination: target, .. } => {
            if let Some(t) = target {
                *t += by
            }
        }
        SwitchInt { targets, .. } => {
            *targets = SwitchTargets::new(
                targets.branches().map(|(v, t)| (v, t + by)).collect(),
                targets.otherwise() + by,
            )
        }
        Resume | Abort | Return | Unreachable => {}
    }
    if let Drop { unwind, .. } | Assert { unwind, .. } | Call { unwind, .. } | InlineAsm { unwind, .. } = k {
        match (&mut *unwind, out) {
            (UnwindAction::Cleanup(t), _) => *t += by,
            (UnwindAction::Continue, Some(out)) => *unwind = out.clone(),
            _ => {}
        }
    }
}
/// Blocks that only run during a panic.
fn cleanup_blocks(c: &Code) -> Vec<bool> {
    let mut is = vec![false; c.blocks.len()];
    let ways_out = c.blocks.iter().filter_map(|b| b.terminator.kind.unwind());
    let mut todo: Vec<usize> = ways_out
        .filter_map(|u| match u {
            UnwindAction::Cleanup(u) => Some(*u),
            _ => None,
        })
        .collect();
    while let Some(b) = todo.pop() {
        if !std::mem::replace(&mut is[b], true) {
            todo.extend(c.blocks[b].terminator.successors())
        }
    }
    is
}
