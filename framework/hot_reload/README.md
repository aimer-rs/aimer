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
- The state does not fit it, for example because a field changed its type: the
  app is cleared for a frame and starts again.
- The computer that compiles sends only what changed since the version that
  runs. If that does not fit, the app goes on until the whole module is there.
- It was made for other libraries or is damaged: it is refused with the reason,
  and the app goes on with its old code.

## Speed

Cargo reads profiles from the workspace root only. Without these lines in the
program's own `Cargo.toml` the interpreter itself runs unoptimized, many times
slower:

```toml
[profile.dev.package.aimer_vm]
opt-level = 3
[profile.dev.package.aimer_bytecode]
opt-level = 3
[profile.dev.package.aimer_hot_reload]
opt-level = 3
```

## Platforms

AArch64 macOS and iOS. On any other target this crate is empty.
