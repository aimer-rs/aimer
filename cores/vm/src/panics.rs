//! Panics in interpreted code, with stable Rust only: catching them, and running destructors on their way up.
use super::{LFunc, Stack, vm};
use aimer_bytecode::{Ins, NO_UNWIND, PASSED, cmp};
use std::{panic::Location, ptr, sync::atomic::Ordering::Relaxed};
type Panic = Box<dyn std::any::Any + Send>;
/// The compiler's `catch_unwind` in terms of the stable one: calls `run(data)`, and `caught(data, panic)` if that
/// panicked. `caught` is std's `do_catch`. It hands `panic` to std's `cleanup`, which would unpack a raw exception and
/// count the panic as over. Both have happened here, so the driver puts [`caught_panic`] in the place of `cleanup`.
pub fn catch(run: fn(*mut u8), data: *mut u8, caught: fn(*mut u8, *mut u8)) -> bool {
    let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(data))) else {
        return false;
    };
    caught(data, Box::into_raw(Box::new(panic)).cast());
    true
}
/// Has the signature of std's `cleanup`, including its calling convention.
///
/// # Safety
/// `panic` comes from [`catch`] and is used once.
pub unsafe fn caught_panic(panic: *mut u8) -> Panic {
    // SAFETY: `catch` made it from a `Box<Panic>` and gave up ownership.
    *unsafe { Box::from_raw(panic.cast::<Panic>()) }
}

/// Held while compiled code waits for interpreted code. When a panic leaves the interpreter, dropping this runs the
/// cleanup code of every interpreted function in between, the innermost first, as the platform's unwinder does for
/// compiled ones. All of it happens during the panic, so `std::thread::panicking` is true in destructors.
pub struct Running {
    st: *mut Stack,
    sp: *mut u8,
    frames: usize,
    pc: *const Ins,
    returned: bool,
}
impl Running {
    /// # Safety
    /// `st` is the stack of this thread.
    pub unsafe fn new(st: *mut Stack) -> Running {
        // SAFETY: as above.
        unsafe {
            let pc = std::mem::replace(&mut (*st).pc, ptr::null());
            Running {
                st,
                sp: (*st).sp,
                frames: (*st).frames.len(),
                pc,
                returned: false,
            }
        }
    }
    pub fn returned(mut self) {
        self.returned = true
    }
    unsafe fn unwind(&self) {
        // SAFETY: the frames above `self.frames` belong to the interpreter loop the panic just left. Each has its
        // whole stack frame still in place, because only this function takes frames away during a panic.
        unsafe {
            let st = self.st;
            // Destructors must also work when the panic is about the stack being full.
            let end = (*st).end;
            (*st).end = (*st).hard_end;
            let mut pc = std::mem::replace(&mut (*st).pc, ptr::null());
            while (*st).frames.len() > self.frames {
                let top = (*st).frames.at.add((*st).frames.len() - 1);
                let f: *const LFunc = (*top).running.load(Relaxed);
                let base = (*st).sp.sub((*f).frame as usize);
                match pad(&*f, pc) {
                    Some(NO_UNWIND) => no_unwind(&(*f).name),
                    Some(to) => {
                        let mut unused = [0u128; 1];
                        let cleanup = (*f).ins.as_ptr().add(to as usize);
                        vm().exec(st, f, base, unused.as_mut_ptr().cast(), cleanup)
                    }
                    None => {}
                }
                pc = (*top).pc;
                (*st).sp = base;
                (*st).frames.truncate((*st).frames.len() - 1)
            }
            (*st).end = end
        }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: made by `new` on this thread.
        unsafe {
            if !self.returned {
                self.unwind()
            }
            (*self.st).sp = self.sp;
            (*self.st).pc = self.pc;
            (*self.st).frames.truncate(self.frames)
        }
    }
}
/// The place in the source of the check at the instruction before `pc`, if the compiler gave it one.
///
/// # Safety
/// `f` runs with the frame at `base`.
pub unsafe fn place(f: &LFunc, pc: *const Ins, base: *const u8) -> Option<&'static Location<'static>> {
    let at = ((pc as usize - f.ins.as_ptr() as usize) / size_of::<Ins>()) as u32 - 1;
    let lines = f.lines.as_chunks::<2>().0;
    let [_, to] = lines[lines.binary_search_by_key(&at, |l| l[0]).ok()?];
    // SAFETY: the compiler made the constant from a `Location`, and callers pass a pointer to one.
    unsafe {
        let p = if to & PASSED != 0 {
            base.add((to & !PASSED) as usize).cast::<usize>().read_unaligned()
        } else {
            f.addrs[to as usize] as usize
        };
        (p as *const Location<'static>).as_ref()
    }
}
/// The message of a check that compared `x` and `y` and found none of the outcomes in `k`. An index has to be less than the
/// length, but the compiler may have turned the comparison round.
pub fn compared(message: &str, k: u16, x: u64, y: u64) -> String {
    let (index, len) = if k & cmp::LESS != 0 { (x, y) } else { (y, x) };
    message
        .replace("{len}", &len.to_string())
        .replace("{index}", &index.to_string())
}
/// Panics at a place that is only known when the program runs.
///
/// Rust passes the caller of a `#[track_caller]` function as a hidden last argument, and has no way to choose it. So the
/// function is declared a second time with that argument in sight. The interpreter calls all compiled functions that
/// ask for their caller this way.
pub fn panic_at(message: &String, at: &'static Location<'static>) -> ! {
    unsafe extern "Rust" {
        #[link_name = "aimer_vm_panic_at_caller"]
        fn with_place(message: &String, at: &'static Location<'static>) -> !;
    }
    // SAFETY: the function below, with the argument that the compiler adds to it.
    unsafe { with_place(message, at) }
}
#[track_caller]
#[unsafe(export_name = "aimer_vm_panic_at_caller")]
fn panic_at_caller(message: &String) -> ! {
    panic!("{message}")
}
/// The cleanup code for a panic at the instruction before `pc`, if there is any.
fn pad(f: &LFunc, pc: *const Ins) -> Option<u32> {
    if pc.is_null() {
        return None;
    }
    let at = ((pc as usize - f.ins.as_ptr() as usize) / size_of::<Ins>()) as u32 - 1;
    let pads = f.pads.as_chunks::<3>().0;
    let i = pads.partition_point(|p| p[0] <= at).checked_sub(1)?;
    (at < pads[i][1]).then_some(pads[i][2])
}
/// What compiled code does when a panic reaches a destructor of another panic, or a function that must not unwind.
pub fn no_unwind(name: &str) -> ! {
    eprintln!("panic in a function that cannot unwind: `{name}`");
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_panic_names_the_place_it_is_given() {
        let here = Location::caller();
        let seen = Arc::new(Mutex::new(None));
        let (to, me) = (seen.clone(), std::thread::current().id());
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |i| {
            if std::thread::current().id() == me {
                *to.lock().unwrap() = i.location().map(|l| (l.file().to_owned(), l.line(), l.column()))
            }
        }));
        let r = std::panic::catch_unwind(|| panic_at(&"message".to_owned(), here));
        std::panic::set_hook(old);
        assert_eq!(r.unwrap_err().downcast_ref::<String>().unwrap(), "message");
        let place = (here.file().to_owned(), here.line(), here.column());
        assert_eq!(*seen.lock().unwrap(), Some(place));
    }
}
