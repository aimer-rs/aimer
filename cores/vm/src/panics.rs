//! Panics in interpreted code, with stable Rust only: catching them, and running destructors on their way up.
use super::{LFunc, Stack, vm};
use aimer_bytecode::{Ins, NO_UNWIND};
use std::{ptr, sync::atomic::Ordering::Relaxed};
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
