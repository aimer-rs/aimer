#![allow(static_mut_refs, clippy::all)]
use bc::Program;
use vm::{Patch, Vm, vm};
#[path = "../../user/app_v1.rs"]
mod app;
#[path = "../../user/bench.rs"]
mod bench;
#[path = "../../user/features.rs"]
#[allow(dead_code, unused)]
mod features;

/// Loads a module. With `CHANGES` in the environment, only what changed since the one that runs, if that is known:
/// both ways must lead to the same output.
fn load(p: &str) -> Result<Patch, String> {
    thread_local!(static SEEN: std::cell::RefCell<Vec<Program>> = const { std::cell::RefCell::new(vec![]) });
    let bytes = std::fs::read(p).unwrap_or_else(|e| panic!("{p}: {e}"));
    let read = |b: &[u8]| vm().read(b).unwrap_or_else(|e| panic!("{p}: {e}"));
    let whole = read(&bytes);
    let functions = whole.module.funcs.len();
    if std::env::var_os("CHANGES").is_none() {
        return vm().load(whole);
    }
    let update = SEEN.with_borrow_mut(|seen| {
        let new = Program::new(bytes).unwrap();
        let old = seen.iter().find(|p| p.version() == vm().version());
        let update = old.map_or(whole, |old| read(&new.since(old)));
        seen.push(new);
        update
    });
    let mut p = vm().load(update)?;
    // A change does not mention the others.
    p.same = functions - p.changed.len() - p.moved - p.added;
    Ok(p)
}
fn run<R>(name: &str) -> R {
    let id = vm()
        .id(name)
        .unwrap_or_else(|| panic!("no function {name}"));
    let mut r = std::mem::MaybeUninit::<R>::uninit();
    unsafe {
        vm().call(id, &[], r.as_mut_ptr().cast());
        r.assume_init()
    }
}
fn attempt<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|e| {
        e.downcast_ref::<String>()
            .cloned()
            .or(e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()
    })
}
fn show(l: &str, r: &Result<Patch, String>) {
    match r {
        Ok(p) => println!(
            "{l}: {} replaced, {} new, {} unchanged, {} bytes of new code {:?}",
            p.changed.len(),
            p.added,
            p.same + p.moved,
            p.bytes,
            p.changed
        ),
        Err(e) => println!("{l}: REFUSED, {e}"),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if std::env::var_os("SHOW").is_none() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    Vm::install(vm::symbols!());
    let dir = &a[2];
    let f = |n: &str| format!("{dir}/{n}.abc");
    match a[1].as_str() {
        "features" => {
            load(&f("features")).unwrap();
            let (mut ok, mut bad) = (0, 0);
            macro_rules! t { ($($n:ident)*) => { $( let (v, n) = (attempt(|| run::<String>(concat!("features::", stringify!($n)))), attempt(features::$n));
                let same = match (&v, &n) { (Ok(a), Ok(b)) => a == b, (Err(a), Err(b)) => a.starts_with(b.split(':').next().unwrap()), _ => false }; if same { ok += 1 } else { bad += 1 }
                println!("{} {:18} vm={:?}{}", if same { "ok  " } else { "FAIL" }, stringify!($n), v, if same { String::new() } else { format!(" native={n:?}") }); )* } }
            if let Some(n) = a.get(3) {
                println!(
                    "{n}: {:?}",
                    attempt(|| run::<String>(&format!("features::{n}")))
                );
                return;
            }
            t!(native_call callback generics errors vectors iterators dynamic enums strings function_pointers floats sorting debug_format hash_map overflow_panics user_display drop_order string_map slices wide_ints boxed_closures btree parse_std index_panics abi_scalars abi_aggregates abi_pairs abi_callbacks native_panics panic_round_trip spill_calls spill_callbacks c_structs rc_dyn any_types atomics atomics_that_compare catches once_boxed constructors functions_by_name same_names_in_blocks thread_locals thread_locals_alike upcasting threads async_blocks vectors_of_the_processor assembly_of_the_processor text_scan closures_in_generics panics_nested panics_in_threads panics_resumed panics_in_async panics_in_drop panics_poison unwinds_in_order unwinds_through_compiled unwinds_out_of_drop unwinds_release_locks unwinds_futures inlined_values inlined_numbers inlined_comparisons inlined_matches inlined_callers inlined_panics caller_lines panic_lines index_messages wide_matches constant_tests);
            println!("{ok} match native, {bad} do not");
            let deep = attempt(|| run::<String>("features::overflow_unwinds"));
            println!("stack overflow: {deep:?}");
            bad += (deep.as_deref() != Ok("[true, true]")) as i32;
            if bad > 0 {
                std::process::exit(1)
            }
        }
        "reload" => {
            show("load v1", &load(&f("app_v1")));
            let mut ui: mini::App = run("app::start");
            let mut nat = app::start();
            for _ in 0..2 {
                let (x, y) = (ui.render(), nat.render());
                println!("  {x}");
                assert_eq!(x, y, "VM and native output differ");
                ui.press("+");
                nat.press("+");
            }
            show("patch v2", &load(&f("app_v2")));
            println!("  {}", ui.render());
            ui.press("+");
            println!("  {}", ui.render());
            show(
                "patch v3 (field added)",
                &load(&f("app_v3_layout")),
            );
            println!("  {}   (still running)", ui.render());
            drop(ui);
            vm().restart();
            show(
                "patch v3 after state reset",
                &load(&f("app_v3_layout")),
            );
            let mut ui: mini::App = run("app::start");
            println!("  {}", ui.render());
            drop(ui);
            drop(nat);
            vm().restart();
            load(&f("app_v1")).unwrap();
            // The same source with a line added at the top: panics name other lines, and nothing was edited.
            let moved = load(&f("app_moved")).unwrap();
            println!("  moved down: {:?} edited, some moved: {}", moved.changed, moved.moved > 0);
            load(&f("app_v1")).unwrap();
            let p = f("app_v2");
            mini::on_reload_point(Box::new(move || {
                show(
                    "  swap while long_running is on the stack",
                    &load(&p),
                )
            }));
            println!("  long_running: {}", run::<String>("app::long_running"));
        }
        // A program keeps running while its structs gain and lose fields.
        "tail" => {
            let patch = |n: &str| {
                let r = load(&f(n));
                show(
                    n,
                    &r.as_ref()
                        .map(|p| Patch {
                            changed: vec![],
                            ..Patch {
                                added: p.added,
                                moved: p.moved,
                                same: p.same,
                                bytes: p.bytes,
                                changed: vec![],
                            }
                        })
                        .map_err(|e| e.clone()),
                );
                r.is_ok()
            };
            let log = || println!("    log: {}", run::<String>("tail::logged"));
            assert!(patch("tail_v1"));
            let mut a: mini::App = run("tail::start");
            let mut b: mini::App = run("tail::start");
            let untouched: mini::App = run("tail::start");
            println!("  a {}", a.render());
            a.press("+");
            println!("  a {}", a.render());
            for n in ["tail_nodefault", "tail_v2"] {
                patch(n);
            }
            println!("  a {}", a.render());
            println!("  a {}", a.render());
            println!("  b {}", b.render());
            println!("  {}", run::<String>("tail::fresh"));
            log();
            let mut c: mini::App = run("tail::start");
            println!("  c {}", c.render());
            assert!(patch("tail_v3"));
            let mut d: mini::App = run("tail::start");
            a.press("+");
            for (n, x) in [("a", &mut a), ("b", &mut b), ("c", &mut c), ("d", &mut d)] {
                println!("  {n} {}", x.render());
            }
            println!("  {}", run::<String>("tail::fresh"));
            log();
            for (n, x) in [
                ("a", a),
                ("b", b),
                ("c", c),
                ("d", d),
                ("untouched", untouched),
            ] {
                drop(x);
                println!("  dropped {n}");
                log()
            }
            if !patch("tail_const") {
                vm().restart();
                assert!(patch("tail_const"))
            }
            println!("  constant {}", run::<u32>("tail::constant"));
            let mut e: mini::App = run("tail::start");
            println!("  e {}", e.render());
            drop(e);
            vm().restart();
            assert!(patch("tail_race_v1"));
            run::<u32>("tail::make");
            println!("  {}", run::<String>("tail::race"));
            assert!(patch("tail_race_v2"));
            println!("  {}", run::<String>("tail::race"));
        }
        "generic" => {
            let patch = |n: &str| match load(&f(n)) {
                Ok(_) => {
                    println!("{n}: loaded");
                    true
                }
                Err(e) => {
                    println!("{n}: REFUSED, {e}");
                    false
                }
            };
            let log = || println!("    log: {}", run::<String>("gen_::logged"));
            patch("gen_v1");
            let mut a: mini::App = run("gen_::start");
            println!("  a {}", a.render());
            let idle: mini::App = run("gen_::start");
            patch("gen_v2");
            println!("  a {}", a.render());
            println!("  a {}", a.render());
            let mut b: mini::App = run("gen_::start");
            println!("  b {}", b.render());
            log();
            patch("gen_v3");
            println!("  a {}", a.render());
            println!("  b {}", b.render());
            log();
            patch("gen_nodefault");
            println!("  a {}", a.render());
            drop(a);
            println!("  dropped a");
            log();
            drop(b);
            println!("  dropped b");
            log();
            drop(idle);
            println!("  dropped idle");
            log();
        }
        "enum" => {
            let patch = |n: &str| match load(&f(n)) {
                Ok(_) => {
                    println!("{n}: loaded");
                    true
                }
                Err(e) => {
                    println!("{n}: REFUSED, {e}");
                    false
                }
            };
            let log = || println!("    log: {}", run::<String>("en::logged"));
            patch("enum_v1");
            let mut a: mini::App = run("en::start");
            println!("  a {}", a.render());
            let idle: mini::App = run("en::start");
            patch("enum_v2");
            println!("  a {}", a.render());
            println!("  a {}", a.render());
            let mut b: mini::App = run("en::start");
            println!("  b {}", b.render());
            log();
            patch("enum_v3");
            println!("  a {}", a.render());
            println!("  a {}", a.render());
            println!("  b {}", b.render());
            drop(a);
            println!("  dropped a");
            log();
            drop(b);
            println!("  dropped b");
            log();
            drop(idle);
            println!("  dropped idle");
            log();
            patch("enum_gone");
            vm().restart();
            patch("enum_gone");
            let mut c: mini::App = run("en::start");
            println!("  c {}", c.render());
        }
        // Old code that uses a removed field must not meet a value that never had it.
        "stale" => {
            let patch = |n: &str| match load(&f(n)) {
                Ok(_) => {
                    println!("{n}: loaded");
                    true
                }
                Err(e) => {
                    println!("{n}: REFUSED, {e}");
                    false
                }
            };
            for n in ["stale_callback", "stale_same", "stale_generic"] {
                patch(&format!("{n}_v1"));
                run::<u32>("stale::add");
                let mut ui: mini::App = run("stale::start");
                ui.render();
                patch(&format!("{n}_v2"));
                run::<u32>("stale::add");
                ui.press("show");
                println!("  old button shows {:?}", run::<String>("stale::seen"));
                drop(ui);
                vm().restart()
            }
            patch("stale_frame_v1");
            let p = f("stale_frame_v2");
            mini::on_reload_point(Box::new(move || match load(&p) {
                Ok(_) => println!("  while running: loaded"),
                Err(e) => println!("  while running: REFUSED, {e}"),
            }));
            println!("  {}", run::<String>("stale::work"));
            patch("stale_frame_v2");
            println!("  {}", run::<String>("stale::work"));
            vm().restart();
            patch("stale_enum_v1");
            let p = f("stale_enum_v2");
            mini::on_reload_point(Box::new(move || match load(&p) {
                Ok(_) => println!("  while running: loaded"),
                Err(e) => println!("  while running: REFUSED, {e}"),
            }));
            println!("  {}", run::<String>("stale::work"));
            patch("stale_enum_v2");
            println!("  {}", run::<String>("stale::work"));
            vm().restart();
            patch("stale_thread_v1");
            run::<u32>("stale::begin");
            patch("stale_thread_v2");
            println!("  thread saw {:?}", run::<String>("stale::end"));
            std::thread::sleep(std::time::Duration::from_millis(50));
            patch("stale_thread_v2");
            println!("  {}", run::<String>("stale::now"));
            vm().restart();
            // A waiting async function goes on with the code that knows what it holds.
            patch("stale_async_v1");
            run::<u32>("stale::begin");
            patch("stale_async_v2");
            println!("  waited: {}", run::<String>("stale::end"));
            run::<u32>("stale::begin");
            println!("  new: {}", run::<String>("stale::end"));
        }
        // The code that changes is in another crate than the app's.
        "member" => {
            let report = || println!("  {}", run::<String>("member_app::report"));
            show("v1", &load(&f("member_v1")).map(|p| Patch { bytes: 0, ..p }));
            report();
            let mut ui: mini::App = run("member_app::start");
            ui.render();
            ui.press("one pressed 0 at (3, 4)");
            run::<u32>("member_app::begin");
            println!("  {}", ui.render());
            let p = load(&f("member_v2")).unwrap();
            println!("v2: replaced {:?}", p.changed);
            report();
            println!("  {}", ui.render());
            ui.press("two pressed 5 at (3, 4)");
            println!("  {}", ui.render());
            println!("  waited: {}", run::<u32>("member_app::end"));
            println!("  {:?}", attempt(|| run::<u32>("member_app::fails")));
            // A static of the crate has another type.
            println!("v3: refused {}", load(&f("member_v3")).is_err());
            println!("  {}", ui.render());
            drop(ui);
            vm().restart();
            load(&f("member_v3")).unwrap();
            println!("  {}", run::<mini::App>("member_app::start").render());
        }
        "diff" => {
            load(&f(&a[3])).unwrap();
            show("diff", &load(&f(&a[4])))
        }
        "bench" => {
            load(&f("bench")).unwrap();
            macro_rules! b { ($($n:ident)*) => {{ $( { let id = vm().id(concat!("bench::", stringify!($n))).unwrap(); let mut s: Vec<f64> = (0..11).map(|_| { let t = std::time::Instant::now(); for _ in 0..1000 { let mut r = 0i32; unsafe { vm().call(id, &[], (&raw mut r).cast()) } assert_eq!(std::hint::black_box(r), bench::$n()); } t.elapsed().as_secs_f64() * 1e3 }).collect();
                s.sort_by(f64::total_cmp); println!("{:12} {:9.1} us/call", stringify!($n), s[5]); } )* }} }
            b!(locals branches calls recursion projections)
        }
        m => panic!("unknown mode {m}"),
    }
}
