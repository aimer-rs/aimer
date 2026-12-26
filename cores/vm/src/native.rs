//! Calls between bytecode and compiled code using rustc's own calling convention.
//!
//! Both directions are fixed machine code built ahead of time, so this works where the
//! platform refuses to run code created at runtime.

use aimer_bytecode::part;
use std::arch::{global_asm, naked_asm};
use std::mem::MaybeUninit;

/// Argument and result registers. The assembly below depends on this layout.
#[repr(C)]
#[derive(Default)]
pub struct Regs {
    pub x: [u64; 8],
    pub x8: u64,
    _pad: u64,
    pub d: [u64; 8],
    stack: u64,
    stack_len: u64,
}

/// Loads every argument register, calls `target`, and stores the result registers.
///
/// # Safety
/// `regs` must hold valid arguments for `target`'s real signature.
#[unsafe(naked)]
pub unsafe extern "C-unwind" fn call(target: usize, regs: *mut Regs) {
    naked_asm!(
        ".cfi_startproc",
        "stp x29, x30, [sp, #-32]!",
        ".cfi_def_cfa_offset 32",
        ".cfi_offset w30, -24",
        ".cfi_offset w29, -32",
        "mov x29, sp",
        ".cfi_def_cfa w29, 32",
        "str x19, [sp, #16]",
        ".cfi_offset w19, -16",
        "mov x19, x1",
        "mov x16, x0",
        "ldp x9, x10, [x19, #144]",
        "sub sp, sp, x10",
        "mov x11, sp",
        "2:",
        "cbz x10, 3f",
        "ldr x12, [x9], #8",
        "str x12, [x11], #8",
        "sub x10, x10, #8",
        "b 2b",
        "3:",
        "ldp d0, d1, [x19, #80]",
        "ldp d2, d3, [x19, #96]",
        "ldp d4, d5, [x19, #112]",
        "ldp d6, d7, [x19, #128]",
        "ldr x8, [x19, #64]",
        "ldp x0, x1, [x19]",
        "ldp x2, x3, [x19, #16]",
        "ldp x4, x5, [x19, #32]",
        "ldp x6, x7, [x19, #48]",
        "blr x16",
        "stp x0, x1, [x19]",
        "stp d0, d1, [x19, #80]",
        "stp d2, d3, [x19, #96]",
        "mov sp, x29",
        "ldr x19, [sp, #16]",
        "ldp x29, x30, [sp], #32",
        "ret",
        ".cfi_endproc",
    )
}

/// Entry points handed to compiled code. Entry `n` tells [`enter`] that slot `n` was called.
pub const SLOTS: usize = 1 << 18;
#[cfg(target_vendor = "apple")]
global_asm!(
    ".text", ".p2align 3", "_aimer_slots:",
    ".rept 262144", "adr x17, .", "b _aimer_slot_common", ".endr",
    ".p2align 2", "_aimer_slot_common:", ".cfi_startproc",
    "stp x29, x30, [sp, #-176]!", ".cfi_def_cfa_offset 176", ".cfi_offset w30, -168", ".cfi_offset w29, -176",
    "mov x29, sp", ".cfi_def_cfa w29, 176",
    "stp x0, x1, [sp, #16]", "stp x2, x3, [sp, #32]", "stp x4, x5, [sp, #48]", "stp x6, x7, [sp, #64]", "str x8, [sp, #80]",
    "stp d0, d1, [sp, #96]", "stp d2, d3, [sp, #112]", "stp d4, d5, [sp, #128]", "stp d6, d7, [sp, #144]",
    "add x0, sp, #16", "mov x1, x17", "bl {enter}",
    "ldp x0, x1, [sp, #16]", "ldp d0, d1, [sp, #96]", "ldp d2, d3, [sp, #112]",
    "ldp x29, x30, [sp], #176", "ret", ".cfi_endproc",
    ".section __DATA,__const", ".p2align 3", "_aimer_slots_base:", ".quad _aimer_slots",
    ".globl _aimer_slots_base", ".text",
    enter = sym enter,
);
// The same with the names and sections of ELF.
#[cfg(not(target_vendor = "apple"))]
global_asm!(
    ".text", ".p2align 3", "aimer_slots:",
    ".rept 262144", "adr x17, .", "b aimer_slot_common", ".endr",
    ".p2align 2", "aimer_slot_common:", ".cfi_startproc",
    "stp x29, x30, [sp, #-176]!", ".cfi_def_cfa_offset 176", ".cfi_offset w30, -168", ".cfi_offset w29, -176",
    "mov x29, sp", ".cfi_def_cfa w29, 176",
    "stp x0, x1, [sp, #16]", "stp x2, x3, [sp, #32]", "stp x4, x5, [sp, #48]", "stp x6, x7, [sp, #64]", "str x8, [sp, #80]",
    "stp d0, d1, [sp, #96]", "stp d2, d3, [sp, #112]", "stp d4, d5, [sp, #128]", "stp d6, d7, [sp, #144]",
    "add x0, sp, #16", "mov x1, x17", "bl {enter}",
    "ldp x0, x1, [sp, #16]", "ldp d0, d1, [sp, #96]", "ldp d2, d3, [sp, #112]",
    "ldp x29, x30, [sp], #176", "ret", ".cfi_endproc",
    ".section .data.rel.ro,\"aw\"", ".p2align 3", "aimer_slots_base:", ".quad aimer_slots",
    ".hidden aimer_slots_base", ".globl aimer_slots_base", ".text",
    enter = sym enter,
);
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
    unsafe { aimer_slots_base + slot * 8 }
}
/// Returns the slot an address belongs to, if it is one of ours.
#[inline]
pub fn slot_of(address: usize) -> Option<usize> {
    let n = address.wrapping_sub(unsafe { aimer_slots_base }) / 8;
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
pub fn describe(abi: &[u32]) -> (impl Iterator<Item = Part> + Clone + '_, impl Iterator<Item = Part> + Clone + '_) {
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
#[derive(Default)]
pub struct Assign {
    x: usize,
    d: usize,
    stack: usize,
}
impl Assign {
    pub fn next(&mut self, p: &Part) -> Place {
        let float = p.kind == part::FLOAT;
        let used = if float { &mut self.d } else { &mut self.x };
        if *used < 8 {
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
impl Regs {
    /// Stack arguments of the compiled caller. Only valid for registers saved by an entry point.
    pub fn incoming_stack(&self) -> *const u8 {
        (&raw const *self).cast::<u8>().wrapping_add(160)
    }
}

/// Calls compiled code with arguments in memory.
///
/// # Safety
/// `abi` must describe `target`, and `arg(i)` must point at a valid value of argument `i`.
pub unsafe fn invoke(target: usize, abi: &[u32], arg: impl Fn(usize) -> *mut u8, ret: *mut u8) {
    unsafe {
        let (args, result) = describe(abi);
        let (mut regs, mut assign) = (Regs::default(), Assign::default());
        // Few calls have arguments here, so clearing it first would be most of the work.
        let mut stack = MaybeUninit::<[u64; 32]>::uninit();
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
}
