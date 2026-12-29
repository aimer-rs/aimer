# aimer_hot_build

The side of hot reload that runs on the developer's computer. `aimer run --hot`
is made of it, and so are the checks in `host/hot_driver`. `aimer_hot_reload` is the other
side, in the running app.

1. [`Project`] reads an app's manifest and writes a small program beside its
   build output. It has the same dependencies as the app, but not the app.
2. [`Compiler`] drives the compiler in `host/hot_driver`: once to list what the libraries
   export, which the small program needs to be built, and then on every edit to
   turn the app into bytecode.
3. [`Server`] sends the bytecode to every app that connects. An app that runs an
   older version gets only what changed since. Working that out happens here,
   because this computer is faster than a phone.

[`Session`] puts the last two together.

The members of the app's workspace that it uses run from bytecode too, as [`Members`]. Each is
compiled to a file with its types and all its code first, which the app is then compiled against.

An app that already runs keeps its state, so nothing here restarts anything.
What cannot be changed in a running app is everything outside of these crates:
other dependencies, the manifest and the platform project.
