//! The registers of AArch64.
use super::{Regs, enter};
#[cfg(not(windows))]
use std::arch::naked_asm;
use std::arch::{asm, global_asm};

/// How many registers there are for integer arguments.
pub const INTS: usize = 8;
/// Whether the address for a result in memory is an argument before the others, or has a register of its own.
pub const HIDDEN_RESULT: bool = false;
/// Whether an argument's position alone decides its register, so that integers and floats use up each other's.
pub const BY_POSITION: bool = false;
/// Bytes between the return address and the arguments on the stack.
pub const SHADOW: usize = 0;
/// From one entry point to the next.
pub const SLOT_BYTES: usize = 8;

/// The register that tells threads apart.
#[inline(always)]
pub fn thread_register() -> usize {
    let v: usize;
    // SAFETY: only reads a register that every program may read.
    unsafe {
        #[cfg(target_vendor = "apple")]
        asm!("mrs {}, tpidrro_el0", out(reg) v, options(nomem, nostack, preserves_flags));
        #[cfg(windows)]
        asm!("mov {}, x18", out(reg) v, options(nomem, nostack, preserves_flags));
        #[cfg(not(any(target_vendor = "apple", windows)))]
        asm!("mrs {}, tpidr_el0", out(reg) v, options(nomem, nostack, preserves_flags));
    }
    v
}
/// Loads every argument register, calls `target`, and stores the result registers.
///
/// # Safety
/// `regs` must hold valid arguments for `target`'s real signature.
#[cfg(not(windows))]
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
#[cfg(not(any(target_vendor = "apple", windows)))]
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

// Windows unwinds with tables of its own, which `.seh_` describes instead of `.cfi_`. The code is the same.
#[cfg(windows)]
unsafe extern "C-unwind" {
    #[link_name = "aimer_call"]
    pub fn call(target: usize, regs: *mut Regs);
}
#[cfg(windows)]
global_asm!(
        ".text", ".p2align 2", ".globl aimer_call",
        ".def aimer_call", ".scl 2", ".type 32", ".endef",
        "aimer_call:", ".seh_proc aimer_call",
        "stp x29, x30, [sp, #-32]!", ".seh_save_fplr_x 32",
        "str x19, [sp, #16]", ".seh_save_reg x19, 16",
        "mov x29, sp", ".seh_set_fp",
        ".seh_endprologue",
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
        ".seh_startepilogue",
        "mov sp, x29", ".seh_set_fp",
        "ldr x19, [sp, #16]", ".seh_save_reg x19, 16",
        "ldp x29, x30, [sp], #32", ".seh_save_fplr_x 32",
        ".seh_endepilogue",
        "ret", ".seh_endproc",
);
#[cfg(windows)]
global_asm!(
    ".text", ".p2align 3", "aimer_slots:",
    ".rept 262144", "adr x17, .", "b aimer_slot_common", ".endr",
    ".p2align 2",
    ".def aimer_slot_common", ".scl 3", ".type 32", ".endef",
    "aimer_slot_common:", ".seh_proc aimer_slot_common",
    "stp x29, x30, [sp, #-176]!", ".seh_save_fplr_x 176",
    "mov x29, sp", ".seh_set_fp", ".seh_endprologue",
    "stp x0, x1, [sp, #16]", "stp x2, x3, [sp, #32]", "stp x4, x5, [sp, #48]", "stp x6, x7, [sp, #64]", "str x8, [sp, #80]",
    "stp d0, d1, [sp, #96]", "stp d2, d3, [sp, #112]", "stp d4, d5, [sp, #128]", "stp d6, d7, [sp, #144]",
    "add x0, sp, #16", "mov x1, x17", "bl {enter}",
    "ldp x0, x1, [sp, #16]", "ldp d0, d1, [sp, #96]", "ldp d2, d3, [sp, #112]",
    ".seh_startepilogue", "ldp x29, x30, [sp], #176", ".seh_save_fplr_x 176", ".seh_endepilogue", "ret", ".seh_endproc",
    ".section .rdata,\"dr\"", ".p2align 3", ".globl aimer_slots_base", "aimer_slots_base:", ".quad aimer_slots", ".text",
    enter = sym enter,
);
