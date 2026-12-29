//! Runs rustc's frontend on a crate and lowers monomorphic MIR to bytecode.
#![feature(rustc_private)]
extern crate rustc_abi;
extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_public;
extern crate rustc_public_bridge;
extern crate rustc_span;
extern crate rustc_target;
extern crate rustc_trait_selection;
mod abi;
mod bindgen;
mod bodies;
mod cache;
mod consts;
mod lower;
mod names;
mod own;
mod reuse;
mod tail;
use bc::*;
use bc::{HashMap, HashSet};
use rustc_public::{
    CrateDef, CrateDefType, ItemKind,
    mir::alloc::GlobalAlloc,
    mir::mono::{Instance, InstanceKind, StaticDef},
    ty::*,
};
use std::collections::{BTreeMap, VecDeque};
use std::ops::ControlFlow;

/// How to lower something after all that was to be taken from `reuse`.
enum Wanted {
    Fn(Instance),
    Dyn(Ty, Option<Binder<ExistentialTraitRef>>),
}
#[derive(Default)]
pub struct G {
    cache: cache::Cache,
    reuse: reuse::Reuse,
    bodies: bodies::Bodies,
    own: HashSet<String>,
    wanted: HashMap<String, Wanted>,
    resolved: HashMap<Instance, Ref>,
    natives: HashSet<String>,
    native_abi: HashMap<String, Vec<u32>>,
    thunks: HashSet<String>,
    seen: HashSet<String>,
    queue: VecDeque<(String, rustc_public::mir::Body, bool, bool, Option<Ty>)>,
    tailed: HashSet<Ty>,
    facts: HashMap<(String, usize), (Option<String>, bool)>,
    any_body: Option<rustc_public::mir::Body>,
    /// Library functions that are inlined, and those that were looked at in vain.
    small: HashMap<Instance, Option<std::rc::Rc<lower::Code>>>,
    renumbers: HashMap<Ty, bool>,
    factual: HashSet<String>,
    noted: HashSet<Ty>,
    m: Module,
    /// What each closure is called. Not by what rustc prints, which is the same for all that a macro of a library wrote:
    /// every `thread_local!` has one.
    closures: HashMap<Ty, String>,
    types: HashSet<String>,
    allocs: HashMap<String, String>,
    pub traps: BTreeMap<String, usize>,
    pub external: BTreeMap<String, usize>,
}

impl G {
    /// Closure type names contain line numbers; replace them with stable definition paths.
    pub fn note_closure(&mut self, t: Ty) {
        let mut seen = std::mem::take(&mut self.noted);
        self.note(t, &mut seen);
        self.noted = seen
    }
    fn note(&mut self, t: Ty, seen: &mut HashSet<Ty>) {
        let t = names::real(t);
        if !seen.insert(t) {
            return;
        }
        let TyKind::RigidTy(r) = t.kind() else { return };
        match r {
            RigidTy::Closure(d, a) => {
                self.note_args(&a, seen);
                let key = names::closure_key(t);
                if self.closures.contains_key(&key) {
                    return;
                }
                self.closures.insert(key, format!("{{{}}}", d.name()));
                // A closure of the user crate that captures something else is another closure: values
                // made before a patch then keep the code that understands them.
                if own::has(d.def_id()) {
                    let h = self.layout_hash(t, &mut HashSet::default());
                    self.closures.insert(key, format!("{{{}#{h:x}}}", d.name()));
                }
            }
            RigidTy::Coroutine(d, a) => {
                self.note_args(&a, seen);
                let key = names::closure_key(t);
                if self.closures.contains_key(&key) {
                    return;
                }
                self.closures.insert(key, format!("{{{}}}", d.name()));
                // A suspended coroutine resumes by state number, which only means something to the
                // code it was made by, so any edit of its body makes it another coroutine.
                if own::has(d.def_id()) {
                    let text = rustc_middle::ty::tls::with(|tcx| {
                        let d = rustc_public::rustc_internal::internal(tcx, d.def_id());
                        // Metadata has the code of a member, but not where its body is.
                        let Some(d) = d.as_local() else {
                            return format!("{:x}", bodies::mir_hash(tcx, d));
                        };
                        tcx.sess
                            .source_map()
                            .span_to_snippet(tcx.hir_span_with_body(tcx.local_def_id_to_hir_id(d)))
                            .unwrap_or_default()
                    });
                    let mut h = fnv(
                        self.layout_hash(t, &mut HashSet::default()),
                        text.as_bytes(),
                    );
                    // Nor may it go on with another version of what it waits for.
                    for held in names::held(t) {
                        self.note(held, seen);
                        h = fnv(h, self.name(held).as_bytes())
                    }
                    self.closures.insert(key, format!("{{{}#{h:x}}}", d.name()));
                }
            }
            RigidTy::Adt(d, a) => {
                self.note_args(&a, seen);
                if own::has(d.def_id()) {
                    if tail::enabled() {
                        if tail::of(t).is_some() {
                            self.tailed.insert(t);
                        }
                        for v in d.variants() {
                            for f in v.fields() {
                                self.note(f.ty_with_args(&a), seen)
                            }
                        }
                    }
                    let n = self.name(t);
                    if self.types.insert(n.clone()) {
                        let h = self.layout_hash(t, &mut HashSet::default());
                        self.m.types.push((n, h))
                    }
                }
            }
            RigidTy::FnDef(_, a) => self.note_args(&a, seen),
            RigidTy::Ref(_, t, _)
            | RigidTy::RawPtr(t, _)
            | RigidTy::Array(t, _)
            | RigidTy::Slice(t) => self.note(t, seen),
            RigidTy::Tuple(ts) => ts.into_iter().for_each(|t| self.note(t, seen)),
            _ => {}
        }
    }
    fn note_args(&mut self, a: &GenericArgs, seen: &mut HashSet<Ty>) {
        for a in &a.0 {
            if let GenericArgKind::Type(t) = a {
                self.note(*t, seen)
            }
        }
    }
    /// Puts these names into `s`, which is made of the types `ts`.
    pub fn norm(&self, s: String, ts: &[Ty]) -> String {
        if !s.contains('{') {
            return s;
        }
        let found: Vec<_> = ts.iter().map(|t| names::closures_in(*t)).collect();
        let (mut out, mut rest) = (String::new(), s.as_str());
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            // Not up to the next `}`: the path of a closure in another crate can have some of its own.
            let closure = found.iter().flat_map(|f| f.iter()).find(|c| rest.starts_with(&*c.0));
            if let Some((n, x)) = closure.and_then(|c| Some((c.0.len(), self.closures.get(&c.1)?))) {
                out.push_str(x);
                rest = &rest[n..]
            } else {
                out.push('{');
                rest = &rest[1..]
            }
        }
        out + rest
    }
    /// The name of a type whose closures were noted.
    fn name(&self, t: Ty) -> String {
        let t = names::real(t);
        self.norm(t.to_string(), &[t]) + &names::suffix(&[t])
    }
    pub fn sym(&mut self, i: Instance) -> String {
        for a in &i.args().0 {
            if let GenericArgKind::Type(t) = a {
                self.note_closure(*t)
            }
        }
        let types: Vec<Ty> = i.args().0.iter().filter_map(|a| a.ty().copied()).collect();
        let n = self.norm(i.name(), &types)
            + &names::suffix_of(i.def.def_id())
            + &names::suffix(&types);
        let n = match i.ty().kind() {
            TyKind::RigidTy(RigidTy::Closure(d, _)) if own::has(d.def_id()) => {
                self.note_closure(i.ty());
                format!("{n} of {}", self.name(i.ty()))
            }
            TyKind::RigidTy(RigidTy::Coroutine(d, _)) if own::has(d.def_id()) => {
                self.note_closure(i.ty());
                format!("{n} of {}", self.name(i.ty()))
            }
            // Running code may still call the version with the old signature, so that is another function.
            k @ TyKind::RigidTy(RigidTy::FnDef(d, _)) if own::has(d.def_id()) => {
                let sig = k.fn_sig().unwrap().skip_binder();
                for t in &sig.inputs_and_output {
                    self.note_closure(*t)
                }
                let types = sig
                    .inputs_and_output
                    .iter()
                    .map(|t| names::real(*t).to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "{n} : {}{}",
                    self.norm(types, &sig.inputs_and_output),
                    names::suffix(&sig.inputs_and_output)
                )
            }
            _ => n,
        };
        if i.kind == InstanceKind::Shim && !n.contains("drop_") {
            n + shim_suffix(i)
        } else {
            n
        }
    }
    /// The compiled function a call goes to, if there is one.
    pub fn elsewhere(&mut self, i: Instance) -> Result<Option<Ref>, String> {
        if let Some(r) = self.resolved.get(&i) {
            return Ok(Some(r.clone()).filter(|r| matches!(r, Ref::Native(_))));
        }
        // The VM catches panics with the stable `catch_unwind`, which has done the work of these two already.
        if !own::has(i.def.def_id()) {
            match i.name().rsplit("::").next() {
                Some("cleanup") if i.name() == "std::panicking::catch_unwind::cleanup" => {
                    let r = Ref::Native("vm:caught_panic".into());
                    self.resolved.insert(i, r.clone());
                    return Ok(Some(r));
                }
                // It would take the VM's pointer for a raw exception.
                Some("__rust_panic_cleanup") => {
                    return Err("std catches panics in a way this driver does not know".into());
                }
                _ => {}
            }
        }
        // The table lists no closure and no instance of a generic function (see `bindgen`), and asking rustc for the
        // symbol of one makes it read every library's exports.
        let generic = i
            .args()
            .0
            .iter()
            .any(|a| !matches!(a, GenericArgKind::Lifetime(_)));
        if !generic
            && !matches!(
                i.kind,
                InstanceKind::Intrinsic | InstanceKind::Virtual { .. }
            )
        {
            let m = i.mangled_name();
            if self.natives.contains(&m) {
                self.resolved.insert(i, Ref::Native(m.clone()));
                return Ok(Some(Ref::Native(m)));
            }
        }
        if i.is_foreign_item() && i.mangled_name().starts_with("llvm.") {
            return Err(format!("processor instruction `{}`", i.mangled_name()));
        }
        // C functions are found by the dynamic linker when the program loads.
        if i.is_foreign_item() && !i.mangled_name().contains("__rust") {
            return Ok(Some(Ref::Native(format!("c:{}", i.mangled_name()))));
        }
        Ok(None)
    }
    /// Names the callee: a compiled symbol when one exists, otherwise interpreted MIR.
    pub fn callee(&mut self, i: Instance) -> Result<Ref, String> {
        if let Some(r) = self.resolved.get(&i) {
            return Ok(r.clone());
        }
        if let Some(r) = self.elsewhere(i)? {
            return Ok(r);
        }
        let s = self.sym(i);
        if self.seen.contains(&s) {
            return Ok(Ref::Fn(s));
        }
        self.resolved.insert(i, Ref::Fn(s.clone()));
        if self.cache.pure_instance(&i) {
            if self.cache.funcs.contains_key(&s) {
                self.seen.insert(s.clone());
                return Ok(Ref::Fn(s));
            }
            self.cache.note_fresh(&s)
        } else if self.reuse.enabled() {
            // Members are the same here as whatever is kept, see `reuse::definitions`.
            let own = i.def.krate().is_local;
            if own {
                self.own.insert(s.clone());
            }
            let made_of = if own { Some(i) } else { async_dropped(&i) };
            let code = made_of.and_then(|x| self.code_of(&x, x == i));
            if self.reuse.want(&s, key_of(&i, own), code) && made_of.is_some() == code.is_some() {
                self.seen.insert(s.clone());
                self.wanted.insert(s.clone(), Wanted::Fn(i));
                return Ok(Ref::Fn(s));
            }
            self.reuse.waiting.remove(&s);
        }
        self.lower(i, s)
    }
    /// What a function of the crate is lowered from. `itself` is false for one that rustc derives from it.
    fn code_of(&mut self, i: &Instance, itself: bool) -> Option<bodies::Code> {
        use rustc_public::rustc_internal::{internal, stable};
        let (mut code, types) = rustc_middle::ty::tls::with(|tcx| {
            let i = internal(tcx, *i);
            let (code, types) = self.bodies.get(tcx, i.def.def_id(), i.args)?;
            let types: Vec<Ty> = types.into_iter().map(|t| stable(names::erased(tcx, t))).collect();
            Some((code, types))
        })?;
        for t in &types {
            self.note_closure(*t)
        }
        code.types = bodies::mix(types.iter().map(|t| (self.name(*t), names::deep(*t))));
        code.direct &= itself && i.kind == InstanceKind::Item;
        Some(code)
    }
    /// Meets the closures and statics that kept functions refer to, as far as they can be named without knowing who
    /// uses them. Usually only the functions around them bring them in, and those may all be kept.
    fn meet(&mut self) {
        for t in rustc_middle::ty::tls::with(bodies::closures) {
            if let Some(i) = body_of(t) {
                let s = self.sym(i);
                if self.reuse.knows(&s) {
                    let _ = self.callee(i);
                }
            }
        }
        for item in rustc_public::all_local_items() {
            if let Ok(s) = StaticDef::try_from(item)
                && self.reuse.knows_static(&static_name(s))
            {
                let _ = self.own_static(s);
            }
        }
    }
    fn lower(&mut self, i: Instance, s: String) -> Result<Ref, String> {
        let body = if i.is_foreign_item() { None } else { lower::body(i) };
        let Some(body) = body else {
            *self.external.entry(s.clone()).or_default() += 1;
            self.resolved.remove(&i);
            return Err(format!("no native symbol for `{s}`"));
        };
        self.seen.insert(s.clone());
        let dropped = if i.kind == InstanceKind::Shim && s.contains("drop_") {
            i.args().0.first().and_then(|a| a.ty().copied())
        } else {
            None
        };
        self.queue.push_back((s.clone(), body, own::has(i.def.def_id()), i.requires_caller_location(), dropped));
        Ok(Ref::Fn(s))
    }
    /// Like `callee`, for a function whose address is taken and may reach compiled code.
    pub fn fn_addr(&mut self, i: Instance) -> Result<Ref, String> {
        let r = self.callee(i)?;
        if let Ref::Fn(s) = &r
            && !self.cache.thunks.contains_key(s)
            && self.thunks.insert(s.clone())
        {
            let abi = abi::describe(&i.fn_abi().map_err(|e| format!("{e:?}"))?)?;
            self.m.thunks.push(Thunk {
                func: s.clone(),
                abi,
            });
            // The function may be cached from a program that only called it. Its entry point is still new.
            if self.cache.funcs.contains_key(s) {
                self.cache.note_fresh(s)
            }
        }
        Ok(r)
    }
    pub fn global(&mut self, a: GlobalAlloc) -> Result<Ref, String> {
        self.global_of(a, None)
    }
    /// Like `global`, for memory known to hold a `t`.
    pub fn global_of(&mut self, a: GlobalAlloc, t: Option<Ty>) -> Result<Ref, String> {
        match a {
            GlobalAlloc::Function(i) => self.fn_addr(i),
            GlobalAlloc::Memory(m) => self.memory(&m, None, t),
            GlobalAlloc::Static(s) => self.static_(s),
            GlobalAlloc::VTable(t, p) => self.dyn_record(t, p),
            GlobalAlloc::TypeId { .. } => Err("TypeId constant".into()),
        }
    }
    fn static_(&mut self, s: StaticDef) -> Result<Ref, String> {
        let m = Instance::from(s).mangled_name();
        if self.natives.contains(&m) {
            return Ok(Ref::Native(m));
        }
        if !own::has(s.def_id()) {
            return Err(format!("static of another crate `{}`", s.name()));
        }
        self.own_static(s)
    }
    /// Thread-locals of compiled crates are shared with them through a generated accessor.
    pub fn thread_local(&mut self, s: StaticDef) -> Result<Ref, String> {
        let m = format!("tls:{}", Instance::from(s).mangled_name());
        if self.natives.contains(&m) {
            return Ok(Ref::Native(m));
        }
        // Only interpreted code can name this one; the VM makes a copy of it for each thread.
        if own::has(s.def_id()) {
            return self.own_static(s);
        }
        Err(format!("no accessor for thread-local `{}`", s.name()))
    }
    fn own_static(&mut self, s: StaticDef) -> Result<Ref, String> {
        let n = static_name(s);
        if self.allocs.contains_key(&n) {
            return Ok(Ref::Data(n));
        }
        self.allocs.insert(n.clone(), n.clone());
        let a = s.eval_initializer().map_err(|e| format!("{e:?}"))?;
        self.memory(&a, Some(n), Some(s.ty()))
    }
    fn memory(
        &mut self,
        a: &Allocation,
        name: Option<String>,
        t: Option<Ty>,
    ) -> Result<Ref, String> {
        let mut bytes: Vec<u8> = a.bytes.iter().map(|b| b.unwrap_or(0)).collect();
        let inner = match t {
            Some(t) => self.renumber(a, &mut bytes, t)?,
            None => HashMap::default(),
        };
        let mut relocs = vec![];
        for (o, p) in &a.provenance.ptrs {
            if let GlobalAlloc::TypeId { .. } = p.0.into() {
                continue;
            }
            let add = u64::from_le_bytes(bytes[*o..*o + 8].try_into().unwrap());
            relocs.push((
                *o as u32,
                (self.global_of(p.0.into(), inner.get(o).copied())?, add),
            ));
        }
        // Content-addressed names keep function hashes stable across edits.
        let name = name.unwrap_or_else(|| {
            format!(
                "data:{:016x}",
                fnv(
                    fnv(FNV, &bytes),
                    format!("{relocs:?}{}", a.align).as_bytes()
                )
            )
        });
        if self.seen.insert(name.clone()) {
            self.m.datas.push(Data {
                name: name.clone(),
                align: a.align as u32,
                bytes,
                relocs,
            })
        }
        Ok(Ref::Data(name))
    }
    /// Structural fingerprint of a type, following pointers, used to protect live state.
    pub fn layout_hash(&self, t: Ty, seen: &mut HashSet<Ty>) -> u64 {
        let t = names::real(t);
        let mut h = fnv(FNV, self.name(t).as_bytes());
        // Whether such a struct can still be used is decided field by field when the module is loaded.
        if tail::of(t).is_some() {
            return fnv(h, b"tail");
        }
        if !seen.insert(t) {
            return h;
        }
        if let Ok(l) = t.layout() {
            h = fnv(h, format!("{:?}", l.shape()).as_bytes())
        }
        let mut sub = vec![];
        if let TyKind::RigidTy(r) = t.kind() {
            match r {
                RigidTy::Adt(d, a) => {
                    for v in d.variants() {
                        for f in v.fields() {
                            h = fnv(h, f.name.as_bytes());
                            sub.push(f.ty_with_args(&a))
                        }
                    }
                }
                RigidTy::Tuple(ts) => sub = ts,
                RigidTy::Ref(_, t, _)
                | RigidTy::RawPtr(t, _)
                | RigidTy::Array(t, _)
                | RigidTy::Slice(t) => sub.push(t),
                RigidTy::Closure(d, a) => {
                    for n in rustc_middle::ty::tls::with(|tcx| {
                        tcx.closure_saved_names_of_captured_variables(
                            rustc_public::rustc_internal::internal(tcx, d.def_id()),
                        )
                        .iter()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                    }) {
                        h = fnv(h, n.as_bytes())
                    }
                    sub =
                        a.0.iter()
                            .filter_map(|a| a.ty().copied())
                            .filter(|t| matches!(t.kind(), TyKind::RigidTy(RigidTy::Tuple(_))))
                            .collect()
                }
                _ => {}
            }
        }
        for s in sub {
            h = fnv(h, &self.layout_hash(s, seen).to_le_bytes())
        }
        h
    }
    /// Lowers what live values of `t` need when its fields change: how to drop each one, and how to make each new one.
    fn tail_facts(&mut self, t: Ty) {
        let Some((key, whole)) = tail::of(t) else {
            return;
        };
        if !self.factual.insert(key.clone()) {
            return;
        }
        let TyKind::RigidTy(RigidTy::Adt(d, a)) = t.kind() else {
            return;
        };
        for (v, def) in d.variants().iter().enumerate() {
            let Some((key, known)) = whole.clone().part(key.clone(), Some(v)) else {
                continue;
            };
            let types: Vec<Ty> = def
                .fields()
                .iter()
                .map(|f| names::real(f.ty_with_args(&a)))
                .collect();
            for (i, f) in known.fields.iter().zip(&types) {
                let drop = Instance::resolve_drop_in_place(*f);
                let drop = if drop.is_empty_shim() {
                    None
                } else {
                    match self.callee(drop) {
                        Ok(Ref::Fn(s)) => Some(s),
                        _ => None,
                    }
                };
                let default = known.tail.slots[*i].generation > 0 && tail::default_of(*f).is_some();
                self.facts.insert((key.clone(), *i), (drop, default));
            }
            for g in 1..=known.tail.blocks.len() as u32 {
                let f = lower::tail_maker(self, &key, &known, &types, g);
                self.reuse.keys.insert(f.name.clone(), 0);
                self.m.funcs.push(f)
            }
        }
    }
    fn dyn_name(
        &mut self,
        t: Ty,
        principal: &Option<Binder<ExistentialTraitRef>>,
    ) -> (String, String) {
        self.note_closure(t);
        let ty = self.name(t);
        let trait_ = principal.as_ref().map_or("auto".to_string(), |p| {
            let p = p.clone().skip_binder();
            let types: Vec<Ty> = p.generic_args.0.iter().filter_map(|a| a.ty().copied()).collect();
            types.iter().for_each(|t| self.note_closure(*t));
            let text = format!(
                "{}{}{:?}",
                p.def_id.name(),
                names::suffix_of(p.def_id.def_id()),
                types.iter().map(|t| names::real(*t).to_string()).collect::<Vec<_>>()
            );
            self.norm(text, &types) + &names::suffix(&types)
        });
        let name = format!("{ty} as {trait_}");
        (name, trait_)
    }
    pub fn dyn_record(
        &mut self,
        t: Ty,
        principal: Option<Binder<ExistentialTraitRef>>,
    ) -> Result<Ref, String> {
        let (name, trait_) = self.dyn_name(t, &principal);
        if !self.seen.insert(format!("dyn:{name}")) {
            return Ok(Ref::Dyn(name));
        }
        if self.cache.pure(t)
            && principal.as_ref().is_none_or(|p| {
                let p = p.clone().skip_binder();
                !own::has(p.def_id.def_id())
                    && p.generic_args
                        .0
                        .iter()
                        .all(|a| a.ty().is_none_or(|t| self.cache.pure(*t)))
            })
        {
            if self.cache.dyns.contains_key(&name) {
                return Ok(Ref::Dyn(name));
            }
            self.cache.note_fresh(&name)
        } else if self.reuse.enabled() {
            let mut key = names::deep(t);
            if let Some(p) = &principal {
                for a in p
                    .clone()
                    .skip_binder()
                    .generic_args
                    .0
                    .iter()
                    .filter_map(|a| a.ty())
                {
                    key = fnv(key, &names::deep(*a).to_le_bytes())
                }
            }
            let n = reuse::dyn_key(&name);
            if self.reuse.want(&n, key, None) {
                self.wanted.insert(n, Wanted::Dyn(t, principal));
                return Ok(Ref::Dyn(name));
            }
        }
        self.lower_dyn(t, principal, name, trait_)
    }
    fn lower_dyn(
        &mut self,
        t: Ty,
        principal: Option<Binder<ExistentialTraitRef>>,
        name: String,
        trait_: String,
    ) -> Result<Ref, String> {
        let drop = Instance::resolve_drop_in_place(t);
        let drop = if drop.is_empty_shim() {
            None
        } else {
            Some(self.callee(drop)?)
        };
        let mut methods = vec![];
        if let Some(p) = principal {
            let principal_is_local = own::has(p.clone().skip_binder().def_id.def_id());
            // Bound lifetimes (`dyn for<'a> Fn(&'a T)`) must be erased before asking for the vtable.
            let tr = rustc_middle::ty::tls::with(|tcx| {
                let b = rustc_public::rustc_internal::internal(tcx, p.with_self_ty(t));
                rustc_public::rustc_internal::stable(tcx.instantiate_bound_regions_with_erased(b))
            });
            if principal_is_local {
                // Methods are called by position, so a changed method list invalidates existing objects.
                let mut h = FNV;
                for e in tr.vtable_entries() {
                    if let VtblEntry::Method(i) = e {
                        let k = i.ty().kind();
                        h = fnv(h, i.trimmed_name().rsplit("::").next().unwrap().as_bytes());
                        if let Some(s) = k.fn_sig() {
                            let s = s.skip_binder();
                            for t in &s.inputs_and_output[1..] {
                                self.note_closure(*t);
                                h = fnv(h, self.name(*t).as_bytes())
                            }
                        }
                    }
                }
                let n = format!("trait {trait_}");
                if self.types.insert(n.clone()) {
                    self.m.types.push((n, h))
                }
            }
            for e in tr.vtable_entries() {
                methods.push(match e {
                    VtblEntry::Method(i) => match self.fn_addr(i) {
                        Ok(r) => Some(r),
                        Err(e) => {
                            *self
                                .traps
                                .entry(format!("vtable of {name}: {e}"))
                                .or_default() += 1;
                            None
                        }
                    },
                    VtblEntry::TraitVPtr(r) => {
                        let p = rustc_middle::ty::tls::with(|tcx| {
                            let r = rustc_public::rustc_internal::internal(tcx, r);
                            rustc_public::rustc_internal::stable(rustc_middle::ty::Binder::dummy(
                                rustc_middle::ty::ExistentialTraitRef::erase_self_ty(tcx, r),
                            ))
                        });
                        Some(self.dyn_record(t, Some(p))?)
                    }
                    _ => None,
                });
            }
        }
        let l = t.layout().map_err(|e| format!("{e:?}"))?.shape();
        self.m.dyns.push(Dyn {
            name: name.clone(),
            trait_,
            size: l.size.bytes() as u32,
            align: l.abi_align as u32,
            drop: match drop {
                None => None,
                Some(Ref::Fn(s)) => Some(s),
                Some(r) => return Err(format!("native drop {r:?} in vtable")),
            },
            methods,
            library: false,
        });
        Ok(Ref::Dyn(name))
    }
}
/// Tells apart the functions rustc makes around one method. A `dyn FnOnce` that holds a function passed by name has two
/// of them for `call_once`: the one in its table takes the function by address, and calls the other.
fn shim_suffix(i: Instance) -> &'static str {
    use rustc_middle::ty::{InstanceKind::Shim, ShimKind};
    rustc_middle::ty::tls::with(|tcx| match rustc_public::rustc_internal::internal(tcx, i).def {
        Shim(ShimKind::VTable(_)) => "#shim of a table",
        Shim(ShimKind::Reify(..)) => "#shim of a pointer",
        _ => "#shim",
    })
}

/// What `reuse` compares about an instance besides its name. For a function of the crate that includes the
/// signature with the types behind `impl Trait`, and whether callers must tell where they are.
fn key_of(i: &Instance, own: bool) -> u64 {
    let mut h = FNV;
    let mut add = |x: u64| h = fnv(h, &x.to_le_bytes());
    for a in &i.args().0 {
        match a {
            GenericArgKind::Type(t) => add(names::deep(*t)),
            GenericArgKind::Const(c) => add(fnv(
                FNV,
                rustc_middle::ty::tls::with(|tcx| {
                    rustc_public::rustc_internal::internal(tcx, c).to_string()
                })
                .as_bytes(),
            )),
            _ => {}
        }
    }
    if own {
        let t = i.ty();
        add(names::deep(t));
        if let (TyKind::RigidTy(RigidTy::FnDef(..)), Some(s)) = (t.kind(), t.kind().fn_sig()) {
            for t in &s.skip_binder().inputs_and_output {
                add(names::deep(*t))
            }
        }
        add(rustc_middle::ty::tls::with(|tcx| {
            rustc_public::rustc_internal::internal(tcx, *i)
                .def
                .requires_caller_location(tcx)
        }) as u64)
    }
    h
}
/// The async block that this function drops, if it does that. What there is to drop is up to the code of the block.
fn async_dropped(i: &Instance) -> Option<Instance> {
    use rustc_middle::ty::{self, InstanceKind::Shim, ShimKind};
    rustc_middle::ty::tls::with(|tcx| {
        let Shim(ShimKind::DropGlue(_, Some(t))) = rustc_public::rustc_internal::internal(tcx, *i).def else {
            return None;
        };
        match t.kind() {
            ty::Coroutine(d, a) if d.is_local() => {
                Some(rustc_public::rustc_internal::stable(ty::Instance::new_raw(*d, *a)))
            }
            _ => None,
        }
    })
}
fn static_name(s: StaticDef) -> String {
    format!("static:{}{}", s.name(), names::suffix_of(s.def_id()))
}
/// The function holding the body of a closure or async block of the crate.
fn body_of(t: Ty) -> Option<Instance> {
    rustc_middle::ty::tls::with(|tcx| {
        use rustc_middle::ty;
        use rustc_public::rustc_internal::{internal, stable};
        Some(stable(match internal(tcx, t).kind() {
            ty::Closure(d, a) => ty::Instance::resolve_closure(tcx, *d, *a, a.as_closure().kind()),
            ty::Coroutine(d, a) => ty::Instance::new_raw(*d, *a),
            _ => return None,
        }))
    })
}

fn run() -> ControlFlow<()> {
    let symbols = std::fs::read_to_string(std::env::var("ABC_NATIVES").unwrap()).unwrap();
    rustc_middle::ty::tls::with(|tcx| bindgen::check(tcx, &symbols));
    if !build(std::env::var_os("ABC_NO_REUSE").is_none(), &symbols) {
        eprintln!("lowering everything");
        assert!(
            build(false, &symbols),
            "nothing was reused and something is still missing"
        )
    }
    ControlFlow::Break(())
}
/// Returns false when something taken from an earlier run does not fit after all.
fn build(reuse: bool, symbols: &str) -> bool {
    let t0 = std::time::Instant::now();
    let verbose = std::env::var("ABC_VERBOSE").is_ok();
    let mut g = G {
        cache: cache::Cache::open(),
        natives: symbols
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(String::from)
            .collect(),
        ..G::default()
    };
    let t1 = t0.elapsed();
    if g.cache.enabled() {
        let d = rustc_middle::ty::tls::with(reuse::definitions);
        if verbose {
            eprintln!("  time    definitions {:?}", t0.elapsed() - t1)
        }
        g.reuse = reuse::Reuse::open(&g.cache, d, &tail::base(), reuse);
        let t = t0.elapsed();
        g.bodies = rustc_middle::ty::tls::with(bodies::Bodies::of_crate);
        if verbose {
            eprintln!("  time    bodies {:?}", t0.elapsed() - t)
        }
    }
    if verbose {
        eprintln!(
            "  time    opening caches {:?}, reuse {}",
            t0.elapsed(),
            g.reuse.on
        )
    }
    let mut roots = vec![];
    for item in rustc_public::all_local_items() {
        if item.kind() != ItemKind::Fn
            || item.requires_monomorphization()
            || item.ty().kind().is_closure()
        {
            continue;
        }
        if let Ok(i) = Instance::try_from(item)
            && let Ok(Ref::Fn(s)) = g.callee(i)
        {
            // It may be that no function is lowered at all.
            if g.any_body.is_none() {
                g.any_body = lower::body(i)
            }
            roots.push(s)
        }
    }
    if g.reuse.on {
        g.meet()
    }
    let mut again = 0;
    loop {
        while let Some((name, body, own, asks, dropped)) = g.queue.pop_front() {
            if g.any_body.is_none() {
                g.any_body = Some(body.clone())
            }
            let f = lower::function(&mut g, name, body, own, asks, dropped);
            g.m.funcs.push(f);
        }
        // Lowering these can bring in more functions, and those more structs.
        let more: Vec<Ty> = g.tailed.drain().collect();
        if !more.is_empty() {
            for t in more {
                g.tail_facts(t)
            }
            continue;
        }
        if !g.queue.is_empty() {
            continue;
        }
        let allocs = &g.allocs;
        let spoiled = g.reuse.spoiled(&g.bodies, |s| allocs.contains_key(s));
        if spoiled.is_empty() {
            break;
        }
        again += spoiled.len();
        for n in spoiled {
            match g.wanted.remove(&n) {
                Some(Wanted::Fn(i)) => {
                    let _ = g.lower(i, n);
                }
                Some(Wanted::Dyn(t, p)) => {
                    let (name, trait_) = g.dyn_name(t, &p);
                    let _ = g.lower_dyn(t, p, name, trait_);
                }
                None => {}
            }
        }
    }
    let t2 = t0.elapsed();
    for f in &mut g.m.funcs {
        f.library = g.cache.is_pure(&f.name)
    }
    for d in &mut g.m.dyns {
        d.library = g.cache.is_pure(&d.name)
    }
    g.cache.save(&g.m);
    // A type only kept functions mention was not looked at in this run, so what was found out about it then still counts.
    let mut tails = tail::finish(&g.facts);
    let mut types = std::mem::take(&mut g.m.types);
    if g.reuse.on {
        for (n, h) in &g.reuse.m.types {
            if !g.types.contains(n) {
                types.push((n.clone(), *h))
            }
        }
        for (n, t) in &g.reuse.m.tails {
            if !g.factual.contains(n) {
                match tails.iter_mut().find(|x| x.0 == *n) {
                    Some(x) => x.1 = t.clone(),
                    None => tails.push((n.clone(), t.clone())),
                }
            }
        }
    }
    // Removing a field later takes the function that drops it. One removed before may name a function that only the
    // running program still has.
    let live = |t: &Tail| {
        t.slots
            .iter()
            .filter(|s| s.removed == 0)
            .filter_map(|s| s.drop.clone())
            .collect::<Vec<_>>()
    };
    let here: HashSet<&String> = g.m.funcs.iter().map(|f| &f.name).collect();
    let slots: Vec<String> = tails
        .iter()
        .flat_map(|(_, t)| {
            live(t).into_iter().chain(
                t.variants
                    .iter()
                    .filter(|v| !v.gone)
                    .flat_map(|v| live(&v.body)),
            )
        })
        .filter(|s| here.contains(s) || g.cache.funcs.contains_key(s) || g.reuse.knows(s))
        .collect();
    let makers: Vec<String> =
        g.m.funcs
            .iter()
            .map(|f| &f.name)
            .filter(|n| n.starts_with("tail "))
            .chain(g.reuse.makers())
            .cloned()
            .collect();
    let out = match reuse::assemble(
        &g.m,
        &g.cache,
        &g.reuse,
        roots
            .iter()
            .chain(&slots)
            .chain(&makers)
            .map(|s| (0, s))
            .collect(),
        types,
        tails,
    ) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("not reusable: {e}");
            return false;
        }
    };
    g.reuse.save(&out, &g.cache);
    let t3 = t0.elapsed();
    let mut bytes = vec![];
    out.write(&mut bytes);
    let bytes = seal(libraries(symbols), &bytes);
    std::fs::write(std::env::var("ABC_OUT").unwrap(), &bytes).unwrap();
    tail::save(&out.tails);
    if verbose {
        eprintln!(
            "  time    lowering {:?} (own functions: {} of {}, kept ones lowered again: {again}), cache {:?}, writing {:?}",
            t2,
            g.m.funcs.iter().filter(|f| g.own.contains(&f.name)).count(),
            g.own.len(),
            t3 - t2,
            t0.elapsed() - t3
        );
        for (k, n) in &g.external {
            eprintln!("  unbound {n:3} {k}")
        }
        for (k, n) in &g.traps {
            if !k.starts_with("no native") {
                eprintln!("  trap    {n:3} {k}")
            }
        }
    }
    eprintln!(
        "lowered {} functions, {} cached, {} kept, {} instructions, {} KB in {:.0} ms",
        g.m.funcs.len(),
        out.cached,
        out.kept,
        out.funcs.iter().map(|f| f.ins.len()).sum::<usize>(),
        bytes.len() / 1024,
        t0.elapsed().as_secs_f64() * 1e3
    );
    true
}
struct Driver(bool);
impl rustc_driver::Callbacks for Driver {
    fn config(&mut self, c: &mut rustc_interface::interface::Config) {
        if tail::enabled() {
            c.override_queries = Some(|_, p| tail::install(p))
        }
    }
    fn after_analysis<'tcx>(
        &mut self,
        _: &rustc_interface::interface::Compiler,
        tcx: rustc_middle::ty::TyCtxt<'tcx>,
    ) -> rustc_driver::Compilation {
        self.0 = rustc_public::rustc_internal::run(tcx, || {
            let _ = run();
        })
        .is_ok();
        rustc_driver::Compilation::Stop
    }
}
/// rustc reports a constant that builds a struct with fields elsewhere by panicking, so that counts as failing too.
fn compile(args: &[String]) -> bool {
    let mut d = Driver(false);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rustc_driver::catch_fatal_errors(|| rustc_driver::compiler_entrypoint(args, &mut d)).is_ok()
    }));
    r.unwrap_or(false) && d.0
}
fn main() {
    // Lets a stable compiler accept the `-Z` flags below. Only this process is affected, not the libraries.
    // SAFETY: no other thread exists yet.
    unsafe { std::env::set_var("RUSTC_BOOTSTRAP", "1") };
    let mut args: Vec<String> = std::env::args().collect();
    // More than four help little. What this crate adds to rustc runs on one thread.
    if !args.iter().any(|a| a.starts_with("-Zthreads")) {
        args.push("-Zthreads=4".into())
    }
    if let Ok(out) = std::env::var("ABC_BINDGEN") {
        let crates: Vec<String> = std::env::var("ABC_CRATES")
            .unwrap_or_default()
            .split_whitespace()
            .map(String::from)
            .collect();
        match rustc_public::run_with_tcx!(&args, move |tcx| bindgen::run(tcx, &out, &crates)) {
            Err(rustc_public::CompilerError::Interrupted(())) => return,
            _ => std::process::exit(1),
        }
    }
    if let Ok(file) = std::env::var("ABC_METADATA") {
        args.extend(own::metadata_arguments(&file));
        struct Plain;
        impl rustc_driver::Callbacks for Plain {}
        let done = rustc_driver::catch_fatal_errors(|| rustc_driver::compiler_entrypoint(&args, &mut Plain));
        std::process::exit(done.is_err() as i32)
    }
    // An optimised build would inline functions of the crate too, and edits of those would not reach a running loop.
    // `lower::code` inlines library functions instead.
    args.push("-Zinline-mir=no".into());
    if compile(&args) {
        return;
    }
    // A constant cannot build a struct whose fields are partly elsewhere, so then every struct gets a plain
    // layout again. The loader will ask for a restart. Ordinary mistakes are reported a second time, without this.
    if std::env::var_os("ABC_PATCH").is_some() && tail::extended() {
        eprintln!("building again without the layouts of the running program");
        let s = std::process::Command::new(std::env::current_exe().unwrap())
            .args(&args[1..])
            .env_remove("ABC_PATCH")
            .status()
            .unwrap();
        std::process::exit(s.code().unwrap_or(1))
    }
    std::process::exit(1)
}
