//! Loading bytecode into the running app. All of this but [`submit`] belongs to the UI thread.
use crate::{
    app, assets, root,
    source::{answer, say},
};
use aimer_bytecode::Update;
use aimer_time::{Clock, Instant, SystemClock};
use aimer_vm::{Vm, vm};
use std::cell::{Cell, RefCell};
use std::mem::MaybeUninit;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static NAME: OnceLock<String> = OnceLock::new();
/// The newest bytecode nobody has looked at yet. An older one it replaces is not needed: each is the whole app, or a
/// change of the version that runs.
static ARRIVED: Mutex<Option<New>> = Mutex::new(None);
struct New {
    bytes: Vec<u8>,
    update: Update,
    note: String,
}
/// Why the app is blank.
enum Waiting {
    /// It is not.
    No,
    /// There is no code that can be used.
    ForCode,
    /// To start with this module, once the old widgets are gone.
    With(Vec<u8>),
    /// To start again with the code that runs, once the old widgets are gone.
    Again,
}
/// An app that panics this soon after it started again does so because of its code, not of the state it had.
const SOON: Duration = Duration::from_secs(3);
aimer_tls::thread_local! {
    static WAITING: RefCell<Waiting> = const { RefCell::new(Waiting::No) };
    /// When the app got a new state for the code that runs now.
    static RENEWED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// What [`update`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The app continues with the new code and its old state.
    Patched(String),
    /// The state does not fit the new code, for this reason. The app is blank until [`restart`], before which one
    /// frame must be drawn, so that the old widgets are gone.
    Restart(String),
    /// These bytes are no use here. The app continues with its old code. That also happens with a change that does
    /// not fit the state: only a whole module can start the app again.
    Refused(String),
}

pub(crate) fn start(name: &str, symbols: aimer_vm::Symbols) {
    assert!(NAME.set(name.to_owned()).is_ok(), "a program has one host");
    Vm::install(symbols)
}
fn read(bytes: &[u8]) -> Result<Update, String> {
    vm().read(bytes)
}
/// Installs a module and describes what changed, and says what of the app's `main` did.
fn install(update: Update) -> Result<(String, Main), String> {
    let start = Instant::now();
    vm().load(update).map(|p| {
        let main = format!("{}::main", NAME.get().expect("a host was made"));
        let main = Main {
            itself: p.changed.iter().any(|f| is_function(f, &main)),
            closures: p.changed.iter().any(|f| is_closure_in(f, &main)),
        };
        let moved = match p.moved {
            0 => String::new(),
            n => format!(" ({n} only moved)"),
        };
        let report = format!(
            "{} replaced, {} new, {} unchanged{moved}, {} KB in {:.1} ms",
            p.changed.len(),
            p.added,
            p.same + p.moved,
            p.bytes / 1024,
            start.elapsed().as_secs_f64() * 1e3
        );
        (report, main)
    })
}
/// What changed of the app's `main`.
struct Main {
    itself: bool,
    /// Something in a closure, which may be a setup.
    closures: bool,
}
/// Whether `name` is a closure in the function `path`.
fn is_closure_in(name: &str, path: &str) -> bool {
    name.strip_prefix(path)
        .is_some_and(|rest| rest.starts_with("::{closure"))
}
/// Whether `name`, which may end with a signature, is the function `path`.
fn is_function(name: &str, path: &str) -> bool {
    name.strip_prefix(path)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(" : "))
}
/// Loads bytecode without telling the widgets, and describes what changed.
pub fn load(bytes: &[u8]) -> Result<String, String> {
    install(read(bytes)?).map(|(report, _)| report)
}
/// Finds a function of the app without arguments whose result has the size of a `T`.
pub(crate) fn find<T>(function: &str) -> Option<usize> {
    let path = format!("{}::{function}", NAME.get().expect("a host was made"));
    let id = vm().id(&path)?;
    assert!(
        vm().takes_nothing_and_returns(id, size_of::<T>()),
        "`{path}` must take no arguments and return {}",
        std::any::type_name::<T>()
    );
    Some(id)
}
pub(crate) fn run<T>(id: usize) -> T {
    let mut out = MaybeUninit::<T>::uninit();
    // SAFETY: `find` checked the arguments and the size of the result. The app's own compiler checked nothing
    // about its type, so a wrong type of the same size is the one mistake that gets this far.
    unsafe {
        vm().call(id, &[], out.as_mut_ptr().cast());
        out.assume_init()
    }
}
/// Calls a function of the app by its path in the crate, for example `fonts::register`. It must take and return nothing.
///
/// # Panics
/// When there is no such function, or it panics.
pub fn call(function: &str) {
    run::<()>(find::<()>(function).unwrap_or_else(|| panic!("the app has no `{function}`")))
}

/// Whether the app is blank and waits for [`restart`] or for code it can use.
pub fn is_waiting() -> bool {
    WAITING.with_borrow(|w| !matches!(w, Waiting::No))
}
/// Lets the app begin blank, until a module arrives.
pub(crate) fn begin_blank() {
    WAITING.set(Waiting::ForCode)
}
/// Takes the first module instead of [`tick`], which only looks once there is a window. Returns whether one that
/// can be used arrived in time.
pub(crate) fn first(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        let new = ARRIVED.lock().expect("nothing panics while holding it").take();
        if let Some(new) = new {
            let result = install(new.update);
            answer();
            match result {
                Ok((report, _)) => {
                    say(&format!("started: {report}"));
                    WAITING.set(Waiting::No);
                    return true;
                }
                Err(e) => say(&e),
            }
        }
        std::thread::sleep(Duration::from_millis(5))
    }
    false
}
/// Replaces the app's code. Must not be called from a widget.
pub fn update(bytes: Vec<u8>) -> Outcome {
    match read(&bytes) {
        Ok(update) => replace(bytes, update),
        Err(e) => Outcome::Refused(e),
    }
}
fn replace(bytes: Vec<u8>, update: Update) -> Outcome {
    let whole = update.base.is_none();
    if is_waiting() {
        if !whole {
            return Outcome::Refused("the app starts again, which takes a whole module".into());
        }
        // The old widgets may still be there, and the state they hold is given up already.
        WAITING.set(Waiting::With(bytes));
        return Outcome::Restart("a restart was under way".into());
    }
    match install(update) {
        Ok((report, main)) => {
            // The state is older than this code.
            RENEWED.set(None);
            aimer_quiver::rebuild_all_widgets();
            if main.itself || main.closures {
                app::remake(main.closures)
            }
            Outcome::Patched(report)
        }
        // The app is better off with its old state and code until all of the new code is here.
        Err(why) if !whole => Outcome::Refused(why),
        Err(why) => {
            root::set_blank(true);
            WAITING.set(Waiting::With(bytes));
            Outcome::Restart(why)
        }
    }
}
/// Starts the app again with the newest bytecode, after [`Outcome::Restart`] and a drawn frame.
/// If that fails, the app stays blank and waits for better code.
pub fn restart() -> Result<String, String> {
    restart_at(SystemClock.now())
}
fn restart_at(now: Instant) -> Result<String, String> {
    if !root::is_blank() {
        return Err("the old widgets are still there".into());
    }
    let bytes = match WAITING.replace(Waiting::ForCode) {
        Waiting::With(bytes) => Some(bytes),
        Waiting::Again => None,
        other => {
            WAITING.set(other);
            return Err("nothing to restart with".into());
        }
    };
    app::end();
    let report = match bytes {
        Some(bytes) => {
            vm().restart();
            load(&bytes)?
        }
        None => "the same code with a new state".into(),
    };
    app::begin_again()?;
    RENEWED.set(Some(now));
    WAITING.set(Waiting::No);
    root::set_blank(false);
    Ok(report)
}
/// Hands new bytecode to the UI thread from any thread. A [`live`](crate::Root::live) root takes it between two frames.
/// `note` goes into the message about it.
pub fn submit(bytes: Vec<u8>, note: impl Into<String>) {
    // Reading takes longer than installing, so it happens on this thread.
    match read(&bytes) {
        Ok(update) => {
            *ARRIVED.lock().expect("nothing panics while holding it") = Some(New {
                bytes,
                update,
                note: note.into(),
            })
        }
        Err(e) => {
            say(&format!("refused, still running the last version: {e}"));
            answer()
        }
    }
}
/// Starts the app again after a panic while it was drawn, with the code it has: state from before an edit, such as a
/// list that code of today expects to be longer, is what a reload most often leaves wrong. If the new state
/// panics as well, the app stays blank until there is other code.
pub(crate) fn drawing_panicked(message: &str) {
    drawing_panicked_at(message, SystemClock.now())
}
fn drawing_panicked_at(message: &str, now: Instant) {
    if is_waiting() {
        // Widgets that are about to go, or those of another window. Why the app is blank was told already.
        return;
    }
    say(&format!("the app panicked while it was drawn: {message}"));
    let soon = RENEWED
        .get()
        .is_some_and(|then| now.saturating_duration_since(then) < SOON);
    WAITING.set(if soon {
        say("it had just started again, so it stays blank until the next change of its code");
        Waiting::ForCode
    } else {
        Waiting::Again
    });
    root::set_blank(true)
}
/// One look at what arrived, between frames, when the UI thread is in no interpreted code.
/// A restart takes two of these, with a drawn frame in between.
pub(crate) fn tick() {
    tick_by(&SystemClock)
}
fn tick_by(clock: &impl Clock) {
    // Before the code, which may name an asset that is new.
    assets::tick();
    let new = ARRIVED.lock().expect("nothing panics while holding it").take();
    if let Some(New { bytes, update, note }) = new {
        let (waited, whole) = (is_waiting(), update.base.is_none());
        match replace(bytes, update) {
            Outcome::Patched(report) => {
                say(&format!("{report}{note}"));
                answer()
            }
            // The answer comes after the restart.
            Outcome::Restart(why) if !waited => say(&why),
            Outcome::Restart(_) => {}
            // The other side sends the whole module next, and then the reason is told.
            Outcome::Refused(why) => {
                if whole {
                    say(&why)
                }
                answer()
            }
        }
    }
    let (with, again) = WAITING.with_borrow(|w| (matches!(w, Waiting::With(_)), matches!(w, Waiting::Again)));
    if root::is_blank() && (with || again) {
        match restart_at(clock.now()) {
            Ok(report) => say(&format!("restarted: {report}")),
            Err(e) => say(&e),
        }
        // The other side sent nothing for the same code, and could take an answer for one to something newer.
        if with {
            answer()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer_bytecode::{Func, Module, Program, Ser, seal};
    use aimer_container::ZeroSizedBox;
    use aimer_quiver::frame_panic::on_frame_panic;
    use aimer_quiver::{AimerApp, HeadlessAimerApp};
    use aimer_time::ManualClock;
    use aimer_widget::base::{BuildContext, ResolvedSize};
    use aimer_widget::{
        AnyElement, AnyWidget, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement, Widget,
    };
    use std::sync::MutexGuard;

    aimer_tls::thread_local! {
        /// How often the app was made.
        static MADE: Cell<usize> = const { Cell::new(0) };
        /// How often the app will panic when it is drawn.
        static BAD: Cell<usize> = const { Cell::new(0) };
        static CLOCK: ManualClock = ManualClock::new();
    }
    /// An app that may panic in its `paint`.
    struct Picture;
    impl Widget for Picture {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            Element::boxed(self)
        }
    }
    impl VisitorElement for Picture {}
    impl Rebuildable for Picture {}
    impl EventElement for Picture {}
    impl Element for Picture {
        fn name(&self) -> &'static str {
            "Picture"
        }
    }
    impl LayoutElement for Picture {
        fn computed_size(&self, ctx: &BuildContext) -> ResolvedSize {
            ctx.parent_size
        }
    }
    impl Drawable for Picture {
        fn update(&self, _ctx: &BuildContext) {}
        fn can_paint(&self, _ctx: &BuildContext) -> bool {
            true
        }
        fn paint_needs_recording(&self, _ctx: &BuildContext) -> bool {
            true
        }
        fn paint(&self, _ctx: &BuildContext) {
            if BAD.get() > 0 {
                BAD.set(BAD.get() - 1);
                panic!("a list is too short")
            }
        }
    }
    fn picture() -> AnyWidget {
        MADE.set(MADE.get() + 1);
        Widget::boxed(Picture)
    }
    /// Opens an app that is started again when drawing it panics, with [`CLOCK`] as the time.
    fn open_picture() -> HeadlessAimerApp<aimer_modal::ModalHost<crate::Root>> {
        BAD.set(0);
        on_frame_panic(Some(|message| drawing_panicked_at(message, CLOCK.with(Clock::now))));
        let mut app = AimerApp::start_headless(crate::Root::compiled(picture));
        app.render_frame();
        app
    }
    /// Draws a frame in which the app panics.
    fn draw_badly(app: &mut HeadlessAimerApp<aimer_modal::ModalHost<crate::Root>>) {
        BAD.set(1);
        aimer_quiver::rebuild_all_widgets();
        app.render_frame();
        assert_eq!(BAD.get(), 0, "the app was not drawn");
    }
    /// As much as a restart takes.
    fn go_on(app: &mut HeadlessAimerApp<aimer_modal::ModalHost<crate::Root>>) {
        app.render_frame();
        CLOCK.with(|c| tick_by(c));
        app.render_frame();
    }
    /// Stands in for the interpreted `root`: the modules here hold no code, only the layouts that decide what happens.
    fn app() -> AnyWidget {
        MADE.set(MADE.get() + 1);
        Widget::boxed(ZeroSizedBox)
    }
    /// A module whose type `State` has this layout.
    fn module(layout: u64) -> Vec<u8> {
        let module = Module {
            types: vec![("app::State".into(), layout)],
            ..Module::default()
        };
        let mut body = vec![];
        module.w(&mut body);
        seal("", &body)
    }
    /// One interpreter per process, so one test at a time. Leaves it as after loading `module(1)`.
    fn begin() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if NAME.get().is_none() {
            // SAFETY: no names, so no address is read.
            start("app", unsafe { aimer_vm::Symbols::new("", std::ptr::null()) });
        }
        ARRIVED.lock().expect("nothing panics while holding it").take();
        WAITING.set(Waiting::No);
        RENEWED.set(None);
        vm().restart();
        load(&module(1)).expect("a good module");
        guard
    }
    fn open() -> HeadlessAimerApp<aimer_modal::ModalHost<crate::Root>> {
        let mut app = AimerApp::start_headless(crate::Root::compiled(app));
        app.render_frame();
        app
    }

    #[test]
    fn a_fitting_module_is_patched_in() {
        let _one = begin();
        let _app = open();
        assert!(matches!(update(module(1)), Outcome::Patched(_)));
        assert!(!is_waiting());
    }

    #[test]
    fn a_new_asset_builds_the_widgets_again_and_keeps_the_code() {
        let _one = begin();
        let mut app = open_picture();
        let version = vm().version();
        assets::replace("tests/picture.png", b"new");
        CLOCK.with(|c| tick_by(c));
        // Only a widget that is built again is painted.
        BAD.set(1);
        app.render_frame();
        assert_eq!(BAD.get(), 0, "the widgets were not built again");
        assert_ne!(aimer_live_assets::revision("tests/picture.png"), 0);
        assert_eq!(vm().version(), version);
    }

    #[test]
    fn a_changed_layout_restarts_after_a_drawn_frame() {
        let _one = begin();
        let mut app = open();
        let made = MADE.get();
        assert!(matches!(update(module(2)), Outcome::Restart(why) if why.contains("State")));
        restart().expect_err("the old widgets are still in the tree");
        app.render_frame();
        assert!(root::is_blank());
        restart().expect("the old widgets are gone");
        app.render_frame();
        assert!(!root::is_blank() && !is_waiting());
        assert_eq!(MADE.get(), made + 1);
        assert!(matches!(update(module(2)), Outcome::Patched(_)));
    }

    #[test]
    fn a_panic_while_drawing_starts_the_app_again_with_the_same_code() {
        let _one = begin();
        let mut app = open_picture();
        let (made, version) = (MADE.get(), vm().version());
        draw_badly(&mut app);
        assert!(is_waiting());
        restart().expect_err("the old widgets are still in the tree");
        app.render_frame();
        assert!(root::is_blank());
        CLOCK.with(|c| tick_by(c));
        app.render_frame();
        assert!(!is_waiting() && !root::is_blank());
        assert_eq!((MADE.get(), vm().version()), (made + 1, version));
    }

    #[test]
    fn an_app_that_panics_again_at_once_is_blank_until_there_is_other_code() {
        let _one = begin();
        let mut app = open_picture();
        draw_badly(&mut app);
        go_on(&mut app);
        let made = MADE.get();
        CLOCK.with(|c| c.advance(SOON - Duration::from_millis(1)));
        draw_badly(&mut app);
        for _ in 0..5 {
            CLOCK.with(|c| c.advance(SOON));
            go_on(&mut app);
        }
        assert!(is_waiting() && root::is_blank());
        assert_eq!(MADE.get(), made, "it was started again");
        // What the other side sends after a save: a change first, and the whole module as that is refused.
        assert!(matches!(update(change(&module(1), &module(2))), Outcome::Refused(_)));
        submit(module(2), "");
        CLOCK.with(|c| tick_by(c));
        app.render_frame();
        assert!(!is_waiting() && !root::is_blank());
        assert_eq!(MADE.get(), made + 1);
    }

    #[test]
    fn a_later_panic_starts_the_app_again_once_more() {
        let _one = begin();
        let mut app = open_picture();
        let made = MADE.get();
        for n in 1..=3 {
            draw_badly(&mut app);
            go_on(&mut app);
            assert!(!is_waiting(), "restart {n}");
            assert_eq!(MADE.get(), made + n);
            CLOCK.with(|c| c.advance(SOON));
        }
    }

    #[test]
    fn code_that_arrives_after_a_restart_may_find_its_state_too_old_as_well() {
        let _one = begin();
        let mut app = open_picture();
        let made = MADE.get();
        draw_badly(&mut app);
        go_on(&mut app);
        assert!(matches!(update(module(1)), Outcome::Patched(_)));
        draw_badly(&mut app);
        go_on(&mut app);
        assert!(!is_waiting() && !root::is_blank());
        assert_eq!(MADE.get(), made + 2);
    }

    #[test]
    fn unusable_bytes_change_nothing() {
        let _one = begin();
        let _app = open();
        let good = module(1);
        for bad in [&b"hello"[..], &[], &good[..good.len() - 1], &seal("other", &[])] {
            assert!(matches!(update(bad.to_vec()), Outcome::Refused(_)));
            submit(bad.to_vec(), "");
            assert!(ARRIVED.lock().expect("nothing panics while holding it").is_none());
        }
        assert!(!is_waiting() && !root::is_blank());
        assert!(matches!(update(good), Outcome::Patched(_)));
    }

    /// The change from one module to another, as the other computer sends it.
    fn change(from: &[u8], to: &[u8]) -> Vec<u8> {
        let read = |b: &[u8]| Program::new(b.to_vec()).expect("a good module");
        read(to).since(&read(from))
    }

    #[test]
    fn a_change_that_does_not_fit_leaves_the_app_as_it_is() {
        let _one = begin();
        let mut app = open();
        let version = vm().version();
        assert!(matches!(update(change(&module(1), &module(2))), Outcome::Refused(why) if why.contains("State")));
        app.render_frame();
        assert!(!is_waiting() && !root::is_blank());
        assert_eq!(vm().version(), version);
        assert!(matches!(update(module(2)), Outcome::Restart(_)));
        assert!(
            matches!(update(change(&module(1), &module(2))), Outcome::Refused(_)),
            "only a whole module can start the app"
        );
    }

    #[test]
    fn a_change_of_another_version_is_refused() {
        let _one = begin();
        let _app = open();
        assert!(
            matches!(update(change(&module(2), &module(1))), Outcome::Refused(why) if why.contains("another version"))
        );
        assert!(!is_waiting());
    }

    #[test]
    fn a_path_leads_to_the_function_with_the_newest_signature() {
        let _one = begin();
        // Enough of them that finding the right ones by luck is out of the question.
        let paths: Vec<String> = (0..20).map(|n| format!("app::f{n}")).collect();
        let with = |signature: &str| {
            let func = |p: &String| Func {
                name: format!("{p} : {signature}"),
                ..Func::default()
            };
            let mut body = vec![];
            Module {
                funcs: paths.iter().map(func).collect(),
                ..Module::default()
            }
            .w(&mut body);
            seal("", &body)
        };
        load(&with("old")).expect("a good module");
        load(&change(&with("old"), &with("new"))).expect("a fitting change");
        for p in &paths {
            assert_eq!(vm().id(p), vm().id(&format!("{p} : new")));
            assert!(vm().id(p).is_some());
        }
    }

    #[test]
    fn main_is_told_from_what_is_inside_or_beside_it() {
        assert!(is_function("app::main", "app::main"));
        assert!(is_function("app::main : fn()", "app::main"));
        for other in [
            "app::main::{closure#0} : fn()",
            "app::main_menu : fn()",
            "app::x::main : fn()",
        ] {
            assert!(!is_function(other, "app::main"), "{other}");
        }
        assert!(is_closure_in("app::main::{closure#0} : fn()", "app::main"));
        assert!(is_closure_in("app::main::{closure#0}::{closure#1}", "app::main"));
        for other in [
            "app::main : fn()",
            "app::main_menu::{closure#0}",
            "app::x::main::{closure#0}",
        ] {
            assert!(!is_closure_in(other, "app::main"), "{other}");
        }
    }

    #[test]
    fn an_app_without_code_is_blank_until_some_arrives() {
        let _one = begin();
        vm().restart();
        begin_blank();
        let mut app = open();
        let made = MADE.get();
        submit(change(&module(1), &module(2)), "");
        tick();
        app.render_frame();
        assert!(root::is_blank() && is_waiting() && vm().version() == 0);
        submit(module(2), "");
        tick();
        app.render_frame();
        assert!(!root::is_blank() && !is_waiting() && vm().version() != 0);
        assert_eq!(MADE.get(), made + 1);
    }

    #[test]
    #[should_panic(expected = "the app has no `missing`")]
    fn calling_a_missing_function_names_it() {
        let _one = begin();
        call("missing")
    }

    /// Modules arrive, frames are drawn and the UI thread looks for modules, in any order. The other side sends
    /// changes when it can, and never anything before the last thing was dealt with.
    /// With `panics`, drawing the app sometimes panics, and time passes.
    fn simulate(seed: u64, steps: usize, panics: bool) {
        let _one = begin();
        let mut app = if panics { open_picture() } else { open() };
        let mut random = seed | 1;
        let mut next = |n: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % n
        };
        let all: Vec<Program> = (1..=3)
            .map(|n| Program::new(module(n)).expect("a good module"))
            .collect();
        let mut newest = 0;
        // What is on its way, and whether it is whole.
        let mut sent: Option<(usize, bool)> = None;
        let mut send = |to: usize, tried: Option<(usize, bool)>| {
            let known = all.iter().find(|p| p.version() == vm().version());
            match known {
                Some(old) if tried != Some((to, false)) => {
                    submit(all[to].since(old), "");
                    (to, false)
                }
                _ => {
                    submit(all[to].bytes().to_vec(), "");
                    (to, true)
                }
            }
        };
        // Asking for the request takes it, so it is kept here until a frame answers it.
        let mut redraw = false;
        for step in 0..steps + 12 {
            // At the end, only what is needed to finish still happens.
            if step == steps {
                BAD.set(0);
                if WAITING.with_borrow(|w| matches!(w, Waiting::ForCode)) {
                    // It panicked twice, and only an edit helps.
                    newest = (0..3).find(|n| all[*n].version() != vm().version()).expect("three differ")
                }
            }
            match if step < steps {
                next(if panics { 11 } else { 8 })
            } else {
                3 + step as u64 % 4
            } {
                0..=1 => newest = next(3) as usize,
                2 => submit(b"damaged".to_vec(), ""),
                8 => BAD.set(1 + next(2) as usize),
                9 => CLOCK.with(|c| c.advance(Duration::from_millis(next(4000)))),
                10 => aimer_quiver::rebuild_all_widgets(),
                3..=5 => {
                    CLOCK.with(|c| tick_by(c));
                    let stopped = WAITING.with_borrow(|w| matches!(w, Waiting::ForCode));
                    let idle = !is_waiting()
                        || matches!(sent, Some((_, false)))
                        || (stopped && sent != Some((newest, true)));
                    let current = vm().version() == all[newest].version();
                    if idle && !current {
                        sent = Some(send(newest, sent))
                    }
                }
                _ => {
                    app.render_frame();
                    redraw = false
                }
            }
            redraw |= app.take_redraw_request();
            assert!(
                !root::is_blank() || is_waiting() || redraw,
                "seed {seed}, step {step}: blank with nothing to change that"
            );
        }
        assert!(!is_waiting(), "seed {seed}: the app did not come back");
        assert_eq!(vm().version(), all[newest].version(), "seed {seed}: an old module runs");
        app.render_frame();
        assert!(!root::is_blank(), "seed {seed}: the app is blank");
    }

    #[test]
    fn the_newest_module_wins_in_any_order_of_events() {
        for seed in 1..=60 {
            simulate(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15), 60, false)
        }
    }

    #[test]
    fn the_newest_module_wins_even_if_drawing_panics_at_times() {
        for seed in 1..=60 {
            simulate(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15), 60, true)
        }
    }
}
