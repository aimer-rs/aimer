//! The registers of x86-64, as Windows uses them.
use super::{Regs, enter};
use std::arch::{asm, global_asm};

/// How many registers there are for integer arguments.
pub const INTS: usize = 4;
/// Whether the address for a result in memory is an argument before the others, or has a register of its own.
pub const HIDDEN_RESULT: bool = true;
/// Whether an argument's position alone decides its register, so that integers and floats use up each other's.
pub const BY_POSITION: bool = true;
/// Bytes between the return address and the arguments on the stack. The callee may keep its registers there.
pub const SHADOW: usize = 32;
/// From one entry point to the next.
pub const SLOT_BYTES: usize = 16;

/// The address of the thread's block, which tells threads apart.
#[inline(always)]
pub fn thread_register() -> usize {
    let v: usize;
    // SAFETY: `NtTib.Self` is at 0x30 in the block of every thread.
    unsafe { asm!("mov {}, gs:[0x30]", out(reg) v, options(nostack, preserves_flags, readonly)) }
    v
}
unsafe extern "C-unwind" {
    /// Loads every argument register, calls `target`, and stores the result registers.
    ///
    /// # Safety
    /// `regs` must hold valid arguments for `target`'s real signature.
    #[link_name = "aimer_call"]
    pub fn call(target: usize, regs: *mut Regs);
}

// `.seh_` describes the frames for unwinding, which on Windows goes by tables of its own. It recognises the end of a
// function by its instructions, so these must stay as they are: `lea rsp` or `add rsp`, `pop`s, and `ret`.
global_asm!(
    ".text", ".p2align 4", ".globl aimer_call",
    ".def aimer_call", ".scl 2", ".type 32", ".endef",
    "aimer_call:", ".seh_proc aimer_call",
    "push rbp", ".seh_pushreg rbp",
    "push rbx", ".seh_pushreg rbx",
    "sub rsp, 8", ".seh_stackalloc 8", // for the alignment
    "mov rbp, rsp", ".seh_setframe rbp, 0",
    ".seh_endprologue",
    "mov rbx, rdx",
    "mov r11, rcx",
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
    "sub rsp, {shadow}",
    "movsd xmm0, [rbx + 80]",
    "movsd xmm1, [rbx + 88]",
    "movsd xmm2, [rbx + 96]",
    "movsd xmm3, [rbx + 104]",
    "mov rcx, [rbx]",
    "mov rdx, [rbx + 8]",
    "mov r8, [rbx + 16]",
    "mov r9, [rbx + 24]",
    "call r11",
    "mov [rbx], rax",
    "mov [rbx + 8], rdx",
    "movsd [rbx + 80], xmm0",
    "movsd [rbx + 88], xmm1",
    "lea rsp, [rbp + 8]",
    "pop rbx",
    "pop rbp",
    "ret", ".seh_endproc",
    shadow = const SHADOW,
);

// `jmp` is written in bytes, else the assembler would choose between two lengths for each. `Regs` is above the shadow
// space for `enter`, and its two fields that are not there and the way back make the distance to the caller's shadow
// space 160 bytes, as elsewhere.
global_asm!(
    ".text", ".p2align 4", "aimer_slots:",
    ".rept 262144", "lea r11, [rip - 7]", ".byte 0xe9", ".long aimer_slot_common - . - 4", ".long 0xcccccccc", ".endr",
    ".def aimer_slot_common", ".scl 3", ".type 32", ".endef",
    "aimer_slot_common:", ".seh_proc aimer_slot_common",
    "sub rsp, 184", ".seh_stackalloc 184", ".seh_endprologue",
    "mov [rsp + 32], rcx", "mov [rsp + 40], rdx", "mov [rsp + 48], r8", "mov [rsp + 56], r9",
    "movsd [rsp + 112], xmm0", "movsd [rsp + 120], xmm1", "movsd [rsp + 128], xmm2", "movsd [rsp + 136], xmm3",
    "lea rcx, [rsp + 32]", "mov rdx, r11", "call {enter}",
    // For a result in memory, the first is still its address, which the caller expects back.
    "mov rax, [rsp + 32]", "mov rdx, [rsp + 40]", "movsd xmm0, [rsp + 112]", "movsd xmm1, [rsp + 120]",
    "add rsp, 184", "ret", ".seh_endproc",
    ".section .rdata,\"dr\"", ".p2align 3", ".globl aimer_slots_base", "aimer_slots_base:", ".quad aimer_slots", ".text",
    enter = sym enter,
);
