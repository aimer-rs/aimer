//! Frees code that nothing can run any more, and gives its place to new code.
//!
//! Threads read the function table without locks, so a function that was replaced may still be running, or about to:
//! between looking a function up and entering it, a thread leaves no trace. [`Pin`] marks the time a thread spends
//! in interpreted code. A replaced function is freed once every other thread has been outside since then. What the
//! loading thread itself runs is known exactly, because it does nothing else meanwhile.
//!
//! A function that is in the program no more keeps its place as long as anything leads to it. Entry points and
//! vtables count as in use for good: compiled code may have kept them, for example as a callback.
use super::{ALL, LFunc, Loader, NO_DROP, Slot, Stack, Vm, stack};
use aimer_bytecode::{Data, HashMap, Op, Ref};
use std::{
    ptr,
    sync::atomic::{
        AtomicU64,
        Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst},
        fence,
    },
};

/// How the names of statics begin.
pub const STATIC: &str = "static:";
/// Goes up with every change of the function table.
static EPOCH: AtomicU64 = AtomicU64::new(1);

/// Held by a thread from before it looks up the first function until it leaves interpreted code.
pub struct Pin(*const AtomicU64);
impl Pin {
    /// # Safety
    /// `st` is the stack of this thread.
    #[inline]
    pub unsafe fn new(st: *mut Stack) -> Pin {
        // SAFETY: stacks are never freed.
        let pinned = unsafe { &(*st).pinned };
        if pinned.load(Relaxed) != 0 {
            // Compiled code in between called back.
            return Pin(ptr::null());
        }
        pinned.store(EPOCH.load(Acquire), Release);
        // Either this thread sees the new table, or the loader sees this thread.
        fence(SeqCst);
        Pin(pinned)
    }
}
impl Drop for Pin {
    #[inline]
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: as in `new`.
            unsafe { (*self.0).store(0, Release) }
        }
    }
}

/// Whether every thread but `me` has been outside interpreted code since `epoch`.
fn others_left(me: *mut Stack, epoch: u64) -> bool {
    let all = ALL.lock().expect("nothing panics while holding it");
    all.0.iter().all(|s| {
        // SAFETY: stacks are never freed.
        let at = unsafe { (**s).pinned.load(Acquire) };
        *s == me || at == 0 || at > epoch
    })
}

/// How much code is in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct Usage {
    /// The places in the function table that are taken.
    pub places: usize,
    /// Functions that were replaced and wait for a thread to leave them.
    pub waiting: usize,
    /// Entry points that were given out.
    pub entries: usize,
}

impl Vm {
    #[doc(hidden)]
    pub fn usage(&self) -> Usage {
        let l = self.loader.lock().expect("nothing panics while holding it");
        Usage {
            places: l.funcs - l.free.len(),
            waiting: l.retired.len(),
            entries: l.slots,
        }
    }
    /// Finds out which of these new constants lead to nothing of the app. The code has to be in the table already.
    pub(super) fn find_library_constants<'a>(&self, l: &mut Loader, new: impl Iterator<Item = &'a Data> + Clone) {
        for d in new.clone() {
            l.datas.get_mut(&d.name).expect("it was just made").library = !d.name.starts_with(STATIC)
        }
        // Until none is left that leads to one that does not count, in whatever order they come.
        loop {
            let library = |r: &Ref| match r {
                // SAFETY: only the loader frees functions, and vtables are never freed.
                Ref::Fn(s) => unsafe { self.func(l.names[s]).as_ref().is_some_and(|f| f.library) },
                Ref::Dyn(s) => unsafe { (*l.dyns[s]).library },
                Ref::Data(s) => l.datas[s].library,
                _ => true,
            };
            let not = |d: &&Data| l.datas[&d.name].library && !d.relocs.iter().all(|(_, (r, _))| library(r));
            let found: Vec<&Data> = new.clone().filter(not).collect();
            if found.is_empty() {
                break;
            }
            for d in found {
                l.datas.get_mut(&d.name).expect("it was just made").library = false
            }
        }
        // The program may write to what a static points to. After a restart it expects the value from the source.
        let by_name: HashMap<&str, &Data> = new.clone().map(|d| (d.name.as_str(), d)).collect();
        let mut todo: Vec<&Data> = new.filter(|d| d.name.starts_with(STATIC)).collect();
        while let Some(d) = todo.pop() {
            for (_, (r, _)) in &d.relocs {
                if let Ref::Data(s) = r
                    && let Some(m) = l.datas.get_mut(s)
                    && std::mem::take(&mut m.library)
                {
                    todo.extend(by_name.get(s.as_str()))
                }
            }
        }
    }
    /// Takes over functions that are in the table no more.
    pub(super) fn retire(l: &mut Loader, replaced: Vec<*mut LFunc>) {
        if replaced.is_empty() {
            return;
        }
        fence(SeqCst);
        let epoch = EPOCH.fetch_add(1, AcqRel);
        l.retired.extend(replaced.into_iter().map(|f| (f, epoch)))
    }
    /// Frees the retired functions that no thread can be running.
    pub(super) fn free_retired(l: &mut Loader) {
        if l.retired.is_empty() {
            return;
        }
        let me = stack();
        fence(SeqCst);
        // SAFETY: this is the stack of this thread, and everything on it is still in memory.
        let mine = unsafe { (*me).frames.running() };
        // They are in the order of their epochs, and there are few of those.
        let mut last = (0, false);
        l.retired.retain(|&(f, epoch)| {
            if last.0 != epoch {
                last = (epoch, others_left(me, epoch))
            }
            let free = last.1 && !mine.contains(&f.cast_const());
            if free {
                // SAFETY: made from a `Box`, out of the table, and no thread has it.
                drop(unsafe { Box::from_raw(f) })
            }
            !free
        })
    }
    /// Frees the functions that `roots`, entry points, vtables and running code do not lead to. Does nothing while
    /// another thread runs interpreted code, as that may call any of them next; the next load tries again.
    pub(super) fn sweep(&self, l: &mut Loader, roots: Vec<usize>) {
        let me = stack();
        fence(SeqCst);
        // A thread that comes in after this does so through something that is kept.
        if !others_left(me, u64::MAX) {
            return;
        }
        let mut kept = vec![false; l.funcs];
        // SAFETY: what is in the table or retired is in memory, and only the loader, which is locked, frees it.
        unsafe {
            let mut todo = (*me).frames.running();
            for f in &todo {
                let id = (**f).id;
                kept[id] |= ptr::eq(self.func(id), *f)
            }
            todo.extend(l.retired.iter().map(|r| r.0.cast_const()));
            let given = (0..l.slots).filter_map(|n| match self.slot(n) {
                Slot::Func { id, .. } => Some(*id),
                Slot::Drop(d) => Some((**d).drop.load(Acquire)).filter(|d| *d != NO_DROP),
            });
            let mut keep = |id: usize, todo: &mut Vec<*const LFunc>| {
                if !std::mem::replace(&mut kept[id], true) && !self.func(id).is_null() {
                    todo.push(self.func(id))
                }
            };
            roots.into_iter().chain(given).for_each(|id| keep(id, &mut todo));
            while let Some(f) = todo.pop() {
                for i in &(*f).ins {
                    if i.op == Op::Call {
                        keep(i.a as usize, &mut todo)
                    }
                }
            }
            for (id, _) in kept.iter().enumerate().filter(|k| !k.1) {
                let f = self.funcs[id].swap(ptr::null_mut(), AcqRel);
                if !f.is_null() {
                    drop(Box::from_raw(f));
                    l.free.push(id)
                }
            }
        }
        l.names.retain(|_, id| kept[*id]);
        l.sweep = false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Symbols, vm};
    use aimer_bytecode::{Dyn, Func, Ins, Module, Thunk, Update};
    use std::sync::{Mutex, MutexGuard, mpsc};

    /// One interpreter per process, so one test at a time. Leaves it without a program.
    fn begin() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: no names, so no address is read.
        Vm::install(unsafe { Symbols::new("", ptr::null()) });
        restart_with(vec![func("app::last", 0, &[])]);
        // Something goes away, so what the test before this left of library code does as well.
        load(with(vec![]));
        guard
    }
    fn ins(op: Op, k: u16, a: u32, b: u32) -> Ins {
        Ins { op, k, a, b, c: 0 }
    }
    /// Returns `n` after calling `calls`.
    fn func(name: &str, n: u32, calls: &[&str]) -> Func {
        let mut code: Vec<Ins> = (0..calls.len()).map(|i| ins(Op::Call, 0, i as u32, 0)).collect();
        // Their results go where the own result is written afterwards.
        code.extend([ins(Op::Imm, 4, 0, n), ins(Op::Ret, 0, 0, 0)]);
        Func {
            name: name.into(),
            hash: n as u64 + 1,
            frame: 16,
            ret: 4,
            ins: code,
            refs: calls.iter().map(|c| Ref::Fn(c.to_string())).collect(),
            ..Func::default()
        }
    }
    fn library(f: Func) -> Func {
        Func { library: true, ..f }
    }
    fn with(funcs: Vec<Func>) -> Module {
        Module {
            funcs,
            ..Module::default()
        }
    }
    fn load(module: Module) {
        try_load(module).expect("a good module")
    }
    fn try_load(module: Module) -> Result<(), String> {
        let update = Update {
            version: 1,
            base: None,
            module,
            removed: vec![],
        };
        vm().load(update).map(drop)
    }
    fn restart_with(funcs: Vec<Func>) {
        vm().restart();
        load(with(funcs))
    }
    fn id(name: &str) -> usize {
        vm().id(name).expect("a loaded function")
    }
    fn run(id: usize) -> u32 {
        let mut out = 0u32;
        // SAFETY: made by `func`.
        unsafe { vm().call(id, &[], (&raw mut out).cast()) };
        out
    }
    fn places() -> usize {
        vm().usage().places
    }

    #[test]
    fn restarts_do_not_use_up_the_table() {
        let _one = begin();
        let app = |n| {
            vec![
                func("app::a", n, &["app::b", "lib::c"]),
                func("app::b", n, &[]),
                library(func("lib::c", 7, &[])),
            ]
        };
        restart_with(app(1));
        let (before, c) = (places(), id("lib::c"));
        for n in 2..50 {
            restart_with(app(n));
            assert_eq!((run(id("app::a")), run(id("app::b"))), (n, n));
            assert_eq!(id("lib::c"), c, "library code stays where it is");
            assert_eq!(places(), before)
        }
    }

    #[test]
    fn code_with_an_entry_point_outlives_the_restart_with_all_it_calls() {
        let _one = begin();
        let before = places();
        let callback = Thunk {
            func: "app::callback".into(),
            abi: vec![],
        };
        let funcs = vec![
            func("app::callback", 1, &["app::inner"]),
            func("app::inner", 2, &[]),
            func("app::other", 3, &[]),
        ];
        load(Module {
            thunks: vec![callback],
            ..with(funcs)
        });
        let (callback, inner) = (id("app::callback"), id("app::inner"));
        restart_with(vec![func("app::callback", 4, &[]), func("app::new", 5, &[])]);
        assert_ne!(id("app::callback"), callback, "old values keep their old code");
        assert_eq!((run(callback), run(inner)), (1, 2));
        assert_eq!(run(id("app::callback")), 4);
        assert_eq!(places(), before + 4, "only `other` is gone");
    }

    #[test]
    fn the_destructor_in_a_vtable_outlives_the_restart() {
        let _one = begin();
        let table = Dyn {
            name: "app::T as Trait".into(),
            trait_: "Trait".into(),
            size: 4,
            align: 4,
            drop: Some("app::drop".into()),
            methods: vec![],
            library: false,
        };
        load(Module {
            dyns: vec![table],
            ..with(vec![func("app::drop", 6, &[])])
        });
        let drop = id("app::drop");
        restart_with(vec![func("app::x", 1, &[])]);
        assert_eq!(run(drop), 6);
    }

    #[test]
    fn library_code_that_changed_is_not_put_in_the_place_of_the_old() {
        let _one = begin();
        let callback = Thunk {
            func: "lib::f".into(),
            abi: vec![],
        };
        load(Module {
            thunks: vec![callback],
            ..with(vec![library(func("lib::f", 1, &[]))])
        });
        let old = id("lib::f");
        restart_with(vec![library(func("lib::f", 2, &[]))]);
        assert_ne!(id("lib::f"), old);
        assert_eq!((run(old), run(id("lib::f"))), (1, 2));
    }

    #[test]
    fn replaced_and_removed_code_is_freed_after_a_reload() {
        let _one = begin();
        load(with(vec![func("app::a", 1, &["app::gone"]), func("app::gone", 1, &[])]));
        let (a, before) = (id("app::a"), places());
        load(with(vec![func("app::a", 2, &[])]));
        assert_eq!((id("app::a"), run(a)), (a, 2));
        assert_eq!((places(), vm().usage().waiting), (before - 1, 0));
        assert_eq!(vm().id("app::gone"), None);
        load(with(vec![func("app::a", 3, &["app::gone"]), func("app::gone", 4, &[])]));
        assert_eq!((run(a), run(id("app::gone"))), (3, 4));
    }

    #[test]
    fn code_stays_while_another_thread_is_inside() {
        let _one = begin();
        load(with(vec![func("app::a", 1, &["app::gone"]), func("app::gone", 1, &[])]));
        let before = places();
        let ((inside, is_inside), (leave, may_leave)) = (mpsc::channel(), mpsc::channel::<()>());
        let thread = std::thread::spawn(move || {
            // SAFETY: the stack of this thread.
            let outer = unsafe { Pin::new(stack()) };
            // Compiled code calls back, which must not end the outer call.
            assert_eq!(run(id("app::a")), 1);
            inside.send(()).unwrap();
            may_leave.recv().unwrap();
            drop(outer);
            inside.send(()).unwrap();
            // It lives on, but outside.
            may_leave.recv().unwrap_err();
        });
        is_inside.recv().unwrap();
        load(with(vec![func("app::a", 2, &[])]));
        assert_eq!((places(), vm().usage().waiting), (before, 1));
        leave.send(()).unwrap();
        is_inside.recv().unwrap();
        load(with(vec![func("app::a", 2, &[])]));
        assert_eq!((places(), vm().usage().waiting), (before - 1, 0));
        drop(leave);
        thread.join().unwrap();
    }

    #[test]
    fn a_full_table_is_an_error_that_changes_nothing() {
        let _one = begin();
        load(with(vec![func("app::a", 1, &[])]));
        let free = crate::MAX_FUNCS - places();
        let many = (0..=free).map(|n| Func {
            name: format!("app::f{n}"),
            ..Func::default()
        });
        let why = try_load(with(many.collect())).unwrap_err();
        assert!(why.contains("start the program again"), "{why}");
        assert_eq!(run(id("app::a")), 1);
    }

    #[test]
    fn library_constants_stay_and_what_belongs_to_the_app_does_not() {
        let _one = begin();
        let data = |name: &str, to: Option<Ref>| Data {
            name: name.into(),
            align: 8,
            bytes: vec![0; 8],
            relocs: to.map(|r| (0, (r, 0))).into_iter().collect(),
        };
        let to = |name: &str| Some(Ref::Data(name.into()));
        let module = || Module {
            // What points to another comes first, as the driver writes them.
            datas: vec![
                data("data:outer", to("data:inner")),
                data("data:inner", None),
                data("data:app", to("data:callback")),
                data("data:callback", Some(Ref::Fn("app::f".into()))),
                data("static:S", to("data:behind")),
                data("data:behind", None),
            ],
            thunks: vec![Thunk {
                func: "app::f".into(),
                abi: vec![],
            }],
            ..with(vec![func("app::f", 1, &[])])
        };
        let addresses = || {
            let l = vm().loader.lock().unwrap();
            [
                "data:outer",
                "data:inner",
                "data:app",
                "data:callback",
                "static:S",
                "data:behind",
            ]
            .map(|n| l.datas[n].at as usize)
        };
        load(module());
        let old = addresses();
        vm().restart();
        load(module());
        let new = addresses();
        let same: Vec<bool> = old.iter().zip(&new).map(|(a, b)| a == b).collect();
        assert_eq!(same, [true, true, false, false, false, false]);
    }

    /// Threads run code that is replaced and freed under them all the time.
    #[test]
    fn threads_never_meet_freed_code() {
        let _one = begin();
        let app = |n: u32| {
            let calls: Vec<String> = (0..8).map(|i| format!("app::part{i}")).collect();
            let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
            let mut all = vec![func("app::root", 1000, &calls)];
            all.extend(calls.iter().map(|c| func(c, n, &["app::leaf"])));
            all.push(func("app::leaf", n, &[]));
            all
        };
        load(with(app(0)));
        let (root, before) = (id("app::root"), places());
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        let mut runs = 0u64;
                        while !done.load(Relaxed) {
                            assert_eq!(run(root), 1000);
                            runs += 1
                        }
                        runs
                    })
                })
                .collect();
            let mut most = 0;
            for n in 1..3000 {
                load(with(app(n)));
                most = most.max(vm().usage().waiting)
            }
            done.store(true, Relaxed);
            let runs: Vec<u64> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            assert!(runs.iter().all(|r| *r > 0));
            assert!(most < 9 * 2999, "nothing was freed while they ran");
        });
        load(with(app(0)));
        assert_eq!((places(), vm().usage().waiting), (before, 0));
    }
}
