//! Names for types that contain closures.
//!
//! rustc prints a closure as its place in the source. That changes when a line moves, and it is the
//! same for every instance of the generic function around the closure, though each is its own type.
use bc::{FNV, fnv};
use rustc_middle::ty::{self, Ty, TyCtxt, print::with_no_trimmed_paths};
use rustc_span::def_id::DefId;

fn closures<'tcx>(t: Ty<'tcx>) -> Vec<(DefId, ty::GenericArgs<'tcx>, String)> {
    let mut out: Vec<(DefId, ty::GenericArgs<'tcx>, String)> = vec![];
    for a in t.walk() {
        if let Some(c) = a.as_type()
            && let ty::Closure(d, a) | ty::Coroutine(d, a) | ty::CoroutineClosure(d, a) = c.kind()
            && !out.iter().any(|x| x.0 == *d && x.1 == *a)
        {
            out.push((*d, *a, with_no_trimmed_paths!(c.to_string())))
        }
    }
    out
}
/// Lifetimes never affect a layout or the code, and some belong to a `for<'a>` outside the type.
pub fn erased<'tcx>(tcx: TyCtxt<'tcx>, t: Ty<'tcx>) -> Ty<'tcx> {
    ty::fold_regions(tcx, t, |_, _| tcx.lifetimes.re_erased)
}
/// The type behind any `impl Trait` and `I::Item` in `t`. A signature shows those, a layout never does.
pub fn real(t: rustc_public::ty::Ty) -> rustc_public::ty::Ty {
    use rustc_middle::ty::TypeVisitableExt;
    thread_local!(static REAL: std::cell::RefCell<bc::HashMap<rustc_public::ty::Ty, rustc_public::ty::Ty>> = Default::default());
    if let Some(r) = REAL.with_borrow(|m| m.get(&t).copied()) {
        return r;
    }
    let r = ty::tls::with(|tcx| {
        let i = erased(tcx, rustc_public::rustc_internal::internal(tcx, t));
        if !i.has_aliases() || i.has_non_region_param() {
            return t;
        }
        tcx.try_normalize_erasing_regions(
            ty::TypingEnv::fully_monomorphized(),
            ty::Unnormalized::new_wip(i),
        )
        .map_or(t, rustc_public::rustc_internal::stable)
    });
    REAL.with_borrow_mut(|m| m.insert(t, r));
    r
}
/// Tells apart what `of` prints the same: everything the closures in `t` are generic over and capture.
fn identity<'tcx>(tcx: TyCtxt<'tcx>, found: &[(DefId, ty::GenericArgs<'tcx>, String)]) -> u64 {
    let mut h = FNV;
    for (d, args, _) in found {
        h = fnv(h, tcx.def_path_str(*d).as_bytes());
        if d.is_local() {
            for n in tcx.closure_saved_names_of_captured_variables(*d).iter() {
                h = fnv(h, n.as_str().as_bytes())
            }
        }
        for a in args.iter() {
            h = match a.as_type() {
                Some(t) => fnv(h, &hash(tcx, t).to_le_bytes()),
                None if a.as_region().is_some() => h,
                None => fnv(h, a.to_string().as_bytes()),
            };
            h = fnv(h, b",")
        }
    }
    h
}
/// A hash of the name. Types nest deeply and share their parts, so each is only spelled out once.
fn hash<'tcx>(tcx: TyCtxt<'tcx>, t: Ty<'tcx>) -> u64 {
    thread_local!(static HASHES: std::cell::RefCell<bc::HashMap<Ty<'static>, u64>> = Default::default());
    // SAFETY: only the lifetime changes. Types are compared and hashed by address, so a key is never read
    // through, and no address is reused because a process compiles once and rustc keeps its types until the end.
    let key = unsafe { std::mem::transmute::<Ty<'tcx>, Ty<'static>>(t) };
    if let Some(h) = HASHES.with_borrow(|m| m.get(&key).copied()) {
        return h;
    }
    let h = fnv(FNV, of(tcx, t).as_bytes());
    HASHES.with_borrow_mut(|m| m.insert(key, h));
    h
}
/// A name that is the same in every build in which the type is.
pub fn of<'tcx>(tcx: TyCtxt<'tcx>, t: Ty<'tcx>) -> String {
    let t = erased(tcx, t);
    let mut s = with_no_trimmed_paths!(t.to_string());
    let found = closures(t);
    if found.is_empty() {
        return s;
    }
    for (d, _, text) in &found {
        s = s.replace(text, &format!("{{{}}}", tcx.def_path_str(*d)))
    }
    format!("{s}#{:x}", identity(tcx, &found))
}
/// What to add to a name made of these types: nothing unless they contain a closure inside something generic.
pub fn suffix(ts: &[rustc_public::ty::Ty]) -> String {
    let mut h = FNV;
    let mut any = false;
    for t in ts {
        if let Some(x) = generic_closures(*t) {
            any = true;
            h = fnv(h, &x.to_le_bytes())
        }
    }
    if any {
        format!("#{h:x}")
    } else {
        String::new()
    }
}
/// Nearly every name asks this about types seen before, so the answers are kept.
fn generic_closures(t: rustc_public::ty::Ty) -> Option<u64> {
    thread_local!(static KNOWN: std::cell::RefCell<bc::HashMap<rustc_public::ty::Ty, Option<u64>>> = Default::default());
    if let Some(r) = KNOWN.with_borrow(|m| m.get(&t).copied()) {
        return r;
    }
    let r = ty::tls::with(|tcx| {
        let found = closures(erased(
            tcx,
            rustc_public::rustc_internal::internal(tcx, real(t)),
        ));
        found
            .iter()
            .any(|(d, a, _)| {
                let n = tcx.generics_of(tcx.typeck_root_def_id(*d)).count();
                a.iter().take(n).any(|a| a.as_region().is_none())
            })
            .then(|| identity(tcx, &found))
    });
    KNOWN.with_borrow_mut(|m| m.insert(t, r));
    r
}

/// Tells a type apart from every other version of it: its name, what the closures in it capture and return, and
/// what the async blocks in it hold while they wait.
pub fn deep(t: rustc_public::ty::Ty) -> u64 {
    ty::tls::with(|tcx| {
        deep_in(
            tcx,
            erased(tcx, rustc_public::rustc_internal::internal(tcx, real(t))),
        )
    })
}
fn deep_in<'tcx>(tcx: TyCtxt<'tcx>, t: Ty<'tcx>) -> u64 {
    thread_local!(static DEEP: std::cell::RefCell<bc::HashMap<Ty<'static>, u64>> = Default::default());
    // SAFETY: as in `hash`.
    let key = unsafe { std::mem::transmute::<Ty<'tcx>, Ty<'static>>(t) };
    if let Some(h) = DEEP.with_borrow(|m| m.get(&key).copied()) {
        return h;
    }
    // An async function that calls itself holds its own type. Inside itself the name has to do.
    let mut h = hash(tcx, t);
    DEEP.with_borrow_mut(|m| m.insert(key, h));
    for a in t.walk() {
        if let Some(c) = a.as_type()
            && let ty::Coroutine(d, args) = c.kind()
            && d.is_local()
            && let Some(l) = tcx.mir_coroutine_witnesses(*d)
        {
            h = fnv(
                h,
                format!("{:?}{:?}", l.variant_fields, l.storage_conflicts).as_bytes(),
            );
            for f in &l.field_tys {
                let f = ty::EarlyBinder::bind(tcx, f.ty)
                    .instantiate(tcx, args)
                    .skip_normalization();
                let f = tcx
                    .try_normalize_erasing_regions(
                        ty::TypingEnv::fully_monomorphized(),
                        ty::Unnormalized::new_wip(f),
                    )
                    .unwrap_or(f);
                h = fnv(h, &deep_in(tcx, erased(tcx, f)).to_le_bytes())
            }
        }
    }
    DEEP.with_borrow_mut(|m| m.insert(key, h));
    h
}
