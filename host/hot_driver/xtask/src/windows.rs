//! Programs on a computer or virtual machine with Windows, built here and started there over SSH.
//!
//! The variable `WINDOWS` is the command that runs others there: `ssh me@address`, with whatever options it needs. It
//! has to log in with a key. Windows needs nothing but its OpenSSH server.
use crate::tools::{Fail, command, output};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The directory for the programs, in the home directory of the user there.
const THERE: &str = "aimer_hot";

/// Tells cargo how to link for Windows, with the libraries that `cargo xwin` downloads.
pub fn build(cargo: &mut Command, target: &str) -> Fail {
    let cache = match std::env::var_os("XWIN_CACHE_DIR") {
        Some(d) => PathBuf::from(d),
        None => {
            let home = std::env::home_dir().ok_or("there is no home directory")?;
            home.join(if cfg!(target_os = "macos") { "Library/Caches/cargo-xwin" } else { ".cache/cargo-xwin" })
        }
    };
    let arch = target.split('-').next().unwrap_or("");
    let libraries = ["crt/lib", "sdk/lib/um", "sdk/lib/ucrt"].map(|d| cache.join("xwin").join(d).join(arch));
    if let Some(missing) = libraries.iter().find(|d| !d.is_dir()) {
        return Err(format!("{} is not there; `cargo xwin cache xwin` downloads it", missing.display()));
    }
    let linker = format!("CARGO_TARGET_{}_LINKER", target.replace('-', "_").to_uppercase());
    cargo
        .env(linker, "rust-lld")
        .env("LIB", libraries.map(|d| d.display().to_string()).join(";"));
    Ok(())
}
fn there(line: &str) -> Fail<Command> {
    let ssh = std::env::var("WINDOWS").map_err(|_| "set WINDOWS to the command that reaches it, like `ssh me@address`")?;
    let mut words = ssh.split_whitespace();
    let mut c = Command::new(words.next().ok_or("WINDOWS is empty")?);
    c.args(words).arg(line);
    Ok(c)
}
/// Copies the program `host` and all bytecode in `out`.
pub fn push(host: &Path, out: &Path) -> Fail {
    output(&mut there(&format!("(if exist {THERE} rmdir /s /q {THERE}) & mkdir {THERE}\\out"))?)?;
    let files = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let names = files.flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "abc"));
    let names: Vec<_> = names.filter_map(|f| f.file_name().map(|n| n.to_owned())).collect();
    let send = |from: &Path, names: &[std::ffi::OsString], to: &str| -> Fail {
        let mut tar = command("tar", &["-c", "-z", "-f", "-", "-C"])
            .arg(from)
            .args(names)
            .env("COPYFILE_DISABLE", "1")
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("tar: {e}"))?;
        let archive = tar.stdout.take().ok_or("tar has no output")?;
        output(there(&format!("tar -x -z -f - -C {to}"))?.stdin(archive))?;
        match tar.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("tar failed".into()),
        }
    };
    send(out, &names, &format!("{THERE}\\out"))?;
    let (directory, name) = (host.parent(), host.file_name());
    send(directory.ok_or("no directory")?, &[name.ok_or("no name")?.to_owned()], THERE)
}
/// The program that [`push`] copied, in one of its modes. More arguments can follow.
pub fn run(mode: &str, changes: bool) -> Fail<Command> {
    let set = if changes { "set CHANGES=1&& " } else { "" };
    there(&format!("cd {THERE} && {set}host.exe {mode} out"))
}
