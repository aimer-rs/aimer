# aimer_hot_reload

Runs an Aimer app from bytecode and replaces its code while it runs. Aimer and
all other libraries stay compiled. This is for development: an app with a
[`Source::Network`] runs whatever that address sends.

`aimer run --hot` does everything described here by itself. The app keeps
its `#[aimer::main]`, which hands its `AimerApp` over instead of starting it. A
small compiled program shows it:

```ignore
use aimer::hot_reload::{Host, Source, symbols};

fn main() {
    Host::new("my_app", symbols!())
        .module("out/my_app.abc")
        .source(Source::from_env())
        .run();
}
```

[`Host`] is all a program needs. [`Root`], [`load`], [`update`] and [`restart`]
are for tests that decide themselves when something is loaded.

## What happens to new code

- It fits the running app: every widget builds again and keeps its state. If
  `main` itself changed, it runs again and its new widget is shown.
- A widget had panicked and shows its error: it builds again too, with the state
  it had. Only a panic while it took over its parent's configuration loses that
  state, and it starts over.
- An event handler panicked: a debug build logs it with its source line and goes
  on, so the handler can be fixed and used again. What it changed before the
  panic stays changed.
- The app panicked while a frame was drawn, in a `paint` or a layout: it is
  logged with its source line, and the app starts again with a new state and the
  code it has. The usual reason is state from before the edit, such as a list
  loaded at the start that the new code expects to be longer, or a new `Vec`
  field, which begins empty. If it panics again within three seconds, the app
  stays blank until the next change. Values in a `static` or a thread-local of
  the app outlive this kind of start.
- The state does not fit it, for example because a field changed its type: the
  app is cleared for a frame and starts again.
- The computer that compiles sends only what changed since the version that
  runs. If that does not fit, the app goes on until the whole module is there.
- An asset was replaced or added: every widget builds again and shows it. A sound
  or a video that is open goes on with what it has, and a font that was
  registered already stays as it is until the app is started again.
- It was made for other libraries or is damaged: it is refused with the reason,
  and the app goes on with its old code.

## Speed

Cargo reads profiles from the workspace root only. Without these lines in the
program's own `Cargo.toml` the interpreter itself runs unoptimized, many times
slower:

```toml
[profile.dev.package.aimer_vm]
opt-level = 3
debug-assertions = false
[profile.dev.package.aimer_bytecode]
opt-level = 3
[profile.dev.package.aimer_hot_reload]
opt-level = 3
```

The app's own code is interpreted, its `main` included. Work done there on every
pixel of the pictures, for example, can take seconds before the window shows,
and again at every restart. The log says when `main` begins and how long it
took.

## Platforms

AArch64 macOS and iOS, and AArch64 and x86-64 Android, Linux and Windows. On any other target this crate is empty.
