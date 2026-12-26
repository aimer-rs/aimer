//! Clears up the instructions of a finished function. The passes over MIR see whole locals. What is left after them are
//! copies through temporaries that lowering made, casts that change nothing, addresses that a load can work out itself, and
//! flags that nobody looks at.
//!
//! Everything here is about bytes of the frame. A part of it whose address was taken can be read and written behind the
//! scenes, so it is left as it is, and only read or written in fewer steps.
use bc::{Ins, NO_UNWIND, Op, PASSED, bin, cmp, intr, ty as sc};

/// Which parts of the frame belong together: whoever has the address of one byte can reach the rest of its part.
#[derive(Default)]
pub struct Parts {
    /// Offset and size of each local.
    pub locals: Vec<(u32, u32)>,
    /// The same for each temporary, after the number of the instruction before which it was made.
    pub temporaries: Vec<(u32, u32, u32)>,
    /// The instructions at which statements start. No temporary outlives one.
    pub statements: Vec<u32>,
}
/// The function, as far as it matters here.
pub struct Function<'a> {
    pub ins: &'a mut Vec<Ins>,
    pub pool: &'a mut [u32],
    pub pads: &'a mut Vec<u32>,
    pub lines: &'a mut Vec<u32>,
    pub frame: u32,
    pub ret: u32,
    pub parts: Parts,
}
/// How often the passes run at most. Each makes room for the next one.
const ROUNDS: usize = 4;
/// How far back the instruction that made a value is looked for.
const NEAR: usize = 24;
/// Bytes of liveness to keep at most. Functions that need more are very large, and take long.
const LARGE: usize = 1 << 22;

/// Bytes of the frame, as offset and length.
type Span = (u32, u32);
fn meet(a: Span, b: Span) -> bool {
    a.1 != 0 && b.1 != 0 && a.0 < b.0 + b.1 && b.0 < a.0 + a.1
}
/// What an instruction does to the frame.
#[derive(Default)]
struct Effects {
    reads: Vec<Span>,
    /// What it always writes, after it has read everything.
    writes: Option<Span>,
    /// What it may write.
    touches: Vec<Span>,
    /// Reads or writes elsewhere, or runs other code.
    memory: bool,
    panics: bool,
    /// All it does is to write.
    pure: bool,
}
enum Known {
    /// The same bytes are here.
    Copy(u32),
    /// The pointer that is here, plus a number.
    Sum(u32, u32),
    /// The address of this place in the frame.
    Address(u32),
    Number(u64),
    /// The whole number of this type that is here, in a larger type.
    Wider(u32, u16),
    /// The variant for the tag that is here and has this size. The last number leads to how it is worked out.
    Variant(u32, u32, u32),
}
impl Known {
    /// The other place that has to keep its value for this to stay true.
    fn needs(&self, size: u32) -> Option<Span> {
        match *self {
            Known::Copy(x) => Some((x, size)),
            Known::Sum(x, _) => Some((x, 8)),
            Known::Wider(x, t) => Some((x, sc::size(t))),
            Known::Variant(x, n, _) => Some((x, n)),
            Known::Address(_) | Known::Number(_) => None,
        }
    }
}
/// What is known about some bytes, and whether others can write to a place this is about.
type Fact = (Span, Known, bool);
struct Neat<'a> {
    f: Function<'a>,
    /// Which locals and temporaries had their address taken.
    local: Vec<bool>,
    temporary: Vec<bool>,
}
fn moves(n: u32) -> Op {
    match n {
        1 => Op::Mov1,
        4 => Op::Mov4,
        8 => Op::Mov8,
        16 => Op::Mov16,
        _ => Op::MovN,
    }
}
fn moved(i: &Ins) -> Option<u32> {
    match i.op {
        Op::Mov1 | Op::Mov4 | Op::Mov8 | Op::Mov16 | Op::MovN => Some(i.c),
        _ => None,
    }
}
fn mov(a: u32, b: u32, n: u32) -> Ins {
    let op = if a == b || n == 0 { Op::Nop } else { moves(n) };
    Ins { op, k: 0, a, b, c: n }
}
/// Instructions that skip the next one, which has to stay one instruction.
fn skips(op: Op) -> bool {
    matches!(op, Op::TailFind | Op::TailGone)
}
fn jumps(op: Op) -> bool {
    op == Op::JmpEq || super::fuse::jumps(op)
}
/// Whether the next instruction can never follow.
fn ends(op: Op) -> bool {
    matches!(op, Op::Jmp | Op::Switch | Op::Table | Op::Ret | Op::Trap | Op::Resume)
}

/// A set of bytes of the frame.
#[derive(Clone, PartialEq)]
struct Set(Vec<u64>);
impl Set {
    fn each(s: Span, mut f: impl FnMut(usize, u64)) {
        let (mut at, end) = (s.0 as usize, (s.0 + s.1) as usize);
        while at < end {
            let n = (64 - at % 64).min(end - at);
            f(at / 64, (u64::MAX >> (64 - n)) << (at % 64));
            at += n
        }
    }
    fn add(&mut self, s: Span) {
        Self::each(s, |w, m| self.0[w] |= m)
    }
    fn remove(&mut self, s: Span) {
        Self::each(s, |w, m| self.0[w] &= !m)
    }
    fn any(&self, s: Span) -> bool {
        let mut found = false;
        Self::each(s, |w, m| found |= self.0[w] & m != 0);
        found
    }
    /// Adds all of `o`, and says whether that changed anything.
    fn join(&mut self, o: &Set) -> bool {
        let mut changed = false;
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            changed |= *b & !*a != 0;
            *a |= b
        }
        changed
    }
}

pub fn neat(f: Function) {
    if f.ins.len() < 2 {
        return;
    }
    let mut n = Neat { f, local: vec![], temporary: vec![] };
    n.f.parts.locals.retain(|l| l.1 > 0);
    n.f.parts.locals.sort_unstable();
    // First, because a temporary that is read in place of a variable has to stay.
    n.addresses();
    n.backward();
    for _ in 0..ROUNDS {
        n.addresses();
        let forward = n.forward();
        n.unreached();
        let Some(backward) = n.backward() else { break };
        if !(forward || backward) {
            break;
        }
    }
    n.addresses();
    n.tests();
    n.pairs();
    n.compact()
}
impl Neat<'_> {
    /// The end of the part that `at` is in when instruction `i` runs, and whether its address was taken.
    fn part(&self, i: usize, at: u32) -> (u32, bool) {
        let p = &self.f.parts;
        if let Some(n) = p.locals.partition_point(|l| l.0 <= at).checked_sub(1) {
            let (from, size) = p.locals[n];
            if at < from + size {
                return (from + size, self.local.get(n).copied().unwrap_or(false));
            }
        }
        match self.temporary_at(i, at) {
            Some(n) => {
                let (_, from, size) = p.temporaries[n];
                (from + size, self.temporary.get(n).copied().unwrap_or(false))
            }
            None => (self.f.frame, true),
        }
    }
    fn temporary_at(&self, i: usize, at: u32) -> Option<usize> {
        let p = &self.f.parts;
        let statement = p.statements.partition_point(|s| *s as usize <= i).checked_sub(1)?;
        let first = p.statements[statement];
        let mut n = p.temporaries.partition_point(|t| t.0 as usize <= i);
        while let Some(before) = n.checked_sub(1)
            && p.temporaries[before].0 >= first
        {
            n = before;
            let (_, from, size) = p.temporaries[n];
            if from <= at && at < from + size {
                return Some(n);
            }
        }
        None
    }
    /// Whether nobody but the instructions that name these bytes can read or write them.
    fn private(&self, i: usize, s: Span) -> bool {
        let (end, shared) = self.part(i, s.0);
        !shared && s.0 + s.1 <= end
    }
    fn addresses(&mut self) {
        let mut local = vec![false; self.f.parts.locals.len()];
        let mut temporary = vec![false; self.f.parts.temporaries.len()];
        let named = self.f.lines.as_chunks::<2>().0.iter().filter(|l| l[1] & PASSED != 0);
        let named = named.map(|l| (l[0] as usize, l[1] & !PASSED));
        let taken = self.f.ins.iter().enumerate();
        let taken = taken.filter(|i| matches!(i.1.op, Op::Lea | Op::IdxLea)).map(|(n, i)| (n, i.b));
        for (i, at) in taken.chain(named) {
            let locals = &self.f.parts.locals;
            if let Some(n) = locals.partition_point(|l| l.0 <= at).checked_sub(1) {
                // The address of nothing can be the end of a part.
                let (from, size) = locals[n];
                if at <= from + size {
                    local[n] = true
                }
                if at < from + size {
                    continue;
                }
            }
            if let Some(n) = self.temporary_at(i, at) {
                temporary[n] = true
            }
        }
        (self.local, self.temporary) = (local, temporary)
    }
    fn effects(&self, i: usize) -> Effects {
        use Op::*;
        let Ins { op, k, a, b, c } = self.f.ins[i];
        // From a place to the end of what it is in, where the size is not known here.
        let rest = |at: u32| (at, self.part(i, at).0 - at.min(self.part(i, at).0));
        let pool = |n: usize| self.f.pool[b as usize..].iter().take(n).copied();
        let number = sc::size;
        let kind = (k >> cmp::TYPE) & 15;
        let to = |s: Span| Effects { writes: Some(s), pure: true, ..Effects::default() };
        let reads = |reads: Vec<Span>| Effects { reads, ..Effects::default() };
        match op {
            Nop | Jmp => reads(vec![]),
            Imm => to((a, k as u32)),
            Bytes => to((a, c)),
            DataPtr | FnPtr => to((a, 8)),
            Mov1 | Mov4 | Mov8 | Mov16 | MovN => Effects { reads: vec![(b, c)], ..to((a, c)) },
            Load => Effects { reads: vec![(b, 8)], memory: true, ..to((a, k as u32)) },
            Store => Effects { memory: true, ..reads(vec![(a, 8), (b, k as u32)]) },
            Lea => to((a, 8)),
            IdxLea => Effects { reads: vec![(c, 8)], ..to((a, 8)) },
            PtrAdd => Effects { reads: vec![(b, 8)], ..to((a, 8)) },
            IdxAdd => Effects { reads: vec![(b, 8), (c, 8)], ..to((a, 8)) },
            Bin | BinImm => {
                let (o, n) = (k >> 8, number(k & 255));
                let compares = matches!(o, bin::EQ | bin::LT | bin::LE | bin::NE | bin::GE | bin::GT | bin::CMP);
                let mut from = vec![(b, n)];
                if op == Bin {
                    from.push((c, n))
                }
                let divides = matches!(o, bin::DIV | bin::REM);
                let to = to((a, if compares { 1 } else { n }));
                Effects { reads: from, panics: divides, pure: !divides, ..to }
            }
            Checked => Effects { reads: [b, c].map(|x| (x, number(k & 255))).into(), ..to((a, number(k & 255) + 1)) },
            CheckedImm => Effects { reads: vec![(b, number(k & 255))], ..to((a, number(k & 255) + 1)) },
            Over => {
                let n = number(k & 255);
                Effects { reads: vec![(b, n), (c, n)], panics: true, pure: false, ..to((a, n)) }
            }
            OverImm => {
                let n = number(k & 255);
                Effects { reads: vec![(b, n)], panics: true, pure: false, ..to((a, n)) }
            }
            Un => Effects { reads: vec![(b, number(k))], ..to((a, number(k))) },
            Cast | Niche => Effects { reads: vec![(b, number(k >> 8))], ..to((a, number(k & 255))) },
            Fill => Effects { reads: vec![(b, k as u32)], ..to((a, k as u32 * c)) },
            JmpEq | Switch | Table => reads(vec![(a, k as u32)]),
            LoadEq => Effects { memory: true, ..reads(vec![(a, 8)]) },
            Jmp4 => reads(vec![(a, 4), (b, 4)]),
            Jmp4Imm => reads(vec![(a, 4)]),
            Jmp8 => reads(vec![(a, 8), (b, 8)]),
            Jmp8Imm => reads(vec![(a, 8)]),
            JmpF | JmpN => reads(vec![(a, number(kind)), (b, number(kind))]),
            JmpNImm | JmpFImm => reads(vec![(a, number(kind))]),
            Check4 => Effects { panics: true, ..reads(vec![(a, 4), (b, 4)]) },
            Check4Imm => Effects { panics: true, ..reads(vec![(a, 4)]) },
            Check8 => Effects { panics: true, ..reads(vec![(a, 8), (b, 8)]) },
            Check8Imm => Effects { panics: true, ..reads(vec![(a, 8)]) },
            CheckF | CheckN => Effects { panics: true, ..reads(vec![(a, number(kind)), (b, number(kind))]) },
            CheckNImm => Effects { panics: true, ..reads(vec![(a, number(kind))]) },
            Assert => Effects { panics: true, ..reads(vec![(a, 1)]) },
            Call | CallNative | CallVirt | CallPtr => {
                let args: Vec<_> = pool(k as usize).map(rest).collect();
                // Compiled code can get the address of a large argument, and may change it.
                let mut touches = if op == Call { vec![] } else { args.clone() };
                touches.push(rest(c));
                let mut from = args;
                if op == CallPtr {
                    from.push((a, 8))
                }
                Effects { touches, memory: true, panics: true, ..reads(from) }
            }
            DropDyn => Effects { memory: true, panics: true, ..reads(vec![(a, 16)]) },
            MakeDyn => Effects { reads: vec![(b, 8)], ..to((a, 16)) },
            Tls | TlsOwn => Effects { pure: false, memory: true, panics: true, ..to((a, 8)) },
            Intr => {
                // More than it has does no harm.
                let from = pool(4).filter(|at| *at < self.f.frame).map(rest).collect();
                let whole = match k {
                    intr::atomic_load
                    | intr::atomic_xchg
                    | intr::atomic_xadd
                    | intr::atomic_xsub
                    | intr::atomic_and
                    | intr::atomic_or
                    | intr::atomic_nand
                    | intr::atomic_max
                    | intr::atomic_min
                    | intr::atomic_umax
                    | intr::atomic_umin
                    | intr::atomic_xor
                    | intr::volatile_load
                        if c <= 8 =>
                    {
                        Some((a, c))
                    }
                    intr::thread_register | intr::max_usize => Some((a, 8)),
                    _ => None,
                };
                let touches = if whole.is_some() { vec![] } else { vec![rest(a)] };
                Effects { writes: whole, touches, memory: true, panics: whole.is_none(), ..reads(from) }
            }
            Ret => reads(vec![(0, self.f.ret)]),
            Trap => Effects { panics: true, ..reads(vec![]) },
            Resume => reads(vec![]),
            TailFind | TailNew => Effects { pure: false, memory: true, reads: vec![(b, 8)], ..to((a, 8)) },
            TailPush => Effects { pure: false, memory: true, reads: vec![(a, 8), (b, 8)], ..to((a, 8)) },
            TailGone => Effects { memory: true, touches: vec![(a, 8)], ..reads(vec![(b, 8)]) },
            TailFree => Effects { memory: true, ..reads(vec![(a, 8)]) },
            TagMap => Effects { pure: false, panics: true, reads: vec![(b, 1)], ..to((a, k as u32)) },
        }
    }
    /// The places in the pool where a jump finds its targets.
    fn table(&self, i: &Ins) -> Vec<usize> {
        let (at, n) = (i.b as usize, i.c as usize);
        match i.op {
            Op::Table => (at..=at + n).collect(),
            Op::Switch => (0..n).map(|j| at + j * 3 + 2).chain([at + n * 3]).collect(),
            _ => vec![],
        }
    }
    fn next(&self, i: usize) -> Vec<usize> {
        let x = &self.f.ins[i];
        let mut to = vec![];
        if !ends(x.op) {
            to.push(i + 1)
        }
        if skips(x.op) {
            to.push(i + 2)
        }
        if x.op == Op::Jmp {
            to.push(x.a as usize)
        }
        if jumps(x.op) {
            to.push(x.c as usize)
        }
        to.extend(self.table(x).into_iter().map(|p| self.f.pool[p] as usize));
        to
    }
    /// Where a panic in instruction `i` goes, if that is in this function.
    fn pad(&self, i: usize) -> Option<usize> {
        let pads = self.f.pads.as_chunks::<3>().0;
        let n = pads.partition_point(|p| p[0] as usize <= i).checked_sub(1)?;
        ((i as u32) < pads[n][1] && pads[n][2] != NO_UNWIND).then_some(pads[n][2] as usize)
    }
    /// The instructions that do not only follow the one before them.
    fn leaders(&self) -> Vec<bool> {
        let mut is = vec![false; self.f.ins.len() + 1];
        is[0] = true;
        for (i, x) in self.f.ins.iter().enumerate() {
            if ends(x.op) || jumps(x.op) || skips(x.op) {
                is[i + 1] = true;
                for to in self.next(i) {
                    is[to] = true
                }
            }
        }
        for p in self.f.pads.as_chunks::<3>().0 {
            if p[2] != NO_UNWIND {
                is[p[2] as usize] = true
            }
        }
        is
    }

    /// Reads values where they come from.
    fn forward(&mut self) -> bool {
        let leaders = self.leaders();
        let mut known: Vec<Fact> = vec![];
        let mut changed = false;
        let floor = self.f.parts.locals.last().map_or(0, |l| l.0 + l.1);
        for i in 0..self.f.ins.len() {
            if leaders[i] {
                known.clear()
            }
            if self.f.parts.statements.binary_search(&(i as u32)).is_ok() {
                known.retain(|(to, from, _)| {
                    let other = if let Known::Address(x) = from { Some(*x) } else { from.needs(to.1).map(|s| s.0) };
                    to.0 < floor && other.is_none_or(|x| x < floor)
                })
            }
            let before = self.f.ins[i];
            let new = self.simpler(i, before, &known);
            if new != before {
                self.f.ins[i] = new;
                changed = true
            }
            let e = self.effects(i);
            for w in e.writes.iter().chain(&e.touches) {
                known.retain(|(to, from, _)| {
                    !meet(*to, *w) && from.needs(to.1).is_none_or(|s| !meet(s, *w))
                })
            }
            if e.memory && !matches!(new.op, Op::Load | Op::LoadEq) {
                known.retain(|k| !k.2)
            }
            let Some(to) = e.writes else { continue };
            let from = match new.op {
                _ if moved(&new).is_some() => Known::Copy(new.b),
                Op::PtrAdd => Known::Sum(new.b, new.c),
                Op::Lea => Known::Address(new.b),
                Op::Imm if new.k <= 8 => Known::Number(new.b as u64 | (new.c as u64) << 32),
                Op::Cast if new.k >> 8 < sc::F32 && new.k & 255 < sc::F32 => Known::Wider(new.b, new.k >> 8),
                Op::Niche => Known::Variant(new.b, sc::size(new.k >> 8), new.c),
                _ => continue,
            };
            let needs = from.needs(to.1);
            if needs.is_none_or(|s| !meet(s, to)) {
                let shared = !self.private(i, to) || needs.is_some_and(|s| !self.private(i, s));
                known.push((to, from, shared))
            }
        }
        changed
    }
    /// The same instruction with what is known put in.
    fn simpler(&self, i: usize, mut x: Ins, known: &[Fact]) -> Ins {
        use Op::*;
        let source = |at: u32, n: u32| {
            known.iter().find_map(|((to, size), from, _)| match from {
                Known::Copy(s) if n > 0 && *to <= at && at + n <= to + size => Some(s + (at - to)),
                _ => None,
            })
        };
        let exactly = |at: u32, n: u32| known.iter().find(|k| k.0 == (at, n)).map(|k| &k.1);
        let follow = |at: &mut u32, n: u32| {
            while let Some(s) = source(*at, n) {
                *at = s
            }
        };
        let constant = |at: u32, t: u16| match exactly(at, sc::size(t)) {
            Some(Known::Number(v)) => super::fuse::small(*v, t),
            _ => None,
        };
        if x.op == Cast {
            let (from, to) = (x.k >> 8, x.k & 255);
            // The low bytes come first.
            if from < sc::F32 && to < sc::F32 && sc::size(to) <= sc::size(from) {
                x = mov(x.a, x.b, sc::size(to))
            }
        }
        match x.op {
            Mov1 | Mov4 | Mov8 | Mov16 | MovN => {
                follow(&mut x.b, x.c);
                if let Some(Known::Number(v)) = exactly(x.b, x.c) {
                    return Ins { op: Imm, k: x.c as u16, a: x.a, b: *v as u32, c: (*v >> 32) as u32 };
                }
                if x.a == x.b {
                    x.op = Nop
                }
            }
            Load | Store | PtrAdd => {
                let n = x.k as u32;
                if x.op == Store {
                    follow(&mut x.b, n)
                }
                let base = if x.op == Store { &mut x.a } else { &mut x.b };
                loop {
                    follow(base, 8);
                    match exactly(*base, 8) {
                        Some(Known::Sum(s, more)) if let Some(sum) = x.c.checked_add(*more) => {
                            *base = *s;
                            x.c = sum
                        }
                        Some(Known::Address(o)) => {
                            // Only as far as the same local goes.
                            let Some(at) = o.checked_add(x.c) else { break };
                            if at + n > self.part(i, *o).0 || at >= self.part(i, *o).0 {
                                break;
                            }
                            return match x.op {
                                Load => mov(x.a, at, n),
                                Store => mov(at, x.b, n),
                                _ => Ins { op: Lea, k: 0, a: x.a, b: at, c: 0 },
                            };
                        }
                        _ => break,
                    }
                }
                if x.op == PtrAdd && x.c == 0 {
                    x = mov(x.a, x.b, 8)
                }
            }
            IdxAdd => {
                follow(&mut x.b, 8);
                follow(&mut x.c, 8);
                if let Some(Known::Number(v)) = exactly(x.c, 8)
                    && let Some(by) = v.checked_mul(x.k as u64).and_then(|v| u32::try_from(v).ok())
                {
                    return Ins { op: PtrAdd, k: 0, a: x.a, b: x.b, c: by };
                }
            }
            IdxLea => follow(&mut x.c, 8),
            Bin | Checked | Over => {
                let t = x.k & 255;
                follow(&mut x.b, sc::size(t));
                follow(&mut x.c, sc::size(t));
                if let Some(v) = constant(x.c, t) {
                    let op = match x.op {
                        Bin => BinImm,
                        Checked => CheckedImm,
                        _ => OverImm,
                    };
                    return Ins { op, c: v, ..x };
                }
            }
            BinImm | CheckedImm | OverImm => follow(&mut x.b, sc::size(x.k & 255)),
            Un => follow(&mut x.b, sc::size(x.k)),
            Cast | Niche => follow(&mut x.b, sc::size(x.k >> 8)),
            MakeDyn => follow(&mut x.b, 8),
            CallPtr => follow(&mut x.a, 8),
            JmpEq => {
                follow(&mut x.a, x.k as u32);
                if let Some(Known::Number(v)) = exactly(x.a, x.k as u32) {
                    let v = if x.k == 8 { *v } else { *v & ((1 << (x.k * 8)) - 1) };
                    let op = if v == x.b as u64 { Jmp } else { Nop };
                    return Ins { op, k: 0, a: x.c, b: 0, c: 0 };
                }
                match exactly(x.a, x.k as u32) {
                    Some(Known::Wider(s, t)) if x.b as u64 <= most(*t) => {
                        return Ins { k: sc::size(*t) as u16, a: *s, ..x };
                    }
                    Some(Known::Variant(s, n, p)) => {
                        let p = &self.f.pool[*p as usize..][..5];
                        if let Some(new) = tagged(x, *s, *n, p.try_into().expect("five numbers")) {
                            return new;
                        }
                    }
                    _ => {}
                }
            }
            Switch => follow(&mut x.a, x.k as u32),
            Table => {
                follow(&mut x.a, x.k as u32);
                // Whatever is negative is past the end either way.
                if let Some(Known::Wider(s, t)) = exactly(x.a, x.k as u32)
                    && x.c as u64 <= most(*t)
                {
                    return Ins { k: sc::size(*t) as u16, a: *s, ..x };
                }
            }
            Assert => follow(&mut x.a, 1),
            Jmp4Imm | Check4Imm => follow(&mut x.a, 4),
            Jmp8Imm | Check8Imm => follow(&mut x.a, 8),
            JmpNImm | JmpFImm | CheckNImm => follow(&mut x.a, sc::size(x.k >> cmp::TYPE & 15)),
            Jmp4 | Check4 | Jmp8 | Check8 | JmpF | JmpN | CheckF | CheckN => {
                let t = x.k >> cmp::TYPE & 15;
                follow(&mut x.a, sc::size(t));
                follow(&mut x.b, sc::size(t));
                if let Some(v) = constant(x.b, t) {
                    let op = match x.op {
                        Jmp4 => Jmp4Imm,
                        Check4 => Check4Imm,
                        Jmp8 => Jmp8Imm,
                        Check8 => Check8Imm,
                        JmpF => JmpFImm,
                        JmpN => JmpNImm,
                        CheckN => CheckNImm,
                        _ => return x,
                    };
                    return Ins { op, b: v, ..x };
                }
            }
            _ => {}
        }
        x
    }
    /// Empties what no longer runs.
    fn unreached(&mut self) {
        let mut seen = vec![false; self.f.ins.len()];
        let mut todo = vec![0];
        while let Some(i) = todo.pop() {
            if i >= seen.len() || std::mem::replace(&mut seen[i], true) {
                continue;
            }
            todo.extend(self.next(i));
            if self.effects(i).panics {
                todo.extend(self.pad(i))
            }
        }
        for (x, _) in self.f.ins.iter_mut().zip(seen).filter(|x| !x.1) {
            *x = Ins { op: Op::Nop, k: 0, a: 0, b: 0, c: 0 }
        }
    }

    /// Changes `live` from after instruction `i` to before it.
    fn before(&self, e: &Effects, i: usize, live: &mut Set, starts: &[Option<Set>]) {
        if let Some(w) = e.writes {
            live.remove(w)
        }
        for r in &e.reads {
            live.add(*r)
        }
        if e.panics
            && let Some(pad) = self.pad(i)
            && let Some(l) = &starts[pad]
        {
            live.join(l);
        }
    }
    /// What is read later, for the start of each block and, after its first instruction and its end, for the end. `None`
    /// when the function is too large.
    #[allow(clippy::type_complexity)]
    fn liveness(&self) -> Option<(Vec<Option<Set>>, Vec<(usize, usize, Set)>)> {
        let leaders = self.leaders();
        let words = (self.f.frame as usize).div_ceil(64);
        let blocks: Vec<usize> = (0..self.f.ins.len()).filter(|i| leaders[*i]).collect();
        if blocks.len() * words * 8 > LARGE {
            return None;
        }
        let end = |n: usize| blocks.get(n + 1).copied().unwrap_or(self.f.ins.len());
        let effects: Vec<_> = (0..self.f.ins.len()).map(|i| self.effects(i)).collect();
        // What is read later, for the start of each block.
        let mut starts: Vec<Option<Set>> = vec![None; self.f.ins.len() + 2];
        let after = |last: usize, starts: &[Option<Set>]| {
            let mut live = Set(vec![0; words]);
            for to in self.next(last) {
                if let Some(Some(l)) = starts.get(to) {
                    live.join(l);
                }
            }
            live
        };
        loop {
            let mut changed = false;
            for (n, from) in blocks.iter().enumerate().rev() {
                let mut live = after(end(n) - 1, &starts);
                for i in (*from..end(n)).rev() {
                    self.before(&effects[i], i, &mut live, &starts)
                }
                if starts[*from].as_ref() != Some(&live) {
                    starts[*from] = Some(live);
                    changed = true
                }
            }
            if !changed {
                break;
            }
        }
        let ranges: Vec<_> = blocks.iter().enumerate().map(|(n, b)| (*b, end(n), after(end(n) - 1, &starts))).collect();
        Some((starts, ranges))
    }
    /// Lets instructions write to where their result ends up, and removes those whose result nobody reads. `None` when the
    /// function is too large.
    fn backward(&mut self) -> Option<bool> {
        let (starts, ranges) = self.liveness()?;
        let mut any = false;
        for (from, end, mut live) in ranges {
            for i in (from..end).rev() {
                let e = self.effects(i);
                let useless = e.pure && e.writes.is_some_and(|w| self.private(i, w) && !live.any(w));
                if useless || self.retarget(from, i, &live) {
                    self.f.ins[i] = Ins { op: Op::Nop, k: 0, a: 0, b: 0, c: 0 };
                    any = true;
                    continue;
                }
                self.before(&e, i, &mut live, &starts)
            }
        }
        Some(any)
    }
    /// Whether instruction `i` moves a value that is now made in the right place at once.
    fn retarget(&mut self, first: usize, i: usize, live: &Set) -> bool {
        let x = self.f.ins[i];
        let Some(n) = moved(&x) else { return false };
        let (to, from) = ((x.a, n), (x.b, n));
        if meet(to, from) || !self.private(i, from) || live.any(from) {
            return false;
        }
        let private = self.private(i, to);
        for j in (first..i).rev().take(NEAR) {
            let e = self.effects(j);
            if e.writes == Some(from) {
                let y = &self.f.ins[j];
                use Op::*;
                // These have read all they need before they write.
                let reads_first = matches!(y.op, Bin | BinImm | Un | Cast | Load | PtrAdd | IdxAdd | IdxLea | Niche);
                // What it writes must be all it does to the frame.
                let fits = !e.panics
                    && e.touches.is_empty()
                    && !matches!(y.op, Op::TailPush | Op::TailFind | Op::Fill)
                    && (reads_first || !e.reads.iter().any(|r| meet(*r, to)));
                if fits {
                    self.f.ins[j].a = x.a
                }
                return fits;
            }
            let uses = |s: Span| e.reads.iter().chain(&e.writes).chain(&e.touches).any(|r| meet(*r, s));
            if uses(from) || uses(to) || e.panics || (e.memory && !private) {
                return false;
            }
        }
        false
    }

    /// Makes one instruction of a load and the jump that is all it is for.
    fn tests(&mut self) {
        let Some((_, ranges)) = self.liveness() else { return };
        for (from, end, live) in ranges {
            let jump = self.f.ins[end - 1];
            if jump.op != Op::JmpEq {
                continue;
            }
            let Some(at) = (from..end - 1).rev().find(|i| self.f.ins[*i].op != Op::Nop) else { continue };
            let load = self.f.ins[at];
            let value = (load.a, load.k as u32);
            if load.op == Op::Load
                && (jump.a, jump.k) == (load.a, load.k)
                && load.c < 1 << 12
                && self.private(at, value)
                && !live.any(value)
            {
                self.f.ins[at] = Ins { op: Op::Nop, k: 0, a: 0, b: 0, c: 0 };
                self.f.ins[end - 1] = Ins { op: Op::LoadEq, k: load.k | (load.c as u16) << 4, a: load.b, ..jump }
            }
        }
    }

    /// Makes one instruction of two that move neighbours.
    fn pairs(&mut self) {
        let leaders = self.leaders();
        let mut last: Option<usize> = None;
        for i in 0..self.f.ins.len() {
            if leaders[i] {
                last = None
            }
            if self.f.ins[i].op == Op::Nop {
                continue;
            }
            if let Some(j) = last
                && let Some(both) = pair(self.f.ins[j], self.f.ins[i])
            {
                self.f.ins[j] = Ins { op: Op::Nop, k: 0, a: 0, b: 0, c: 0 };
                self.f.ins[i] = both
            }
            last = Some(i)
        }
    }
    /// Takes out what is empty now, and moves what refers to instructions along.
    fn compact(&mut self) {
        let count = self.f.ins.len();
        // Where a jump to an instruction ends up. A chain of jumps can be a loop.
        let ins = &*self.f.ins;
        let follow = |mut to: usize| {
            for _ in 0..8 {
                while to + 1 < count && ins[to].op == Op::Nop {
                    to += 1
                }
                match ins[to].op {
                    Op::Jmp => to = ins[to].a as usize,
                    _ => break,
                }
            }
            to
        };
        let mut new = ins.clone();
        let mut tables = vec![];
        for (i, x) in ins.iter().enumerate() {
            match x.op {
                Op::Jmp => {
                    let to = follow(x.a as usize);
                    new[i] = if ins[to].op == Op::Ret { ins[to] } else { Ins { a: to as u32, ..*x } }
                }
                op if jumps(op) => new[i].c = follow(x.c as usize) as u32,
                _ => tables.extend(self.table(x)),
            }
        }
        for p in &tables {
            self.f.pool[*p] = follow(self.f.pool[*p] as usize) as u32
        }
        *self.f.ins = new;
        // A jump to what comes next anyway goes last, because others may lead to it.
        self.unreached();
        let mut stays: Vec<bool> = self.f.ins.iter().map(|x| x.op != Op::Nop).collect();
        for i in 0..count {
            if i > 0 && skips(self.f.ins[i - 1].op) {
                stays[i] = true
            }
        }
        for i in (0..count).rev() {
            let x = self.f.ins[i];
            let held = i > 0 && skips(self.f.ins[i - 1].op);
            if x.op == Op::Jmp && !held && x.a as usize > i && !stays[i + 1..x.a as usize].iter().any(|s| *s) {
                stays[i] = false
            }
        }
        let mut at = vec![0u32; count + 1];
        for i in 0..count {
            at[i + 1] = at[i] + stays[i] as u32
        }
        for i in 0..count {
            let x = &mut self.f.ins[i];
            if x.op == Op::Jmp {
                x.a = at[x.a as usize]
            } else if jumps(x.op) {
                x.c = at[x.c as usize]
            }
        }
        let live: Vec<usize> = (0..count).flat_map(|i| self.table(&self.f.ins[i])).collect();
        for p in live {
            self.f.pool[p] = at[self.f.pool[p] as usize]
        }
        let pads = self.f.pads.as_chunks::<3>().0.iter();
        *self.f.pads = pads
            .map(|p| [at[p[0] as usize], at[p[1] as usize], if p[2] == NO_UNWIND { p[2] } else { at[p[2] as usize] }])
            .filter(|p| p[0] < p[1])
            .flatten()
            .collect();
        let lines = self.f.lines.as_chunks::<2>().0.iter();
        *self.f.lines = lines.filter(|l| stays[l[0] as usize]).flat_map(|l| [at[l[0] as usize], l[1]]).collect();
        let mut n = 0;
        self.f.ins.retain(|_| (stays[n], n += 1).0)
    }
}
/// The largest number up to which a type and all larger ones agree on what the bits mean.
fn most(t: u16) -> u64 {
    let bits = (sc::size(t) * 8).min(64) - (t <= sc::I128) as u32;
    u64::MAX >> (64 - bits)
}
/// The jump `x` for one variant of an enum, as a comparison of the tag at `s` with `n` bytes. `p` is what `Op::Niche` gets.
fn tagged(x: Ins, s: u32, n: u32, p: [u32; 5]) -> Option<Ins> {
    let mask = u64::MAX >> (64 - n * 8);
    let start = p[0] as u64 | (p[1] as u64) << 32;
    let (more, first, other) = (p[2], p[3], p[4]);
    let niches = first..=first.checked_add(more)?;
    let t = match n {
        1 => sc::U8,
        2 => sc::U16,
        4 => sc::U32,
        _ => sc::U64,
    };
    let compare = |ways: u16, v: u64| {
        let op = match n {
            4 => Op::Jmp4Imm,
            8 => Op::Jmp8Imm,
            _ => Op::JmpNImm,
        };
        let b = super::fuse::small(v, t)?;
        Some(Ins { op, k: ways | t << cmp::TYPE, a: s, b, c: x.c })
    };
    if niches.contains(&other) {
        return None;
    }
    if niches.contains(&x.b) {
        let tag = start.wrapping_add((x.b - first) as u64) & mask;
        return match u32::try_from(tag) {
            Ok(b) => Some(Ins { k: n as u16, a: s, b, ..x }),
            _ => compare(cmp::EQUAL, tag),
        };
    }
    if x.b != other {
        return None;
    }
    let last = start.checked_add(more as u64).filter(|l| *l <= mask)?;
    if more == 0 {
        compare(cmp::ALL - cmp::EQUAL, start)
    } else if start == 0 {
        compare(cmp::GREATER, last)
    } else if last == mask {
        compare(cmp::LESS, start)
    } else {
        None
    }
}
/// One instruction for `x` and then `y`, if they move neighbours of 4 or 8 bytes to neighbours.
fn pair(x: Ins, y: Ins) -> Option<Ins> {
    let follows = |a: u32, b: u32, n: u32| a.checked_add(n) == Some(b);
    if x.op != y.op {
        return None;
    }
    let n = match x.op {
        Op::Mov4 | Op::Mov8 => x.c,
        Op::Load | Op::Store if x.k == y.k && matches!(x.k, 4 | 8) => x.k as u32,
        _ => return None,
    };
    let twice = 2 * n;
    let (l, h) = match x.op {
        Op::Mov4 | Op::Mov8 if y.a < x.a => (y, x),
        Op::Load | Op::Store if y.c < x.c => (y, x),
        _ => (x, y),
    };
    match x.op {
        Op::Mov4 | Op::Mov8 => {
            (follows(l.a, h.a, n) && follows(l.b, h.b, n) && !meet((l.a, twice), (l.b, twice)))
                .then(|| mov(l.a, l.b, twice))
        }
        Op::Load => {
            let same = x.b == y.b && !meet((x.b, 8), (x.a, n));
            (same && follows(l.c, h.c, n) && follows(l.a, h.a, n)).then_some(Ins { k: twice as u16, ..l })
        }
        _ => (x.a == y.a && follows(l.c, h.c, n) && follows(l.b, h.b, n)).then_some(Ins { k: twice as u16, ..l }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u32 = 128;
    fn i(op: Op, k: u16, a: u32, b: u32, c: u32) -> Ins {
        Ins { op, k, a, b, c }
    }
    /// Clears up a function that returns 8 bytes. It has a local of 8 bytes at every multiple of 8 below 64, except that
    /// 48 has 16. Temporaries of 8 bytes follow, all from the only statement.
    struct Test {
        ins: Vec<Ins>,
        pool: Vec<u32>,
        pads: Vec<u32>,
        lines: Vec<u32>,
    }
    impl Test {
        fn new(ins: Vec<Ins>) -> Self {
            Test { ins, pool: vec![], pads: vec![], lines: vec![] }
        }
        fn neat(mut self) -> Self {
            let locals = [0, 8, 16, 24, 32, 40].map(|o| (o, 8)).into_iter().chain([(48, 16)]).collect();
            neat(Function {
                ins: &mut self.ins,
                pool: &mut self.pool,
                pads: &mut self.pads,
                lines: &mut self.lines,
                frame: FRAME,
                ret: 8,
                parts: Parts {
                    locals,
                    temporaries: (64..FRAME).step_by(8).map(|o| (0, o, 8)).collect(),
                    statements: vec![0],
                },
            });
            self
        }
    }
    fn neated(ins: Vec<Ins>) -> Vec<Ins> {
        Test::new(ins).neat().ins
    }
    const RET: Ins = Ins { op: Op::Ret, k: 0, a: 0, b: 0, c: 0 };

    #[test]
    fn values_go_to_their_place_at_once() {
        let ins = neated(vec![i(Op::Load, 8, 64, 8, 16), mov(16, 64, 8), mov(0, 16, 8), RET]);
        assert_eq!(ins, [i(Op::Load, 8, 0, 8, 16), RET]);
    }

    #[test]
    fn a_copy_stays_when_its_source_changes() {
        let ins = vec![mov(64, 8, 8), i(Op::Load, 8, 8, 16, 0), i(Op::Bin, 8, 0, 64, 8), RET];
        assert_eq!(neated(ins.clone()), ins);
        // Both are read where they were before the swap.
        let swap = vec![mov(64, 8, 8), mov(8, 16, 8), mov(16, 64, 8), i(Op::Bin, bin::SUB << 8 | 8, 0, 8, 16), RET];
        assert_eq!(neated(swap), [i(Op::Bin, bin::SUB << 8 | 8, 0, 16, 8), RET]);
    }

    #[test]
    fn a_place_with_an_address_is_left_alone() {
        // The callee sees 16 through its address, so the write must happen, and before the call.
        let call = i(Op::Call, 1, 0, 0, 24);
        let ins = vec![i(Op::Imm, 8, 16, 7, 0), i(Op::Lea, 0, 64, 16, 0), call, mov(0, 16, 8), RET];
        let got = Test { pool: vec![64], ..Test::new(ins.clone()) }.neat().ins;
        assert_eq!(got, ins);
        // Without the address it is only a number.
        let ins = vec![i(Op::Imm, 8, 16, 7, 0), i(Op::Imm, 8, 64, 1, 0), call, mov(0, 16, 8), RET];
        let got = Test { pool: vec![64], ..Test::new(ins) }.neat().ins;
        assert_eq!(got, [i(Op::Imm, 8, 64, 1, 0), call, i(Op::Imm, 8, 0, 7, 0), RET]);
    }

    #[test]
    fn what_cleanup_reads_is_written() {
        let call = i(Op::Call, 0, 0, 0, 24);
        let ins = vec![
            i(Op::Imm, 1, 16, 1, 0),
            call,
            i(Op::Imm, 1, 16, 0, 0),
            i(Op::Imm, 8, 0, 5, 0),
            RET,
            i(Op::JmpEq, 1, 16, 0, 7),
            call,
            i(Op::Resume, 0, 0, 0, 0),
        ];
        let got = Test { pads: vec![0, 4, 5], lines: vec![1, 11, 6, 12], ..Test::new(ins.clone()) }.neat();
        // Nothing can panic any more once the flag is cleared.
        let mut want = ins;
        want.remove(2);
        want[4].c = 6;
        assert_eq!(got.ins, want);
        assert_eq!((got.pads, got.lines), (vec![0, 3, 4], vec![1, 11, 5, 12]));
    }

    #[test]
    fn a_loop_keeps_what_the_next_round_reads() {
        let ins = vec![
            i(Op::Imm, 8, 16, 0, 0),
            i(Op::BinImm, 8, 64, 16, 1),
            mov(16, 64, 8),
            i(Op::Jmp8Imm, cmp::LESS | sc::U64 << cmp::TYPE, 16, 10, 1),
            mov(0, 16, 8),
            RET,
        ];
        let got = neated(ins);
        let add = i(Op::BinImm, 8, 16, 16, 1);
        assert!(got.contains(&add), "{got:?}");
        assert_eq!(got.len(), 5);
        assert_eq!(got.iter().find(|x| x.op == Op::Jmp8Imm).map(|x| x.c), Some(1));
    }

    #[test]
    fn tables_and_skipped_instructions_keep_their_targets() {
        let ins = vec![
            mov(64, 8, 8),
            i(Op::Table, 8, 64, 0, 1),
            i(Op::Nop, 0, 0, 0, 0),
            i(Op::TailFind, 0, 16, 24, 0),
            i(Op::Jmp, 0, 7, 0, 0),
            mov(0, 16, 8),
            RET,
            i(Op::Imm, 8, 0, 1, 0),
            RET,
        ];
        let got = Test { pool: vec![7, 3], ..Test::new(ins) }.neat();
        let at = |op| got.ins.iter().position(|x| x.op == op).unwrap();
        assert_eq!(got.ins[0], i(Op::Table, 8, 8, 0, 1));
        assert_eq!(got.pool, [at(Op::Imm) as u32, at(Op::TailFind) as u32]);
        // Exactly one instruction is skipped.
        assert_eq!(got.ins[at(Op::TailFind) + 1], i(Op::Jmp, 0, at(Op::Imm) as u32, 0, 0));
        assert_eq!(got.ins[at(Op::TailFind) + 2], mov(0, 16, 8));
    }

    #[test]
    fn offsets_go_into_the_load() {
        let ins = neated(vec![i(Op::PtrAdd, 0, 64, 8, 24), i(Op::Load, 8, 72, 64, 8), mov(0, 72, 8), RET]);
        assert_eq!(ins, [i(Op::Load, 8, 0, 8, 32), RET]);
        // Not past the largest offset.
        let ins = vec![i(Op::PtrAdd, 0, 64, 8, u32::MAX), i(Op::Load, 8, 0, 64, 8), RET];
        assert_eq!(neated(ins.clone()), ins);
    }

    #[test]
    fn a_loaded_tag_is_tested_at_once() {
        let zero = i(Op::Imm, 8, 0, 0, 0);
        let ins = |used: u32| vec![i(Op::Load, 1, 64, 8, 9), i(Op::JmpEq, 1, 64, 3, 4), zero, RET, mov(0, used, 8), RET];
        assert_eq!(neated(ins(16))[0], i(Op::LoadEq, 1 | 9 << 4, 8, 3, 3));
        // The tag is read again.
        assert_eq!(neated(ins(64))[0].op, Op::Load);
    }

    #[test]
    fn a_wider_number_is_tested_as_it_is() {
        let ins = |t: u16, v: u32| {
            let cast = i(Op::Cast, t << 8 | sc::I64, 64, 8, 0);
            neated(vec![cast, i(Op::JmpEq, 8, 64, v, 3), RET, i(Op::Imm, 8, 0, 1, 0), RET])
        };
        assert_eq!(ins(sc::U8, 255)[0], i(Op::JmpEq, 1, 8, 255, 2));
        assert_eq!(ins(sc::I8, 127)[0], i(Op::JmpEq, 1, 8, 127, 2));
        // As a byte this would be -128.
        assert_eq!(ins(sc::I8, 128)[0].op, Op::Cast);
    }

    #[test]
    fn numbers_agree_up_to_the_sign() {
        assert_eq!([sc::I8, sc::U8, sc::I64, sc::U64].map(most), [127, 255, i64::MAX as u64, u64::MAX]);
    }

    #[test]
    fn variants_are_found_by_their_tag() {
        // What the interpreter does for `Op::Niche`, and then for the jump.
        let variant = |tag: u64, n: u32, p: [u32; 5]| {
            let start = p[0] as u64 | (p[1] as u64) << 32;
            let rel = tag.wrapping_sub(start) & (u64::MAX >> (64 - n * 8));
            if rel <= p[2] as u64 { rel + p[3] as u64 } else { p[4] as u64 }
        };
        let taken = |x: Ins, tag: u64| match x.op {
            Op::JmpEq => tag == x.b as u64,
            _ => {
                let n = sc::size(x.k >> cmp::TYPE & 15);
                let with = x.b as i32 as u64 & (u64::MAX >> (64 - n * 8));
                x.k >> (tag.cmp(&with) as i8 + 1) as u16 & 1 != 0
            }
        };
        let kinds = [
            (8, [0, 0, 0, 0, 1]),
            (8, [1, 1 << 31, 3, 1, 0]),
            (4, [1_000_000_000, 0, 0, 0, 1]),
            (4, [0x11_0000, 0, 2, 1, 0]),
            (1, [2, 0, 0, 0, 1]),
            (1, [0, 0, 3, 0, 4]),
            (1, [250, 0, 5, 1, 0]),
            (1, [254, 0, 3, 1, 0]),
        ];
        let mut found = 0;
        for (n, p) in kinds {
            let start = p[0] as u64 | (p[1] as u64) << 32;
            let mask = u64::MAX >> (64 - n * 8);
            let near = (0..=8).flat_map(|d| [start.wrapping_add(d), start.wrapping_sub(d), d, mask - d]);
            let tags: Vec<_> = near.map(|t| t & mask).collect();
            for v in 0..=6 {
                let Some(new) = tagged(i(Op::JmpEq, 8, 64, v, 9), 8, n, p) else { continue };
                found += 1;
                assert_eq!((new.a, new.c), (8, 9));
                for t in &tags {
                    assert_eq!(taken(new, *t), variant(*t, n, p) == v as u64, "{p:?} variant {v} tag {t:#x}")
                }
            }
        }
        assert!(found > 15, "{found}")
    }

    #[test]
    fn neighbours_move_together() {
        let ins = vec![mov(48, 16, 8), mov(56, 24, 8), i(Op::Store, 16, 8, 48, 0), RET];
        let got = neated(ins);
        assert!(got.contains(&mov(48, 16, 16)), "{got:?}");
        // The second one reads what the first one wrote.
        assert_eq!(pair(mov(8, 0, 8), mov(16, 8, 8)), None);
        let (a, b) = (i(Op::Load, 8, 24, 8, 8), i(Op::Load, 8, 16, 8, 0));
        assert_eq!(pair(a, b), Some(i(Op::Load, 16, 16, 8, 0)));
        // The first one replaces the pointer.
        assert_eq!(pair(i(Op::Load, 8, 8, 8, 0), i(Op::Load, 8, 16, 8, 8)), None);
    }

    #[test]
    fn whole_floats_fit_into_an_instruction() {
        use crate::lower::fuse::small;
        assert_eq!(small(100f32.to_bits() as u64, sc::F32), Some(100));
        assert_eq!(small((-2f64).to_bits(), sc::F64), Some(-2i32 as u32));
        for v in [0.5f32, -0.0, f32::NAN, f32::INFINITY, 1e20] {
            assert_eq!(small(v.to_bits() as u64, sc::F32), None, "{v}")
        }
    }
}
