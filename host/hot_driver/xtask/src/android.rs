//! Programs on an Android device or emulator, without an app around them.
use crate::tools::{Fail, command, output};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The directory on the device. Programs may run from here.
const THERE: &str = "/data/local/tmp/aimer_hot";
/// The oldest version of Android the generated projects support.
const API: u32 = 24;

/// The Rust target for the device or emulator.
pub fn target() -> Fail<&'static str> {
    target_of(output(&mut command("adb", &["shell", "getprop", "ro.product.cpu.abi"]))?.trim())
}
fn target_of(abi: &str) -> Fail<&'static str> {
    match abi {
        "arm64-v8a" => Ok("aarch64-linux-android"),
        "x86_64" => Ok("x86_64-linux-android"),
        _ => Err(format!("the interpreter does not run on an Android device for {abi}")),
    }
}
/// Tells cargo to use the linker of the NDK.
pub fn build(cargo: &mut Command, target: &str) -> Fail {
    let script = if cfg!(windows) { ".cmd" } else { "" };
    let linker = ndk()?.join("bin").join(format!("{target}{API}-clang{script}"));
    let variable = format!("CARGO_TARGET_{}_LINKER", target.replace('-', "_").to_uppercase());
    cargo.env(variable, linker);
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
    // Named so on a computer with any processor.
    let system = if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS };
    Ok(home.join("toolchains/llvm/prebuilt").join(format!("{system}-x86_64")))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_decides_the_target() {
        assert_eq!(target_of("arm64-v8a").as_deref(), Ok("aarch64-linux-android"));
        assert_eq!(target_of("x86_64").as_deref(), Ok("x86_64-linux-android"));
        for old in ["armeabi-v7a", "x86", ""] {
            assert!(target_of(old).is_err(), "{old}")
        }
    }
}
