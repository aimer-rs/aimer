#![doc = include_str!("../README.md")]
// Entering and leaving compiled code needs the platform's calling convention, and only this one is written.
#![cfg(any(
    all(target_arch = "aarch64", target_vendor = "apple"),
    all(
        any(target_os = "android", target_os = "linux", target_os = "windows"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    )
))]
// The rules are about the web, where this crate is empty.
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types)]
//!
//! # Safety
//! Bytecode comes from code rustc accepted, and every size and offset comes from
//! rustc's own layouts, so frame accesses are in bounds.
//!
//! # Threads
//! Each thread has its own [`Stack`]. Code is shared: functions and entry points are read
//! without locks through atomic pointers, so a patch can land while other threads run. What
//! it replaces is freed when no thread can be running it, see [`reclaim`]. Everything only the
//! loader needs is behind one mutex.
mod native;
mod numbers;
mod panics;
mod reclaim;
use aimer_bytecode::{ty as sc, *};
use native::Regs;
pub use native::Symbols;
use numbers::{binary, cast, checked, holds_float, holds_small, holds4, holds8, over};
use panics::{Running, catch, caught_panic};
use reclaim::Pin;
use std::{
    alloc::Layout,
    cell::Cell,
    collections::{HashMap, HashSet},
    ptr::{self, copy_nonoverlapping as cp},
    sync::{
        Mutex, OnceLock,
        atomic::{
            AtomicPtr, AtomicU64, AtomicUsize,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
};
pub struct LFunc {
    pub name: String,
    hash: u64,
    frame: u32,
    ret: u32,
    args: Vec<(u32, u32)>,
    ins: Vec<Ins>,
    pool: Vec<u32>,
    addrs: Vec<u64>,
    msgs: Vec<String>,
    uses: Vec<(String, u32)>,
    pads: Vec<u32>,
    lines: Vec<u32>,
    places: u64,
    world: usize,
    id: usize,
    library: bool,
}
/// Bookkeeping for one concrete type viewed as one trait. Compiled code sees only `vtable`.
pub struct LDyn {
    drop: AtomicUsize,
    vtable: AtomicPtr<usize>,
    methods: usize,
    library: bool,
}
const NO_DROP: usize = usize::MAX;
/// What an entry point given to compiled code runs.
enum Slot {
    Func { id: usize, abi: Vec<u32> },
    Drop(*mut LDyn),
}
struct Frame {
    pc: *const Ins,
    f: *const LFunc,
    base: *mut u8,
    dst: *mut u8,
    /// The function this frame is for; the fields above belong to its caller.
    running: AtomicPtr<LFunc>,
}
/// A stack of frames at a fixed address, so the loader can see what another thread is running.
/// Only `len` entries mean anything, and only `running` may be read by other threads. What was
/// running before the loader looked, and still is, is always seen.
struct Frames {
    at: *mut Frame,
    len: AtomicUsize,
}
/// Every function takes at least this much stack, so the stack ends before the frames do.
const MIN_FRAME: u32 = 64;
const MAX_FRAMES: usize = STACK_BYTES / MIN_FRAME as usize + 1;
impl Frames {
    #[inline(always)]
    fn len(&self) -> usize {
        self.len.load(Relaxed)
    }
    #[inline(always)]
    unsafe fn push(&self, f: Frame) {
        unsafe {
            let n = self.len();
            self.at.add(n).write(f);
            self.len.store(n + 1, Release)
        }
    }
    #[inline(always)]
    unsafe fn pop(&self) -> *const Frame {
        unsafe {
            let n = self.len() - 1;
            self.len.store(n, Relaxed);
            self.at.add(n)
        }
    }
    fn truncate(&self, n: usize) {
        self.len.store(n, Relaxed)
    }
    fn running(&self) -> Vec<*const LFunc> {
        (0..self.len.load(Acquire))
            .map(|i| unsafe { (*(&raw const (*self.at.add(i)).running)).load(Relaxed) as *const LFunc })
            .filter(|f| !f.is_null())
            .collect()
    }
}
/// The interpreter state of one thread.
struct Stack {
    sp: *mut u8,
    /// Leaves [`RESERVE`] free, which only destructors that run during a panic may use.
    end: *mut u8,
    hard_end: *mut u8,
    /// Where this thread left the running function for compiled code or a panic, else null.
    pc: *const Ins,
    frames: Frames,
    /// When this thread began to run interpreted code, or 0 while it does not. See [`Pin`].
    pinned: AtomicU64,
    locals: HashMap<u64, *mut u8>,
}
/// By the numbers of the operators.
const VERBS: [&str; 3] = ["add", "subtract", "multiply"];
const STACK_BYTES: usize = 64 << 20;
const RESERVE: usize = 1 << 20;
/// Stacks of finished threads. Their pages are reused rather than returned to the system.
struct Free(Vec<*mut Stack>);
unsafe impl Send for Free {}
/// Every stack ever made. They are never freed.
static ALL: Mutex<Free> = Mutex::new(Free(vec![]));
static FREE: Mutex<Free> = Mutex::new(Free(vec![]));
struct Release1;
impl Drop for Release1 {
    fn drop(&mut self) {
        let s = STACK.replace(ptr::null_mut());
        if !s.is_null() {
            // Later thread-local destructors may still hold pointers into this thread's variables, so those stay allocated.
            unsafe { (*s).locals.clear() }
            FREE.lock().expect("nothing panics while holding it").0.push(s)
        }
    }
}
thread_local! { static STACK: Cell<*mut Stack> = const { Cell::new(ptr::null_mut()) }; static RELEASE: Release1 = const { Release1 }; }
#[inline]
fn stack() -> *mut Stack {
    let s = STACK.get();
    if s.is_null() { new_stack() } else { s }
}
#[cold]
fn new_stack() -> *mut Stack {
    let s = FREE
        .lock()
        .expect("nothing panics while holding it")
        .0
        .pop()
        .unwrap_or_else(|| unsafe {
            let sp = std::alloc::alloc_zeroed(Layout::from_size_align_unchecked(STACK_BYTES, 16));
            let at =
                std::alloc::alloc_zeroed(Layout::array::<Frame>(MAX_FRAMES).expect("a size below isize::MAX")).cast();
            let s = Box::into_raw(Box::new(Stack {
                sp,
                end: sp.add(STACK_BYTES - RESERVE),
                hard_end: sp.add(STACK_BYTES),
                pc: ptr::null(),
                frames: Frames {
                    at,
                    len: AtomicUsize::new(0),
                },
                pinned: AtomicU64::new(0),
                locals: HashMap::new(),
            }));
            ALL.lock().expect("nothing panics while holding it").0.push(s);
            s
        });
    STACK.set(s);
    let _ = RELEASE.try_with(|_| ());
    s
}
const MAX_FUNCS: usize = 1 << 19;
struct Loader {
    world: usize,
    version: u64,
    tails: HashMap<String, Tail>,
    layouts: HashMap<u64, Layout>,
    types: HashMap<String, u64>,
    names: HashMap<String, usize>,
    current: Vec<usize>,
    natives: HashMap<&'static str, usize>,
    datas: HashMap<String, Memory>,
    dyns: HashMap<String, *mut LDyn>,
    entries: HashMap<usize, usize>,
    funcs: usize,
    slots: usize,
    /// Places below `funcs` whose function was freed.
    free: Vec<usize>,
    /// Functions that are in the table no more, but that a thread may be running, with the time they left it.
    retired: Vec<(*mut LFunc, u64)>,
    /// Whether functions went away since [`Vm::sweep`] looked for those that nothing leads to.
    sweep: bool,
}
unsafe impl Send for Loader {}
/// Constant or static memory. It is never freed: a `&'static str` may be anywhere.
struct Memory {
    at: *mut u8,
    layout: Layout,
    /// Whether it is a constant that leads to nothing of the app.
    library: bool,
}
pub struct Vm {
    libraries: &'static str,
    funcs: Box<[AtomicPtr<LFunc>]>,
    slots: Box<[AtomicPtr<Slot>]>,
    loader: Mutex<Loader>,
}
static VM: OnceLock<Vm> = OnceLock::new();
#[inline]
pub fn vm() -> &'static Vm {
    VM.get().expect("VM not installed")
}
/// A table of null pointers; untouched pages cost nothing.
fn table<T>(n: usize) -> Box<[AtomicPtr<T>]> {
    unsafe { Box::<[AtomicPtr<T>]>::new_zeroed_slice(n).assume_init() }
}

#[derive(Debug)]
pub struct Patch {
    pub changed: Vec<String>,
    /// Functions that are the same but at other lines of the source. They are replaced as well, so that panics name the
    /// right line.
    pub moved: usize,
    pub added: usize,
    pub same: usize,
    pub bytes: usize,
}

impl Loader {
    fn slot(&mut self, s: Slot) -> usize {
        let n = self.slots;
        let a = native::slot_address(n);
        self.slots += 1;
        vm().slots[n].store(Box::into_raw(Box::new(s)), Release);
        a
    }
    fn resolve(&self, r: &Ref) -> u64 {
        (match r {
            // A missing C function stays null and is reported if it is ever called.
            Ref::Native(s) if s.starts_with("c:") => native::c_symbol(&s[2..]),
            Ref::Native(s) if s == "vm:caught_panic" => caught_panic as *const () as usize,
            Ref::Native(s) => *self
                .natives
                .get(s.as_str())
                .unwrap_or_else(|| panic!("native symbol {s} missing; rebuild the host")),
            Ref::Data(s) => self.datas[s].at as usize,
            Ref::Dyn(s) => self.dyns[s] as usize,
            Ref::Msg(_) | Ref::Old(_) => 0,
            // Only functions whose address is taken have an entry point.
            Ref::Fn(s) => self.entries.get(&self.names[s]).copied().unwrap_or(0),
        }) as u64
    }
    /// Creates or refreshes a vtable that compiled code can use directly.
    fn link_dyn(&mut self, d: &Dyn) {
        unsafe {
            let p = match self.dyns.get(&d.name) {
                Some(p) => *p,
                None => {
                    let p = Box::into_raw(Box::new(LDyn {
                        drop: NO_DROP.into(),
                        vtable: AtomicPtr::default(),
                        methods: 0,
                        library: d.library,
                    }));
                    self.dyns.insert(d.name.clone(), p);
                    p
                }
            };
            (*p).drop
                .store(d.drop.as_ref().map_or(NO_DROP, |s| self.names[s]), Release);
            let new = (*p).vtable.load(Acquire).is_null() || (*p).methods != d.methods.len();
            // The word before the vtable links back to the record. Objects made earlier keep the old table.
            let t = if new {
                let t = Box::leak(vec![0usize; d.methods.len().max(3) + 1].into_boxed_slice()).as_mut_ptr();
                *t = p as usize;
                (*p).methods = d.methods.len();
                *t.add(1) = self.slot(Slot::Drop(p));
                t.add(1)
            } else {
                (*p).vtable.load(Acquire)
            };
            // Compiled code on other threads may be reading this table.
            let set = |i: usize, v: usize| (*t.add(i).cast::<AtomicUsize>()).store(v, Release);
            set(1, d.size as usize);
            set(2, d.align as usize);
            for (i, m) in d.methods.iter().enumerate() {
                if let Some(m) = m {
                    set(
                        i,
                        match m {
                            Ref::Dyn(n) => self.dyns.get(n).map_or(0, |d| (**d).vtable.load(Acquire) as usize),
                            m => {
                                let a = self.resolve(m) as usize;
                                assert!(
                                    a != 0,
                                    "method {i} of `{}` has no entry point; the module was built wrongly",
                                    d.name
                                );
                                a
                            }
                        },
                    )
                }
            }
            if new {
                (*p).vtable.store(t, Release)
            }
        }
    }
}
impl Vm {
    /// Makes the interpreter of this program, which may call the compiled functions in `symbols`.
    /// Only the first call has an effect.
    pub fn install(symbols: Symbols) {
        let _ = VM.set(Vm {
            libraries: symbols.libraries(),
            funcs: table(MAX_FUNCS),
            slots: table(native::SLOTS),
            loader: Mutex::new(Loader {
                world: 0,
                version: 0,
                tails: HashMap::new(),
                layouts: HashMap::new(),
                types: HashMap::new(),
                names: HashMap::new(),
                current: vec![],
                natives: symbols.iter().collect(),
                datas: HashMap::new(),
                dyns: HashMap::new(),
                entries: HashMap::new(),
                funcs: 0,
                slots: 0,
                free: vec![],
                retired: vec![],
                sweep: false,
            }),
        });
    }
    /// Finds a function by path, whatever its signature.
    pub fn id(&self, n: &str) -> Option<usize> {
        let l = self.loader.lock().expect("nothing panics while holding it");
        l.names.get(n).copied().or_else(|| {
            l.names
                .iter()
                .filter(|(k, _)| k.strip_prefix(n).is_some_and(|r| r.starts_with(" : ")))
                .map(|x| *x.1)
                .find(|i| l.current.binary_search(i).is_ok())
        })
    }
    /// The version of the program that is loaded, or 0 when there is none or the last one did not get in completely.
    pub fn version(&self) -> u64 {
        self.loader.lock().expect("nothing panics while holding it").version
    }
    /// Whether calling this function without arguments writes `size` bytes of result.
    pub fn takes_nothing_and_returns(&self, id: usize, size: usize) -> bool {
        // SAFETY: this is the stack of this thread, and pinned, it keeps the function in memory.
        unsafe {
            let _pin = Pin::new(stack());
            self.func(id)
                .as_ref()
                .is_some_and(|f| f.args.is_empty() && f.ret as usize == size)
        }
    }
    /// Forgets the app, so the next module starts fresh. Library code stays, as it would be the
    /// same again. Values that outlive this keep their old code, which stays in memory as long as
    /// an entry point leads to it. The caller must have dropped the old widget tree:
    /// old and new versions of a type share a `TypeId`, so Aimer would match them with each other.
    pub fn restart(&self) {
        let mut l = self.loader.lock().expect("nothing panics while holding it");
        // SAFETY: only the loader frees functions, and vtables are never freed.
        let library = |id: usize| unsafe { self.func(id).as_ref().is_some_and(|f| f.library) };
        l.names.retain(|_, id| library(*id));
        l.entries.retain(|id, _| library(*id));
        l.dyns.retain(|_, d| unsafe { (**d).library });
        l.datas.retain(|_, d| d.library);
        l.sweep = true;
        l.types.clear();
        l.tails.clear();
        l.current.clear();
        l.version = 0;
        l.world += 1
    }
    #[inline]
    fn func(&self, id: usize) -> *const LFunc {
        self.funcs[id].load(Acquire)
    }
    #[inline]
    fn slot(&self, n: usize) -> &'static Slot {
        unsafe { &*self.slots[n].load(Acquire) }
    }
    /// This thread's copy of an interpreted thread-local, made from its initial value.
    unsafe fn local(&self, template: u64) -> *mut u8 {
        unsafe {
            let s = stack();
            if let Some(p) = (*s).locals.get(&template) {
                return *p;
            }
            let layout = self.loader.lock().expect("nothing panics while holding it").layouts[&template];
            let p = std::alloc::alloc(layout);
            cp(template as *const u8, p, layout.size());
            (*s).locals.insert(template, p);
            p
        }
    }
    unsafe fn dropped(&self, d: *mut LDyn, data: *mut u8) {
        unsafe {
            let f = (*d).drop.load(Acquire);
            if f != NO_DROP {
                self.call(f, &[&raw const data as *const u8], [0u8; 16].as_mut_ptr())
            }
        }
    }
    /// Runs the function behind an entry point called by compiled code.
    pub unsafe fn entered(&self, slot: usize, r: &mut Regs) {
        unsafe {
            let (id, abi) = match self.slot(slot) {
                Slot::Drop(d) => return self.dropped(*d, r.x[0] as *mut u8),
                Slot::Func { id, abi } => (*id, abi),
            };
            let st = stack();
            let _pin = Pin::new(st);
            let f = &*self.func(id);
            let base = (*st).sp;
            let (args, result) = native::describe(abi);
            let mut assign = native::Assign::new(&result);
            for p in args {
                let (at, n) = f.args[p.arg];
                let to = base.add(at as usize);
                let from: *const u8 = match assign.next(&p) {
                    native::Place::Int(i) => (&raw const r.x[i]).cast(),
                    native::Place::Float(i) => (&raw const r.d[i]).cast(),
                    native::Place::Stack(at) => r.incoming_stack().add(at),
                };
                if p.kind == part::INDIRECT {
                    native::copy(*from.cast::<*const u8>(), to, n as usize)
                } else {
                    native::copy(from, to.add(p.offset), p.size)
                }
            }
            let mut buf = [0u128; 4];
            let direct = !native::in_memory(&result);
            let out = if direct { buf.as_mut_ptr().cast() } else { r.result() };
            self.start(f, base, out);
            let (mut x, mut d) = (0, 0);
            if direct {
                for p in result {
                    let from = out.add(p.offset);
                    if p.kind == part::FLOAT {
                        r.d[d] = 0;
                        native::copy(from, (&raw mut r.d[d]).cast(), p.size);
                        d += 1
                    } else {
                        r.x[x] = 0;
                        native::copy(from, (&raw mut r.x[x]).cast(), p.size);
                        x += 1
                    }
                }
            }
        }
    }
    /// Reads a module for [`Vm::load`]. Fails when it was not made for this program, which must not be ignored:
    /// layouts of compiled types could differ, and the code would read and write the wrong memory.
    pub fn read(&self, bytes: &[u8]) -> Result<Update, String> {
        aimer_bytecode::open(bytes, self.libraries)
    }
    /// Installs a module, replacing only functions whose code changed. Fails when existing values
    /// cannot be used by the new code, or when old code that may still run cannot use new values.
    /// The caller must then drop its state and call [`Vm::restart`] before trying again. Best called
    /// where no interpreted code is running on this thread.
    ///
    /// A change of a module can only be loaded over that module, see [`Vm::version`].
    pub fn load(&self, update: Update) -> Result<Patch, String> {
        let mut guard = self.loader.lock().expect("nothing panics while holding it");
        let l = &mut *guard;
        let m = update.module;
        if update.base.is_some_and(|b| b != l.version) {
            return Err("this is a change of another version than the one that runs".into());
        }
        for (n, h) in &m.types {
            if l.types.get(n).is_some_and(|o| o != h) {
                return Err(format!("the layout of `{n}` changed"));
            }
        }
        for (n, t) in &m.tails {
            if let Some(old) = l.tails.get(n) {
                t.extends(old).map_err(|e| {
                    if e == "changed" {
                        format!("the layout of `{n}` changed")
                    } else {
                        format!("`{n}` {e}")
                    }
                })?
            }
        }
        if l.current.is_empty() {
            // SAFETY: only the loader frees functions.
            let same = |f: &Func, id: usize| unsafe {
                self.func(id)
                    .as_ref()
                    .is_some_and(|old| old.hash == f.hash && f.library)
            };
            // Old values lead to the library code that stayed, so it must never be replaced by other code.
            if m.funcs
                .iter()
                .any(|f| l.names.get(&f.name).is_some_and(|id| !same(f, *id)))
            {
                l.names.clear();
                l.entries.clear();
                l.dyns.clear();
                l.datas.clear()
            }
            if l.sweep {
                let library = l.names.values().copied().collect();
                self.sweep(l, library)
            }
        }
        let added = m.funcs.iter().filter(|f| !l.names.contains_key(&f.name)).count();
        if l.funcs - l.free.len() + added > MAX_FUNCS {
            return Err(format!(
                "{added} more functions needed, {} left; start the program again",
                MAX_FUNCS - (l.funcs - l.free.len())
            ));
        }
        // SAFETY: vtables are never freed.
        let has_table = |d: &Dyn| unsafe { l.dyns.get(&d.name).is_some_and(|o| (**o).methods == d.methods.len()) };
        let slots = m
            .thunks
            .iter()
            .filter(|t| l.names.get(&t.func).is_none_or(|id| !l.entries.contains_key(id)))
            .count()
            + m.dyns.iter().filter(|d| !has_table(d)).count();
        if l.slots + slots > native::SLOTS {
            return Err(format!(
                "{slots} more entry points needed, {} left; start the program again",
                native::SLOTS - l.slots
            ));
        }
        // A value made by new code lacks the fields this patch removes, so no old code may look for them.
        // Nor may it meet a variant it does not know.
        let tails = parts(&m.tails);
        let removes = {
            let old = parts(&l.tails);
            tails.iter().any(|(n, t)| {
                old.get(n).is_some_and(|old| {
                    t.variants.len() > old.variants.len()
                        || t.slots
                            .iter()
                            .zip(&old.slots)
                            .any(|(a, b)| a.removed > 0 && b.removed == 0)
                })
            })
        };
        if removes {
            let mut new: HashSet<usize> = m.funcs.iter().filter_map(|f| l.names.get(&f.name).copied()).collect();
            if update.base.is_some() {
                // What a change does not mention is in the new program as it is.
                new.extend(&l.current);
                for f in &update.removed {
                    new.remove(&l.names[f]);
                }
            }
            self.stale_callback(l, &new, &tails)?;
            self.stale_frames(l, &new, &tails)?
        }
        l.types.extend(m.types.iter().cloned());
        l.tails.extend(m.tails.iter().cloned());
        let mut p = Patch {
            changed: vec![],
            moved: 0,
            added: 0,
            same: 0,
            bytes: 0,
        };
        for f in &m.funcs {
            if !l.names.contains_key(&f.name) {
                let id = l.free.pop().unwrap_or(l.funcs);
                l.funcs = l.funcs.max(id + 1);
                l.names.insert(f.name.clone(), id);
            }
        }
        // Until all of it is in place, this is neither version.
        l.version = 0;
        let before = match update.base {
            None => std::mem::take(&mut l.current),
            Some(_) => vec![],
        };
        let gone: HashSet<usize> = update.removed.iter().map(|f| l.names[f]).collect();
        l.current.retain(|id| !gone.contains(id));
        l.current.extend(m.funcs.iter().map(|f| l.names[&f.name]));
        l.current.sort_unstable();
        l.current.dedup();
        l.sweep |= !gone.is_empty() || before.iter().any(|id| l.current.binary_search(id).is_err());
        let mut fresh = std::collections::HashSet::new();
        for d in &m.datas {
            if l.datas
                .get(&d.name)
                .is_none_or(|o| o.layout.size() != d.bytes.len().max(1))
            {
                unsafe {
                    let y = Layout::from_size_align_unchecked(d.bytes.len().max(1), d.align.max(1) as usize);
                    let a = std::alloc::alloc(y);
                    cp(d.bytes.as_ptr(), a, d.bytes.len());
                    l.datas.insert(
                        d.name.clone(),
                        Memory {
                            at: a,
                            layout: y,
                            library: false,
                        },
                    );
                    if d.name.starts_with("static:") {
                        l.layouts.insert(a as u64, y);
                    }
                    fresh.insert(d.name.as_str());
                }
            }
        }
        for t in &m.thunks {
            let id = l.names[&t.func];
            if !l.entries.contains_key(&id) {
                let a = l.slot(Slot::Func { id, abi: t.abi.clone() });
                l.entries.insert(id, a);
            }
        }
        for _ in 0..2 {
            for d in &m.dyns {
                l.link_dyn(d)
            }
        } // twice: vtables may point at each other
        // A static keeps the value the program gave it, so only new memory is filled in.
        for d in &m.datas {
            if fresh.contains(d.name.as_str()) {
                for (o, (r, add)) in &d.relocs {
                    let v = if let Ref::Dyn(n) = r {
                        unsafe { (*l.dyns[n]).vtable.load(Acquire) as u64 }
                    } else {
                        l.resolve(r)
                    } + add;
                    unsafe { ptr::write_unaligned(l.datas[&d.name].at.add(*o as usize).cast(), v) }
                }
            }
        }
        // New functions first: replaced ones may call them as soon as they are visible.
        let (new, old): (Vec<_>, Vec<_>) = m.funcs.into_iter().partition(|f| self.func(l.names[&f.name]).is_null());
        let mut replaced = vec![];
        for mut f in new.into_iter().chain(old) {
            let id = l.names[&f.name];
            let old = self.func(id);
            let same = !old.is_null() && unsafe { (*old).hash } == f.hash;
            if same && unsafe { (*old).places } == f.places {
                p.same += 1;
                continue;
            }
            let mut w = vec![];
            f.w(&mut w);
            p.bytes += w.len();
            if old.is_null() {
                p.added += 1
            } else if same {
                p.moved += 1
            } else {
                p.changed.push(f.name.clone())
            }
            let addrs = f.refs.iter().map(|r| l.resolve(r)).collect();
            for i in &mut f.ins {
                if i.op == Op::Call {
                    match &f.refs[i.a as usize] {
                        Ref::Fn(s) => i.a = l.names[s] as u32,
                        // After a restart no value has the field this would drop.
                        Ref::Old(s) => match l.names.get(s) {
                            Some(n) => i.a = *n as u32,
                            None => i.op = Op::Nop,
                        },
                        _ => {}
                    }
                }
            }
            let msgs = f
                .refs
                .iter()
                .map(|r| if let Ref::Msg(s) = r { s.clone() } else { String::new() })
                .collect();
            let old = self.funcs[id].swap(
                Box::into_raw(Box::new(LFunc {
                    name: f.name,
                    hash: f.hash,
                    frame: f.frame.max(MIN_FRAME),
                    ret: f.ret,
                    args: f.args,
                    ins: f.ins,
                    pool: f.pool,
                    addrs,
                    msgs,
                    uses: f.uses,
                    pads: f.pads,
                    lines: f.lines,
                    places: f.places,
                    world: l.world,
                    id,
                    library: f.library,
                })),
                AcqRel,
            );
            if !old.is_null() {
                replaced.push(old)
            }
        }
        Vm::retire(l, replaced);
        self.find_library_constants(l, m.datas.iter().filter(|d| fresh.contains(d.name.as_str())));
        // Another thread may have entered old code between the check above and now.
        if removes {
            std::thread::sleep(std::time::Duration::from_millis(1));
            let new = l.current.iter().copied().collect();
            self.stale_frames(l, &new, &tails)?
        }
        Vm::free_retired(l);
        if l.sweep {
            self.sweep(l, l.current.clone())
        }
        l.version = update.version;
        Ok(p)
    }
    /// Why old code that uses a removed field may still run once the functions in `new` are replaced.
    /// New code never names such a field, so any function that does is old.
    fn stale(
        &self,
        l: &Loader,
        new: &HashSet<usize>,
        tails: &HashMap<String, &Tail>,
        f: *const LFunc,
        seen: &mut HashSet<usize>,
    ) -> Option<String> {
        let mut todo = vec![f];
        while let Some(f) = todo.pop() {
            let f = unsafe { &*f };
            if f.world != l.world {
                continue;
            }
            for (s, i) in &f.uses {
                if i & MATCHES != 0 {
                    if tails.get(s).is_some_and(|t| t.variants.len() as u32 > i & !MATCHES) {
                        return Some(format!("does not know the new variants of `{s}`"));
                    }
                    continue;
                }
                if let Some(slot) = tails.get(s).and_then(|t| t.slots.get(*i as usize))
                    && slot.removed > 0
                {
                    return Some(format!("uses the removed field `{}` of `{s}`", slot.name));
                }
            }
            // Calls find their target when they are made, so they reach new code where there is some.
            for i in &f.ins {
                if i.op == Op::Call {
                    let id = i.a as usize;
                    if !new.contains(&id) && seen.insert(id) {
                        let g = self.func(id);
                        if !g.is_null() {
                            todo.push(g)
                        }
                    }
                }
            }
        }
        None
    }
    /// Functions the patch does not replace, but whose address was given out or that drop a trait object, may be called at any time.
    fn stale_callback(&self, l: &Loader, new: &HashSet<usize>, tails: &HashMap<String, &Tail>) -> Result<(), String> {
        let mut seen = HashSet::new();
        let drops = l
            .dyns
            .values()
            .map(|d| unsafe { (**d).drop.load(Acquire) })
            .filter(|d| *d != NO_DROP);
        for id in l.entries.keys().copied().chain(drops) {
            if !new.contains(&id)
                && seen.insert(id)
                && !self.func(id).is_null()
                && let Some(r) = self.stale(l, new, tails, self.func(id), &mut seen)
            {
                return Err(format!("a callback from before the edit {r}"));
            }
        }
        Ok(())
    }
    /// Checks what is running now. Other threads get a moment to leave old code, since most of it runs briefly;
    /// this thread cannot leave while it is here.
    fn stale_frames(&self, l: &Loader, new: &HashSet<usize>, tails: &HashMap<String, &Tail>) -> Result<(), String> {
        let me = stack();
        let end = std::time::Instant::now() + std::time::Duration::from_millis(100);
        loop {
            let mut stacks = ALL.lock().expect("nothing panics while holding it").0.clone();
            stacks.sort_by_key(|s| *s != me);
            // The first one found is on this thread if any is, and the outermost of its thread.
            let mut found = None;
            'all: for s in stacks {
                for f in unsafe { (*s).frames.running() } {
                    if let Some(r) = self.stale(l, new, tails, f, &mut HashSet::new()) {
                        let name = unsafe { (*f).name.split(" : ").next().expect("split gives at least one part") };
                        found = Some((format!("`{name}` is running and {r}"), s == me));
                        break 'all;
                    }
                }
            }
            match found {
                None => return Ok(()),
                Some((r, mine)) if mine || std::time::Instant::now() > end => return Err(r),
                _ => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
        }
    }
    /// Calls a function by id. Arguments and result are pointers to values.
    pub unsafe fn call(&self, id: usize, args: &[*const u8], ret: *mut u8) {
        unsafe {
            let st = stack();
            let _pin = Pin::new(st);
            let f = self.func(id).as_ref().expect("the function is still in the program");
            let base = (*st).sp;
            for (a, (o, n)) in args.iter().zip(&f.args) {
                cp(*a, base.add(*o as usize), *n as usize)
            }
            self.start(f, base, ret)
        }
    }
    /// Runs `f` with its arguments already in the frame at `base`, unwinding cleanly.
    unsafe fn start(&self, f: *const LFunc, base: *mut u8, ret: *mut u8) {
        unsafe {
            let st = stack();
            let running = Running::new(st);
            if base.add((*f).frame as usize) > (*st).end {
                panic!("script stack overflow in `{}`", (*f).name)
            }
            (*st).sp = base.add((*f).frame as usize);
            (*st).frames.push(Frame {
                pc: ptr::null(),
                f: ptr::null(),
                base,
                dst: ret,
                running: AtomicPtr::new(f as *mut _),
            });
            self.exec(st, f, base, ret, (*f).ins.as_ptr());
            running.returned()
        }
    }

    /// Runs `f` from `pc` until it returns or its cleanup code ends.
    unsafe fn exec(&self, st: *mut Stack, f: *const LFunc, base: *mut u8, ret: *mut u8, mut pc: *const Ins) {
        unsafe {
            let depth = (*st).frames.len();
            let (mut f, mut base, mut dst) = (f, base, ret);
            macro_rules! at {
                ($o:expr) => {
                    base.add($o as usize)
                };
            }
            macro_rules! rd {
                ($t:ty, $o:expr) => {
                    ptr::read_unaligned(at!($o) as *const $t)
                };
            }
            macro_rules! wr {
                ($o:expr, $v:expr) => {
                    ptr::write_unaligned(at!($o).cast(), $v)
                };
            }
            // Calling a cold function here instead makes the whole loop more than twice as slow; run `host bench` after a change.
            macro_rules! bad { ($($t:tt)*) => {{ (*st).pc = pc; panic!("{} in `{}`", format!($($t)*), (*f).name) }} }
            // The same for a check of the program itself, which names its place in the source.
            macro_rules! fail {
                ($($t:tt)*) => {{
                    (*st).pc = pc;
                    match panics::place(&*f, pc, base) {
                        Some(at) => panics::panic_at(&format!($($t)*), at),
                        None => panic!("{} in `{}`", format!($($t)*), (*f).name),
                    }
                }};
            }
            // Runs compiled code, which may panic.
            macro_rules! outside {
                ($e:expr) => {{
                    (*st).pc = pc;
                    $e;
                    (*st).pc = ptr::null()
                }};
            }
            macro_rules! enter {
                ($id:expr, $i:expr, $first:expr) => {{
                    let g = &*self.func($id);
                    let nb = (*st).sp;
                    let skip = g.args.len().wrapping_sub($i.k as usize);
                    if skip != 0 && (skip > g.args.len() || g.args[..skip].iter().any(|a| a.1 != 0)) {
                        bad!("argument count mismatch calling `{}`", g.name)
                    }
                    if nb.add(g.frame as usize) > (*st).end {
                        bad!("script stack overflow")
                    }
                    for (j, (o, n)) in g.args[skip..].iter().enumerate() {
                        let s = at!(*(*f).pool.as_ptr().add($i.b as usize + j));
                        let s: *const u8 = if j == 0 { $first(s) } else { s };
                        let d = nb.add(*o as usize);
                        match n {
                            4 => ptr::write_unaligned(d as *mut u32, ptr::read_unaligned(s.cast())),
                            8 => ptr::write_unaligned(d as *mut u64, ptr::read_unaligned(s.cast())),
                            n => native::copy(s, d, *n as usize),
                        }
                    }
                    (*st).frames.push(Frame {
                        pc,
                        f,
                        base,
                        dst,
                        running: AtomicPtr::new(g as *const _ as *mut _),
                    });
                    dst = at!($i.c);
                    (*st).sp = nb.add(g.frame as usize);
                    base = nb;
                    f = g;
                    pc = g.ins.as_ptr();
                }};
            }
            macro_rules! native {
                ($target:expr, $i:expr) => {{
                    if $target == 0 {
                        bad!("C function not found")
                    }
                    let p = (*f).pool.as_ptr().add($i.b as usize);
                    let k = $i.k as usize;
                    let abi = &(&(*f).pool)[$i.b as usize + k..];
                    // A closure that borrows the variable of the loop would keep it in memory for every instruction.
                    let base = base;
                    outside!(native::invoke($target, abi, |j| at!(*p.add(j)), at!($i.c)))
                }};
            }
            macro_rules! jump_if {
                ($i:expr, $e:expr) => {
                    if $e {
                        pc = (*f).ins.as_ptr().add($i.c as usize)
                    }
                };
            }
            macro_rules! insist {
                ($i:expr, $e:expr) => {
                    if !$e {
                        fail!("{}", (&(*f).msgs)[$i.c as usize])
                    }
                };
            }
            // The same for whole numbers of 64 bits, which can be an index and a length.
            macro_rules! insist8 {
                ($i:expr, $x:expr, $y:expr) => {
                    let (x, y) = ($x, $y);
                    if !holds8($i.k, x, y) {
                        fail!(
                            "{}",
                            panics::compared(&(&(*f).msgs)[$i.c as usize], $i.k, x, y)
                        )
                    }
                };
            }
            loop {
                let i = &*pc;
                pc = pc.add(1);
                match i.op {
                    Op::Nop => {}
                    Op::Imm => {
                        let v = i.b as u64 | (i.c as u64) << 32;
                        match i.k {
                            4 => wr!(i.a, v as u32),
                            8 => wr!(i.a, v),
                            1 => wr!(i.a, v as u8),
                            _ => wr!(i.a, v as u16),
                        }
                    }
                    Op::Bytes => cp((*f).pool.as_ptr().add(i.b as usize).cast(), at!(i.a), i.c as usize),
                    Op::DataPtr => wr!(i.a, *(*f).addrs.as_ptr().add(i.b as usize) + i.c as u64),
                    Op::FnPtr => wr!(i.a, (&(*f).addrs)[i.b as usize]),
                    Op::Mov1 => wr!(i.a, rd!(u8, i.b)),
                    Op::Mov4 => wr!(i.a, rd!(u32, i.b)),
                    Op::Mov8 => wr!(i.a, rd!(u64, i.b)),
                    Op::Mov16 => wr!(i.a, rd!(u128, i.b)),
                    Op::MovN => ptr::copy(at!(i.b), at!(i.a), i.c as usize),
                    Op::Load => {
                        let p = rd!(*const u8, i.b).add(i.c as usize);
                        match i.k {
                            4 => wr!(i.a, ptr::read_unaligned(p as *const u32)),
                            8 => wr!(i.a, ptr::read_unaligned(p as *const u64)),
                            n => native::copy(p, at!(i.a), n as usize),
                        }
                    }
                    Op::Store => {
                        let p = rd!(*mut u8, i.a).add(i.c as usize);
                        match i.k {
                            4 => ptr::write_unaligned(p as *mut u32, rd!(u32, i.b)),
                            8 => ptr::write_unaligned(p as *mut u64, rd!(u64, i.b)),
                            n => native::copy(at!(i.b), p, n as usize),
                        }
                    }
                    Op::Lea => wr!(i.a, at!(i.b)),
                    Op::PtrAdd => wr!(i.a, rd!(u64, i.b).wrapping_add(i.c as u64)),
                    Op::IdxAdd => wr!(i.a, rd!(u64, i.b).wrapping_add(rd!(u64, i.c).wrapping_mul(i.k as u64))),
                    Op::IdxLea => wr!(
                        i.a,
                        (at!(i.b) as u64).wrapping_add(rd!(u64, i.c).wrapping_mul(i.k as u64))
                    ),
                    Op::Bin => {
                        if !binary(i.k, at!(i.a), at!(i.b), at!(i.c).cast_const()) {
                            bad!("invalid arithmetic")
                        }
                    }
                    Op::Checked => checked(i.k, at!(i.a), at!(i.b), at!(i.c).cast_const()),
                    Op::BinImm => {
                        if !binary(i.k, at!(i.a), at!(i.b), i.c) {
                            bad!("invalid arithmetic")
                        }
                    }
                    Op::CheckedImm => checked(i.k, at!(i.a), at!(i.b), i.c),
                    Op::Over => {
                        if over(i.k, at!(i.a), at!(i.b), at!(i.c).cast_const()) {
                            fail!("attempt to {} with overflow", VERBS[(i.k >> 8) as usize])
                        }
                    }
                    Op::OverImm => {
                        if over(i.k, at!(i.a), at!(i.b), i.c) {
                            fail!("attempt to {} with overflow", VERBS[(i.k >> 8) as usize])
                        }
                    }
                    Op::Jmp4 => jump_if!(i, holds4(i.k, rd!(u32, i.a), rd!(u32, i.b))),
                    Op::Jmp4Imm => jump_if!(i, holds4(i.k, rd!(u32, i.a), i.b)),
                    Op::Jmp8 => jump_if!(i, holds8(i.k, rd!(u64, i.a), rd!(u64, i.b))),
                    Op::Jmp8Imm => jump_if!(i, holds8(i.k, rd!(u64, i.a), i.b as i32 as u64)),
                    Op::JmpF => jump_if!(i, holds_float(i.k, at!(i.a), at!(i.b).cast_const())),
                    Op::JmpFImm => jump_if!(i, holds_float(i.k, at!(i.a), i.b)),
                    Op::JmpN => jump_if!(i, holds_small(i.k, at!(i.a), at!(i.b).cast_const())),
                    Op::JmpNImm => jump_if!(i, holds_small(i.k, at!(i.a), i.b)),
                    Op::Check4 => insist!(i, holds4(i.k, rd!(u32, i.a), rd!(u32, i.b))),
                    Op::Check4Imm => insist!(i, holds4(i.k, rd!(u32, i.a), i.b)),
                    Op::Check8 => {
                        insist8!(i, rd!(u64, i.a), rd!(u64, i.b));
                    }
                    Op::Check8Imm => {
                        insist8!(i, rd!(u64, i.a), i.b as i32 as u64);
                    }
                    Op::CheckF => insist!(i, holds_float(i.k, at!(i.a), at!(i.b).cast_const())),
                    Op::CheckN => insist!(i, holds_small(i.k, at!(i.a), at!(i.b).cast_const())),
                    Op::CheckNImm => insist!(i, holds_small(i.k, at!(i.a), i.b)),
                    Op::Un => match (i.b, i.k) {
                        (b, sc::F32) => wr!(i.a, -rd!(f32, b)),
                        (b, sc::F64) => wr!(i.a, -rd!(f64, b)),
                        (b, t) => {
                            let n = sc::size(t) as usize;
                            let mut v = 0u128;
                            cp(at!(b), (&raw mut v).cast(), n);
                            let v = match i.c {
                                0 => !v,
                                1 => v.wrapping_neg(),
                                _ => v ^ 1,
                            };
                            cp((&raw const v).cast(), at!(i.a), n)
                        }
                    },
                    Op::Cast => cast(i.k, at!(i.a), at!(i.b)),
                    Op::Niche => {
                        let (c, d) = (i.k >> 8, i.k & 255);
                        let p = &(&(*f).pool)[i.c as usize..];
                        let n = sc::size(c);
                        let mut t = 0u64;
                        cp(at!(i.b), (&raw mut t).cast(), n as usize);
                        let start = p[0] as u64 | (p[1] as u64) << 32;
                        let mask = if n == 8 { u64::MAX } else { (1 << (n * 8)) - 1 };
                        let rel = t.wrapping_sub(start) & mask;
                        let v = if rel <= p[2] as u64 {
                            rel + p[3] as u64
                        } else {
                            p[4] as u64
                        };
                        cp((&raw const v).cast(), at!(i.a), sc::size(d) as usize)
                    }
                    Op::Fill => {
                        for j in 0..i.c as usize {
                            cp(at!(i.b), at!(i.a).add(j * i.k as usize), i.k as usize)
                        }
                    }
                    Op::Jmp => pc = (*f).ins.as_ptr().add(i.a as usize),
                    Op::JmpEq => {
                        let v = match i.k {
                            1 => rd!(u8, i.a) as u64,
                            4 => rd!(u32, i.a) as u64,
                            8 => rd!(u64, i.a),
                            _ => rd!(u16, i.a) as u64,
                        };
                        if v == i.b as u64 {
                            pc = (*f).ins.as_ptr().add(i.c as usize)
                        }
                    }
                    Op::LoadEq => {
                        let p = rd!(*const u8, i.a).add((i.k >> 4) as usize);
                        let v = match i.k & 15 {
                            1 => p.read() as u64,
                            4 => ptr::read_unaligned(p as *const u32) as u64,
                            8 => ptr::read_unaligned(p as *const u64),
                            _ => ptr::read_unaligned(p as *const u16) as u64,
                        };
                        if v == i.b as u64 {
                            pc = (*f).ins.as_ptr().add(i.c as usize)
                        }
                    }
                    Op::Switch => {
                        let mut v = 0u128;
                        cp(at!(i.a), (&raw mut v).cast(), i.k as usize);
                        let p = &(&(*f).pool)[i.b as usize..];
                        let n = i.c as usize;
                        let mut t = p[n * 3];
                        for j in 0..n {
                            if (p[j * 3] as u64 | (p[j * 3 + 1] as u64) << 32) as u128 == v {
                                t = p[j * 3 + 2];
                                break;
                            }
                        }
                        pc = (*f).ins.as_ptr().add(t as usize)
                    }
                    Op::Table => {
                        let v = match i.k {
                            1 => rd!(u8, i.a) as u64,
                            4 => rd!(u32, i.a) as u64,
                            8 => rd!(u64, i.a),
                            _ => rd!(u16, i.a) as u64,
                        };
                        let p = (*f).pool.as_ptr().add(i.b as usize);
                        pc = (*f).ins.as_ptr().add(*p.add(v.min(i.c as u64) as usize) as usize)
                    }
                    Op::Assert => {
                        if rd!(u8, i.a) as u16 != i.k {
                            fail!("{}", (&(*f).msgs)[i.b as usize])
                        }
                    }
                    Op::Call => enter!(i.a as usize, i, |s| s as *const u8),
                    Op::CallPtr | Op::CallVirt => {
                        let target = if i.op == Op::CallPtr {
                            rd!(usize, i.a)
                        } else {
                            *(*(at!((&(*f).pool)[i.b as usize]).add(8) as *const *const usize)).add(i.a as usize)
                        };
                        if target == 0 {
                            bad!("method was not lowered")
                        }
                        match native::slot_of(target) {
                            Some(n) => match self.slot(n) {
                                Slot::Func { id, .. } => enter!(*id, i, |s| s as *const u8),
                                Slot::Drop(_) => bad!("drop entry called as a method"),
                            },
                            None => native!(target, i),
                        }
                    }
                    Op::CallNative => native!((&(*f).addrs)[i.a as usize] as usize, i),
                    Op::DropDyn => {
                        let (d, t) = (rd!(*mut u8, i.a), *rd!(*const usize, i.a + 8));
                        match native::slot_of(t) {
                            Some(n) => {
                                let Slot::Drop(r) = self.slot(n) else { unreachable!() };
                                outside!(self.dropped(*r, d))
                            }
                            None if t != 0 => {
                                outside!(std::mem::transmute::<usize, unsafe fn(*mut u8)>(t)(d))
                            }
                            None => {}
                        }
                    }
                    Op::MakeDyn => {
                        let d = (&(*f).addrs)[i.c as usize] as *mut LDyn;
                        let data = rd!(u64, i.b);
                        wr!(i.a, data);
                        wr!(i.a + 8, (*d).vtable.load(Acquire))
                    }
                    Op::Tls => wr!(
                        i.a,
                        std::mem::transmute::<u64, extern "C" fn() -> u64>((&(*f).addrs)[i.b as usize])()
                    ),
                    Op::TlsOwn => wr!(i.a, self.local((&(*f).addrs)[i.b as usize])),
                    Op::Intr => {
                        // For the closures, as in `native!`.
                        let base = base;
                        let p = (&(*f).pool).get(i.b as usize..).unwrap_or(&[]);
                        let s = i.c as usize;
                        let u = |j: usize| rd!(usize, p[j]);
                        match i.k {
                            intr::copy_nonoverlapping | intr::copy => {
                                ptr::copy(u(0) as *const u8, u(1) as *mut u8, u(2) * s)
                            }
                            intr::write_bytes => ptr::write_bytes(u(0) as *mut u8, rd!(u8, p[1]), u(2) * s),
                            intr::compare_bytes => {
                                let (a, b) = (
                                    std::slice::from_raw_parts(u(0) as *const u8, u(2)),
                                    std::slice::from_raw_parts(u(1) as *const u8, u(2)),
                                );
                                wr!(i.a, a.cmp(b) as i32)
                            }
                            intr::ptr_offset_from_unsigned | intr::ptr_offset_from => {
                                wr!(i.a, (u(0) as isize - u(1) as isize) / s.max(1) as isize)
                            }
                            intr::arith_offset => wr!(
                                i.a,
                                (u(0) as isize).wrapping_add(rd!(isize, p[1]).wrapping_mul(s as isize))
                            ),
                            intr::black_box => ptr::copy(at!(p[0]), at!(i.a), s),
                            intr::raw_eq => wr!(
                                i.a,
                                std::slice::from_raw_parts(u(0) as *const u8, s)
                                    == std::slice::from_raw_parts(u(1) as *const u8, s)
                            ),
                            intr::typed_swap_nonoverlapping => {
                                ptr::swap_nonoverlapping(u(0) as *mut u8, u(1) as *mut u8, s)
                            }
                            intr::volatile_load => cp(u(0) as *const u8, at!(i.a), s),
                            intr::volatile_store => cp(at!(p[1]), u(0) as *mut u8, s),
                            intr::abort => bad!("abort"),
                            n @ intr::simd_eq..=intr::simd_umaxp => vector(n, i.c, at!(i.a), |j| at!(p[j]), |j| p[j]),
                            intr::thread_register => wr!(i.a, native::thread_register()),
                            intr::max_usize => wr!(i.a, u(0).max(u(1))),
                            intr::atomic_fence => std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst),
                            // Function pointers are always real code addresses, so the platform's own unwinder can run them.
                            intr::catch_unwind => wr!(
                                i.a,
                                catch(
                                    std::mem::transmute::<usize, fn(*mut u8)>(u(0)),
                                    u(1) as *mut u8,
                                    std::mem::transmute::<usize, fn(*mut u8, *mut u8)>(u(2))
                                )
                            ),
                            n @ intr::atomic_load..=intr::atomic_xor => {
                                use std::sync::atomic::{Ordering::SeqCst, *};
                                let p_at = |j: usize| p[j];
                                macro_rules! a {
                                    ($t:ty, $a:ty, $signed:ty) => {{
                                        let p = &*(u(0) as *const $a);
                                        let signed = &*(u(0) as *const $signed);
                                        let v = |j: usize| rd!($t, p_at(j));
                                        match n {
                                            intr::atomic_load => wr!(i.a, p.load(SeqCst)),
                                            intr::atomic_store => p.store(v(1), SeqCst),
                                            intr::atomic_xchg => wr!(i.a, p.swap(v(1), SeqCst)),
                                            intr::atomic_xadd => wr!(i.a, p.fetch_add(v(1), SeqCst)),
                                            intr::atomic_xsub => wr!(i.a, p.fetch_sub(v(1), SeqCst)),
                                            intr::atomic_and => wr!(i.a, p.fetch_and(v(1), SeqCst)),
                                            intr::atomic_or => wr!(i.a, p.fetch_or(v(1), SeqCst)),
                                            intr::atomic_nand => wr!(i.a, p.fetch_nand(v(1), SeqCst)),
                                            intr::atomic_max => wr!(i.a, signed.fetch_max(v(1) as _, SeqCst)),
                                            intr::atomic_min => wr!(i.a, signed.fetch_min(v(1) as _, SeqCst)),
                                            intr::atomic_umax => wr!(i.a, p.fetch_max(v(1), SeqCst)),
                                            intr::atomic_umin => wr!(i.a, p.fetch_min(v(1), SeqCst)),
                                            intr::atomic_xor => wr!(i.a, p.fetch_xor(v(1), SeqCst)),
                                            _ => {
                                                let r = p.compare_exchange(v(1), v(2), SeqCst, SeqCst);
                                                wr!(i.a, r.unwrap_or_else(|e| e));
                                                wr!(i.a as usize + size_of::<$t>(), r.is_ok())
                                            }
                                        }
                                    }};
                                }
                                match s {
                                    1 => a!(u8, AtomicU8, AtomicI8),
                                    2 => a!(u16, AtomicU16, AtomicI16),
                                    4 => a!(u32, AtomicU32, AtomicI32),
                                    8 => a!(u64, AtomicU64, AtomicI64),
                                    _ => bad!("{} of {s} bytes", INTRINSICS[n as usize]),
                                }
                            }
                            n => {
                                let t = i.c as u16;
                                let bits = sc::size(t) * 8;
                                let mut v = 0u128;
                                cp(at!(p[0]), (&raw mut v).cast(), bits as usize / 8);
                                match n {
                                    intr::ctpop => wr!(i.a, v.count_ones()),
                                    intr::ctlz | intr::ctlz_nonzero => {
                                        wr!(i.a, v.leading_zeros() - (128 - bits))
                                    }
                                    intr::cttz | intr::cttz_nonzero => {
                                        wr!(i.a, v.trailing_zeros().min(bits))
                                    }
                                    intr::bswap => {
                                        let r = v.swap_bytes() >> (128 - bits);
                                        cp((&raw const r).cast(), at!(i.a), bits as usize / 8)
                                    }
                                    intr::rotate_left | intr::rotate_right => {
                                        let k = rd!(u32, p[1]) % bits;
                                        let k = if n == intr::rotate_left { k } else { (bits - k) % bits };
                                        let r = if k == 0 { v } else { v << k | v >> (bits - k) };
                                        cp((&raw const r).cast(), at!(i.a), bits as usize / 8)
                                    }
                                    intr::saturating_add | intr::saturating_sub => {
                                        let (x, y) = (at!(p[0]), at!(p[1]));
                                        macro_rules! sat {
                                            ($t:ty) => {{
                                                let (x, y) = (
                                                    ptr::read_unaligned(x as *const $t),
                                                    ptr::read_unaligned(y as *const $t),
                                                );
                                                wr!(
                                                    i.a,
                                                    if n == intr::saturating_add {
                                                        x.saturating_add(y)
                                                    } else {
                                                        x.saturating_sub(y)
                                                    }
                                                )
                                            }};
                                        }
                                        match t {
                                            sc::I8 => sat!(i8),
                                            sc::I16 => sat!(i16),
                                            sc::I32 => sat!(i32),
                                            sc::I64 => sat!(i64),
                                            sc::I128 => sat!(i128),
                                            sc::U8 => sat!(u8),
                                            sc::U16 => sat!(u16),
                                            sc::U32 => sat!(u32),
                                            sc::U64 => sat!(u64),
                                            _ => sat!(u128),
                                        }
                                    }
                                    n => bad!("intrinsic {} for type {t}", INTRINSICS[n as usize]),
                                }
                            }
                        }
                    }
                    Op::TailFind => {
                        let b = tail(rd!(*mut u8, i.b), i.c).find(|b| (**b).generation == i.k as u32);
                        if b.is_some() {
                            pc = pc.add(1)
                        }
                        wr!(i.a, b.unwrap_or(ptr::null_mut()))
                    }
                    Op::TailNew => {
                        let p = &(&(*f).pool)[i.c as usize..];
                        let next = rd!(*mut Block, i.b);
                        let b =
                            std::alloc::alloc_zeroed(Layout::from_size_align_unchecked(p[2] as usize, p[3] as usize))
                                as *mut Block;
                        b.write(Block {
                            next,
                            generation: p[0],
                            made_by: p[1] | if i.k != 0 { Block::WHOLE } else { 0 },
                            size: p[2],
                            align: p[3],
                        });
                        wr!(i.a, b)
                    }
                    Op::TailPush => wr!(i.a, push(rd!(*mut Block, i.a), rd!(*mut u8, i.b), i.c)),
                    Op::TailGone => {
                        let p = &(&(*f).pool)[i.c as usize..];
                        let this = rd!(*mut u8, i.b);
                        let (generation, offset, removed) = (p[1], p[2] as usize, p[3]);
                        let by = |b: *mut Block| (*b).made_by & !Block::WHOLE;
                        let at = if generation == 0 {
                            if tail(this, p[0]).any(|b| (*b).made_by & Block::WHOLE != 0 && by(b) >= removed) {
                                None
                            } else {
                                Some(this)
                            }
                        } else {
                            tail(this, p[0])
                                .find(|b| (**b).generation == generation && by(*b) < removed)
                                .map(|b| b.cast())
                        };
                        match at {
                            Some(b) => wr!(i.a, b.add(offset)),
                            None => pc = pc.add(1),
                        }
                    }
                    Op::TagMap => {
                        let p = &(&(*f).pool)[i.c as usize..];
                        let tag = rd!(u8, i.b) as u32;
                        match p[1..1 + 2 * p[0] as usize].chunks(2).find(|c| c[0] == tag) {
                            Some(c) => {
                                let v = c[1] as u64;
                                cp((&raw const v).cast(), at!(i.a), i.k as usize)
                            }
                            None => bad!("a value of a variant this code does not know"),
                        }
                    }
                    Op::TailFree => {
                        let this = rd!(*mut u8, i.a);
                        let all: Vec<_> = tail(this, i.b).collect();
                        ptr::write(this.add(i.b as usize).cast(), 0u64);
                        for b in all {
                            std::alloc::dealloc(
                                b.cast(),
                                Layout::from_size_align_unchecked((*b).size as usize, (*b).align as usize),
                            )
                        }
                    }
                    Op::Resume if i.k == 0 => return,
                    Op::Resume => panics::no_unwind(&(*f).name),
                    Op::Trap => bad!("{}", (&(*f).msgs)[i.a as usize]),
                    Op::Ret => {
                        let n = (*f).ret;
                        match n {
                            0 => {}
                            4 => ptr::write_unaligned(dst as *mut u32, rd!(u32, 0)),
                            8 => ptr::write_unaligned(dst as *mut u64, rd!(u64, 0)),
                            n => native::copy(base, dst, n as usize),
                        }
                        (*st).sp = base;
                        if (*st).frames.len() == depth {
                            return;
                        }
                        let r = &*(*st).frames.pop();
                        pc = r.pc;
                        f = r.f;
                        base = r.base;
                        dst = r.dst;
                    }
                }
            }
        }
    }
}
/// The records by name, with those of an enum's variants as `Enum::Variant`.
fn parts<'a>(tails: impl IntoIterator<Item = impl Pair<'a>>) -> HashMap<String, &'a Tail> {
    let mut out = HashMap::new();
    for x in tails {
        let (n, t) = x.pair();
        for v in &t.variants {
            out.insert(format!("{n}::{}", v.name), &v.body);
        }
        out.insert(n.clone(), t);
    }
    out
}
trait Pair<'a> {
    fn pair(self) -> (&'a String, &'a Tail);
}
impl<'a> Pair<'a> for (&'a String, &'a Tail) {
    fn pair(self) -> (&'a String, &'a Tail) {
        self
    }
}
impl<'a> Pair<'a> for &'a (String, Tail) {
    fn pair(self) -> (&'a String, &'a Tail) {
        (&self.0, &self.1)
    }
}
/// Holds the fields one patch added to one value. The fields follow.
#[repr(C)]
struct Block {
    next: *mut Block,
    generation: u32,
    /// The newest generation the code that made this block knew, and whether it made the whole value.
    made_by: u32,
    size: u32,
    align: u32,
}
impl Block {
    const WHOLE: u32 = 1 << 31;
}
/// The blocks of the value at `this`, whose tail is at offset `at`.
unsafe fn tail(this: *mut u8, at: u32) -> impl Iterator<Item = *mut Block> {
    unsafe {
        let mut b = (*(this.add(at as usize) as *const AtomicPtr<Block>)).load(Acquire);
        std::iter::from_fn(move || {
            let r = b;
            if r.is_null() {
                return None;
            }
            b = (*r).next;
            Some(r)
        })
    }
}
/// Adds a block unless another thread added one of the same generation first. Returns the one in use.
unsafe fn push(new: *mut Block, this: *mut u8, at: u32) -> *mut Block {
    unsafe {
        let head = &*(this.add(at as usize) as *const AtomicPtr<Block>);
        loop {
            let h = head.load(Acquire);
            // The one that lost is leaked; its fields have only just been made.
            if let Some(b) = tail(this, at).find(|b| (**b).generation == (*new).generation) {
                return b;
            }
            (*new).next = h;
            if head.compare_exchange(h, new, Release, Acquire).is_ok() {
                return new;
            }
        }
    }
}
/// Lane-wise vector operations. `c` packs the lane type and the vector size.
unsafe fn vector(n: u16, c: u32, out: *mut u8, arg: impl Fn(usize) -> *mut u8, word: impl Fn(usize) -> u32) {
    unsafe {
        let (t, total) = ((c >> 16) as u16, (c & 0xffff) as usize);
        let w = sc::size(t) as usize;
        let lanes = total / w;
        let set = |j: usize| *arg(0).add(j * w + w - 1) & 0x80 != 0; // lane sign bit; masks are all ones or all zeros
        match n {
            intr::simd_splat => {
                for j in 0..lanes {
                    cp(arg(0), out.add(j * w), w)
                }
            }
            intr::simd_extract => cp(arg(0).add(arg(1).cast::<u32>().read_unaligned() as usize * w), out, w),
            intr::simd_cast => {
                let to = word(1) as u16;
                for j in 0..lanes {
                    cast(t << 8 | to, out.add(j * sc::size(to) as usize), arg(0).add(j * w))
                }
            }
            intr::simd_bitmask => {
                let mut m = 0u64;
                for j in 0..lanes {
                    m |= (set(j) as u64) << j
                }
                cp((&raw const m).cast(), out, word(1) as usize)
            }
            intr::simd_reduce_all => *out = (0..lanes).all(set) as u8,
            intr::simd_reduce_any => *out = (0..lanes).any(set) as u8,
            intr::simd_reduce_max | intr::simd_reduce_min => {
                let mut best = 0;
                for j in 1..lanes {
                    let mut less = 0u8;
                    binary(
                        bin::LT << 8 | t,
                        &mut less,
                        arg(0).add(best * w),
                        arg(0).add(j * w).cast_const(),
                    );
                    if (less != 0) == (n == intr::simd_reduce_max) {
                        best = j
                    }
                }
                cp(arg(0).add(best * w), out, w)
            }
            intr::simd_shuffle => {
                let mut r = [0u8; 64];
                let k = arg(2).cast::<u32>(); // as many indices as result lanes; the caller sized `out` from the result type
                for j in 0..word(3) as usize {
                    let x = k.add(j).read_unaligned() as usize;
                    cp(
                        if x < lanes {
                            arg(0).add(x * w)
                        } else {
                            arg(1).add((x - lanes) * w)
                        },
                        r.as_mut_ptr().add(j * w),
                        w,
                    )
                }
                cp(r.as_ptr(), out, word(3) as usize * w)
            }
            intr::simd_umaxp => {
                let (mut r, m) = ([0u8; 16], |a: *mut u8, j: usize| (*a.add(j)).max(*a.add(j + 1)));
                for j in 0..8 {
                    r[j] = m(arg(0), j * 2);
                    r[j + 8] = m(arg(1), j * 2)
                }
                cp(r.as_ptr(), out, 16)
            }
            _ => {
                let k = match n {
                    intr::simd_eq => bin::EQ,
                    intr::simd_ne => bin::NE,
                    intr::simd_ge => bin::GE,
                    intr::simd_gt => bin::GT,
                    intr::simd_lt => bin::LT,
                    intr::simd_le => bin::LE,
                    intr::simd_or => bin::OR,
                    intr::simd_and => bin::AND,
                    intr::simd_xor => bin::XOR,
                    intr::simd_add => bin::ADD,
                    intr::simd_sub => bin::SUB,
                    intr::simd_shl => bin::SHL,
                    intr::simd_shr => bin::SHR,
                    n => panic!("vector operation {}", INTRINSICS[n as usize]),
                };
                for j in 0..lanes {
                    let mut v = [0u8; 16];
                    binary(
                        k << 8 | t,
                        v.as_mut_ptr(),
                        arg(0).add(j * w),
                        arg(1).add(j * w).cast_const(),
                    );
                    if (bin::EQ..=bin::GT).contains(&k) {
                        v = [if v[0] != 0 { 255 } else { 0 }; 16]
                    }
                    cp(v.as_ptr(), out.add(j * w), w)
                }
            }
        }
    }
}
