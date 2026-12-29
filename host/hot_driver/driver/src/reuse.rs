//! Keeps between runs what was lowered for the user crate: its own functions, and the library functions that are
//! specialised for its types.
//!
//! `Vec<Tab>::push` cannot be kept like a pure function (see `cache`), because it depends on the crate. But
//! it only depends on part of it, and most edits only change function bodies. It is used again when
//! - `definitions` is the same: every type, trait, impl and constant of the crate;
//! - the types it is specialised for are the same all the way down, see `names::deep`;
//! - the recorded layouts it was built for are the ones of this build, see `tail`;
//! - every function of the crate it can reach still exists with the same signature. A signature shows the type
//!   behind `impl Trait`, the one thing a body edit can change for others.
//!
//! A function of the crate itself also needs the same code, see `bodies`. New code alone is no reason to lower
//! those that call it: they only have its name.
//!
//! Most functions of the crate are met in every run, whoever calls them. One that is generic may only be reached
//! through kept functions, and its name alone does not say how to get at it. When its code has changed, the kept
//! functions that lead to it are lowered again, from the nearest one this run has met. That one meets the next.
use bc::{HashMap, HashSet, *};
use crate::bodies::{Bodies, Code};
use rustc_hir::def::DefKind;
use rustc_middle::ty::TyCtxt;

/// So many functions are rather lowered again in each run than writing all that is kept. That takes as long as
/// lowering some hundreds.
const SPARE: usize = 64;

#[derive(Default)]
struct Node {
    key: u64,
    /// For a function of the crate.
    code: Option<Code>,
    always: bool,
    nodes: Vec<u32>,
    outside: Vec<u32>,
}
#[derive(Default)]
pub struct Reuse {
    path: Option<String>,
    stamp: (u64, u64),
    pub on: bool,
    /// Every layout is the one the definitions alone give, with nothing left from earlier patches.
    plain: bool,
    pub m: Module,
    funcs: HashMap<String, u32>,
    datas: HashMap<String, u32>,
    dyns: HashMap<String, u32>,
    thunks: HashMap<String, u32>,
    names: Vec<String>,
    nodes: Vec<Node>,
    /// Functions and statics of the crate that nodes refer to. `None` is something this build cannot have.
    outside: Vec<(String, Option<u64>)>,
    /// The key of each function (or `dyn:` table) this run has met, and which of them it wants to take from here.
    pub keys: HashMap<String, u64>,
    /// The same for the code of the crate's functions.
    codes: HashMap<String, Code>,
    pub waiting: HashSet<String>,
    /// Kept items that no longer fit this build.
    bad: HashSet<String>,
}
pub fn dyn_key(n: &str) -> String {
    format!("dyn:{n}")
}
fn name_of(r: &Ref) -> Option<(u8, &String)> {
    match r {
        Ref::Fn(s) => Some((0, s)),
        Ref::Data(s) => Some((1, s)),
        Ref::Dyn(s) => Some((2, s)),
        _ => None,
    }
}
fn refs_of_dyn(d: &Dyn) -> impl Iterator<Item = (u8, &String)> {
    d.methods
        .iter()
        .flatten()
        .filter_map(name_of)
        .chain(d.drop.iter().map(|s| (0, s)))
}
fn refs_of_data(d: &Data) -> impl Iterator<Item = (u8, &String)> {
    d.relocs.iter().filter_map(|r| name_of(&r.1.0))
}

impl Reuse {
    /// `base` is the layout record this build follows.
    pub fn open(
        cache: &crate::cache::Cache,
        definitions: u64,
        base: &HashMap<String, Tail>,
        on: bool,
    ) -> Reuse {
        let Some(path) = cache.path.as_ref().map(|p| format!("{p}.types")) else {
            return Reuse::default();
        };
        let mut r = Reuse {
            path: Some(path.clone()),
            stamp: (cache.key, fnv(definitions, &[crate::tail::enabled() as u8])),
            plain: base.is_empty(),
            ..Reuse::default()
        };
        if !on {
            return r;
        }
        let Ok(b) = std::fs::read(&path) else {
            return r;
        };
        let mut i = &b[..];
        if i.len() < 20 || <(u64, u64)>::r(&mut i) != r.stamp {
            return r;
        }
        let plain = u32::r(&mut i) != 0;
        let m = Module::r(&mut i);
        let keys: HashMap<String, u64> = Vec::<(String, u64)>::r(&mut i).into_iter().collect();
        let codes: HashMap<String, Code> = Vec::<(String, Code)>::r(&mut i).into_iter().collect();
        if base.is_empty() {
            if !plain {
                return r;
            }
        } else if m.tails.iter().any(|(n, t)| base.get(n) != Some(t)) {
            return r;
        }
        r.on = true;
        r.plain |= plain && base.len() == m.tails.len();
        let index = |n: usize, i: usize| (n + i) as u32;
        let (nf, nd) = (m.funcs.len(), m.datas.len());
        for (i, f) in m.funcs.iter().enumerate() {
            r.funcs.insert(f.name.clone(), index(0, i));
            r.names.push(f.name.clone())
        }
        for (i, d) in m.datas.iter().enumerate() {
            r.datas.insert(d.name.clone(), index(nf, i));
            r.names.push(d.name.clone())
        }
        for (i, d) in m.dyns.iter().enumerate() {
            r.dyns.insert(d.name.clone(), index(nf + nd, i));
            r.names.push(dyn_key(&d.name))
        }
        for (i, t) in m.thunks.iter().enumerate() {
            r.thunks.insert(t.func.clone(), i as u32);
        }
        let mut seen: HashMap<(u8, String), u32> = HashMap::default();
        let mut node = |r: &mut Reuse,
                        name: &str,
                        always: bool,
                        refs: &mut dyn Iterator<Item = (u8, &String)>| {
            let mut n = Node {
                key: keys.get(name).copied().unwrap_or(0),
                code: codes.get(name).copied(),
                always,
                ..Node::default()
            };
            for (k, s) in refs {
                if match k {
                    0 => cache.funcs.contains_key(s),
                    1 => cache.datas.contains_key(s),
                    _ => cache.dyns.contains_key(s),
                } {
                    continue;
                }
                if let Some(i) = match k {
                    0 => &r.funcs,
                    1 => &r.datas,
                    _ => &r.dyns,
                }
                .get(s)
                {
                    n.nodes.push(*i);
                    continue;
                }
                let i = *seen.entry((k, s.clone())).or_insert_with(|| {
                    r.outside.push((
                        s.clone(),
                        match k {
                            0 => keys.get(s).copied(),
                            1 if s.starts_with("static:") => Some(0),
                            _ => None,
                        },
                    ));
                    r.outside.len() as u32 - 1
                });
                n.outside.push(i);
            }
            r.nodes.push(n)
        };
        for f in &m.funcs {
            node(
                &mut r,
                &f.name,
                false,
                &mut f.refs.iter().filter_map(name_of),
            )
        }
        for d in &m.datas {
            node(&mut r, &d.name, true, &mut refs_of_data(d))
        }
        for d in &m.dyns {
            node(&mut r, &dyn_key(&d.name), false, &mut refs_of_dyn(d))
        }
        r.m = m;
        r
    }
    /// Whether the kept version of an item is the one this run has.
    fn same(&self, name: &str, key: &str, list: &HashMap<String, u32>) -> bool {
        list.get(name).is_some_and(|i| {
            let n = &self.nodes[*i as usize];
            self.keys.get(key).is_none_or(|k| *k == n.key) && self.same_code(key, n)
        })
    }
    /// Whether this run has the function with the code it was lowered from, or has not met it.
    fn same_code(&self, name: &str, n: &Node) -> bool {
        self.codes.get(name).is_none_or(|c| {
            n.code
                .is_some_and(|k| (k.item, k.code, k.types) == (c.item, c.code, c.types))
        })
    }
    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }
    /// Notes that this run needs `name`. True when it may come from here, until `spoiled` says otherwise. `code` is for
    /// a function of the crate.
    pub fn want(&mut self, name: &str, key: u64, code: Option<Code>) -> bool {
        self.keys.insert(name.to_owned(), key);
        if let Some(c) = code {
            self.codes.insert(name.to_owned(), c);
        }
        if !self.on {
            return false;
        }
        let i = match name.strip_prefix("dyn:") {
            Some(d) => self.dyns.get(d),
            None => self.funcs.get(name),
        };
        let ok = i.is_some_and(|i| {
            let n = &self.nodes[*i as usize];
            n.key == key && self.same_code(name, n)
        });
        if ok {
            self.waiting.insert(name.to_owned());
        }
        ok
    }
    /// Takes out everything waiting that leads to something this build does not have in the same form, unless there is
    /// something else waiting on the way.
    pub fn spoiled(&mut self, bodies: &Bodies, has_static: impl Fn(&str) -> bool) -> Vec<String> {
        if !self.on {
            return vec![];
        }
        let gone: Vec<bool> = self
            .outside
            .iter()
            .map(|(n, k)| match k {
                None => true,
                Some(_) if n.starts_with("static:") => !has_static(n),
                Some(k) => self.keys.get(n) != Some(k),
            })
            .collect();
        // 1: used as it is. 2: this run has another version. 3: this run lowered one that is called the same way.
        let state: Vec<u8> = self
            .nodes
            .iter()
            .zip(&self.names)
            .map(|(n, name)| {
                if n.always {
                    1
                } else {
                    match self.keys.get(name) {
                        // It would have been met, or it is to be found.
                        None if n.code.is_some_and(|c| c.direct || !bodies.has(&c)) => 2,
                        None => 1,
                        Some(k) if *k != n.key => 2,
                        Some(_) if self.waiting.contains(name) => 1,
                        Some(_) => 3,
                    }
                }
            })
            .collect();
        let mut back: Vec<Vec<u32>> = vec![vec![]; self.nodes.len()];
        let mut bad = vec![false; self.nodes.len()];
        let mut todo = vec![];
        for (i, n) in self.nodes.iter().enumerate() {
            if state[i] != 1 {
                continue;
            }
            for m in &n.nodes {
                back[*m as usize].push(i as u32)
            }
            if n.outside.iter().any(|o| gone[*o as usize])
                || n.nodes.iter().any(|m| state[*m as usize] == 2)
            {
                bad[i] = true;
                todo.push(i)
            }
        }
        while let Some(i) = todo.pop() {
            // Those that lead to it only have its name, which stays right.
            if self.waiting.contains(&self.names[i]) {
                continue;
            }
            for b in &back[i] {
                if !std::mem::replace(&mut bad[*b as usize], true) {
                    todo.push(*b as usize)
                }
            }
        }
        let mut out: Vec<String> = bad
            .iter()
            .zip(&self.names)
            .filter(|(b, n)| **b && self.waiting.contains(*n))
            .map(|(_, n)| n.clone())
            .collect();
        out.sort();
        self.bad = bad
            .iter()
            .zip(&self.names)
            .filter(|b| *b.0)
            .map(|b| b.1.clone())
            .collect();
        for n in &out {
            self.waiting.remove(n);
        }
        out
    }
    pub fn func(&self, n: &str) -> Option<&Func> {
        if self.bad.contains(n) {
            return None;
        }
        self.funcs.get(n).map(|i| &self.m.funcs[*i as usize])
    }
    pub fn data(&self, n: &str) -> Option<&Data> {
        self.datas
            .get(n)
            .map(|i| &self.m.datas[*i as usize - self.m.funcs.len()])
    }
    pub fn dyn_(&self, n: &str) -> Option<&Dyn> {
        if self.bad.contains(&dyn_key(n)) {
            return None;
        }
        self.dyns
            .get(n)
            .map(|i| &self.m.dyns[*i as usize - self.m.funcs.len() - self.m.datas.len()])
    }
    /// Whether a function was kept, even if it no longer fits. Then `func` does not find it, and everything is lowered.
    pub fn knows(&self, n: &str) -> bool {
        self.funcs.contains_key(n)
    }
    /// Whether a kept function may refer to this static of the crate.
    pub fn knows_static(&self, n: &str) -> bool {
        self.outside.iter().any(|(s, _)| s == n)
    }
    pub fn makers(&self) -> impl Iterator<Item = &String> {
        self.m
            .funcs
            .iter()
            .map(|f| &f.name)
            .filter(|n| n.starts_with("tail "))
    }
    /// The entry point of a function, unless this run has another version of the function.
    pub fn thunk(&self, n: &str) -> Option<&Thunk> {
        self.thunks.get(n).map(|i| &self.m.thunks[*i as usize])
    }
    /// How much of the finished build could not be taken from here.
    fn missing(&self, out: &Built, cache: &crate::cache::Cache) -> usize {
        let funcs = out.funcs.iter().filter(|f| {
            !cache.funcs.contains_key(&f.name) && !self.same(&f.name, &f.name, &self.funcs)
        });
        let dyns = out.dyns.iter().filter(|d| {
            !cache.dyns.contains_key(&d.name) && !self.same(&d.name, &dyn_key(&d.name), &self.dyns)
        });
        let thunks = out
            .thunks
            .iter()
            .filter(|t| !cache.thunks.contains_key(&t.func) && !self.thunks.contains_key(&t.func));
        self.bad.len()
            + out.types.len().abs_diff(self.m.types.len())
            + funcs.count()
            + dyns.count()
            + thunks.count()
    }
    /// Keeps what the finished build has beyond the pure items.
    pub fn save(&self, out: &Built, cache: &crate::cache::Cache) {
        let Some(path) = &self.path else { return };
        // Most edits leave little new to keep. A layout has to be, or the next fresh build could use nothing.
        if self.on && out.tails.len() == self.m.tails.len() && self.missing(out, cache) <= SPARE {
            return;
        }
        let mut b = vec![];
        self.stamp.w(&mut b);
        (self.plain as u32).w(&mut b);
        fn list<T: Ser>(b: &mut Vec<u8>, x: Vec<&T>) {
            (x.len() as u32).w(b);
            for x in x {
                x.w(b)
            }
        }
        let funcs: Vec<&Func> = out
            .funcs
            .iter()
            .copied()
            .filter(|f| !cache.funcs.contains_key(&f.name))
            .collect();
        let dyns: Vec<&Dyn> = out
            .dyns
            .iter()
            .copied()
            .filter(|d| !cache.dyns.contains_key(&d.name))
            .collect();
        let by_name: HashMap<&String, &Data> = out.datas.iter().map(|d| (&d.name, *d)).collect();
        let mut datas: Vec<&Data> = vec![];
        let mut have: HashSet<&String> = HashSet::default();
        let mut todo: Vec<&String> = funcs
            .iter()
            .flat_map(|f| f.refs.iter().filter_map(name_of))
            .chain(dyns.iter().flat_map(|d| refs_of_dyn(d)))
            .filter(|r| r.0 == 1)
            .map(|r| r.1)
            .collect();
        while let Some(n) = todo.pop() {
            if n.starts_with("static:") || cache.datas.contains_key(n) || !have.insert(n) {
                continue;
            }
            let d = by_name[n];
            datas.push(d);
            todo.extend(refs_of_data(d).filter(|r| r.0 == 1).map(|r| r.1))
        }
        list(&mut b, funcs);
        list(&mut b, datas);
        list(&mut b, dyns);
        list(
            &mut b,
            out.thunks
                .iter()
                .copied()
                .filter(|t| !cache.thunks.contains_key(&t.func))
                .collect(),
        );
        out.types.w(&mut b);
        out.tails.w(&mut b);
        // Kept items this run never met still have the key they came with.
        let mut keys = self.keys.clone();
        for (n, k) in self
            .nodes
            .iter()
            .zip(&self.names)
            .filter(|(n, _)| !n.always)
            .map(|(n, s)| (s, n.key))
            .chain(self.outside.iter().filter_map(|(n, k)| k.map(|k| (n, k))))
        {
            keys.entry(n.clone()).or_insert(k);
        }
        keys.into_iter().collect::<Vec<_>>().w(&mut b);
        let codes: Vec<(String, Code)> = out
            .funcs
            .iter()
            .filter_map(|f| {
                let kept = || self.nodes[*self.funcs.get(&f.name)? as usize].code;
                Some((f.name.clone(), self.codes.get(&f.name).copied().or_else(kept)?))
            })
            .collect();
        codes.w(&mut b);
        let tmp = format!("{path}.{}", std::process::id());
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}
/// A whole program, partly borrowed from the caches. Written in the format of `Module`.
#[derive(Default)]
pub struct Built<'a> {
    pub funcs: Vec<&'a Func>,
    pub datas: Vec<&'a Data>,
    pub dyns: Vec<&'a Dyn>,
    pub thunks: Vec<&'a Thunk>,
    pub types: Vec<(String, u64)>,
    pub tails: Vec<(String, Tail)>,
    pub cached: usize,
    pub kept: usize,
}
impl Built<'_> {
    pub fn write(&self, o: &mut Vec<u8>) {
        fn list<T: Ser>(o: &mut Vec<u8>, x: &[&T]) {
            (x.len() as u32).w(o);
            for x in x {
                x.w(o)
            }
        }
        list(o, &self.funcs);
        list(o, &self.datas);
        list(o, &self.dyns);
        list(o, &self.thunks);
        self.types.w(o);
        self.tails.w(o)
    }
}
/// Gathers all that `roots` lead to, from this run's module first and then from the caches. `Err` names what is nowhere.
pub fn assemble<'a>(
    m: &'a Module,
    cache: &'a crate::cache::Cache,
    reuse: &'a Reuse,
    roots: Vec<(u8, &'a String)>,
    types: Vec<(String, u64)>,
    tails: Vec<(String, Tail)>,
) -> Result<Built<'a>, String> {
    let funcs: HashMap<&String, &Func> = m.funcs.iter().map(|x| (&x.name, x)).collect();
    let datas: HashMap<&String, &Data> = m.datas.iter().map(|x| (&x.name, x)).collect();
    let dyns: HashMap<&String, &Dyn> = m.dyns.iter().map(|x| (&x.name, x)).collect();
    let thunks: HashMap<&String, &Thunk> = m.thunks.iter().map(|x| (&x.func, x)).collect();
    let mut out = Built {
        types,
        tails,
        ..Built::default()
    };
    let mut have: HashSet<(u8, &String)> = HashSet::default();
    let mut todo = roots;
    while let Some((k, n)) = todo.pop() {
        if !have.insert((k, n)) {
            continue;
        }
        let lost = || format!("`{n}` is neither lowered nor kept");
        match k {
            0 => {
                let f = match funcs.get(n) {
                    Some(f) => *f,
                    None => match cache.funcs.get(n) {
                        Some(f) => {
                            out.cached += 1;
                            f
                        }
                        None => {
                            out.kept += 1;
                            reuse.func(n).ok_or_else(lost)?
                        }
                    },
                };
                out.funcs.push(f);
                todo.extend(f.refs.iter().filter_map(name_of));
                out.thunks.extend(
                    thunks
                        .get(n)
                        .copied()
                        .or_else(|| cache.thunks.get(n))
                        .or_else(|| reuse.thunk(n)),
                )
            }
            1 => {
                let d = datas
                    .get(n)
                    .copied()
                    .or_else(|| cache.datas.get(n))
                    .or_else(|| reuse.data(n))
                    .ok_or_else(lost)?;
                out.datas.push(d);
                todo.extend(refs_of_data(d))
            }
            _ => {
                let d = dyns
                    .get(n)
                    .copied()
                    .or_else(|| cache.dyns.get(n))
                    .or_else(|| reuse.dyn_(n))
                    .ok_or_else(lost)?;
                out.dyns.push(d);
                todo.extend(refs_of_dyn(d))
            }
        }
    }
    Ok(out)
}
/// Whether a nested constant is part of the body of a function, so that `bodies` has it.
fn in_function(tcx: TyCtxt<'_>, mut d: rustc_hir::def_id::DefId) -> bool {
    while matches!(tcx.def_kind(d), DefKind::AnonConst | DefKind::Closure) {
        d = tcx.parent(d)
    }
    matches!(tcx.def_kind(d), DefKind::Fn | DefKind::AssocFn) && !tcx.is_const_fn(d)
}
/// One number for everything in the crate that can matter to a library function, except what `Reuse` tracks by
/// name. Source positions are left out, so moving code changes nothing, and so is the order of items. Members of the
/// workspace count with all they are.
pub fn definitions(tcx: TyCtxt<'_>) -> u64 {
    use rustc_data_structures::{
        fingerprint::Fingerprint,
        stable_hash::{StableHash, StableHasher},
    };
    let mut sum = crate::own::members(tcx);
    tcx.with_stable_hashing_context(|mut cx| {
        cx.while_hashing_spans(false, |cx| {
            for id in tcx.iter_local_def_id() {
                let d = id.to_def_id();
                let kind = tcx.def_kind(d);
                let mut h = StableHasher::new();
                macro_rules! add { ($($e:expr),*) => {{ $( $e.stable_hash(cx, &mut h); )* }} }
                // What a constant computes, as code. Names of other constants in it are covered by their own entry.
                macro_rules! body {
                    () => {
                        if tcx.mir_keys(()).contains(&id) {
                            add!(tcx.mir_for_ctfe(d), tcx.promoted_mir(d))
                        }
                    };
                }
                match kind {
                    DefKind::Struct | DefKind::Enum | DefKind::Union => {
                        let a = tcx.adt_def(d);
                        add!(a, tcx.generics_of(d), tcx.clauses_of(d));
                        for f in a.all_fields() {
                            add!(tcx.type_of(f.did))
                        }
                        if a.is_enum() {
                            for (_, x) in a.discriminants(tcx) {
                                add!(x.val)
                            }
                        }
                    }
                    DefKind::Trait => add!(
                        tcx.trait_def(d),
                        tcx.generics_of(d),
                        tcx.clauses_of(d),
                        tcx.explicit_super_clauses_of(d),
                        tcx.associated_item_def_ids(d)
                    ),
                    DefKind::Impl { of_trait: true } => {
                        let t = tcx.impl_trait_header(d);
                        add!(
                            t.trait_ref,
                            t.polarity,
                            tcx.generics_of(d),
                            tcx.clauses_of(d),
                            tcx.associated_item_def_ids(d),
                            tcx.defaultness(d)
                        )
                    }
                    // The hidden type of a method's `impl Trait` is an associated type too, but belongs to a body.
                    DefKind::AssocTy if tcx.is_impl_trait_in_trait(d) => {
                        if matches!(tcx.def_kind(tcx.parent(d)), DefKind::Trait) {
                            add!(tcx.explicit_item_bounds(d))
                        }
                    }
                    DefKind::AssocTy => {
                        let i = tcx.associated_item(d);
                        if i.defaultness(tcx).has_value() {
                            add!(tcx.type_of(d))
                        }
                        if matches!(tcx.def_kind(tcx.parent(d)), DefKind::Trait) {
                            add!(tcx.explicit_item_bounds(d))
                        }
                    }
                    DefKind::Const { .. } | DefKind::AssocConst { .. } => {
                        add!(tcx.type_of(d));
                        body!()
                    }
                    DefKind::AnonConst if !in_function(tcx, d) => body!(),
                    // A call through a `dyn` names no function whose signature could be compared.
                    DefKind::AssocFn if matches!(tcx.def_kind(tcx.parent(d)), DefKind::Trait) => {
                        use rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags;
                        let flags = tcx.codegen_fn_attrs(d).flags;
                        add!(tcx.fn_sig(d), flags.contains(CodegenFnAttrFlags::TRACK_CALLER));
                        if tcx.is_const_fn(d) {
                            body!()
                        }
                    }
                    DefKind::Fn | DefKind::AssocFn if tcx.is_const_fn(d) => body!(),
                    _ => continue,
                }
                add!(tcx.def_path_hash(d));
                let f: Fingerprint = h.finish();
                sum = sum.wrapping_add(f.to_smaller_hash().as_u64());
            }
        })
    });
    sum
}
