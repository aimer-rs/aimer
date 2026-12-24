# aimer_bytecode

The bytecode Aimer apps are hot reloaded with. The compiler driver of
AimerVM writes it and `aimer_vm` runs it.

A [`Module`] is a whole program: its functions, constants, vtables and the
layouts of its types. [`seal`] writes one to bytes and [`open`] reads it back.
[`Program`] compares two of them, so that a running program can be sent only
what changed.
Bytecode works on the real memory of compiled code, so a module made for other
libraries would read and write the wrong places. The header therefore names the
format and the libraries, and `open` refuses what does not fit. The format's
version is a fingerprint of this crate's sources, so it cannot be forgotten.

This is not a stable format. It fits the Aimer version it came with.
