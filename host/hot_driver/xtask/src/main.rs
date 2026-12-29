//! Builds and checks hot reload. `cargo xtask` lists what it can do.
mod android;
mod counter;
mod diff;
mod phone;
mod saltty;
mod saltty_cache;
mod saltty_edits;
mod small;
mod tools;
mod version;
mod windows;

use small::Place;
use tools::Fail;

const HELP: &str = "cargo xtask <what>

  small             73 features against native Rust, and reloading, structs, enums, generics, cache and versions
  small asan        the same under AddressSanitizer
  small simulator   the same in the booted iOS simulator
  small android     the same on the Android device or emulator adb is connected to
  small windows     the same on Windows, which the command in the variable WINDOWS reaches (`ssh me@address`)
  counter           a headless Aimer app against the same one compiled by rustc
  counter simulator the same in the booted simulator
  app               an iOS app in the booted simulator: clicks, edits while it runs, and its picture
  all               all of the above that need no simulator
  bench             how fast the interpreter is
  bench android     the same on Android

  saltty compare    Saltty headless, from bytecode and compiled
  saltty cache      41 difficult edits, each compiled with and without the caches
  saltty edits      a scripted editing session, headless
  saltty structs    changes to the struct that owns Saltty's shells, headless and in a window
  saltty window     Saltty in a window; saving a file in its `src` reloads it
  saltty demo       the editing session in a window

  compile <crate> <file.rs>...   compiles programs that use only `mini` to out/
  diff <a.abc> <b.abc> [--all]   compares two modules

SALTTY names another Saltty checkout, DEVICE another simulator than the booted one, ANDROID_SERIAL
an Android device when there are several, and AIMER_DRIVER another compiler.
To run an app of your own: `aimer run --hot`.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(|a| &**a).collect();
    let result = match words[..] {
        ["small"] => small::run(Place::Here),
        ["small", "asan"] => small::run(Place::Asan),
        ["small", "simulator"] => small::run(Place::Simulator),
        ["small", "android"] => android::target().and_then(|t| small::run(Place::Android(t))),
        ["small", "windows"] => small::run(Place::Windows),
        ["counter"] => counter::run(false),
        ["counter", "simulator"] => counter::run(true),
        ["app"] => phone::run(),
        ["all"] => all(),
        ["bench"] => small::bench(Place::Here),
        ["bench", "android"] => android::target().and_then(|t| small::bench(Place::Android(t))),
        ["bench", "windows"] => small::bench(Place::Windows),
        ["saltty", "compare"] => saltty::compare(),
        ["saltty", "cache"] => saltty_cache::run(),
        ["saltty", "edits"] => saltty_edits::rehearse(),
        ["saltty", "structs"] => saltty_edits::structs(),
        ["saltty", "window"] => saltty::window(),
        ["saltty", "demo"] => saltty_edits::demo(),
        ["compile", name, ref files @ ..] => small::compile_programs(name, files),
        ["diff", a, b, ref more @ ..] => diff::print(a, b, more == ["--all"]),
        _ => return println!("{HELP}"),
    };
    if let Err(e) = result {
        eprintln!("FAILED: {e}");
        std::process::exit(1)
    }
}
/// The ones without a window or a simulator.
fn all() -> Fail {
    small::run(Place::Here)?;
    small::run(Place::Asan)?;
    counter::run(false)?;
    let place = saltty::Saltty::place();
    if !place.exists() {
        println!("SKIPPED: Saltty's checks, there is no {}", place.display());
        return Ok(());
    }
    saltty::compare()?;
    saltty_edits::rehearse()?;
    saltty_cache::run()
}
