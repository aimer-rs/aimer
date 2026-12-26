//! Programs on an Android device or emulator, without an app around them.
use crate::tools::{Fail, command, output};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The directory on the device. Programs may run from here.
const THERE: &str = "/data/local/tmp/aimer_hot";
/// The oldest version of Android the generated projects support.
const API: u32 = 24;

/// Tells cargo to use the linker of the NDK.
pub fn build(cargo: &mut Command) -> Fail {
    let linker = ndk()?.join(format!("bin/aarch64-linux-android{API}-clang"));
    cargo.env("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER", linker);
    Ok(())
}
/// The compilers of `ANDROID_NDK_HOME`, or of the newest NDK that Android Studio installed.
fn ndk() -> Fail<PathBuf> {
    let home = match std::env::var_os("ANDROID_NDK_HOME").filter(|h| !h.is_empty()) {
        Some(home) => PathBuf::from(home),
        None => {
            let sdk = std::env::var_os("ANDROID_HOME").map(PathBuf::from);
            let all = sdk.and_then(|s| std::fs::read_dir(s.join("ndk")).ok());
            let version = |p: &PathBuf| -> Vec<u32> {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                name.split('.').filter_map(|n| n.parse().ok()).collect()
            };
            all.into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .max_by_key(version)
                .ok_or("there is no Android NDK; set ANDROID_NDK_HOME")?
        }
    };
    // The same on a Mac with any processor.
    Ok(home.join("toolchains/llvm/prebuilt/darwin-x86_64"))
}
/// Copies the program `host` and all bytecode in `out` to the device.
pub fn push(host: &Path, out: &Path) -> Fail {
    let directory = format!("{THERE}/out");
    output(&mut command("adb", &["shell", "rm", "-rf", THERE, "&&", "mkdir", "-p", &directory]))?;
    let files = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let files = files.flatten().map(|f| f.path());
    let mut c = command("adb", &["push", "-q"]);
    c.args(files.filter(|f| f.extension().is_some_and(|e| e == "abc")));
    output(c.arg(&directory))?;
    output(command("adb", &["push", "-q"]).arg(host).arg(THERE)).map(drop)
}
/// The program that [`push`] copied, in one of its modes.
pub fn run(mode: &str, changes: bool) -> Fail<Command> {
    let set = if changes { "CHANGES=1" } else { "" };
    // More arguments can follow. The device's shell gets all of them as one line.
    Ok(command("adb", &["shell", "cd", THERE, "&&", set, "./host", mode, "out"]))
}
