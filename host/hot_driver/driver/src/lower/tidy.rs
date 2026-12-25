//! Removes copies between locals, and finds out what can be lowered as one operation. rustc leaves copies like
//! `_4 = copy _1` in place, because LLVM removes them later, and inlining adds one for every argument and result.
use super::code::Code;
use rustc_public::mir::*;
use std::collections::HashMap;

/// How a statement or terminator touches a place.
pub enum Touch<'a> {
    Read(&'a mut Operand),
    /// Read in place, without a copy: the operand of `discriminant`, `len` and the like.
    Look(&'a mut Place),
    /// Its address is taken, so it can change behind the scenes.
    Address(&'a mut Place),
    Write(&'a mut Place),
}
fn in_rvalue(r: &mut Rvalue, f: &mut dyn FnMut(Touch)) {
    match r {
        Rvalue::AddressOf(_, p) | Rvalue::Ref(_, _, p) => f(Touch::Address(p)),
        Rvalue::Aggregate(_, os) => os.iter_mut().for_each(|o| f(Touch::Read(o))),
        Rvalue::BinaryOp(_, a, b) | Rvalue::CheckedBinaryOp(_, a, b) => {
            f(Touch::Read(a));
            f(Touch::Read(b))
        }
        Rvalue::Cast(_, o, _)
        | Rvalue::Repeat(o, _)
        | Rvalue::UnaryOp(_, o)
        | Rvalue::Use(o, _) => f(Touch::Read(o)),
        Rvalue::CopyForDeref(p)
        | Rvalue::Discriminant(p)
        | Rvalue::Len(p)
        | Rvalue::Reborrow(_, _, p) => f(Touch::Look(p)),
        Rvalue::ThreadLocalRef(_) => {}
    }
}
pub fn in_statement(s: &mut StatementKind, f: &mut dyn FnMut(Touch)) {
    match s {
        StatementKind::Assign(p, r) => {
            in_rvalue(r, f);
            f(Touch::Write(p))
        }
        StatementKind::SetDiscriminant { place, .. } => f(Touch::Write(place)),
        StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(c)) => {
            for o in [&mut c.src, &mut c.dst, &mut c.count] {
                f(Touch::Read(o))
            }
        }
        // The rest is not lowered.
        _ => {}
    }
}
/// The operands in an assertion's message are not lowered, so they are left out.
pub fn in_terminator(t: &mut TerminatorKind, f: &mut dyn FnMut(Touch)) {
    match t {
        TerminatorKind::SwitchInt { discr, .. } => f(Touch::Read(discr)),
        TerminatorKind::Drop { place, .. } => f(Touch::Address(place)),
        TerminatorKind::Call {
            func,
            args,
            destination,
            ..
        } => {
            f(Touch::Read(func));
            args.iter_mut().for_each(|a| f(Touch::Read(a)));
            f(Touch::Write(destination))
        }
        TerminatorKind::Assert { cond, .. } => f(Touch::Read(cond)),
        TerminatorKind::InlineAsm { operands, .. } => {
            for o in operands {
                if let Some(p) = &mut o.in_value {
                    f(Touch::Read(p))
                }
                if let Some(p) = &mut o.out_place {
                    f(Touch::Write(p))
                }
            }
        }
        _ => {}
    }
}
pub fn place_of(o: &Operand) -> Option<&Place> {
    match o {
        Operand::Copy(p) | Operand::Move(p) => Some(p),
        _ => None,
    }
}
/// The local an operand is, if it is all of one.
pub fn whole(o: &Operand) -> Option<Local> {
    place_of(o).filter(|p| p.projection.is_empty()).map(|p| p.local)
}
fn through_pointer(p: &Place) -> bool {
    matches!(p.projection.first(), Some(ProjectionElem::Deref))
}

/// Whether where a place is depends on more than the function: on a pointer or an index.
pub fn depends(p: &Place) -> bool {
    let is = |e: &ProjectionElem| matches!(e, ProjectionElem::Deref | ProjectionElem::Index(_));
    p.projection.iter().any(is)
}
fn touched<'a>(t: &'a Touch) -> Option<&'a Place> {
    match t {
        Touch::Read(o) => place_of(o),
        Touch::Look(p) | Touch::Address(p) | Touch::Write(p) => Some(p),
    }
}

/// What happens to one local in the whole function.
#[derive(Clone, Copy, Default)]
pub struct Uses {
    /// Assignments to all of it.
    writes: u32,
    reads: u32,
    /// Reads of all of it.
    whole: u32,
    /// Reads of its first field only and of its second one only: the result and the flag of a checked operation.
    results: u32,
    flags: u32,
    /// It is written in part.
    partly: bool,
    /// Its address is taken, so it can change or be looked at behind the scenes.
    shared: bool,
    parameter: bool,
    result: bool,
}
impl Uses {
    /// Only the assignments and reads that were counted matter.
    fn plain(&self) -> bool {
        !(self.partly || self.shared || self.parameter || self.result)
    }
    /// Written in one place and read in one place, so nobody misses it if both become one operation.
    pub fn once(&self) -> bool {
        self.plain() && self.writes == 1 && self.reads == 1
    }
    /// The result of a checked operation whose flag is only looked at once.
    pub fn checked_once(&self) -> bool {
        self.plain() && self.writes == 1 && self.flags == 1 && self.reads == self.results + self.flags
    }
    /// It has one value from when it gets it.
    fn constant(&self) -> bool {
        !(self.partly || self.shared || self.result) && self.writes + self.parameter as u32 == 1
    }
}
fn count(c: &mut Code) -> Vec<Uses> {
    let mut uses = vec![Uses::default(); c.locals.len()];
    uses[0].result = true;
    for u in &mut uses[1..=c.parameters] {
        u.parameter = true
    }
    let mut see = |t: Touch| {
        let Some(p) = touched(&t) else { return };
        for e in &p.projection {
            if let ProjectionElem::Index(i) = e {
                uses[*i].reads += 1
            }
        }
        let u = &mut uses[p.local];
        if through_pointer(p) {
            u.reads += 1;
            return;
        }
        match t {
            Touch::Read(_) | Touch::Look(_) => {
                u.reads += 1;
                match p.projection.first() {
                    None => u.whole += matches!(t, Touch::Read(_)) as u32,
                    Some(ProjectionElem::Field(0, _)) => u.results += 1,
                    Some(ProjectionElem::Field(1, _)) => u.flags += 1,
                    _ => {}
                }
            }
            Touch::Address(_) => u.shared = true,
            Touch::Write(_) if p.projection.is_empty() => u.writes += 1,
            Touch::Write(_) => u.partly = true,
        }
    };
    for b in &mut c.blocks {
        for s in &mut b.statements {
            in_statement(&mut s.kind, &mut see)
        }
        in_terminator(&mut b.terminator.kind, &mut see)
    }
    uses
}
/// Moves the locals of an inlined function up by `by`.
pub fn renumber(b: &mut BasicBlock, by: usize) {
    let mut up = |t: Touch| {
        let p = match t {
            Touch::Read(Operand::Copy(p) | Operand::Move(p)) => p,
            Touch::Read(_) => return,
            Touch::Look(p) | Touch::Address(p) | Touch::Write(p) => p,
        };
        p.local += by;
        for e in &mut p.projection {
            if let ProjectionElem::Index(i) = e {
                *i += by
            }
        }
    };
    for s in &mut b.statements {
        in_statement(&mut s.kind, &mut up)
    }
    in_terminator(&mut b.terminator.kind, &mut up)
}

/// Replaces copies of what never changes everywhere. A local that is written once is only read after that, so when
/// it is a copy of another such local, both are the same wherever it is read.
fn propagate(c: &mut Code, uses: &[Uses]) {
    let mut same: HashMap<Local, Operand> = HashMap::new();
    // Pointers to places that stay where they are.
    let mut points: HashMap<Local, Place> = HashMap::new();
    for s in c.blocks.iter().flat_map(|b| &b.statements) {
        let StatementKind::Assign(p, r) = &s.kind else {
            continue;
        };
        let u = &uses[p.local];
        if !(p.projection.is_empty() && u.plain() && u.writes == 1) {
            continue;
        }
        if let Rvalue::Ref(_, _, q) | Rvalue::AddressOf(_, q) = r {
            let own = q.projection.get(through_pointer(q) as usize..).unwrap_or(&[]);
            let moves = |e: &ProjectionElem| matches!(e, ProjectionElem::Deref | ProjectionElem::Index(_));
            if (!through_pointer(q) || uses[q.local].constant()) && !own.iter().any(moves) {
                points.insert(p.local, q.clone());
            }
            continue;
        }
        let Rvalue::Use(o, _) = r else { continue };
        if let Some(l) = whole(o)
            && l != p.local
            && uses[l].constant()
        {
            same.insert(p.local, Operand::Copy(l.into()));
        } else if u.reads == u.whole && super::fuse::bits(o).is_some() {
            same.insert(p.local, o.clone());
        }
    }
    fn end(same: &HashMap<Local, Operand>, l: Local) -> Option<&Operand> {
        let mut o = same.get(&l)?;
        while let Some(next) = whole(o).and_then(|m| same.get(&m)) {
            o = next
        }
        Some(o)
    }
    // Of a constant only all of it can be read. This one keeps its copy.
    let parts: Vec<Local> = same
        .keys()
        .filter(|l| uses[**l].reads != uses[**l].whole)
        .filter(|l| end(&same, **l).is_some_and(|o| whole(o).is_none()))
        .copied()
        .collect();
    for l in parts {
        same.remove(&l);
    }
    if same.is_empty() && points.is_empty() {
        return;
    }
    for b in &mut c.blocks {
        b.statements.retain(|s| {
            !matches!(&s.kind, StatementKind::Assign(p, _) if p.projection.is_empty() && same.contains_key(&p.local))
        })
    }
    let end = |l: Local| end(&same, l);
    let local = |l: &mut Local| {
        if let Some(m) = end(*l).and_then(whole) {
            *l = m
        }
    };
    let mut replace = |t: Touch| {
        let p = match t {
            Touch::Read(o) => {
                if let Some(l) = whole(o)
                    && let Some(v) = end(l)
                {
                    *o = v.clone();
                    return;
                }
                if let Operand::Move(p) = o
                    && same.contains_key(&p.local)
                    && !through_pointer(p)
                {
                    *o = Operand::Copy(p.clone())
                }
                match o {
                    Operand::Copy(p) | Operand::Move(p) => p,
                    _ => return,
                }
            }
            Touch::Look(p) | Touch::Address(p) | Touch::Write(p) => p,
        };
        local(&mut p.local);
        // What a pointer to a known place leads to is that place. A pointer is made from earlier ones only.
        while through_pointer(p)
            && let Some(q) = points.get(&p.local)
        {
            let mut to = q.clone();
            to.projection.extend(p.projection.drain(1..));
            *p = to;
            local(&mut p.local)
        }
        for e in &mut p.projection {
            if let ProjectionElem::Index(i) = e {
                local(i)
            }
        }
    };
    for b in &mut c.blocks {
        for s in &mut b.statements {
            in_statement(&mut s.kind, &mut replace)
        }
        in_terminator(&mut b.terminator.kind, &mut replace)
    }
}
/// Puts what `from` says in the place of the local it was copied to. False when that cannot be written down.
fn replace_in_place(p: &mut Place, from: &Operand) -> bool {
    let Some(q) = place_of(from) else {
        return false;
    };
    let mut projection = q.projection.clone();
    projection.append(&mut p.projection);
    *p = Place {
        local: q.local,
        projection,
    };
    true
}
/// Operations that have read all their operands before they write the result, so that may be one of them.
fn reads_first(r: &Rvalue) -> bool {
    matches!(
        r,
        Rvalue::BinaryOp(..)
            | Rvalue::CheckedBinaryOp(..)
            | Rvalue::UnaryOp(UnOp::Not | UnOp::Neg, _)
            | Rvalue::Cast(CastKind::IntToInt, ..)
    )
}
/// Copies that wait in one block for their only reader: the local, the statement that sets it, and what it is.
type Waiting = HashMap<Local, (usize, Operand)>;
/// Lets one reader take from the source of a copy. Returns the statements nobody needs after that.
fn take(waiting: &mut Waiting, overwritten: Option<Local>, t: Touch, gone: &mut Vec<usize>) {
    let source_stays = |o: &Operand| {
        overwritten.is_none() || place_of(o).is_none_or(|p| Some(p.local) != overwritten)
    };
    let p = match t {
        Touch::Read(o) => {
            if let Some(l) = whole(o)
                && let Some((at, from)) = waiting.get(&l)
                && source_stays(from)
            {
                gone.push(*at);
                *o = from.clone();
                waiting.remove(&l);
                return;
            }
            // Part of a copy may be moved away, but then the source must stay as it is.
            if let Operand::Move(p) = o
                && let Some((_, Operand::Copy(_))) = waiting.get(&p.local)
                && !p.projection.contains(&ProjectionElem::Deref)
            {
                *o = Operand::Copy(p.clone())
            }
            match o {
                Operand::Copy(p) | Operand::Move(p) => p,
                _ => return,
            }
        }
        Touch::Look(p) => p,
        // Behind a pointer, only the pointer is read.
        Touch::Address(p) | Touch::Write(p) if through_pointer(p) => p,
        Touch::Address(p) | Touch::Write(p) => {
            indices(waiting, overwritten, p, gone);
            return;
        }
    };
    if let Some((at, from)) = waiting.get(&p.local)
        && source_stays(from)
        && replace_in_place(p, from)
    {
        let (at, l) = (*at, *waiting.iter().find(|w| w.1.0 == *at).expect("just found").0);
        gone.push(at);
        waiting.remove(&l);
    }
    indices(waiting, overwritten, p, gone)
}
fn indices(waiting: &mut Waiting, overwritten: Option<Local>, p: &mut Place, gone: &mut Vec<usize>) {
    for e in &mut p.projection {
        if let ProjectionElem::Index(i) = e
            && let Some((at, from)) = waiting.get(i)
            && let Some(l) = whole(from)
            && Some(l) != overwritten
        {
            gone.push(*at);
            waiting.remove(i);
            *i = l
        }
    }
}
/// Removes copies that are read once, in the block that makes them, while their source is still the same.
fn forward(b: &mut BasicBlock, uses: &[Uses]) {
    let mut waiting = Waiting::new();
    let mut gone = vec![];
    for i in 0..b.statements.len() {
        let s = &mut b.statements[i].kind;
        let written = match s {
            StatementKind::Assign(p, _) | StatementKind::SetDiscriminant { place: p, .. }
                if !through_pointer(p) =>
            {
                Some(p.local)
            }
            _ => None,
        };
        // Building a value in the place it is made from would destroy the source half way.
        let careful = match s {
            StatementKind::Assign(_, r) if reads_first(r) => None,
            _ => written,
        };
        in_statement(s, &mut |t| take(&mut waiting, careful, t, &mut gone));
        if let Some(w) = written {
            waiting.retain(|l, (_, o)| *l != w && place_of(o).is_none_or(|p| p.local != w))
        }
        if let StatementKind::Assign(p, Rvalue::Use(o, _)) = s
            && p.projection.is_empty()
            && uses[p.local].once()
        {
            // What a pointer leads to, or can lead to, may change before it is read.
            let fixed = match place_of(o) {
                None => true,
                Some(q) => !uses[q.local].shared && q.local != p.local && !depends(q),
            };
            if fixed {
                waiting.insert(p.local, (i, o.clone()));
            }
        }
    }
    let t = &mut b.terminator.kind;
    // The callee may write its result while it still reads an argument that was passed by address.
    let careful = match t {
        TerminatorKind::Call { destination, .. } => Some(destination.local),
        _ => None,
    };
    in_terminator(t, &mut |t| take(&mut waiting, careful, t, &mut gone));
    if !gone.is_empty() {
        let mut i = 0;
        b.statements.retain(|_| (!gone.contains(&i), i += 1).0)
    }
}
/// How far back the operation that made a value is looked for.
const NEAR: usize = 24;
/// Lets operations write to where their result is moved right after.
fn backward(c: &mut Code, uses: &[Uses]) {
    let mut before = vec![0; c.blocks.len()];
    // The call that leads to a block, if there is just one.
    let mut calls = vec![None; c.blocks.len()];
    for (i, b) in c.blocks.iter().enumerate() {
        for s in b.terminator.successors() {
            before[s] += 1;
            calls[s] = Some(i)
        }
    }
    for b in 0..c.blocks.len() {
        let mut j = 0;
        while j < c.blocks[b].statements.len() {
            if retarget(c, uses, b, j, calls[b].filter(|p| before[b] == 1 && *p != b)) {
                c.blocks[b].statements.remove(j);
            } else {
                j += 1
            }
        }
    }
}
/// Whether the statement at `j` moves a result that is now written to the right place at once.
fn retarget(c: &mut Code, uses: &[Uses], b: usize, j: usize, call: Option<usize>) -> bool {
    let StatementKind::Assign(to, Rvalue::Use(o, _)) = &c.blocks[b].statements[j].kind else {
        return false;
    };
    let Some(from) = whole(o) else { return false };
    if !uses[from].once() || uses[to.local].shared || depends(to) || to.local == from {
        return false;
    }
    let to = to.clone();
    let touches = |t: Touch, found: &mut bool| {
        if let Some(p) = touched(&t) {
            let index = |e: &ProjectionElem| matches!(e, ProjectionElem::Index(i) if *i == to.local);
            *found |= p.local == to.local || p.projection.iter().any(index)
        }
    };
    for i in (j.saturating_sub(NEAR)..j).rev() {
        let s = &mut c.blocks[b].statements[i].kind;
        let mut found = false;
        if let StatementKind::Assign(p, r) = s
            && p.local == from
        {
            if !p.projection.is_empty() {
                return false;
            }
            in_rvalue(r, &mut |t| touches(t, &mut found));
            if found && !(reads_first(r) && to.projection.is_empty()) {
                return false;
            }
            *p = to;
            return true;
        }
        in_statement(s, &mut |t| touches(t, &mut found));
        if found {
            return false;
        }
    }
    if j >= NEAR {
        return false;
    }
    let Some(call) = call else { return false };
    let k = &mut c.blocks[call].terminator.kind;
    let mut found = false;
    in_terminator(k, &mut |t| touches(t, &mut found));
    if let TerminatorKind::Call { destination, .. } = k
        && *destination == Place::from(from)
        && !found
    {
        *destination = to;
        return true;
    }
    false
}
/// The locals a statement may write or give the address of.
pub fn changed(s: &StatementKind) -> Option<Local> {
    match s {
        StatementKind::Assign(p, _) | StatementKind::SetDiscriminant { place: p, .. } if !through_pointer(p) => {
            Some(p.local)
        }
        _ => None,
    }
}
/// The locals whose address is taken anywhere.
pub fn addressed(blocks: &mut [BasicBlock], locals: usize) -> Vec<bool> {
    let mut is = vec![false; locals];
    let mut see = |t: Touch| {
        if let Touch::Address(p) = t
            && !through_pointer(p)
        {
            is[p.local] = true
        }
    };
    for b in blocks {
        for s in &mut b.statements {
            in_statement(&mut s.kind, &mut see)
        }
        in_terminator(&mut b.terminator.kind, &mut see)
    }
    is
}
/// Removes assignments to what nobody reads. Returns whether there were any.
fn unread(c: &mut Code, uses: &[Uses]) -> bool {
    let mut found = false;
    let gone = |p: &Place| {
        let u = &uses[p.local];
        u.reads == 0 && !u.shared && !u.result && !through_pointer(p)
    };
    for b in &mut c.blocks {
        let before = b.statements.len();
        b.statements.retain(|s| match &s.kind {
            StatementKind::Assign(p, _) | StatementKind::SetDiscriminant { place: p, .. } => !gone(p),
            _ => true,
        });
        found |= b.statements.len() < before
    }
    found
}
pub fn copies(c: &mut Code) {
    let uses = count(c);
    propagate(c, &uses);
    let mut uses = count(c);
    while unread(c, &uses) {
        uses = count(c)
    }
    for b in &mut c.blocks {
        forward(b, &uses)
    }
    let uses = count(c);
    backward(c, &uses)
}

/// Takes out the assignments for which `same` says that the value is already in the frame, inside another local that
/// never changes. Returns which local that is and at which offset.
pub fn share(
    c: &mut Code,
    mut same: impl FnMut(&Code, &Place, &Rvalue) -> Option<(Local, u32)>,
) -> HashMap<Local, (Local, u32)> {
    let uses = count(c);
    let mut found = HashMap::new();
    let mut blocks = std::mem::take(&mut c.blocks);
    for b in &mut blocks {
        b.statements.retain(|s| {
            let StatementKind::Assign(p, r) = &s.kind else {
                return true;
            };
            let u = &uses[p.local];
            if !(p.projection.is_empty() && u.plain() && u.writes == 1) {
                return true;
            }
            match same(c, p, r) {
                Some((l, at)) if l != p.local && uses[l].constant() => {
                    found.insert(p.local, (l, at));
                    false
                }
                _ => true,
            }
        })
    }
    c.blocks = blocks;
    found
}

/// What the lowering may treat as one operation.
pub struct Tidy {
    pub uses: Vec<Uses>,
    /// Blocks that end with a checked operation, and the local its result goes to directly.
    pub results: HashMap<usize, Local>,
}
/// The last statement of a block that does something.
pub fn last(b: &BasicBlock) -> Option<(usize, &Place, &Rvalue)> {
    let i = b.statements.len().checked_sub(1)?;
    match &b.statements[i].kind {
        StatementKind::Assign(p, r) if p.projection.is_empty() => Some((i, p, r)),
        _ => None,
    }
}
/// Whether a statement does something when the program runs.
pub fn is_lowered(s: &StatementKind) -> bool {
    matches!(
        s,
        StatementKind::Assign(..)
            | StatementKind::SetDiscriminant { .. }
            | StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(_))
    )
}
/// The local with the result and the flag, when a block ends with a checked operation and the check of its flag.
pub fn checked(b: &BasicBlock, uses: &[Uses]) -> Option<(usize, Local)> {
    let (i, p, Rvalue::CheckedBinaryOp(BinOp::Add | BinOp::Sub | BinOp::Mul, ..)) = last(b)? else {
        return None;
    };
    let TerminatorKind::Assert {
        cond,
        expected: false,
        ..
    } = &b.terminator.kind
    else {
        return None;
    };
    let q = place_of(cond)?;
    (q.local == p.local
        && matches!(q.projection[..], [ProjectionElem::Field(1, _)])
        && uses[p.local].checked_once())
    .then_some((i, p.local))
}
pub fn tidy(c: &mut Code) -> Tidy {
    let uses = count(c);
    let blocks = &mut c.blocks;
    let mut before = vec![0; blocks.len()];
    for b in &*blocks {
        for s in b.terminator.successors() {
            before[s] += 1
        }
    }
    let mut results = HashMap::new();
    for i in 0..blocks.len() {
        let Some((_, l)) = checked(&blocks[i], &uses) else {
            continue;
        };
        let TerminatorKind::Assert { target, .. } = blocks[i].terminator.kind else {
            continue;
        };
        // One read is the flag, so the other one is all there is to do with the result.
        if before[target] != 1 || uses[l].reads != 2 {
            continue;
        }
        let Some(s) = blocks[target].statements.first() else {
            continue;
        };
        if let StatementKind::Assign(p, Rvalue::Use(o, _)) = &s.kind
            && p.projection.is_empty()
            && place_of(o).is_some_and(|q| {
                q.local == l && matches!(q.projection[..], [ProjectionElem::Field(0, _)])
            })
        {
            results.insert(i, p.local);
            blocks[target].statements.remove(0);
        }
    }
    Tidy { uses, results }
}
