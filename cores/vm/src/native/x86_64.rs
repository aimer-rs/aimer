//! The registers of x86-64, as all systems but Windows use them.
use super::{Regs, enter};
use std::arch::{asm, global_asm, naked_asm};

/// How many registers there are for integer arguments.
pub const INTS: usize = 6;
/// Whether the address for a result in memory is an argument before the others, or has a register of its own.
pub const HIDDEN_RESULT: bool = true;
/// Whether an argument's position alone decides its register, so that integers and floats use up each other's.
pub const BY_POSITION: bool = false;
/// Bytes between the return address and the arguments on the stack.
pub const SHADOW: usize = 0;
/// From one entry point to the next.
pub const SLOT_BYTES: usize = 16;

/// The register that tells threads apart, or rather what it points to: its own value.
#[inline(always)]
pub fn thread_register() -> usize {
    let v: usize;
    // SAFETY: the first word of a thread's block is its address on every ELF platform.
    unsafe { asm!("mov {}, fs:0", out(reg) v, options(nostack, preserves_flags, readonly)) }
    v
}
/// Loads every argument register, calls `target`, and stores the result registers.
///
/// # Safety
/// `regs` must hold valid arguments for `target`'s real signature.
#[unsafe(naked)]
pub unsafe extern "C-unwind" fn call(target: usize, regs: *mut Regs) {
    naked_asm!(
        ".cfi_startproc",
        "push rbp",
        ".cfi_def_cfa_offset 16",
        ".cfi_offset rbp, -16",
        "mov rbp, rsp",
        ".cfi_def_cfa_register rbp",
        "push rbx",
        ".cfi_offset rbx, -24",
        "push rax", // for the alignment
        "mov rbx, rsi",
        "mov r11, rdi",
        "mov rax, [rbx + 144]",
        "mov rcx, [rbx + 152]",
        "sub rsp, rcx",
        "2:",
        "test rcx, rcx",
        "jz 3f",
        "mov rdx, [rax + rcx - 8]",
        "mov [rsp + rcx - 8], rdx",
        "sub rcx, 8",
        "jmp 2b",
        "3:",
        "movsd xmm0, [rbx + 80]",
        "movsd xmm1, [rbx + 88]",
        "movsd xmm2, [rbx + 96]",
        "movsd xmm3, [rbx + 104]",
        "movsd xmm4, [rbx + 112]",
        "movsd xmm5, [rbx + 120]",
        "movsd xmm6, [rbx + 128]",
        "movsd xmm7, [rbx + 136]",
        "mov rdi, [rbx]",
        "mov rsi, [rbx + 8]",
        "mov rdx, [rbx + 16]",
        "mov rcx, [rbx + 24]",
        "mov r8, [rbx + 32]",
        "mov r9, [rbx + 40]",
        "call r11",
        "mov [rbx], rax",
        "mov [rbx + 8], rdx",
        "movsd [rbx + 80], xmm0",
        "movsd [rbx + 88], xmm1",
        "mov rbx, [rbp - 8]",
        "leave",
        ".cfi_def_cfa rsp, 8",
        "ret",
        ".cfi_endproc",
    )
}

// `jmp` is written in bytes, else the assembler would choose between two lengths for each. The stack has the same
// distance to the caller's arguments as on AArch64: 16 bytes of `Regs` that are not there, `rbp` and the way back.
global_asm!(
    ".text", ".p2align 4", "aimer_slots:",
    ".rept 262144", "lea r11, [rip - 7]", ".byte 0xe9", ".long aimer_slot_common - . - 4", ".long 0xcccccccc", ".endr",
    "aimer_slot_common:", ".cfi_startproc",
    "push rbp", ".cfi_def_cfa_offset 16", ".cfi_offset rbp, -16",
    "mov rbp, rsp", ".cfi_def_cfa_register rbp", "sub rsp, 144",
    "mov [rsp], rdi", "mov [rsp + 8], rsi", "mov [rsp + 16], rdx", "mov [rsp + 24], rcx", "mov [rsp + 32], r8", "mov [rsp + 40], r9",
    "movsd [rsp + 80], xmm0", "movsd [rsp + 88], xmm1", "movsd [rsp + 96], xmm2", "movsd [rsp + 104], xmm3",
    "movsd [rsp + 112], xmm4", "movsd [rsp + 120], xmm5", "movsd [rsp + 128], xmm6", "movsd [rsp + 136], xmm7",
    "mov rdi, rsp", "mov rsi, r11", "call {enter}",
    // For a result in memory, the first is still its address, which the caller expects back.
    "mov rax, [rsp]", "mov rdx, [rsp + 8]", "movsd xmm0, [rsp + 80]", "movsd xmm1, [rsp + 88]",
    "leave", ".cfi_def_cfa rsp, 8", "ret", ".cfi_endproc",
    ".section .data.rel.ro,\"aw\"", ".p2align 3", "aimer_slots_base:", ".quad aimer_slots",
    ".hidden aimer_slots_base", ".globl aimer_slots_base", ".text",
    enter = sym enter,
);
