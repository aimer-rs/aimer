mod call;
mod code;
mod fold;
mod fuse;
mod parts;
mod thread;
mod tidy;

use crate::{
    G,
    tail::{self, Known},
};
use bc::{ty as sc, *};
use rustc_public::{
    CrateDefType,
    abi::*,
    mir::alloc::GlobalAlloc,
    mir::{
        mono::{Instance, InstanceKind},
        *,
    },
    ty::{
        Abi, AdtKind, Allocation, ConstantKind, FloatTy, GenericArgKind, IntTy, MirConst, RigidTy,
        Ty, TyConstKind, TyKind, UintTy,
    },
};
use std::{collections::HashMap, rc::Rc};

const HANDLED: &[&str] = &[
    "assert_inhabited",
    "assert_zero_valid",
    "assert_mem_uninitialized_valid",
    "cold_path",
    "assume",
    "likely",
    "unlikely",
    "size_of",
    "align_of",
    "min_align_of",
    "needs_drop",
    "type_id",
    "type_name",
    "size_of_val",
    "align_of_val",
    "min_align_of_val",
    "is_val_statically_known",
    "abort_immediate",
    "exact_div",
    "caller_location",
];
type R<T> = Result<T, String>;
#[derive(Clone, Copy)]
enum Base {
    Frame(u32),
    Ptr(u32, u32),
}
#[derive(Clone, Copy)]
struct Loc {
    b: Base,
    meta: Option<u32>,
}
impl Loc {
    fn at(self, d: u32) -> Loc {
        Loc {
            b: match self.b {
                Base::Frame(o) => Base::Frame(o + d),
                Base::Ptr(s, x) => Base::Ptr(s, x + d),
            },
            meta: self.meta,
        }
    }
}
pub use code::{Code, body};
struct L<'g> {
    g: &'g mut G,
    code: Code,
    /// The block that is being lowered.
    here: usize,
    /// Locals that have no place of their own, but are at an offset in another one.
    shared: HashMap<usize, (usize, u32)>,
    off: Vec<u32>,
    floor: u32,
    cur: u32,
    max: u32,
    ins: Vec<Ins>,
    pool: Vec<u32>,
    refs: Vec<Ref>,
    jumps: Vec<(usize, usize)>,
    pjumps: Vec<(usize, usize)>,
    dropped: Option<Known>,
    uses: std::collections::BTreeSet<(String, u32)>,
    pads: Vec<u32>,
    lines: Vec<u32>,
    /// Which `refs` are places in the source.
    places: std::collections::BTreeSet<u32>,
    /// Where a function that asks for its caller finds the answer.
    passed: Option<u32>,
    tidy: tidy::Tidy,
}
impl<'g> L<'g> {
    fn new(g: &'g mut G, body: Body, own: bool, asks: bool, inline: bool) -> L<'g> {
        let mut code = g.prepare(body, own, asks, inline);
        let shared = tidy::share(&mut code, already_there);
        let tidy = tidy::tidy(&mut code);
        L {
            g,
            code,
            here: 0,
            shared,
            off: vec![],
            floor: 0,
            cur: 0,
            max: 0,
            ins: vec![],
            pool: vec![],
            refs: vec![],
            jumps: vec![],
            pjumps: vec![],
            dropped: None,
            uses: Default::default(),
            pads: vec![],
            lines: vec![],
            places: Default::default(),
            passed: None,
            tidy,
        }
    }
}

fn rigid(t: Ty) -> R<RigidTy> {
    match t.kind() {
        TyKind::RigidTy(r) => Ok(r),
        k => Err(format!("unresolved type {k:?}")),
    }
}
thread_local!(static SHAPES: std::cell::RefCell<HashMap<Ty, R<Rc<LayoutShape>>>> = Default::default());
fn shape(t: Ty) -> R<Rc<LayoutShape>> {
    if let Some(s) = SHAPES.with_borrow(|m| m.get(&t).cloned()) {
        return s;
    }
    let s = t
        .layout()
        .map(|l| Rc::new(l.shape()))
        .map_err(|e| format!("layout: {e:?}"));
    SHAPES.with_borrow_mut(|m| m.insert(t, s.clone()));
    s
}
fn size(t: Ty) -> R<u32> {
    let s = shape(t)?;
    if s.is_unsized() {
        return Err(format!("unsized value {t}"));
    }
    Ok(s.size.bytes() as u32)
}
fn is_unsized(t: Ty) -> bool {
    shape(t).map_or(true, |s| s.is_unsized())
}
fn code(t: Ty) -> R<u16> {
    Ok(match rigid(t)? {
        RigidTy::Bool => sc::U8,
        RigidTy::Char => sc::U32,
        RigidTy::Int(i) => match i {
            IntTy::I8 => sc::I8,
            IntTy::I16 => sc::I16,
            IntTy::I32 => sc::I32,
            IntTy::I64 | IntTy::Isize => sc::I64,
            IntTy::I128 => sc::I128,
        },
        RigidTy::Uint(i) => match i {
            UintTy::U8 => sc::U8,
            UintTy::U16 => sc::U16,
            UintTy::U32 => sc::U32,
            UintTy::U64 | UintTy::Usize => sc::U64,
            UintTy::U128 => sc::U128,
        },
        RigidTy::Float(FloatTy::F32) => sc::F32,
        RigidTy::Float(FloatTy::F64) => sc::F64,
        RigidTy::RawPtr(..) | RigidTy::Ref(..) | RigidTy::FnPtr(_) if size(t)? == 8 => sc::U64,
        RigidTy::Pat(t, _) => code(t)?,
        _ => return Err(format!("not a scalar: {t}")),
    })
}
fn prim(p: Primitive) -> R<u16> {
    Ok(match p {
        Primitive::Pointer(_) => sc::U64,
        Primitive::Int { length, signed } => {
            (match length {
                IntegerLength::I8 => 0,
                IntegerLength::I16 => 1,
                IntegerLength::I32 => 2,
                IntegerLength::I64 => 3,
                IntegerLength::I128 => 4,
            }) + if signed { 0 } else { 5 }
        }
        _ => return Err("float tag".into()),
    })
}
fn scalar(s: Scalar) -> R<u16> {
    match s {
        Scalar::Initialized { value, .. } | Scalar::Union { value } => prim(value),
    }
}
fn field_off(s: &LayoutShape, v: Option<usize>, i: usize) -> R<u32> {
    if let (Some(v), VariantsShape::Multiple { variants, .. }) = (v, &s.variants) {
        return Ok(variants[v].offsets[i].bytes() as u32);
    }
    Ok(match &s.fields {
        FieldsShape::Primitive | FieldsShape::Union(_) => 0,
        FieldsShape::Array { stride, .. } => stride.bytes() as u32 * i as u32,
        FieldsShape::Arbitrary { offsets } => offsets.get(i).ok_or("field index")?.bytes() as u32,
    })
}
/// Where the value of an assignment to `to` already is: in which local, and at which offset. That is so for a part of
/// a local, for a conversion that keeps the bits, and for a wrapper around one value.
fn already_there(c: &Code, to: &Place, r: &Rvalue) -> Option<(usize, u32)> {
    let want = shape(c.locals[to.local].ty).ok()?;
    let (o, at) = match r {
        Rvalue::Use(o, _) => (o, 0),
        Rvalue::Cast(k, o, _) => {
            let from = o.ty(&c.locals).ok()?;
            let keeps = match k {
                CastKind::PtrToPtr
                | CastKind::FnPtrToPtr
                | CastKind::Transmute
                | CastKind::BoxDerefTransmute
                | CastKind::Subtype => true,
                CastKind::IntToInt
                | CastKind::PointerExposeAddress
                | CastKind::PointerWithExposedProvenance => size(from).ok()? as usize == want.size.bytes(),
                _ => false,
            };
            (keeps && size(from).ok()? as usize >= want.size.bytes()).then_some((o, 0))?
        }
        Rvalue::UnaryOp(UnOp::PtrMetadata, o) if want.size.bytes() == 8 => (o, 8),
        Rvalue::Aggregate(k, os) => {
            let t = c.locals[to.local].ty;
            let plain = match k {
                AggregateKind::Adt(d, ..) => d.kind() == AdtKind::Struct && tail::of(t).is_none(),
                AggregateKind::Tuple | AggregateKind::Closure(..) => true,
                _ => false,
            };
            let full = |o: &&Operand| o.ty(&c.locals).and_then(|t| Ok(size(t))).is_ok_and(|n| n != Ok(0));
            let mut parts = os.iter().filter(full);
            let o = parts.next().filter(|_| plain && parts.next().is_none())?;
            let n = size(o.ty(&c.locals).ok()?).ok()?;
            (n as usize == want.size.bytes()).then_some((o, 0))?
        }
        _ => return None,
    };
    let (Operand::Copy(p) | Operand::Move(p)) = o else {
        return None;
    };
    let mut t = c.locals[p.local].ty;
    let (mut offset, mut variant) = (at, None);
    for e in &p.projection {
        match e {
            ProjectionElem::Field(i, _) => {
                if let Some((key, k)) = tail::of(t)
                    && let Some((_, k)) = k.part(key, variant)
                    && k.tail.slots[k.fields[*i]].generation > 0
                {
                    return None;
                }
                offset += field_off(&*shape(t).ok()?, variant, *i).ok()?;
                variant = None
            }
            ProjectionElem::Downcast(v) => {
                variant = Some(v.to_index());
                continue;
            }
            _ => return None,
        }
        t = e.ty(t).ok()?
    }
    // Compiled code may be given the address of a local, and expects it to be aligned.
    let base = shape(c.locals[p.local].ty).ok()?;
    let aligned = want.abi_align <= base.abi_align && offset as u64 % want.abi_align.max(1) == 0;
    (want.is_sized() && aligned).then_some((p.local, offset))
}
/// Finds the single pointer inside `&T`, `Box<T>`, `Rc<T>`, ... and returns its pointee.
fn pointee(t: Ty) -> R<Ty> {
    match rigid(t)? {
        RigidTy::Ref(_, t, _) | RigidTy::RawPtr(t, _) => Ok(t),
        RigidTy::Pat(t, _) => pointee(t),
        RigidTy::Adt(d, a) if d.kind() == AdtKind::Struct => {
            for f in d.variants()[0].fields() {
                let t = f.ty_with_args(&a);
                if size(t)? > 0 {
                    return pointee(t);
                }
            }
            Err("no pointer field".into())
        }
        _ => Err(format!("not a pointer: {t}")),
    }
}
/// Scalar type code of a vector's lanes.
fn simd_lane(t: Ty) -> R<u16> {
    let RigidTy::Adt(d, a) = rigid(t)? else {
        return Err("simd type".into());
    };
    let RigidTy::Array(e, _) = rigid(d.variants()[0].fields()[0].ty_with_args(&a))? else {
        return Err("simd lanes".into());
    };
    code(e)
}
fn unsized_tail(t: Ty) -> R<Ty> {
    match rigid(t)? {
        RigidTy::Adt(d, a) if d.kind() == AdtKind::Struct => {
            match d.variants()[0].fields().last() {
                Some(f) => unsized_tail(f.ty_with_args(&a)),
                None => Ok(t),
            }
        }
        _ => Ok(t),
    }
}
fn tail(t: Ty, u: Ty) -> R<(Ty, Ty)> {
    match (rigid(t)?, rigid(u)?) {
        (RigidTy::Adt(d, a), RigidTy::Adt(e, b)) if d == e => {
            let (f, g) = (d.variants()[0].fields(), e.variants()[0].fields());
            tail(
                f.last().ok_or("empty")?.ty_with_args(&a),
                g.last().unwrap().ty_with_args(&b),
            )
        }
        _ => Ok((t, u)),
    }
}

pub fn function(g: &mut G, name: String, body: Body, own: bool, asks: bool, dropped: Option<Ty>) -> Func {
    for l in body.locals() {
        g.note_closure(l.ty)
    }
    let dropped = dropped.and_then(tail::of).map(|x| x.1);
    // The end of such a function does more than the others, and has to stay one place.
    let mut l = L::new(g, body, own, asks, dropped.is_none());
    l.dropped = dropped;
    let mut args = vec![];
    let mut ret = 0;
    let r: R<()> = (|| {
        for i in 0..l.code.locals.len() {
            if l.shared.contains_key(&i) {
                l.off.push(0);
                continue;
            }
            let t = l.code.locals[i].ty;
            let s = shape(t)?;
            if s.is_unsized() {
                return Err(format!("unsized local {t}"));
            }
            let o = l.tmp(s.size.bytes() as u32, s.abi_align as u32);
            l.off.push(o);
        }
        for i in l.shared.keys() {
            let (mut at, mut offset) = (*i, 0);
            while let Some((next, by)) = l.shared.get(&at) {
                at = *next;
                offset += by
            }
            l.off[*i] = l.off[at] + offset
        }
        if asks {
            l.passed = Some(l.t8())
        }
        l.floor = l.cur;
        ret = size(l.code.locals[0].ty)?;
        for i in 1..=l.code.parameters {
            let t = l.code.locals[i].ty;
            if l.code.spread == Some(i) {
                let s = shape(t)?;
                if let RigidTy::Tuple(ts) = rigid(t)? {
                    for (j, t) in ts.iter().enumerate() {
                        args.push((l.off[i] + field_off(&s, None, j)?, size(*t)?))
                    }
                }
            } else {
                args.push((l.off[i], size(t)?))
            }
        }
        args.extend(l.passed.map(|o| (o, 8)));
        Ok(())
    })();
    match r {
        Err(e) => l.trap(e),
        Ok(()) => l.blocks(),
    }
    l.finish(name, ret, args)
}
impl L<'_> {
    fn finish(self, name: String, ret: u32, args: Vec<(u32, u32)>) -> Func {
        let l = self;
        let mut bytes = vec![];
        l.ins.w(&mut bytes);
        l.pool.w(&mut bytes);
        // Without the lines of the source, so that adding one does not change every function below it.
        for (i, r) in l.refs.iter().enumerate() {
            if !l.places.contains(&(i as u32)) {
                r.w(&mut bytes)
            }
        }
        args.w(&mut bytes);
        let uses: Vec<_> = l.uses.into_iter().collect();
        uses.w(&mut bytes);
        l.pads.w(&mut bytes);
        l.max.w(&mut bytes);
        ret.w(&mut bytes);
        let h = fnv(FNV, &bytes) | 1;
        bytes.clear();
        for i in &l.places {
            l.refs[*i as usize].w(&mut bytes)
        }
        l.lines.w(&mut bytes);
        let places = fnv(FNV, &bytes);
        Func {
            name,
            hash: h,
            frame: l.max.next_multiple_of(16),
            ret,
            args,
            ins: l.ins,
            pool: l.pool,
            refs: l.refs,
            uses,
            pads: l.pads,
            lines: l.lines,
            places,
            library: false,
        }
    }
}
/// Whether an instruction can start a panic or let one through.
fn may_panic(op: Op) -> bool {
    use Op::*;
    matches!(
        op,
        Call | CallNative | CallVirt | CallPtr | DropDyn | Assert | Trap | Over | OverImm | Check4 | Check4Imm | Check8 | Check8Imm | CheckF | CheckN | CheckNImm
    )
}
fn maker_name(key: &str, generation: u32) -> String {
    format!("tail {key} {generation}")
}
/// The function that gives an existing value its block of one generation: `fn(*mut S) -> *mut Block`.
pub fn tail_maker(g: &mut G, key: &str, known: &Known, types: &[Ty], generation: u32) -> Func {
    let body = g.any_body.clone().expect("a lowered function");
    let mut l = L::new(g, body, true, false, false);
    let (out, this, none) = (l.t8(), l.t8(), l.t8());
    l.imm(none, 0, 8);
    l.tail_new(out, none, known, generation, false);
    for (i, t) in known.fields.iter().zip(types) {
        let s = &known.tail.slots[*i];
        if s.generation != generation {
            continue;
        }
        let r: R<()> = (|| {
            let d = tail::default_of(*t)
                .ok_or_else(|| format!("no `Default` for the new field `{}` of `{key}`", s.name))?;
            let sh = shape(*t)?;
            let x = l.tmp(s.size, sh.abi_align as u32);
            // Nobody wrote this call, so a panic names the function itself.
            let mut caller = vec![];
            if d.requires_caller_location() {
                let b = d.body().ok_or("a `default` that asks for its caller")?;
                let o = l.t8();
                l.constant(&b.caller_location(&b.blocks[0].terminator, None), o)?;
                caller.push(o)
            }
            let n = caller.len() as u16;
            match l.g.callee(d)? {
                Ref::Native(m) => {
                    let abi = crate::abi::describe(&d.fn_abi().map_err(|e| format!("{e:?}"))?)?;
                    let p = l.args(&caller, &abi);
                    let r = l.rf(Ref::Native(m));
                    l.e(Op::CallNative, n, r, p, x)
                }
                r => {
                    let p = l.args(&caller, &[]);
                    let r = l.rf(r);
                    l.e(Op::Call, n, r, p, x)
                }
            }
            l.write(
                Loc {
                    b: Base::Ptr(out, s.offset),
                    meta: None,
                },
                x,
                s.size,
            )
        })();
        if let Err(e) = r {
            l.trap(e)
        }
    }
    l.e(Op::TailPush, 0, out, this, known.tail.at);
    l.e(Op::Ret, 0, 0, 0, 0);
    l.finish(maker_name(key, generation), 8, vec![(this, 8)])
}

/// The variant built by a tuple constructor used as a function, such as `Some`.
fn constructor(i: Instance) -> Option<usize> {
    if i.kind != InstanceKind::Item {
        return None;
    }
    rustc_middle::ty::tls::with(|tcx| {
        let d = rustc_public::rustc_internal::internal(tcx, rustc_public::CrateDef::def_id(&i.def));
        if !matches!(tcx.def_kind(d), rustc_hir::def::DefKind::Ctor(..)) {
            return None;
        }
        let p = tcx.parent(d);
        Some(if tcx.def_kind(p) == rustc_hir::def::DefKind::Variant {
            tcx.adt_def(tcx.parent(p))
                .variant_index_with_id(p)
                .as_usize()
        } else {
            0
        })
    })
}
impl L<'_> {
    fn tail_new(&mut self, out: u32, next: u32, k: &Known, generation: u32, whole: bool) {
        let p = self.pool.len() as u32;
        let (n, a) = k.tail.blocks[generation as usize - 1];
        self.pool
            .extend([generation, k.tail.blocks.len() as u32, n, a]);
        self.e(Op::TailNew, whole as u16, out, next, p)
    }
    /// Writes a whole struct that has a tail.
    fn build(&mut self, dst: Loc, k: &Known, ops: &[Operand]) -> R<()> {
        for (i, o) in ops.iter().enumerate() {
            let s = &k.tail.slots[k.fields[i]];
            if s.generation == 0 {
                self.operand_to(o, dst.at(s.offset))?
            }
        }
        let head = self.t8();
        self.imm(head, 0, 8);
        for g in 1..=k.tail.blocks.len() as u32 {
            self.tail_new(head, head, k, g, true);
            for (i, o) in ops.iter().enumerate() {
                let s = &k.tail.slots[k.fields[i]];
                if s.generation == g {
                    self.operand_to(
                        o,
                        Loc {
                            b: Base::Ptr(head, s.offset),
                            meta: None,
                        },
                    )?
                }
            }
        }
        if k.tail.at == NO_TAIL {
            Ok(())
        } else {
            self.write(dst.at(k.tail.at), head, 8)
        }
    }
    fn build_adt(&mut self, dst: Loc, k: Known, t: Ty, v: usize, ops: &[Operand]) -> R<()> {
        if k.is_enum() {
            self.build(dst, &k.variants[v].1, ops)?;
            self.set_variant(dst, t, v)
        } else {
            self.build(dst, &k, ops)
        }
    }
    /// The place of a field a patch added to the struct at `l`. With `peek`, a null pointer when the value never got it.
    fn tail_field(&mut self, l: Loc, key: &str, k: &Known, slot: usize, peek: bool) -> Loc {
        let s = &k.tail.slots[slot];
        let (this, p) = (self.t8(), self.t8());
        self.addr(l, this);
        self.e(Op::TailFind, s.generation as u16, p, this, k.tail.at);
        if peek {
            self.e(Op::Nop, 0, 0, 0, 0)
        } else {
            let r = self.rf(Ref::Fn(maker_name(key, s.generation)));
            let a = self.args(&[this], &[]);
            self.e(Op::Call, 1, r, a, p)
        }
        Loc {
            b: Base::Ptr(p, s.offset),
            meta: None,
        }
    }
    /// The end of a struct's drop glue: fields later code no longer knows, then the blocks.
    fn drop_tail(&mut self, k: &Known) {
        let this = self.off[1];
        for (r, part) in &k.variants {
            if part
                .tail
                .slots
                .iter()
                .any(|s| s.removed > 0 && s.drop.is_some())
            {
                let tag = self.tmp(1, 1);
                self.e(Op::Load, 1, tag, this, 0);
                let at = self.ins.len();
                self.e(Op::JmpEq, 1, tag, k.tail.variants[*r].tag, at as u32 + 2);
                self.e(Op::Jmp, 0, 0, 0, 0);
                self.drop_removed(part);
                self.ins[at + 1].a = self.ins.len() as u32
            }
        }
        self.drop_removed(k);
        if k.tail.at != NO_TAIL {
            self.e(Op::TailFree, 0, this, k.tail.at, 0)
        }
    }
    fn drop_removed(&mut self, k: &Known) {
        let this = self.off[1];
        for s in k.tail.slots.iter().filter(|s| s.removed > 0) {
            if let Some(d) = &s.drop {
                let (p, o) = (self.t8(), self.t8());
                let at = self.pool.len() as u32;
                self.pool
                    .extend([k.tail.at, s.generation, s.offset, s.removed]);
                self.e(Op::TailGone, 0, p, this, at);
                let r = self.rf(Ref::Old(d.clone()));
                let a = self.args(&[p], &[]);
                self.e(Op::Call, 1, r, a, o)
            }
        }
    }
    fn e(&mut self, op: Op, k: u16, a: u32, b: u32, c: u32) {
        self.ins.push(Ins { op, k, a, b, c })
    }
    fn tmp(&mut self, size: u32, align: u32) -> u32 {
        let o = self.cur.next_multiple_of(align.max(1));
        self.cur = o + size;
        self.max = self.max.max(self.cur);
        o
    }
    fn t8(&mut self) -> u32 {
        self.tmp(8, 8)
    }
    fn rf(&mut self, r: Ref) -> u32 {
        if let Some(i) = self.refs.iter().position(|x| *x == r) {
            return i as u32;
        }
        self.refs.push(r);
        self.refs.len() as u32 - 1
    }
    fn trap(&mut self, m: String) {
        *self.g.traps.entry(m.clone()).or_default() += 1;
        let r = self.rf(Ref::Msg(m));
        self.e(Op::Trap, 0, r, 0, 0)
    }
    fn imm(&mut self, a: u32, v: u64, n: u32) {
        self.e(Op::Imm, n as u16, a, v as u32, (v >> 32) as u32)
    }
    fn mov(&mut self, a: u32, b: u32, n: u32) {
        if a == b {
            return;
        }
        match n {
            0 => {}
            1 => self.e(Op::Mov1, 0, a, b, 1),
            4 => self.e(Op::Mov4, 0, a, b, 4),
            8 => self.e(Op::Mov8, 0, a, b, 8),
            16 => self.e(Op::Mov16, 0, a, b, 16),
            n => self.e(Op::MovN, 0, a, b, n),
        }
    }
    fn read(&mut self, l: Loc, t: Ty) -> R<u32> {
        match l.b {
            Base::Frame(o) => Ok(o),
            Base::Ptr(s, d) => {
                let sh = shape(t)?;
                let n = sh.size.bytes() as u32;
                let o = self.tmp(n, sh.abi_align as u32);
                if n > 0xffff {
                    return Err("load over 64 KB".into());
                }
                if n > 0 {
                    self.e(Op::Load, n as u16, o, s, d)
                }
                Ok(o)
            }
        }
    }
    fn write(&mut self, l: Loc, src: u32, n: u32) -> R<()> {
        match l.b {
            Base::Frame(o) => self.mov(o, src, n),
            Base::Ptr(s, d) => {
                if n > 0xffff {
                    return Err("store over 64 KB".into());
                }
                if n > 0 {
                    self.e(Op::Store, n as u16, s, src, d)
                }
            }
        }
        Ok(())
    }
    fn addr(&mut self, l: Loc, out: u32) {
        match l.b {
            Base::Frame(o) => self.e(Op::Lea, 0, out, o, 0),
            Base::Ptr(s, 0) => self.mov(out, s, 8),
            Base::Ptr(s, d) => self.e(Op::PtrAdd, 0, out, s, d),
        }
    }
    fn index(&mut self, l: Loc, idx: u32, n: u32) -> R<Loc> {
        let p = self.t8();
        if n > 0xffff {
            return Err("element over 64 KB".into());
        }
        match l.b {
            Base::Frame(o) => self.e(Op::IdxLea, n as u16, p, o, idx),
            Base::Ptr(s, 0) => self.e(Op::IdxAdd, n as u16, p, s, idx),
            _ => {
                self.addr(l, p);
                self.e(Op::IdxAdd, n as u16, p, p, idx)
            }
        }
        Ok(Loc {
            b: Base::Ptr(p, 0),
            meta: None,
        })
    }
    fn array_len(t: Ty) -> R<Option<u64>> {
        Ok(match rigid(t)? {
            RigidTy::Array(_, n) => Some(n.eval_target_usize().map_err(|e| format!("{e:?}"))?),
            _ => None,
        })
    }

    fn place(&mut self, p: &Place) -> R<(Loc, Ty)> {
        self.place_with(p, false).map(|x| (x.0, x.1))
    }
    /// Also says whether the place is a field a patch added; with `peek`, its pointer may then be null.
    fn place_with(&mut self, p: &Place, peek: bool) -> R<(Loc, Ty, bool)> {
        let mut added = false;
        let mut l = Loc {
            b: Base::Frame(self.off[p.local]),
            meta: None,
        };
        let mut t = self.code.locals[p.local].ty;
        let mut variant = None;
        for (at, e) in p.projection.iter().enumerate() {
            added = false;
            let nt = e.ty(t).map_err(|e| format!("{e:?}"))?;
            let tailed = if let ProjectionElem::Field(i, _) = e {
                tail::of(t)
                    .and_then(|(key, k)| k.part(key, variant))
                    .map(|(key, k)| {
                        self.uses.insert((key.clone(), k.fields[*i] as u32));
                        (key, k, *i)
                    })
            } else {
                None
            };
            match e {
                ProjectionElem::Deref => {
                    let wide = is_unsized(nt);
                    let o = self.read(l, t)?;
                    l = Loc {
                        b: Base::Ptr(o, 0),
                        meta: wide.then_some(o + 8),
                    }
                }
                ProjectionElem::Field(..)
                    if let Some((key, k, i)) = &tailed
                        && k.tail.slots[k.fields[*i]].generation > 0 =>
                {
                    let last = at + 1 == p.projection.len();
                    l = self.tail_field(l, key, k, k.fields[*i], peek && last);
                    added = true
                }
                ProjectionElem::Field(i, f) => {
                    let s = shape(t)?;
                    let d = field_off(&s, variant, *i)?;
                    let keep = is_unsized(*f);
                    if keep
                        && d > 0
                        && let RigidTy::Dynamic(..) = rigid(unsized_tail(*f)?)?
                    {
                        // The real offset depends on the alignment stored in the vtable.
                        let m = l.meta.ok_or("missing vtable")?;
                        let base = self.t8();
                        self.addr(l, base);
                        let al = self.t8();
                        self.e(Op::Load, 8, al, m, 16);
                        let o = self.t8();
                        self.imm(o, d as u64, 8);
                        self.round_up(o, al);
                        self.e(Op::Bin, (bin::ADD << 8) | sc::U64, base, base, o);
                        l.b = Base::Ptr(base, 0);
                    } else {
                        l = l.at(d)
                    }
                    if !keep {
                        l.meta = None
                    }
                }
                ProjectionElem::Downcast(v) => {
                    variant = Some(v.to_index());
                    continue;
                }
                ProjectionElem::Index(i) => {
                    let o = self.off[*i];
                    l = self.index(l, o, size(nt)?)?
                }
                ProjectionElem::ConstantIndex {
                    offset, from_end, ..
                } => {
                    let n = size(nt)?;
                    if !from_end {
                        l = l.at(*offset as u32 * n)
                    } else if let Some(k) = Self::array_len(t)? {
                        l = l.at((k - offset) as u32 * n)
                    } else {
                        let c = self.t8();
                        self.imm(c, *offset, 8);
                        let m = l.meta.ok_or("slice length")?;
                        self.e(Op::Bin, (bin::SUB << 8) | sc::U64, c, m, c);
                        l = self.index(l, c, n)?
                    }
                    l.meta = None
                }
                ProjectionElem::Subslice { from, to, from_end } => {
                    let et = match rigid(t)? {
                        RigidTy::Slice(e) | RigidTy::Array(e, _) => e,
                        _ => return Err("subslice".into()),
                    };
                    let m = l.meta;
                    l = l.at(*from as u32 * size(et)?);
                    if let (Some(m), true) = (m, from_end) {
                        let c = self.t8();
                        self.imm(c, from + to, 8);
                        self.e(Op::Bin, (bin::SUB << 8) | sc::U64, c, m, c);
                        l.meta = Some(c)
                    }
                }
                ProjectionElem::OpaqueCast(_) => {}
            }
            variant = None;
            t = nt;
        }
        Ok((l, t, added))
    }
    /// `value = (value + align - 1) & -align`
    fn round_up(&mut self, value: u32, align: u32) {
        let k = |o: u16| (o << 8) | sc::U64;
        let neg = self.t8();
        self.e(Op::Un, sc::U64, neg, align, 1);
        self.e(Op::Bin, k(bin::SUB), value, value, neg);
        let one = self.t8();
        self.imm(one, 1, 8);
        self.e(Op::Bin, k(bin::SUB), value, value, one);
        self.e(Op::Bin, k(bin::AND), value, value, neg)
    }
    /// Size and alignment of the possibly unsized value of type `t` whose metadata is at `meta`.
    fn measure(&mut self, t: Ty, meta: u32) -> R<(u32, u32)> {
        let (n, al) = (self.t8(), self.t8());
        let s = shape(t)?;
        if s.is_sized() {
            self.imm(n, s.size.bytes() as u64, 8);
            self.imm(al, s.abi_align, 8);
            return Ok((n, al));
        }
        match rigid(t)? {
            RigidTy::Dynamic(..) => {
                self.e(Op::Load, 8, n, meta, 8);
                self.e(Op::Load, 8, al, meta, 16)
            }
            RigidTy::Str => {
                self.mov(n, meta, 8);
                self.imm(al, 1, 8)
            }
            RigidTy::Slice(e) => {
                self.imm(n, size(e)? as u64, 8);
                self.e(Op::Bin, (bin::MUL << 8) | sc::U64, n, n, meta);
                self.imm(al, s.abi_align, 8)
            }
            RigidTy::Adt(d, a) => {
                let fields = d.variants()[0].fields();
                let last = fields.len() - 1;
                let off = field_off(&s, None, last)?;
                let (tn, ta) = self.measure(fields[last].ty_with_args(&a), meta)?;
                self.imm(n, off as u64, 8);
                self.round_up(n, ta);
                self.e(Op::Bin, (bin::ADD << 8) | sc::U64, n, n, tn);
                self.imm(al, s.abi_align, 8);
                let p = self.pool.len() as u32;
                self.e(
                    Op::Intr,
                    intr::max_usize,
                    al,
                    p,
                    8,
                );
                self.pool.extend([al, ta]);
                self.round_up(n, al)
            }
            _ => return Err(format!("size of {t}")),
        }
        Ok((n, al))
    }
    fn alloc_into(&mut self, a: &Allocation, o: u32, t: Ty) -> R<()> {
        let mut b: Vec<u8> = a.bytes.iter().map(|b| b.unwrap_or(0)).collect();
        let inner = self.g.renumber(a, &mut b, t)?;
        if b.is_empty() {
            return Ok(());
        }
        if matches!(b.len(), 1 | 2 | 4 | 8) {
            let mut w = [0; 8];
            w[..b.len()].copy_from_slice(&b);
            if a.provenance.ptrs.is_empty() {
                self.imm(o, u64::from_le_bytes(w), b.len() as u32)
            }
        } else {
            let p = self.pool.len() as u32;
            for c in b.chunks(4) {
                let mut w = [0; 4];
                w[..c.len()].copy_from_slice(c);
                self.pool.push(u32::from_le_bytes(w))
            }
            self.e(Op::Bytes, 0, o, p, b.len() as u32)
        }
        for (at, p) in &a.provenance.ptrs {
            let add = u64::from_le_bytes(b[*at..*at + 8].try_into().unwrap());
            let target = p.0.into();
            if let GlobalAlloc::TypeId { .. } = target {
                if b.len() == 8 {
                    self.imm(o, add, 8)
                }
                continue;
            }
            let g = self.g.global_of(target, inner.get(at).copied())?;
            let op = if let Ref::Data(_) = g {
                Op::DataPtr
            } else {
                Op::FnPtr
            };
            let r = self.rf(g);
            self.e(op, 0, o + *at as u32, r, add as u32)
        }
        Ok(())
    }
    fn constant(&mut self, c: &MirConst, o: u32) -> R<()> {
        match c.kind() {
            ConstantKind::Allocated(a) => self.alloc_into(a, o, c.ty()),
            ConstantKind::ZeroSized => Ok(()),
            ConstantKind::Ty(t) => match t.kind() {
                TyConstKind::Value(t, a) => self.alloc_into(a, o, *t),
                TyConstKind::ZSTValue(_) => Ok(()),
                k => Err(format!("constant {k:?}")),
            },
            k => Err(format!("constant {k:?}")),
        }
    }
    fn oty(&self, o: &Operand) -> R<Ty> {
        o.ty(&self.code.locals).map_err(|e| format!("{e:?}"))
    }
    fn operand(&mut self, o: &Operand) -> R<(u32, Ty)> {
        match o {
            Operand::Copy(p) | Operand::Move(p) => {
                let (l, t) = self.place(p)?;
                Ok((self.read(l, t)?, t))
            }
            Operand::Constant(c) => {
                let t = c.const_.ty();
                let s = shape(t)?;
                let x = self.tmp(s.size.bytes() as u32, s.abi_align as u32);
                self.constant(&c.const_, x)?;
                Ok((x, t))
            }
            Operand::RuntimeChecks(k) => {
                let x = self.tmp(1, 1);
                self.imm(x, matches!(k, RuntimeChecks::OverflowChecks) as u64, 1);
                Ok((x, Ty::bool_ty()))
            }
        }
    }
    fn operand_to(&mut self, o: &Operand, l: Loc) -> R<()> {
        if let (Operand::Copy(p) | Operand::Move(p), Base::Frame(x)) = (o, l.b) {
            let (from, t) = self.place(p)?;
            let n = size(t)?;
            match from.b {
                Base::Frame(s) => self.mov(x, s, n),
                Base::Ptr(..) if n > 0xffff => return Err("load over 64 KB".into()),
                Base::Ptr(..) if n == 0 => {}
                Base::Ptr(s, d) => self.e(Op::Load, n as u16, x, s, d),
            }
            return Ok(());
        }
        if let (Operand::Constant(c), Base::Frame(x)) = (o, l.b) {
            return self.constant(&c.const_, x);
        }
        let (s, t) = self.operand(o)?;
        self.write(l, s, size(t)?)
    }

    fn set_variant(&mut self, l: Loc, t: Ty, v: usize) -> R<()> {
        if let Some((_, k)) = tail::of(t)
            && k.is_enum()
        {
            let x = self.tmp(1, 1);
            self.imm(x, k.tag(v) as u64, 1);
            return self.write(l, x, 1);
        }
        let s = shape(t)?;
        if let VariantsShape::Multiple {
            tag,
            tag_encoding,
            tag_field,
            ..
        } = &s.variants
        {
            let c = scalar(*tag)?;
            let at = field_off(
                &LayoutShape {
                    variants: VariantsShape::Empty,
                    ..(*s).clone()
                },
                None,
                *tag_field,
            )?;
            let val = match tag_encoding {
                TagEncoding::Direct => self.discr(t, v)?,
                TagEncoding::Niche {
                    untagged_variant,
                    niche_variants,
                    niche_start,
                } => {
                    if untagged_variant.to_index() == v {
                        return Ok(());
                    }
                    niche_start.wrapping_add((v - niche_variants.start().to_index()) as u128)
                }
            };
            let x = self.tmp(sc::size(c), sc::size(c));
            if sc::size(c) > 8 {
                return Err("128-bit tag".into());
            }
            self.imm(x, val as u64, sc::size(c));
            self.write(l.at(at), x, sc::size(c))?;
        }
        Ok(())
    }
    fn discr(&self, t: Ty, v: usize) -> R<u128> {
        Ok(match rigid(t)? {
            RigidTy::Adt(d, _) if d.kind() == AdtKind::Enum => {
                d.discriminant_for_variant(VariantIdx::to_val(v)).val
            }
            _ => v as u128,
        })
    }
    fn read_variant(&mut self, l: Loc, t: Ty, out: u32) -> R<()> {
        let dt = t.kind().discriminant_ty().ok_or("discriminant type")?;
        let dc = code(dt)?;
        let s = shape(t)?;
        if let Some((key, k)) = tail::of(t)
            && k.is_enum()
        {
            self.uses
                .insert((key, MATCHES | k.tail.variants.len() as u32));
            if k.renumbered() {
                let src = match l.b {
                    Base::Frame(o) => o,
                    Base::Ptr(p, d) => {
                        let x = self.tmp(1, 1);
                        self.e(Op::Load, 1, x, p, d);
                        x
                    }
                };
                let p = self.pool.len() as u32;
                self.pool.push(k.variants.len() as u32);
                for v in 0..k.variants.len() {
                    self.pool.extend([k.tag(v), k.numbers[v]])
                }
                self.e(Op::TagMap, sc::size(dc) as u16, out, src, p);
                return Ok(());
            }
        }
        match &s.variants {
            VariantsShape::Empty => Err("empty enum".into()),
            VariantsShape::Single { index } => {
                let v = self.discr(t, index.to_index())?;
                self.imm(out, v as u64, sc::size(dc).min(8));
                Ok(())
            }
            VariantsShape::Multiple {
                tag,
                tag_encoding,
                tag_field,
                ..
            } => {
                let c = scalar(*tag)?;
                let n = sc::size(c);
                let at = field_off(
                    &LayoutShape {
                        variants: VariantsShape::Empty,
                        ..(*s).clone()
                    },
                    None,
                    *tag_field,
                )?;
                let l = l.at(at);
                let src = match l.b {
                    Base::Frame(o) => o,
                    Base::Ptr(p, d) => {
                        let x = self.tmp(n, n);
                        self.e(Op::Load, n as u16, x, p, d);
                        x
                    }
                };
                match tag_encoding {
                    TagEncoding::Direct => {
                        let signed = dc < 5;
                        let c = if signed && c >= 5 && c < 10 { c - 5 } else { c };
                        self.e(Op::Cast, (c << 8) | dc, out, src, 0)
                    }
                    TagEncoding::Niche {
                        untagged_variant,
                        niche_variants,
                        niche_start,
                    } => {
                        let (a, b) = (
                            niche_variants.start().to_index(),
                            niche_variants.end().to_index(),
                        );
                        for v in (a..=b).chain([untagged_variant.to_index()]) {
                            if self.discr(t, v)? != v as u128 {
                                return Err("niche with explicit discriminants".into());
                            }
                        }
                        let p = self.pool.len() as u32;
                        self.pool.extend([
                            *niche_start as u32,
                            (*niche_start >> 32) as u32,
                            (b - a) as u32,
                            a as u32,
                            untagged_variant.to_index() as u32,
                        ]);
                        self.e(Op::Niche, (c << 8) | dc, out, src, p)
                    }
                }
                Ok(())
            }
        }
    }
    fn unsize(&mut self, src: u32, from: Ty, to: Ty, out: u32) -> R<()> {
        let (f, t) = tail(pointee(from)?, pointee(to)?)?;
        match (rigid(f)?, rigid(t)?) {
            (RigidTy::Array(_, n), RigidTy::Slice(_)) => {
                let n = n.eval_target_usize().map_err(|e| format!("{e:?}"))?;
                self.mov(out, src, 8);
                self.imm(out + 8, n, 8)
            }
            (RigidTy::Dynamic(..), RigidTy::Dynamic(..)) => {
                self.mov(out, src, 16);
                // Some supertraits have their own vtable, linked from this one.
                let slot = rustc_middle::ty::tls::with(|tcx| {
                    let i = |t: Ty| rustc_public::rustc_internal::internal(tcx, t);
                    let (a, b) = (i(f), i(t));
                    let def = |t: rustc_middle::ty::Ty<'_>| match t.kind() {
                        rustc_middle::ty::Dynamic(p, _) => p.principal_def_id(),
                        _ => None,
                    };
                    if def(a) == def(b) {
                        None
                    } else {
                        tcx.supertrait_vtable_slot((a, b))
                    }
                });
                if let Some(n) = slot {
                    self.e(Op::Load, 8, out + 8, src + 8, n as u32 * 8)
                }
            }
            (_, RigidTy::Dynamic(..)) => {
                let r = self.g.dyn_record(f, t.kind().trait_principal())?;
                let r = self.rf(r);
                self.e(Op::MakeDyn, 0, out, src, r)
            }
            _ => return Err(format!("unsize {from} to {to}")),
        }
        Ok(())
    }
    fn assign(&mut self, p: &Place, rv: &Rvalue) -> R<()> {
        let (dst, dt) = self.place(p)?;
        match rv {
            Rvalue::Use(o, _) => return self.operand_to(o, dst),
            Rvalue::Aggregate(k, ops) => {
                if let (Some((_, w)), AggregateKind::Adt(_, v, ..)) = (tail::of(dt), k) {
                    return self.build_adt(dst, w, dt, v.to_index(), ops);
                }
                let s = shape(dt)?;
                let (v, active) = match k {
                    AggregateKind::Adt(_, v, _, _, a) => (Some(v.to_index()), *a),
                    AggregateKind::Coroutine(..) => (Some(0), None),
                    AggregateKind::CoroutineClosure(..) => return Err("async closure".into()),
                    _ => (None, None),
                };
                if let AggregateKind::RawPtr(..) = k {
                    self.operand_to(&ops[0], dst)?;
                    if size(self.oty(&ops[1])?)? > 0 {
                        self.operand_to(&ops[1], dst.at(8))?
                    }
                    return Ok(());
                }
                for (i, o) in ops.iter().enumerate() {
                    let d = if active.is_some() {
                        0
                    } else {
                        field_off(
                            &s,
                            if let AggregateKind::Coroutine(..) = k {
                                None
                            } else {
                                v
                            },
                            i,
                        )?
                    };
                    self.operand_to(o, dst.at(d))?
                }
                if let Some(v) = v {
                    self.set_variant(dst, dt, v)?
                }
                return Ok(());
            }
            _ => {}
        }
        let s = shape(dt)?;
        let n = s.size.bytes() as u32;
        let out = match dst.b {
            Base::Frame(o) => o,
            _ => self.tmp(n, s.abi_align as u32),
        };
        match rv {
            Rvalue::CopyForDeref(q) | Rvalue::Reborrow(_, _, q) => {
                let (l, t) = self.place(q)?;
                let x = self.read(l, t)?;
                self.mov(out, x, n)
            }
            Rvalue::Ref(_, _, q) | Rvalue::AddressOf(_, q) => {
                let (l, _) = self.place(q)?;
                self.addr(l, out);
                if n == 16 {
                    let m = l.meta.ok_or("missing metadata")?;
                    self.mov(out + 8, m, 8)
                }
            }
            Rvalue::Len(q) => {
                let (l, t) = self.place(q)?;
                match Self::array_len(t)? {
                    Some(k) => self.imm(out, k, 8),
                    None => {
                        let m = l.meta.ok_or("slice length")?;
                        self.mov(out, m, 8)
                    }
                }
            }
            Rvalue::Discriminant(q) => {
                let (l, t) = self.place(q)?;
                self.read_variant(l, t, out)?
            }
            Rvalue::Repeat(o, _) => {
                let (x, t) = self.operand(o)?;
                let e = size(t)?;
                if e > 0 {
                    self.e(Op::Fill, e as u16, out, x, n / e)
                }
            }
            Rvalue::UnaryOp(op, o) => {
                let (x, t) = self.operand(o)?;
                match op {
                    UnOp::PtrMetadata => {
                        if n > 0 {
                            self.mov(out, x + 8, n)
                        }
                    }
                    UnOp::Not => {
                        let b = t.kind().is_bool();
                        self.e(Op::Un, code(t)?, out, x, if b { 2 } else { 0 })
                    }
                    UnOp::Neg => self.e(Op::Un, code(t)?, out, x, 1),
                }
            }
            Rvalue::BinaryOp(op, a, b) => self.binary(*op, a, b, out)?,
            Rvalue::CheckedBinaryOp(op, a, b)
                if let Some((k, x, y)) = self.with_constant(*op, a, b)? =>
            {
                self.e(Op::CheckedImm, k, out, x, y)
            }
            Rvalue::CheckedBinaryOp(op, a, b) => {
                let ((x, t), (y, _)) = (self.operand(a)?, self.operand(b)?);
                let c = code(t)?;
                if field_off(&s, None, 0)? != 0 || field_off(&s, None, 1)? != sc::size(c) {
                    return Err("checked layout".into());
                }
                let k = match op {
                    BinOp::Add => bin::ADD,
                    BinOp::Sub => bin::SUB,
                    BinOp::Mul => bin::MUL,
                    o => return Err(format!("checked {o:?}")),
                };
                self.e(Op::Checked, (k << 8) | c, out, x, y)
            }
            Rvalue::Cast(k, o, to) => {
                let (x, from) = self.operand(o)?;
                match k {
                    CastKind::IntToInt
                    | CastKind::FloatToInt
                    | CastKind::FloatToFloat
                    | CastKind::IntToFloat
                    | CastKind::PointerExposeAddress
                    | CastKind::PointerWithExposedProvenance => {
                        self.e(Op::Cast, (code(from)? << 8) | code(*to)?, out, x, 0)
                    }
                    CastKind::PtrToPtr
                    | CastKind::FnPtrToPtr
                    | CastKind::Transmute
                    | CastKind::BoxDerefTransmute
                    | CastKind::Subtype => self.mov(out, x, n),
                    CastKind::PointerCoercion(c) => match c {
                        PointerCoercion::Unsize => self.unsize(x, from, *to, out)?,
                        PointerCoercion::ReifyFnPointer(_)
                        | PointerCoercion::ClosureFnPointer(_) => {
                            let i = match rigid(from)? {
                                RigidTy::FnDef(d, a) => Instance::resolve_for_fn_ptr(d, &a),
                                RigidTy::Closure(d, a) => Instance::resolve_closure(
                                    d,
                                    &a,
                                    rustc_public::ty::ClosureKind::FnOnce,
                                ),
                                _ => return Err("reify".into()),
                            }
                            .map_err(|e| format!("{e:?}"))?;
                            let r = self.g.fn_addr(i)?;
                            let r = self.rf(r);
                            self.e(Op::FnPtr, 0, out, r, 0)
                        }
                        _ => self.mov(out, x, n),
                    },
                }
            }
            Rvalue::ThreadLocalRef(i) => {
                let r = self
                    .g
                    .thread_local((*i).try_into().map_err(|e| format!("{e:?}"))?)?;
                let op = if let Ref::Native(_) = r {
                    Op::Tls
                } else {
                    Op::TlsOwn
                };
                let r = self.rf(r);
                self.e(op, 0, out, r, 0)
            }
            r => return Err(format!("rvalue {r:?}")),
        }
        self.write(dst, out, n)
    }
    fn binary(&mut self, op: BinOp, a: &Operand, b: &Operand, out: u32) -> R<()> {
        if let Some((k, x, y)) = self.with_constant(op, a, b)? {
            self.e(Op::BinImm, k, out, x, y);
            return Ok(());
        }
        let ((x, t), (mut y, u)) = (self.operand(a)?, self.operand(b)?);
        if op == BinOp::Offset {
            let e = size(pointee(t)?)?;
            if e > 0xffff {
                return Err("element over 64 KB".into());
            }
            self.e(Op::IdxAdd, e as u16, out, x, y);
            return Ok(());
        }
        if size(t)? == 0 {
            return Err("comparison of ZSTs".into());
        }
        let c = if size(t)? == 16
            && matches!(op, BinOp::Eq | BinOp::Ne)
            && matches!(rigid(t)?, RigidTy::RawPtr(..))
        {
            sc::U128
        } else {
            code(t)?
        };
        let k = fuse::number(op);
        if matches!(k, bin::SHL | bin::SHR) && code(u)? != c {
            let z = self.tmp(sc::size(c), sc::size(c));
            self.e(Op::Cast, (code(u)? << 8) | c, z, y, 0);
            y = z
        }
        self.e(Op::Bin, (k << 8) | c, out, x, y);
        Ok(())
    }
    /// Goes to block `b`, which is already at `at`.
    fn back(&mut self, b: usize, at: usize) {
        let first = self.ins[at];
        if first.op == Op::Ret {
            self.ins.push(first)
        } else if fuse::jumps(first.op)
            && let Some((_, out)) = self.pjumps.iter().copied().find(|p| p.0 == usize::MAX - at)
        {
            // A loop that goes on needs one jump this way, not one to the test and the test.
            self.e(first.op, first.k ^ cmp::ALL, first.a, first.b, at as u32 + 1);
            self.jump(out)
        } else {
            self.jump(b)
        }
    }
    fn jump(&mut self, b: usize) {
        self.jumps.push((self.ins.len(), b));
        self.e(Op::Jmp, 0, 0, 0, 0)
    }
    fn blocks(&mut self) {
        let blocks = std::mem::take(&mut self.code.blocks);
        let mut start: bc::HashMap<usize, u32> = Default::default();
        let mut todo = vec![0];
        // Cleanup code goes last, out of the way of what normally runs.
        let mut cleanup = vec![];
        while let Some(b) = todo.pop().or_else(|| cleanup.pop()) {
            if start.contains_key(&b) {
                continue;
            }
            start.insert(b, self.ins.len() as u32);
            self.here = b;
            let fused = self.fused(&blocks[b]);
            for (i, s) in blocks[b].statements.iter().enumerate() {
                self.cur = self.floor;
                if fused.as_ref().is_some_and(|f| f.statement == i) {
                    continue;
                }
                let r = match &s.kind {
                    StatementKind::Assign(p, r) => self.assign(p, r),
                    StatementKind::SetDiscriminant {
                        place,
                        variant_index,
                    } => self
                        .place(place)
                        .and_then(|(l, t)| self.set_variant(l, t, variant_index.to_index())),
                    StatementKind::Intrinsic(NonDivergingIntrinsic::CopyNonOverlapping(c)) => {
                        (|| {
                            let t = pointee(self.oty(&c.src)?)?;
                            let v =
                                [&c.src, &c.dst, &c.count].map(|o| self.operand(o).map(|x| x.0));
                            let p = self.pool.len() as u32;
                            for x in v {
                                self.pool.push(x?)
                            }
                            self.e(Op::Intr, 0, 0, p, size(t)?);
                            Ok(())
                        })()
                    }
                    _ => Ok(()),
                };
                if let Err(e) = r {
                    self.trap(e)
                }
            }
            self.cur = self.floor;
            let mut next = None;
            let first = self.ins.len();
            let r: R<()> = (|| {
                match &blocks[b].terminator.kind {
                    TerminatorKind::Goto { target } => next = Some(*target),
                    TerminatorKind::Return => {
                        if let Some(k) = self.dropped.take() {
                            self.drop_tail(&k);
                            self.dropped = Some(k)
                        }
                        self.e(Op::Ret, 0, 0, 0, 0)
                    }
                    TerminatorKind::Unreachable => return Err("entered unreachable code".into()),
                    TerminatorKind::Resume => {
                        if let Some(k) = self.dropped.take() {
                            self.drop_tail(&k);
                            self.dropped = Some(k)
                        }
                        self.e(Op::Resume, 0, 0, 0, 0)
                    }
                    TerminatorKind::Abort => self.e(Op::Resume, 1, 0, 0, 0),
                    TerminatorKind::Drop { place, target, .. } => {
                        next = Some(*target);
                        self.drop(place)?
                    }
                    TerminatorKind::Call {
                        func,
                        args,
                        destination,
                        target,
                        ..
                    } => {
                        next = *target;
                        self.call(func, args, destination, &blocks[b].terminator)?;
                        if target.is_none() {
                            return Err("diverging call returned".into());
                        }
                    }
                    TerminatorKind::Assert {
                        cond,
                        expected,
                        msg,
                        target,
                        ..
                    } => {
                        next = Some(*target);
                        let text = msg.description().unwrap_or("assertion failed");
                        let term = &blocks[b].terminator;
                        if let Some(f) = &fused {
                            self.fused_assert(f, b, *expected, text)?;
                            return self.checks(term);
                        }
                        let (x, _) = self.operand(cond)?;
                        let m = self.rf(Ref::Msg(text.into()));
                        self.e(Op::Assert, *expected as u16, x, m, 0);
                        self.checks(term)?
                    }
                    TerminatorKind::SwitchInt { discr, targets } => {
                        next = self.switch(discr, targets, fused.as_ref(), &blocks, &mut todo)?
                    }
                    TerminatorKind::InlineAsm {
                        template,
                        operands,
                        destination,
                        ..
                    } => {
                        next = *destination;
                        self.assembly(template, operands)?
                    }
                }
                Ok(())
            })();
            let failed = r.is_err();
            if let Err(e) = r {
                self.trap(e)
            }
            if let TerminatorKind::Call { unwind, .. }
            | TerminatorKind::Drop { unwind, .. }
            | TerminatorKind::Assert { unwind, .. }
            | TerminatorKind::InlineAsm { unwind, .. } = &blocks[b].terminator.kind
                && self.ins[first..].iter().any(|i| may_panic(i.op))
            {
                let to = match unwind {
                    UnwindAction::Cleanup(u) => {
                        cleanup.push(*u);
                        Some(*u as u32)
                    }
                    UnwindAction::Terminate => Some(NO_UNWIND),
                    UnwindAction::Continue | UnwindAction::Unreachable => None,
                };
                if let Some(to) = to {
                    self.pads.extend([first as u32, self.ins.len() as u32, to])
                }
            }
            if failed {
                if !matches!(
                    blocks[b].terminator.kind,
                    TerminatorKind::Call {
                        target: Some(_),
                        ..
                    } | TerminatorKind::Drop { .. }
                ) {
                    continue;
                }
            }
            // Fall through when the successor has not been placed yet.
            if let Some(n) = next {
                if let Some(at) = start.get(&n) {
                    self.back(n, *at as usize)
                } else {
                    todo.push(n)
                }
            }
        }
        for (i, b) in std::mem::take(&mut self.jumps) {
            self.ins[i].a = start[&b]
        }
        for to in self.pads.iter_mut().skip(2).step_by(3) {
            if *to != NO_UNWIND {
                *to = start[&(*to as usize)]
            }
        }
        for (i, b) in std::mem::take(&mut self.pjumps) {
            if i > usize::MAX / 2 {
                self.ins[usize::MAX - i].c = start[&b]
            } else {
                self.pool[i] = start[&b]
            }
        }
    }
}
use rustc_public::ty::VariantIdx;
trait Idx {
    fn to_index(&self) -> usize;
    fn to_val(i: usize) -> Self;
}
impl Idx for VariantIdx {
    fn to_index(&self) -> usize {
        rustc_public_bridge::IndexedVal::to_index(self)
    }
    fn to_val(i: usize) -> Self {
        <VariantIdx as rustc_public_bridge::IndexedVal>::to_val(i)
    }
}
