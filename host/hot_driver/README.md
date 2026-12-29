# Hot reload: the driver and its checks

Runs Rust programs from bytecode, for hot reload while developing
[Aimer](https://github.com/aimer-rs/aimer) apps. Saving a file replaces only the functions that
changed, and the running program keeps its state. This also works where new machine code is not
allowed, such as iOS.

User code, which is the app and the members of its workspace it uses, is compiled by rustc's frontend to MIR, lowered to bytecode, and interpreted. Libraries
stay machine code. No bindings are written by hand: the driver lists every symbol of the compiled
libraries, and the bytecode carries rustc's own calling convention for each call.

To use it, run an app with

    aimer run --hot

on macOS, the iOS Simulator, an iPhone, an iPad, Android, Linux or Windows. It finds the driver
here, in the Aimer checkout the app uses, and builds it the first time. The driver itself runs on
AArch64 macOS, on AArch64 and x86-64 Linux (glibc), and on AArch64 and x86-64 Windows.

This directory is a workspace of its own and not a member of Aimer's, because the driver needs the
`rustc-dev` component. Run the commands below in it.

`cargo xtask` builds and checks all of this, and lists what it can do:

| Command                                     | What it does                                                                                                 |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `cargo xtask small`                         | Compares 73 features with native Rust, runs the reload, struct, enum, generic, cache and version scenarios   |
| `cargo xtask small asan` / `simulator`      | The same under AddressSanitizer / inside the booted iOS simulator                                            |
| `cargo xtask counter` / `counter simulator` | A headless Aimer app from bytecode, next to the same one compiled by rustc                                   |
| `cargo xtask app`                           | An iOS app in the booted simulator: clicks, edits while it runs, and its picture                             |
| `cargo xtask all`                           | All of these that need no simulator, and Saltty's that need no window, if there is a checkout beside Aimer's |

The scenarios run twice: with whole modules, and with only the changes between them.

## Rust version

Everything is built by the stable compiler pinned in `rust-toolchain.toml`. The driver, the
libraries and the host must come from the same version, because bytecode contains its struct layouts
and symbol names. Only the driver uses compiler internals; `.cargo/config.toml` allows it that. They
change between versions, so an upgrade starts with the driver.

## The crates

| Directory                                    | What it is                                                                           |
| -------------------------------------------- | ------------------------------------------------------------------------------------ |
| `driver/`                                    | rustc with a different backend: MIR to bytecode, and `bindgen`                       |
| `tests/host`, `tests/mini`, `tests/user`     | The interpreter's tests, a small library for them, and the programs they run         |
| `xtask/`                                     | Builds and checks everything                                                         |
| `tests/counter`, `tests/saltty`, `tests/ios` | Programs that use `aimer::hot_reload`: a headless comparison, Saltty, and an iOS app |

The other parts are members of Aimer's workspace:

| In the Aimer repository                     | What it is                                                                                                |
| ------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `cores/bytecode` (`aimer_bytecode`)         | The bytecode format; `bc` in the driver's source                                                          |
| `cores/vm` (`aimer_vm`)                     | The interpreter. Knows nothing of widgets                                                                 |
| `framework/hot_reload` (`aimer_hot_reload`) | Runs an app from bytecode and reloads it: `Host`, and `Source` for where new bytecode comes from          |
| `host/hot_build` (`aimer_hot_build`)        | The developer's computer's side: lists the libraries' symbols, compiles on every edit, sends what changed |

Aimer offers the last as `aimer::hot_reload` with its feature `hot-reload`.

An app needs no changes: interpreted, its `main` hands its `AimerApp` to the program around it
instead of starting it. The test apps here have no `main`, but `pub fn root() -> AnyWidget` and
maybe `pub fn setup()`. `aimer run --hot` writes the program around the app, which is short:

```rust
fn main() {
    Host::new("my_app", symbols!()).source(Source::from_env()).run()
}
```

`symbols!()` links the table bindgen made, whose directory the program's build script names in
`AIMER_SYMBOLS` (see `tests/counter/build.rs`).

## Only what changed is sent

The Mac compares the new module with the one the app runs, because it is faster than a phone. An app
says which version it has, by a number in the module's header, when it connects and after everything
it received:

- If the Mac knows that version, it sends the functions, constants and layouts that differ. On the
  demo counter that is 6 KB of 9.7 MB, and an iPad Pro installs it in 1 to 3 ms.
- If the app's state does not fit the change, the app goes on, and gets the whole module to start
  again with.
- An app that was busy or in the background gets one change to the newest version, not every one in
  between.

An app without any code yet is blank until the first module arrives, so nothing has to be put into
its bundle.

## Members of the app's workspace

An app can be made of several crates. The driver compiles each member the app uses to metadata, with
`ABC_METADATA=<file>`, and has rustc put the code of every function in there, not only of generic
ones. The app is compiled against these files instead of the libraries cargo made. They are all in
one directory, `ABC_OWN`, by which the driver knows that their code is the user's and not a
library's (`driver/src/own.rs`). `aimer_hot_build` decides which members that are, and compiles only
those an edit concerns.

Members differ from the app in two ways. Their structs and enums have no tail (see below), so that
another field needs a restart. And an edit of one lowers all code of the app again, as the second
compile cache only follows edits within the app.

## Making the bytecode fast

A call costs the interpreter far more than what `Range::next` or `Cell::get` does, so the driver
works on the code of each function before it writes instructions (`driver/src/lower/`):

- `code.rs` puts small library functions in the place of their calls. **A function of the app is
  never inlined**, not even with `#[inline(always)]`: a running loop reaches the new version of a
  function only through a call. rustc's own MIR inliner is off for the same reason.
- `tidy.rs`, `parts.rs`, `fold.rs` and `thread.rs` clear away what that leaves: copies, a `Some`
  that is taken apart at once, operations on constants, and tests whose outcome is known.
- `fuse.rs` writes common groups as one instruction, such as an addition with its overflow check, or
  a comparison with the branch on it.
- `neat.rs` goes over the finished instructions. Results go straight to where they end up instead of
  through a temporary, what nobody reads is not written, and an enum is tested by its tag as it is
  stored. It leaves every place alone whose address was taken, except for reading it before
  something else can write there.

What a function becomes depends only on itself and on library code, never on what was lowered before
it. The caches rely on that. rustc's debug checks for null and misaligned pointers are left out of
library functions, and stay in those of the app.

`cargo xtask bench` times five small loops. Single runs vary a lot, so compare the lowest of
several.

## Bytecode that does not fit

Bytecode for other library layouts would read and write the wrong memory, so it is refused, and a
running app goes on with the code it has:

- The driver refuses to compile when a library is not the one bindgen saw, and names it. A changed
  private field is enough.
- A program takes only bytecode made for the symbol table it was linked with.
- Bytecode of another format, half a file, or something else entirely is recognised by its header.
  The format's version is a fingerprint of `aimer_bytecode`'s source, so it cannot be forgotten.

The interpreter is one of Aimer's libraries now, so a change to it also asks for bindgen. What
remains is a changed driver with the same format: compile the bytecode again after changing it.

## Panics

A panic in interpreted code runs destructors on its way up and can be caught, also across compiled
code and threads. Each function has its cleanup code behind its normal code, and a table
(`Func::pads`) of which instructions lead there. `panics.rs` in `aimer_vm` runs it frame by frame. A
panic in a destructor during another panic ends the program, as in compiled Rust. The text is the
same as well, except for the debug checks of unsafe code, where the VM leaves out the address or
value.

A panic names the same place in the source as in compiled Rust. A `#[track_caller]` function gets it
as a hidden last argument, as compiled ones do, and `Func::lines` lists the places of the VM's
checks. Those places are not part of a function's hash: one that only moved in its file is replaced,
so that it names the right line, but does not count as edited.

## Memory

There is no garbage collector: values are dropped where rustc says. `reclaim.rs` in `aimer_vm` frees
replaced code:

- After a reload, once every other thread has been outside interpreted code since. A thread that
  never leaves it, such as one that waits in a loop of the app, keeps all code that is replaced from
  then on.
- After `Vm::restart`, library functions that name nothing of the app stay as they are
  (`Func::library`, which `cache.rs` in the driver decides). The app's old functions are freed and
  their places used again, except those an entry point or a vtable leads to: compiled code may still
  have them as a callback.
- Constants, vtables and entry points are never freed, as a value may point to them.

## Reload rules

- A changed function is replaced; code already running finishes with its old version.
- A closure that captures something else is a new closure; existing ones keep their old code.
- A changed struct or enum of the user crate that cannot be patched in place (see below) is refused
  until the host drops its state and calls `Vm::restart`.
- A changed function signature, async function or async block is a new function; whoever holds the
  old one keeps it. One that waits for a changed one while it is suspended is a new one as well.
- Threads can keep running during a patch. After a struct change the host clears the widget tree,
  draws a frame, then restarts: old and new versions of a type share a `TypeId`, so they must never
  meet.

## Saltty

`tests/saltty` runs the real Saltty from the sibling checkout. Its source is read in place and never
written.

| Command                             | What it does                                                                                  |
| ----------------------------------- | --------------------------------------------------------------------------------------------- |
| `cargo xtask saltty compare`        | Runs the same scripted session from bytecode and compiled                                     |
| `cargo xtask saltty cache`          | Compares cached and uncached builds after 41 difficult edits, on fresh and on patched layouts |
| `cargo xtask saltty edits` / `demo` | An editing session, headless / in a window                                                    |
| `cargo xtask saltty structs`        | Changes to the struct that owns the shells, headless and in a window                          |
| `cargo xtask saltty window`         | Real window; saving a file in `Saltty/src` reloads it                                         |

A reload calls `aimer::quiver::rebuild_all_widgets()`, which builds every widget again and keeps its
state. Rebuilding a parent makes Aimer create and discard a second state for its stateful children,
and Saltty starts a shell there. `pass.rs` in `aimer_hot_reload` therefore sits above the app's
root, so the root itself is not made again. An app that starts something in the `create` of a deeper
widget still starts it again on every reload. A restart opens a new shell, and the old one keeps
running until the window closes.

## Changing a struct or enum while it is in use

With `ABC_LAYOUTS=<file>` every ordinary struct of the user crate ends in a hidden pointer, its
tail, and the file records where each field is. A build with `ABC_PATCH=1` keeps those places. New
fields go into a block behind the tail, which the VM makes when an old value is first asked for one,
using the field's `Default`. So values never move, and adding, removing or retyping a field needs no
restart. Renaming a field, or changing its type, counts as removing it and adding another: it starts
again from its default.

Enums can gain variants anywhere, reorder them, and change the fields of a variant like those of a
struct. Each variant keeps the one-byte tag it first got, and code translates it to rustc's number,
so `as u8` and ordering follow the source. An enum that is `Copy` has no tail: a new variant must
fit in the space it has (16 bytes or more when some variant has data, none otherwise), and its
existing variants cannot change.

Each instance of a generic type, such as `Panel<u32>`, has its own record. `driver/src/names.rs`
names the closures in a type by where they are defined, what they capture and what the function
around them is generic over, because rustc prints only a line number, which moves with every edit.

Still a restart: a removed or renamed variant, since a value may still be one; a new field without
`Default`; trait method lists; structs that are `Copy` or empty; structs with a `T: ?Sized` last
field; anything with a `repr`; enums with a number above 255 or an uninhabited variant; a `const` or
`static` whose initial value contains a struct or variant with an added field.

Old code must not look for a removed field in a value made after the patch, which never had it. So a
patch that removes a field is also refused, and needs a restart, if a callback that the new version
no longer has uses that field, or if a function using it is still running after 0.1 s. Callbacks the
new version still has simply get their new code. The same goes for old code that tells the variants
of an enum apart when a patch adds one. Install patches between frames, where the UI thread runs no
interpreted code.

Limits: another thread that enters such a function in the few milliseconds between the check and the
installation is only noticed afterwards. A struct that needed no `Drop` leaks its added block. A
size check such as `assert!(size_of::<S>() == 16)` fails, because of the tail.

`std::mem::discriminant` values and numbers stored before a patch that renumbers variants keep the
old number.

`cargo xtask small` checks all this on small programs, `cargo xtask saltty structs` on Saltty's
shell-owning struct.

## Compile cache

`ABC_CACHE` names a file holding lowered library functions that mention no type of the user crate.
No edit can change those, so they are reused until the driver, the libraries or the flags change.

A second file beside it, `<ABC_CACHE>.types`, holds everything else: the app's own functions, and the
library functions made for its types. They are reused as long as every type, trait, impl and constant
item of the app is the same, so an edit inside of a function lowers little more than that function:

- One of the app's functions is lowered again when its code is another (`bodies.rs`): its MIR, a
  constant inside of it, the line of a call or a check, or a closure, async block or hidden type it
  mentions. A line added at the top of a file therefore lowers what is below it in that file.
- Those that call it stay, since they only have its name. A new signature makes a new name.
- `reuse.rs` keeps track of what leads where, and finds generic functions that only kept ones reach.

An empty `ABC_CACHE` turns both off, and `ABC_NO_REUSE` the second. `ABC_VERBOSE` says how much was
lowered. `cargo xtask diff` compares two builds.

## iOS

`tests/ios` is an iOS app for `cargo xtask app`, linked with the Swift launcher the `aimer` tool
generates. For an app of your own, `aimer run --hot` does everything, including signing on a real
device.

The app connects to the Mac (`RELOAD`), since a phone cannot watch the Mac's files. A simulator uses
the loopback address. A device uses the tunnel that Xcode's tools keep to it, by cable or Wi-Fi, or
else the local network. The Mac sends the app's code only to who knows the password in `RELOAD`,
which is new for every run, but nothing is encrypted. Clicks in the check enter through
`aimer_ios_pointer_event`, where the launcher reports a mouse, not as finger touches.

A real device enforces code signing, which the simulator does not. `aimer run --hot` was tried on an
iPad Pro (iPadOS 27.4) with taps and five edits, by cable. A free Apple account allows three such
apps per device, and its profiles expire after seven days.

## Android

The library is a `cdylib` with the interpreter in it, for `aarch64-linux-android` or
`x86_64-linux-android`, as the device or emulator needs. Android starts apps without an environment,
so `aimer run --hot` writes what is in `RELOAD` elsewhere to the app's private file
`files/aimer_reload`, and `adb reverse` leads the app's connection to this computer.
`cargo xtask small android` runs the feature checks on the device `adb` is connected to. Tried on
the ARM emulator (Android 17), not on a real phone. For x86-64 the feature checks pass with
Android's C library in a container, and an app builds; no app ran there yet.

## Linux

Everything runs on the same computer, and the program around the app is an ordinary executable.
`cargo xtask small`, `small asan` and `counter` work there as on a Mac; `counter` needs a font to be
installed. `small asan` does not look for leaks: what a finished thread and `Vm::restart` leave
behind is on purpose. Tried on Debian 13 in a virtual machine, with `aimer run --hot` on a virtual
X11 screen with software Vulkan; not with Wayland or a real graphics card.

x86-64 passes arguments in other registers, and C structs partly on the stack; `native/x86_64.rs` in
`aimer_vm` and `driver/src/abi.rs` know how. It was tried in the same way, but on a Mac that
translates it (Rosetta), not on a real Intel or AMD processor. With `INTEL=1` and a cross linker in
cargo's configuration, `small`, `small asan` and `counter` on AArch64 Linux check it too;
`small asan` needs Rosetta, as AddressSanitizer does not start under QEMU.

## Windows

On ARM (`aarch64-pc-windows-msvc`) and on Intel and AMD (`x86_64-pc-windows-msvc`). The app is a
program with the interpreter in it, as on Linux. Windows differs in how a function finds the
thread-locals (`bindgen.rs`), in the tables for unwinding and in the lookup of C functions
(`native.rs` in `aimer_vm`). On x86-64 it also passes arguments in other registers: the first four
by position, whether integers or floats, with 32 bytes kept free on the stack
(`native/x86_64_windows.rs`). `aimer_hot_build` puts the compiler's libraries into the driver's
`PATH`, and a long list of libraries into a file, as a command may have 32 KiB only.

It needs Microsoft's C++ Build Tools. The TLS library that Aimer uses needs their component "C++
Clang Compiler for Windows" too, with or without hot reload.

`cargo xtask small` and `cargo xtask counter` run there. From another computer,

    WINDOWS='ssh me@address' cargo xtask small windows

builds the small programs for ARM here and runs them there. It needs the Windows SDK that
`cargo xwin` downloads, the target `aarch64-pc-windows-msvc`, and an OpenSSH server on Windows that
accepts a key.
