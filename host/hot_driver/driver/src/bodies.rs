//! Tells whether the code of a function of the crate is the one an earlier run lowered, without lowering it.
//!
//! Bytecode is made of a function's MIR, the layouts of its types, the values of its constants, and the names and
//! signatures of what it calls. `reuse` covers the last one, and `reuse::definitions` every type, trait, impl and
//! constant item. What is left is here:
//! - `code`, for the MIR itself: with its promoted constants and those written inside of it (`[0; N + 1]`), and with
//!   the place in the source of everything that can name one;
//! - `types`, for what the MIR only names, but whose content is the body of another function: closures, async blocks,
//!   and what `impl Trait` hides.
use bc::{FNV, HashMap, HashSet, Ser, fnv};
use rustc_data_structures::{
    fingerprint::Fingerprint,
    stable_hash::{StableHash, StableHasher},
    sync::par_map,
};
use rustc_hir::def::DefKind;
use rustc_hir::def_id::{DefId, LocalDefId};
use rustc_middle::mir::TerminatorKind;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeSuperVisitable, TypeVisitable, TypeVisitableExt, TypeVisitor};

/// What was lowered to a function.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Code {
    /// Which item it is, whatever it is generic over.
    pub item: u64,
    /// The code of that item.
    pub code: u64,
    /// The types it names, for these arguments.
    pub types: u64,
    /// Whether every run finds the function without going through its callers, because there is only one of it.
    pub direct: bool,
}
impl Ser for Code {
    fn w(&self, o: &mut Vec<u8>) {
        self.item.w(o);
        self.code.w(o);
        self.types.w(o);
        self.direct.w(o)
    }
    fn r(i: &mut &[u8]) -> Code {
        let (item, code, types) = (u64::r(i), u64::r(i), u64::r(i));
        Code {
            item,
            code,
            types,
            direct: bool::r(i),
        }
    }
}
/// The code of an item of the crate.
struct Body {
    code: Code,
    /// In terms of the item's own parameters.
    types: Vec<Ty<'static>>,
}
#[derive(Default)]
pub struct Bodies {
    all: HashMap<DefId, Body>,
    /// `code` for each `item`.
    items: HashMap<u64, u64>,
}
impl Bodies {
    pub fn of_crate(tcx: TyCtxt<'_>) -> Bodies {
        let ids: Vec<LocalDefId> = tcx.mir_keys(()).iter().copied().collect();
        // Looking at a body for the first time makes rustc finish it, which is most of the work.
        let found: Vec<(LocalDefId, Option<(u64, Vec<Ty<'_>>)>)> = par_map(ids, |id| (id, look(tcx, id)));
        let mut all: HashMap<DefId, Body> = HashMap::default();
        let mut inner = vec![];
        for (id, x) in found {
            let Some((code, types)) = x else { continue };
            let d = id.to_def_id();
            if tcx.def_kind(d) == DefKind::AnonConst {
                inner.push((d, code));
                continue;
            }
            all.insert(
                d,
                Body {
                    code: Code {
                        item: hash_of(tcx, d),
                        code,
                        types: 0,
                        direct: single(tcx, d),
                    },
                    // SAFETY: only the lifetime changes. A process compiles once, and rustc keeps its types until
                    // the end.
                    types: unsafe { std::mem::transmute::<Vec<Ty<'_>>, Vec<Ty<'static>>>(types) },
                },
            );
        }
        // A constant inside of a function is part of it, and of the functions around that.
        for (d, code) in inner {
            let own = fnv(hash_of(tcx, d), &code.to_le_bytes());
            let mut at = d;
            while let Some(p) = tcx.opt_parent(at) {
                at = p;
                if let Some(b) = all.get_mut(&at) {
                    b.code.code = b.code.code.wrapping_add(own)
                }
            }
        }
        let items = all.values().map(|b| (b.code.item, b.code.code)).collect();
        Bodies { all, items }
    }
    /// The code of the item, and the types it names for these arguments, which are still missing in the code. `None`
    /// for what rustc makes up itself.
    pub fn get<'tcx>(
        &self,
        tcx: TyCtxt<'tcx>,
        d: DefId,
        args: ty::GenericArgs<'tcx>,
    ) -> Option<(Code, Vec<Ty<'tcx>>)> {
        let b = self.all.get(&d)?;
        let types = b
            .types
            .iter()
            .map(|t| {
                // SAFETY: as in `of_crate`.
                let t = unsafe { std::mem::transmute::<Ty<'static>, Ty<'tcx>>(*t) };
                ty::EarlyBinder::bind(tcx, t)
                    .instantiate(tcx, args)
                    .skip_normalization()
            })
            .collect();
        Some((b.code, types))
    }
    /// Whether the item still exists with this code.
    pub fn has(&self, c: &Code) -> bool {
        self.items.get(&c.item) == Some(&c.code)
    }
}
fn hash_of(tcx: TyCtxt<'_>, d: DefId) -> u64 {
    tcx.def_path_hash(d).0.to_smaller_hash().as_u64()
}
/// A hash of the code of a function, without places in the source.
pub fn mir_hash(tcx: TyCtxt<'_>, d: DefId) -> u64 {
    let mut h = StableHasher::new();
    tcx.with_stable_hashing_context(|mut cx| {
        cx.while_hashing_spans(false, |cx| tcx.instance_mir(ty::InstanceKind::Item(d)).stable_hash(cx, &mut h))
    });
    let h: Fingerprint = h.finish();
    h.to_smaller_hash().as_u64()
}
/// A hash of the body of an item, and the types in it that have to be looked into. `None` for what is not code of a
/// function.
fn look<'tcx>(tcx: TyCtxt<'tcx>, id: LocalDefId) -> Option<(u64, Vec<Ty<'tcx>>)> {
    let d = id.to_def_id();
    let body = match tcx.def_kind(d) {
        DefKind::Fn | DefKind::AssocFn | DefKind::Closure | DefKind::Ctor(..) => {
            tcx.instance_mir(ty::InstanceKind::Item(d))
        }
        DefKind::AnonConst => tcx.mir_for_ctfe(d),
        _ => return None,
    };
    let promoted = tcx.promoted_mir(d);
    let mut h = StableHasher::new();
    tcx.with_stable_hashing_context(|mut cx| {
        cx.while_hashing_spans(false, |cx| {
            body.stable_hash(cx, &mut h);
            promoted.stable_hash(cx, &mut h);
        })
    });
    // Everything that names its place, a check or a call that asks for its caller, ends a block. The names are the ones
    // `TyCtxt::span_as_caller_location` gives.
    let map = tcx.sess.source_map();
    let mut place = |s: rustc_span::Span| {
        let s = s.ctxt().outer_expn().expansion_cause().unwrap_or(s);
        let at = map.lookup_char_pos(s.lo());
        tcx.with_stable_hashing_context(|mut cx| {
            at.file.stable_id.stable_hash(&mut cx, &mut h);
            (at.line as u64).stable_hash(&mut cx, &mut h);
            (at.col_display as u64).stable_hash(&mut cx, &mut h);
        })
    };
    for b in body.basic_blocks.iter() {
        let end = b.terminator();
        match &end.kind {
            TerminatorKind::Call { fn_span, .. } => {
                place(end.source_info.span);
                place(*fn_span)
            }
            TerminatorKind::Assert { .. } | TerminatorKind::Drop { .. } => place(end.source_info.span),
            _ => {}
        }
    }
    // The name of an async block has its text, see `G::note`.
    if tcx.is_coroutine(d) {
        let text = map.span_to_snippet(tcx.hir_span_with_body(tcx.local_def_id_to_hir_id(id)));
        tcx.with_stable_hashing_context(|mut cx| text.unwrap_or_default().stable_hash(&mut cx, &mut h))
    }
    let code: Fingerprint = h.finish();
    let mut v = Hidden {
        tcx,
        seen: HashSet::default(),
        found: vec![],
    };
    body.visit_with(&mut v);
    promoted.visit_with(&mut v);
    Some((code.to_smaller_hash().as_u64(), v.found))
}
/// Finds the types whose content is up to the body of some function of the crate.
struct Hidden<'tcx> {
    tcx: TyCtxt<'tcx>,
    seen: HashSet<Ty<'tcx>>,
    found: Vec<Ty<'tcx>>,
}
impl<'tcx> TypeVisitor<TyCtxt<'tcx>> for Hidden<'tcx> {
    fn visit_ty(&mut self, t: Ty<'tcx>) {
        if !self.seen.insert(t) {
            return;
        }
        let found = match t.kind() {
            ty::Closure(d, _) | ty::Coroutine(d, _) | ty::CoroutineClosure(d, _) => d.is_local(),
            // Who has the function can have what it returns, by `F::Output`.
            ty::FnDef(d, _) => d.is_local() && returns_hidden(self.tcx, *d),
            _ => t.has_aliases() && matches!(t.kind(), ty::Alias(..)),
        };
        if found {
            self.found.push(t)
        }
        t.super_visit_with(self)
    }
}
/// Whether the signature leaves open what the function returns.
pub fn returns_hidden(tcx: TyCtxt<'_>, d: DefId) -> bool {
    let sig = tcx.fn_sig(d).instantiate_identity().skip_normalization();
    sig.skip_binder().output().has_aliases()
}
/// Whether an item is a function, closure or async block that is not inside of something generic.
fn single(tcx: TyCtxt<'_>, d: DefId) -> bool {
    let ordinary = match tcx.def_kind(d) {
        DefKind::Fn | DefKind::AssocFn => true,
        DefKind::Closure => !matches!(
            tcx.type_of(d).instantiate_identity().skip_normalization().kind(),
            ty::CoroutineClosure(..)
        ),
        _ => false,
    };
    ordinary && !tcx.generics_of(tcx.typeck_root_def_id(d)).requires_monomorphization(tcx)
}
/// The type of every closure and async block that is not inside of something generic, so that there is one of each.
pub fn closures(tcx: TyCtxt<'_>) -> Vec<rustc_public::ty::Ty> {
    let mut out = vec![];
    for id in tcx.mir_keys(()) {
        let d = id.to_def_id();
        if tcx.def_kind(d) != DefKind::Closure || !single(tcx, d) {
            continue;
        }
        let t = tcx.type_of(d).instantiate_identity().skip_normalization();
        out.push(crate::names::real(rustc_public::rustc_internal::stable(crate::names::erased(tcx, t))))
    }
    out
}
/// One number for what `types` are in this build. `name` is what `G::name` says about each.
pub fn mix(types: impl Iterator<Item = (String, u64)>) -> u64 {
    types.fold(FNV, |h, (name, deep)| {
        fnv(fnv(h, name.as_bytes()), &deep.to_le_bytes())
    })
}
