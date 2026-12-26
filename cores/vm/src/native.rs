//! Calls between bytecode and compiled code using rustc's own calling convention.
//!
//! Both directions are fixed machine code built ahead of time, so this works where the
//! platform refuses to run code created at runtime.

use aimer_bytecode::part;
use std::mem::MaybeUninit;

#[cfg(target_arch = "aarch64")]
#[path = "native/aarch64.rs"]
mod cpu;
#[cfg(all(target_arch = "x86_64", not(windows)))]
#[path = "native/x86_64.rs"]
mod cpu;
#[cfg(all(target_arch = "x86_64", windows))]
#[path = "native/x86_64_windows.rs"]
mod cpu;
pub use cpu::thread_register;
use cpu::{BY_POSITION, HIDDEN_RESULT, INTS, SHADOW, SLOT_BYTES, call};

/// Argument and result registers. The assembly for each processor depends on this layout.
#[repr(C)]
#[derive(Default)]
pub struct Regs {
    /// For integers, in the order the convention uses them. Results come in the first two.
    pub x: [u64; 8],
    /// Where a result in memory goes, if the convention has a register for just that.
    x8: u64,
    _pad: u64,
    pub d: [u64; 8],
    stack: u64,
    stack_len: u64,
}

/// Entry points handed to compiled code. Entry `n` tells [`enter`] that slot `n` was called.
pub const SLOTS: usize = 1 << 18;
unsafe extern "C" {
    static aimer_slots_base: usize;
}

/// Names and addresses of the compiled functions bytecode may call. Made by [`symbols!`](crate::symbols).
#[derive(Clone, Copy)]
pub struct Symbols {
    names: &'static str,
    addresses: *const usize,
}
impl Symbols {
    /// # Safety
    /// `addresses` holds one address for each line of `names` that does not start with `#`, in the same order, each of the function so named.
    #[doc(hidden)]
    pub const unsafe fn new(names: &'static str, addresses: *const usize) -> Symbols {
        Symbols { names, addresses }
    }
    pub(crate) fn libraries(self) -> &'static str {
        aimer_bytecode::libraries(self.names)
    }
    pub(crate) fn iter(self) -> impl Iterator<Item = (&'static str, usize)> {
        self.names
            .lines()
            .filter(|l| !l.starts_with('#'))
            .enumerate()
            // SAFETY: promised to `new`.
            .map(move |(i, n)| (n, unsafe { *self.addresses.add(i) }))
    }
}
/// The table that `ABC_BINDGEN` made in the directory `AIMER_SYMBOLS`, as [`Symbols`].
///
/// The table must be linked into the program that uses it, so this belongs in the program itself, once.
/// Its build script sets `AIMER_SYMBOLS`:
///
/// ```no_run
/// println!("cargo:rustc-env=AIMER_SYMBOLS={}", "/path/to/out");
/// ```
///
/// Then the program can start the interpreter:
///
/// ```ignore
/// aimer_vm::Vm::install(aimer_vm::symbols!());
/// ```
#[macro_export]
macro_rules! symbols {
    () => {{
        mod table {
            ::std::arch::global_asm!(include_str!(concat!(env!("AIMER_SYMBOLS"), "/symbols.s")));
            unsafe extern "C" {
                pub static aimer_symbols: [usize; 0];
            }
        }
        // SAFETY: both files were written together, in the same order.
        unsafe {
            $crate::Symbols::new(
                include_str!(concat!(env!("AIMER_SYMBOLS"), "/symbols.txt")),
                (&raw const table::aimer_symbols).cast(),
            )
        }
    }};
}
/// The address of a C function that the program or one of its libraries exports, or 0.
#[cfg(windows)]
pub fn c_symbol(name: &str) -> usize {
    use std::ffi::{CString, c_char, c_void};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32EnumProcessModules(process: *mut c_void, modules: *mut *mut c_void, bytes: u32, needed: *mut u32) -> i32;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> usize;
    }
    let name = CString::new(name).expect("symbol names have no NUL");
    let (mut all, mut needed) = (vec![std::ptr::null_mut(); 256], 0);
    loop {
        let room = size_of_val(&*all) as u32;
        // SAFETY: it writes at most `room` bytes.
        if unsafe { K32EnumProcessModules(GetCurrentProcess(), all.as_mut_ptr(), room, &mut needed) } == 0 {
            return 0;
        }
        let n = needed as usize / size_of::<*mut c_void>();
        let fits = n <= all.len();
        all.resize(n, std::ptr::null_mut());
        if fits {
            break;
        }
    }
    // Windows has no search through all of them, and the first is the program itself.
    all.into_iter()
        // SAFETY: the modules were loaded a moment ago, and what a program needs from the start stays loaded.
        .map(|m| unsafe { GetProcAddress(m, name.as_ptr()) })
        .find(|a| *a != 0)
        .unwrap_or(0)
}
/// The address of a C function that the program or one of its libraries exports, or 0.
#[cfg(not(windows))]
pub fn c_symbol(name: &str) -> usize {
    unsafe extern "C" {
        fn dlsym(handle: isize, name: *const std::ffi::c_char) -> usize;
    }
    const RTLD_DEFAULT: isize = if cfg!(target_vendor = "apple") { -2 } else { 0 };
    let name = std::ffi::CString::new(name).expect("symbol names have no NUL");
    unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) }
}
pub fn slot_address(slot: usize) -> usize {
    assert!(slot < SLOTS, "entry point pool exhausted");
    unsafe { aimer_slots_base + slot * SLOT_BYTES }
}
/// Returns the slot an address belongs to, if it is one of ours.
#[inline]
pub fn slot_of(address: usize) -> Option<usize> {
    let n = address.wrapping_sub(unsafe { aimer_slots_base }) / SLOT_BYTES;
    (n < SLOTS).then_some(n)
}

unsafe extern "C-unwind" fn enter(regs: *mut Regs, address: usize) {
    unsafe { crate::vm().entered(slot_of(address).unwrap_unchecked(), &mut *regs) }
}

/// Copies `n` bytes. Nearly all values have one of these sizes, for which a call of `memmove` takes longer than the copy.
///
/// # Safety
/// As for [`std::ptr::copy`]: both must be valid for `n` bytes, and may overlap.
#[inline(always)]
pub unsafe fn copy(from: *const u8, to: *mut u8, n: usize) {
    unsafe {
        match n {
            8 => to.cast::<u64>().write_unaligned(from.cast::<u64>().read_unaligned()),
            4 => to.cast::<u32>().write_unaligned(from.cast::<u32>().read_unaligned()),
            1 => to.write(from.read()),
            16 => to.cast::<u128>().write_unaligned(from.cast::<u128>().read_unaligned()),
            2 => to.cast::<u16>().write_unaligned(from.cast::<u16>().read_unaligned()),
            n => std::ptr::copy(from, to, n),
        }
    }
}
/// One register's worth of an argument or result.
#[derive(Clone, Copy)]
pub struct Part {
    pub arg: usize,
    pub kind: u32,
    pub size: usize,
    pub offset: usize,
}
/// Splits a descriptor into argument and result parts.
#[inline]
pub fn describe(
    abi: &[u32],
) -> (
    impl Iterator<Item = Part> + Clone + '_,
    impl Iterator<Item = Part> + Clone + '_,
) {
    let decode = |w: &u32| Part {
        arg: (w >> 24) as usize,
        kind: w >> 20 & 15,
        size: (w >> 12 & 255) as usize,
        offset: (w & 0xfff) as usize,
    };
    let (args, rest) = abi[2..].split_at(abi[0] as usize);
    (args.iter().map(decode), rest[..abi[1] as usize].iter().map(decode))
}

/// Where one argument part lives, assigned in declaration order.
pub enum Place {
    Int(usize),
    Float(usize),
    Stack(usize),
}
/// Assigns registers, then stack slots: packed to their natural alignment on Apple's platforms, and 8 bytes each elsewhere.
pub struct Assign {
    /// With [`BY_POSITION`], this counts the arguments in registers of either kind.
    x: usize,
    d: usize,
    stack: usize,
}
impl Assign {
    /// For a function with these result parts.
    #[inline(always)]
    pub fn new(result: &(impl Iterator<Item = Part> + Clone)) -> Assign {
        Assign {
            x: (HIDDEN_RESULT && in_memory(result)) as usize,
            d: 0,
            stack: 0,
        }
    }
    #[inline(always)]
    pub fn next(&mut self, p: &Part) -> Place {
        let float = p.kind == part::FLOAT;
        let (used, all) = if float && !BY_POSITION {
            (&mut self.d, 8)
        } else {
            (&mut self.x, INTS)
        };
        if *used < all && !(HIDDEN_RESULT && p.kind == part::STACK) {
            *used += 1;
            return if float {
                Place::Float(*used - 1)
            } else {
                Place::Int(*used - 1)
            };
        }
        let (align, size) = if cfg!(target_vendor = "apple") {
            (p.size.next_power_of_two(), p.size)
        } else {
            (8, 8)
        };
        let at = self.stack.next_multiple_of(align);
        self.stack = at + size;
        Place::Stack(at)
    }
}
/// Whether the caller says where the result goes.
#[inline(always)]
pub fn in_memory(result: &(impl Iterator<Item = Part> + Clone)) -> bool {
    result.clone().next().is_some_and(|p| p.kind == part::INDIRECT)
}
impl Regs {
    /// Where the caller wants a result that is [`in_memory`].
    #[inline(always)]
    pub fn result(&self) -> *mut u8 {
        (if HIDDEN_RESULT { self.x[0] } else { self.x8 }) as *mut u8
    }
    /// Stack arguments of the compiled caller. Only valid for registers saved by an entry point.
    pub fn incoming_stack(&self) -> *const u8 {
        (&raw const *self).cast::<u8>().wrapping_add(160 + SHADOW)
    }
}

/// Calls compiled code with arguments in memory.
///
/// # Safety
/// `abi` must describe `target`, and `arg(i)` must point at a valid value of argument `i`.
pub unsafe fn invoke(target: usize, abi: &[u32], arg: impl Fn(usize) -> *mut u8, ret: *mut u8) {
    unsafe {
        let (args, result) = describe(abi);
        let (mut regs, mut assign) = (Regs::default(), Assign::new(&result));
        // Few calls have arguments here, so clearing it first would be most of the work.
        let mut stack = MaybeUninit::<[u64; 40]>::uninit();
        for p in args {
            let from = arg(p.arg).add(p.offset);
            let mut v = 0u64;
            match p.kind {
                part::INDIRECT => v = arg(p.arg) as u64,
                part::SEXT => {
                    v = match p.size {
                        1 => *from.cast::<i8>() as i64,
                        2 => from.cast::<i16>().read_unaligned() as i64,
                        4 => from.cast::<i32>().read_unaligned() as i64,
                        _ => from.cast::<i64>().read_unaligned(),
                    } as u64
                }
                _ => copy(from, (&raw mut v).cast(), p.size),
            }
            match assign.next(&p) {
                Place::Int(i) => regs.x[i] = v,
                Place::Float(i) => regs.d[i] = v,
                Place::Stack(at) => copy((&raw const v).cast(), stack.as_mut_ptr().cast::<u8>().add(at), p.size),
            }
        }
        regs.stack = stack.as_ptr() as u64;
        regs.stack_len = assign.stack.next_multiple_of(16) as u64;
        regs.x8 = ret as u64; // only read by callees that return through memory
        if HIDDEN_RESULT && in_memory(&result) {
            regs.x[0] = ret as u64
        }
        call(target, &mut regs);
        let (mut x, mut d) = (0, 0);
        for p in result {
            match p.kind {
                part::INDIRECT => {}
                part::FLOAT => {
                    copy((&raw const regs.d[d]).cast(), ret.add(p.offset), p.size);
                    d += 1
                }
                _ => {
                    copy((&raw const regs.x[x]).cast(), ret.add(p.offset), p.size);
                    x += 1
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_of_every_size_may_overlap() {
        for n in 0..=40 {
            for (from, to) in [(0, 50), (8, 9), (9, 8), (8, 16), (16, 8), (4, 4)] {
                let mut bytes: Vec<u8> = (0..100).collect();
                let mut want = bytes.clone();
                want.copy_within(from..from + n, to);
                let p = bytes.as_mut_ptr();
                // SAFETY: both end before the 100 bytes do.
                unsafe { copy(p.add(from), p.add(to), n) }
                assert_eq!(bytes, want, "{n} bytes from {from} to {to}")
            }
        }
    }

    /// Describes arguments of one part each, and results.
    fn abi(args: &[(u32, u32)], result: &[(u32, u32, u32)]) -> Vec<u32> {
        let mut all = vec![args.len() as u32, result.len() as u32];
        all.extend(
            args.iter()
                .enumerate()
                .map(|(i, (kind, size))| (i as u32) << 24 | kind << 20 | size << 12),
        );
        all.extend(
            result
                .iter()
                .map(|(kind, size, offset)| kind << 20 | size << 12 | offset),
        );
        all
    }
    #[test]
    fn mixed_arguments_arrive_in_registers_and_on_the_stack() {
        extern "C" fn digits(a: u64, b: f64, c: i32, d: f32, e: u64, f: f64, g: u64, h: u64, i: u64, j: f64) -> f64 {
            [
                a as f64, b, c as f64, d as f64, e as f64, f, g as f64, h as f64, i as f64, j,
            ]
            .iter()
            .fold(0.0, |all, x| all * 10.0 + x)
        }
        let (mut c, mut d) = (3i32, 4f32);
        let mut ints = [1u64, 5, 7, 8, 9];
        let mut floats = [2f64, 6.0, 0.0];
        let (int, float) = ((part::ZEXT, 8), (part::FLOAT, 8));
        let abi = abi(
            &[
                int,
                float,
                (part::SEXT, 4),
                (part::FLOAT, 4),
                int,
                float,
                int,
                int,
                int,
                float,
            ],
            &[(part::FLOAT, 8, 0)],
        );
        let (x, y) = (ints.as_mut_ptr(), floats.as_mut_ptr());
        // SAFETY: each is within its array.
        let at = unsafe {
            [
                x.cast(),
                y.cast(),
                (&raw mut c).cast(),
                (&raw mut d).cast(),
                x.add(1).cast(),
                y.add(1).cast(),
                x.add(2).cast(),
                x.add(3).cast(),
                x.add(4).cast(),
                y.add(2).cast::<u8>(),
            ]
        };
        let mut result = 0f64;
        // SAFETY: `abi` describes `digits`.
        unsafe { invoke(digits as *const () as usize, &abi, |i| at[i], (&raw mut result).cast()) }
        assert_eq!(result, 1234567890.0)
    }
    #[test]
    fn a_result_in_memory_moves_the_arguments() {
        #[repr(C)]
        #[derive(Debug, Default, PartialEq)]
        struct Large([f64; 5]);
        extern "C" fn large(a: f64, b: u64, c: f64, d: u64, e: f64) -> Large {
            Large([a, b as f64, c, d as f64, e])
        }
        let (mut floats, mut ints) = ([1f64, 3.0, 5.0], [2u64, 4]);
        let (int, float) = ((part::ZEXT, 8), (part::FLOAT, 8));
        let abi = abi(&[float, int, float, int, float], &[(part::INDIRECT, 8, 0)]);
        let (x, y) = (ints.as_mut_ptr(), floats.as_mut_ptr());
        // SAFETY: each is within its array.
        let at = unsafe {
            [
                y.cast(),
                x.cast(),
                y.add(1).cast(),
                x.add(1).cast(),
                y.add(2).cast::<u8>(),
            ]
        };
        let mut result = Large([0.0; 5]);
        // SAFETY: `abi` describes `large`.
        unsafe { invoke(large as *const () as usize, &abi, |i| at[i], (&raw mut result).cast()) }
        assert_eq!(result, Large([1.0, 2.0, 3.0, 4.0, 5.0]))
    }
    #[test]
    fn a_panic_passes_through_a_call() {
        extern "C-unwind" fn fails(_: u64, _: u64, _: u64, _: u64, _: u64, x: u64) {
            std::panic::panic_any(x)
        }
        let mut x = 7u64;
        let from = &raw mut x;
        let abi = abi(&[(part::ZEXT, 8); 6], &[]);
        // SAFETY: `abi` describes `fails`.
        let call = || unsafe { invoke(fails as *const () as usize, &abi, |_| from.cast(), std::ptr::null_mut()) };
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).expect_err("it panics");
        assert_eq!(panic.downcast_ref(), Some(&7u64))
    }
}
