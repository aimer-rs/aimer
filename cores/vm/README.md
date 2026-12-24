# aimer_vm

An interpreter for Rust programs that a compiler driver lowered to
`aimer_bytecode`. It knows nothing of widgets; `aimer_hot_reload` connects it
with Aimer.

Interpreted code uses rustc's own memory layouts and calling convention, so it
and compiled libraries call each other directly, share values and catch each
other's panics. Both directions use machine code that was compiled ahead of
time, which is why it also works on iOS.

- [`symbols!`] links the table of compiled functions a program may call.
- [`Vm::install`] starts the interpreter with it.
- [`Vm::read`] checks bytecode and [`Vm::load`] installs it. Loading again
  replaces only the functions that changed, while the program runs.

It runs on AArch64 macOS and iOS. On any other target this crate is empty.
