//! Names for types that contain closures.
//!
//! rustc prints a closure as its place in the source. That changes when a line moves, and it is the
//! same for every instance of the generic function around the closure, though each is its own type.
//!
//! It also prints one path for all the items with the same name in blocks of one function, see `twin`.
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
/// The closures and async blocks a type mentions, by what rustc prints for each, and as `closure_key` has them. The
/// outermost come first.
pub fn closures_in(t: rustc_public::ty::Ty) -> std::rc::Rc<Vec<(String, rustc_public::ty::Ty)>> {
    type Found = std::rc::Rc<Vec<(String, rustc_public::ty::Ty)>>;
    thread_local!(static FOUND: std::cell::RefCell<bc::HashMap<rustc_public::ty::Ty, Found>> = Default::default());
    if let Some(r) = FOUND.with_borrow(|m| m.get(&t).cloned()) {
        return r;
    }
    let r = std::rc::Rc::new(ty::tls::with(|tcx| {
        let t = rustc_public::rustc_internal::internal(tcx, real(t));
        t.walk()
            .filter_map(|a| a.as_type())
            .filter(|c| matches!(c.kind(), ty::Closure(..) | ty::Coroutine(..)))
            .flat_map(|c| {
                // The name of a function has the crate's in it, that of a type does not. It shows in an async function.
                let full = rustc_middle::ty::print::with_resolve_crate_name!(with_no_trimmed_paths!(c.to_string()));
                let c: rustc_public::ty::Ty = rustc_public::rustc_internal::stable(c);
                let (short, key) = (c.to_string(), closure_key(c));
                let other = (full != short).then_some((full, key));
                std::iter::once((short, key)).chain(other)
            })
            .collect::<Vec<_>>()
    }));
    FOUND.with_borrow_mut(|m| m.insert(t, r.clone()));
    r
}
/// A closure whatever its lifetimes.
pub fn closure_key(t: rustc_public::ty::Ty) -> rustc_public::ty::Ty {
    ty::tls::with(|tcx| {
        rustc_public::rustc_internal::stable(erased(
            tcx,
            rustc_public::rustc_internal::internal(tcx, t),
        ))
    })
}
/// Tells apart items that have the same path: `#[derive(Deserialize)]` makes a `__DeserializeWith` for each field that
/// has a function of its own, in blocks beside each other. `None` for the first of a name, so nearly always.
fn twin(tcx: TyCtxt<'_>, d: DefId) -> Option<u64> {
    use rustc_hir::definitions::DefPathData;
    thread_local!(static TWINS: std::cell::RefCell<bc::HashMap<DefId, Option<u64>>> = Default::default());
    if let Some(r) = TWINS.with_borrow(|m| m.get(&d).copied()) {
        return r;
    }
    let mut h = None;
    let mut mix = |place: u64, x: u64| {
        let so_far = fnv(h.unwrap_or(FNV), &place.to_le_bytes());
        h = Some(fnv(so_far, &x.to_le_bytes()))
    };
    let key = tcx.def_key(d);
    let number = key.disambiguated_data.disambiguator as u64;
    match key.disambiguated_data.data {
        DefPathData::TypeNs(_) | DefPathData::ValueNs(_) if number > 0 => mix(0, number),
        // It prints as what it is for, which may be such an item.
        DefPathData::Impl => {
            let args = match tcx.impl_opt_trait_ref(d) {
                Some(r) => {
                    let r = r.instantiate_identity().skip_normalization();
                    if let Some(x) = twin(tcx, r.def_id) {
                        mix(1, x)
                    }
                    r.args.types().collect()
                }
                None => vec![tcx.type_of(d).instantiate_identity().skip_normalization()],
            };
            for t in args {
                if let Some(x) = twins(tcx, t) {
                    mix(2, x)
                }
            }
        }
        _ => {}
    }
    if let Some(p) = key.parent {
        let p = DefId { index: p, krate: d.krate };
        // Every derive wraps its `impl` in a `const _`. Their numbers change when one is added above, and the
        // `impl` says which it is.
        let derived = matches!(key.disambiguated_data.data, DefPathData::Impl)
            && matches!(tcx.def_key(p).disambiguated_data.data, DefPathData::ValueNs(n) if n == rustc_span::kw::Underscore);
        let p = if derived { tcx.parent(p) } else { p };
        if let Some(x) = twin(tcx, p) {
            mix(3, x)
        }
    }
    TWINS.with_borrow_mut(|m| m.insert(d, h));
    h
}
/// `twin` for all the items a type mentions.
fn twins<'tcx>(tcx: TyCtxt<'tcx>, t: Ty<'tcx>) -> Option<u64> {
    let mut h = None;
    for (i, a) in t.walk().enumerate() {
        let d = match a.as_type().map(|t| *t.kind()) {
            Some(ty::Adt(d, _)) => d.did(),
            Some(ty::Dynamic(p, _)) => match p.principal_def_id() {
                Some(d) => d,
                None => continue,
            },
            Some(
                ty::FnDef(d, _)
                | ty::Foreign(d)
                | ty::Closure(d, _)
                | ty::Coroutine(d, _)
                | ty::CoroutineClosure(d, _),
            ) => d,
            _ => continue,
        };
        if let Some(x) = twin(tcx, d) {
            let so_far = fnv(h.unwrap_or(FNV), &(i as u64).to_le_bytes());
            h = Some(fnv(so_far, &x.to_le_bytes()))
        }
    }
    h
}
/// What to add to the path of an item: nothing unless another item has the same one.
pub fn suffix_of(d: rustc_public::DefId) -> String {
    ty::tls::with(|tcx| twin(tcx, rustc_public::rustc_internal::internal(tcx, d)))
        .map_or(String::new(), |h| format!("#{h:x}"))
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
        if crate::own::krate(tcx, d.krate) {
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
    let twins = twins(tcx, t).map_or(String::new(), |h| format!("#{h:x}"));
    let found = closures(t);
    if found.is_empty() {
        return s + &twins;
    }
    for (d, _, text) in &found {
        s = s.replace(text, &format!("{{{}}}", tcx.def_path_str(*d)))
    }
    format!("{s}#{:x}{twins}", identity(tcx, &found))
}
/// What to add to a name made of these types: nothing unless they contain a closure inside something generic, several
/// that a macro made at the same place, or an item that shares its path with another.
pub fn suffix(ts: &[rustc_public::ty::Ty]) -> String {
    let mut h = FNV;
    let mut any = false;
    for t in ts {
        if let Some(x) = unprinted(*t) {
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
fn unprinted(t: rustc_public::ty::Ty) -> Option<u64> {
    thread_local!(static KNOWN: std::cell::RefCell<bc::HashMap<rustc_public::ty::Ty, Option<u64>>> = Default::default());
    if let Some(r) = KNOWN.with_borrow(|m| m.get(&t).copied()) {
        return r;
    }
    let r = ty::tls::with(|tcx| {
        let t = erased(tcx, rustc_public::rustc_internal::internal(tcx, real(t)));
        let found = closures(t);
        let generic = found
            .iter()
            .enumerate()
            .any(|(i, (d, a, text))| {
                let n = tcx.generics_of(tcx.typeck_root_def_id(*d)).count();
                a.iter().take(n).any(|a| a.as_region().is_none()) || found[..i].iter().any(|x| x.2 == *text)
            })
            .then(|| identity(tcx, &found));
        match (generic, twins(tcx, t)) {
            (Some(a), Some(b)) => Some(fnv(a, &b.to_le_bytes())),
            (a, b) => a.or(b),
        }
    });
    KNOWN.with_borrow_mut(|m| m.insert(t, r));
    r
}

/// The types with a closure or an async block in them that an async block holds while it waits.
pub fn held(t: rustc_public::ty::Ty) -> Vec<rustc_public::ty::Ty> {
    ty::tls::with(|tcx| {
        let ty::Coroutine(d, args) = rustc_public::rustc_internal::internal(tcx, t).kind() else {
            return vec![];
        };
        let Ok(l) = tcx.coroutine_layout(*d, *args) else {
            return vec![];
        };
        l.field_tys
            .iter()
            .map(|f| ty::EarlyBinder::bind(tcx, f.ty).instantiate(tcx, args).skip_normalization())
            .map(|f| real(rustc_public::rustc_internal::stable(erased(tcx, f))))
            .filter(|f| !closures_in(*f).is_empty())
            .collect()
    })
}

/// Tells a type apart from every other version of it: its name, what the closures in it capture and return, and
/// what the async blocks in it hold while they wait. A function in it counts with what it returns.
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
    let real = |t| {
        let t = tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::fully_monomorphized(),
                ty::Unnormalized::new_wip(t),
            )
            .unwrap_or(t);
        erased(tcx, t)
    };
    for a in t.walk() {
        // Whoever is given an async function by name can hold what it returns.
        if let Some(c) = a.as_type()
            && let ty::FnDef(d, args) = c.kind()
            && d.is_local()
            && crate::bodies::returns_hidden(tcx, *d)
        {
            let args = tcx.instantiate_bound_regions_with_erased(*args);
            let sig = tcx.fn_sig(*d).instantiate(tcx, args).skip_normalization();
            let returned = erased(tcx, sig.skip_binder().output());
            h = fnv(h, &deep_in(tcx, real(returned)).to_le_bytes())
        }
        if let Some(c) = a.as_type()
            && let ty::Coroutine(d, args) = c.kind()
            && d.is_local()
            // Not `mir_coroutine_witnesses`, which comes too early to have the flags for what is still to be dropped.
            && let Ok(l) = tcx.coroutine_layout(*d, *args)
        {
            h = fnv(
                h,
                format!("{:?}{:?}", l.variant_fields, l.storage_conflicts).as_bytes(),
            );
            for f in &l.field_tys {
                let f = ty::EarlyBinder::bind(tcx, f.ty)
                    .instantiate(tcx, args)
                    .skip_normalization();
                h = fnv(h, &deep_in(tcx, real(f)).to_le_bytes())
            }
        }
    }
    DEEP.with_borrow_mut(|m| m.insert(key, h));
    h
}
