//! Keeps lowered library code between runs.
//!
//! A function is *pure* when neither it nor its type arguments mention anything defined in the
//! crate being compiled or a member of its workspace that is interpreted too (see `own`). No library uses those. Rust's coherence rules mean such a function cannot reach that crate:
//! everything it calls, every constant it reads and every vtable it builds is pure as well.
//! So pure items form a closed set that no edit of the crate can change, and they stay valid
//! until the driver, the libraries or the compiler flags change.
use bc::*;
use bc::{HashMap, HashSet};
use crate::own;
use rustc_public::{CrateDef, mir::mono::Instance, ty::*};

#[derive(Default)]
pub struct Cache {
    pub path: Option<String>,
    pub key: u64,
    pub funcs: HashMap<String, Func>,
    pub datas: HashMap<String, Data>,
    pub dyns: HashMap<String, Dyn>,
    pub thunks: HashMap<String, Thunk>,
    /// Pure names made by this run.
    fresh: HashSet<String>,
    purity: HashMap<Ty, bool>,
}
impl Cache {
    /// Opens the cache named by `ABC_CACHE`, empty if it was made by other inputs.
    pub fn open() -> Cache {
        let Some(path) = std::env::var("ABC_CACHE").ok().filter(|p| !p.is_empty()) else {
            return Cache::default();
        };
        let stamp = |p: &str| {
            std::fs::metadata(p)
                .map(|m| format!("{p}{}{:?}", m.len(), m.modified().ok()))
                .unwrap_or_default()
        };
        let mut key = fnv(
            FNV,
            stamp(std::env::current_exe().unwrap().to_str().unwrap()).as_bytes(),
        );
        key = fnv(
            key,
            stamp(&std::env::var("ABC_NATIVES").unwrap()).as_bytes(),
        );
        // The source file cannot affect library code. Response files hold the library list, so read them along with the libraries they name.
        for a in std::env::args().skip(1).filter(|a| !a.ends_with(".rs")) {
            let text = a.strip_prefix('@').map_or(a.clone(), |f| {
                std::fs::read_to_string(f).unwrap_or_default()
            });
            for line in text.lines() {
                key = fnv(key, line.as_bytes());
                // Another version of a member is no other library.
                if let Some((_, file)) = line.rsplit_once('=')
                    && !own::file(file.as_ref())
                {
                    key = fnv(key, stamp(file).as_bytes())
                }
            }
        }
        let mut c = Cache {
            path: Some(path.clone()),
            key,
            ..Cache::default()
        };
        if let Ok(b) = std::fs::read(&path)
            && b.len() > 8
            && u64::r(&mut &b[..8]) == key
        {
            let m = Module::r(&mut &b[8..]);
            c.funcs = m.funcs.into_iter().map(|x| (x.name.clone(), x)).collect();
            c.datas = m.datas.into_iter().map(|x| (x.name.clone(), x)).collect();
            c.dyns = m.dyns.into_iter().map(|x| (x.name.clone(), x)).collect();
            c.thunks = m.thunks.into_iter().map(|x| (x.func.clone(), x)).collect();
        }
        c
    }
    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }
    pub fn note_fresh(&mut self, name: &str) {
        self.fresh.insert(name.to_owned());
    }
    /// Whether the function or vtable of this name is pure, once the program is complete.
    pub fn is_pure(&self, name: &str) -> bool {
        self.funcs.contains_key(name) || self.dyns.contains_key(name) || self.fresh.contains(name)
    }
    pub fn pure_instance(&mut self, i: &Instance) -> bool {
        !own::has(i.def.def_id()) && self.pure_args(&i.args()) && self.pure(i.ty())
    }
    fn pure_args(&mut self, a: &GenericArgs) -> bool {
        a.0.iter().all(|a| match a {
            GenericArgKind::Type(t) => self.pure(*t),
            _ => true,
        })
    }
    /// Whether a type mentions nothing from the crate being compiled. Unknown kinds count as impure.
    pub fn pure(&mut self, t: Ty) -> bool {
        if let Some(p) = self.purity.get(&t) {
            return *p;
        }
        let TyKind::RigidTy(r) = t.kind() else {
            return false;
        };
        let p = match r {
            RigidTy::Bool
            | RigidTy::Char
            | RigidTy::Int(_)
            | RigidTy::Uint(_)
            | RigidTy::Float(_)
            | RigidTy::Str
            | RigidTy::Never => true,
            RigidTy::Foreign(d) => !own::has(d.def_id()),
            RigidTy::Adt(d, a) => !own::has(d.def_id()) && self.pure_args(&a),
            RigidTy::FnDef(d, a) => !own::has(d.def_id()) && self.pure_args(&a),
            RigidTy::Closure(d, a) => !own::has(d.def_id()) && self.pure_args(&a),
            RigidTy::Coroutine(d, a) => !own::has(d.def_id()) && self.pure_args(&a),
            RigidTy::Array(t, _)
            | RigidTy::Slice(t)
            | RigidTy::Ref(_, t, _)
            | RigidTy::RawPtr(t, _)
            | RigidTy::Pat(t, _) => self.pure(t),
            RigidTy::Tuple(ts) => ts.into_iter().all(|t| self.pure(t)),
            RigidTy::FnPtr(s) => s
                .skip_binder()
                .inputs_and_output
                .into_iter()
                .all(|t| self.pure(t)),
            RigidTy::Dynamic(ps, _) => ps.into_iter().all(|p| match p.skip_binder() {
                ExistentialPredicate::Trait(t) => {
                    !own::has(t.def_id.def_id()) && self.pure_args(&t.generic_args)
                }
                ExistentialPredicate::Projection(p) => {
                    !own::has(p.def_id.def_id())
                        && self.pure_args(&p.generic_args)
                        && match p.term {
                            TermKind::Type(t) => self.pure(t),
                            TermKind::Const(_) => true,
                        }
                }
                ExistentialPredicate::AutoTrait(d) => !own::has(d.def_id()),
            }),
            _ => false,
        };
        self.purity.insert(t, p);
        p
    }
    /// Saves the pure items this run added, if any.
    pub fn save(&self, m: &Module) {
        let Some(path) = &self.path else { return };
        if self.fresh.is_empty() {
            return;
        }
        let mut all = Module::default();
        let new = |n: &String| self.fresh.contains(n);
        all.funcs = self
            .funcs
            .values()
            .chain(
                m.funcs
                    .iter()
                    .filter(|f| new(&f.name) && !self.funcs.contains_key(&f.name)),
            )
            .cloned()
            .collect();
        all.dyns = self
            .dyns
            .values()
            .chain(
                m.dyns
                    .iter()
                    .filter(|d| new(&d.name) && !self.dyns.contains_key(&d.name)),
            )
            .cloned()
            .collect();
        all.thunks = self
            .thunks
            .values()
            .chain(
                m.thunks
                    .iter()
                    .filter(|t| new(&t.func) && !self.thunks.contains_key(&t.func)),
            )
            .cloned()
            .collect();
        // Only constants reachable from pure items are kept: others may point into the crate.
        let by_name: HashMap<&String, &Data> = m.datas.iter().map(|d| (&d.name, d)).collect();
        let mut datas = self.datas.clone();
        let mut todo: Vec<&String> = all
            .funcs
            .iter()
            .flat_map(|f| &f.refs)
            .filter_map(|r| if let Ref::Data(s) = r { Some(s) } else { None })
            .collect();
        while let Some(n) = todo.pop() {
            if datas.contains_key(n) {
                continue;
            }
            let d = by_name[n];
            datas.insert(n.clone(), d.clone());
            todo.extend(d.relocs.iter().filter_map(|r| {
                if let Ref::Data(s) = &r.1.0 {
                    Some(s)
                } else {
                    None
                }
            }))
        }
        all.datas = datas.into_values().collect();
        let mut out = vec![];
        self.key.w(&mut out);
        all.w(&mut out);
        // Renamed into place so an interrupted run cannot leave half a file.
        let tmp = format!("{path}.{}", std::process::id());
        if std::fs::write(&tmp, out).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}
