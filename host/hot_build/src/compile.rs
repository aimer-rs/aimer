use crate::Libraries;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The driver, the compiler for hot reload, with everything it needs to know about the libraries.
#[derive(Clone, Debug)]
pub struct Compiler {
    /// The program, see [`find_driver`].
    pub driver: PathBuf,
    /// The directory with the list of what the libraries export: `symbols.txt` and `symbols.s`.
    pub symbols: PathBuf,
    pub libraries: Libraries,
    /// More arguments for every call, such as `--target`.
    pub flags: Vec<String>,
}
/// A crate to compile.
#[derive(Clone, Debug)]
pub struct Crate {
    pub name: String,
    /// The file with its root module.
    pub source: PathBuf,
    pub edition: String,
    /// More arguments of `rustc`, such as `--cfg`.
    pub flags: Vec<String>,
    /// What `env!` and macros can see, as cargo sets it.
    pub env: Vec<(String, OsString)>,
}
/// What a compilation writes.
#[derive(Clone, Debug, Default)]
pub struct Output {
    /// The bytecode.
    pub module: PathBuf,
    /// The record of all layouts the program's types ever had, which is read and written again.
    pub layouts: Option<PathBuf>,
    /// What was compiled before, to save time.
    pub cache: Option<PathBuf>,
    /// Keeps the layouts in the record, so that a running program can take the module with its state.
    pub patch: bool,
}

/// What the driver is told through its environment. None of it may come from outside by accident.
const OPTIONS: [&str; 9] = [
    "ABC_BINDGEN",
    "ABC_CACHE",
    "ABC_CRATES",
    "ABC_LAYOUTS",
    "ABC_NATIVES",
    "ABC_NO_REUSE",
    "ABC_OUT",
    "ABC_PATCH",
    "ABC_VERBOSE",
];

impl Compiler {
    fn command(&self, edition: &str) -> Command {
        let mut c = Command::new(&self.driver);
        for o in OPTIONS {
            c.env_remove(o);
        }
        c.args(["--edition", edition, "--crate-type", "lib", "-Awarnings"]);
        c.args(&self.flags).args(self.libraries.arguments());
        c
    }
    /// Lists what the libraries export. The program that runs the bytecode has to be built after this, and again
    /// whenever this returns `true`: then the list is another one than before.
    pub fn bindgen(&self) -> Result<bool, String> {
        let new = self.symbols.join("new");
        write(
            &new.join("stub.rs"),
            &self
                .libraries
                .names()
                .map(|n| format!("extern crate {n};\n"))
                .collect::<String>(),
        )?;
        let mut c = self.command("2024");
        run(c.env("ABC_BINDGEN", &new).arg(new.join("stub.rs")))?;
        let mut changed = false;
        for f in ["symbols.txt", "symbols.s"] {
            // An equal file stays, because cargo goes by its date.
            let text = std::fs::read_to_string(new.join(f)).map_err(|e| format!("{}: {e}", new.join(f).display()))?;
            changed |= write_new(&self.symbols.join(f), &text)?
        }
        Ok(changed)
    }
    /// Compiles `krate`, and returns what the driver said. The error holds the compiler's messages.
    pub fn compile(&self, krate: &Crate, to: &Output) -> Result<String, String> {
        run(&mut self.command_for(krate, to))
    }
    /// The command [`Compiler::compile`] runs, for a caller who wants to change it.
    pub fn command_for(&self, krate: &Crate, to: &Output) -> Command {
        let mut c = self.command(&krate.edition);
        c.args(["--crate-name", &krate.name, "-Coverflow-checks=on"])
            .args(&krate.flags);
        c.arg(&krate.source).envs(krate.env.iter().map(|(k, v)| (k, v)));
        c.env("ABC_NATIVES", self.symbols.join("symbols.txt"))
            .env("ABC_OUT", &to.module);
        for (name, file) in [("ABC_CACHE", &to.cache), ("ABC_LAYOUTS", &to.layouts)] {
            if let Some(f) = file {
                c.env(name, f);
            }
        }
        if to.patch {
            c.env("ABC_PATCH", "1");
        }
        c
    }
}

/// Runs a command to its end. The error is what it wrote to its error output.
pub(crate) fn run(c: &mut Command) -> Result<String, String> {
    let o = c.output().map_err(|e| format!("{}: {e}", c.get_program().display()))?;
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    match o.status.success() {
        true => Ok(said),
        false if said.trim().is_empty() => Err(format!("{} failed, {}", c.get_program().display(), o.status)),
        false => Err(said),
    }
}
fn write(file: &Path, text: &str) -> Result<(), String> {
    let dir = file.parent().expect("a file is in a directory");
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(file, text))
        .map_err(|e| format!("{}: {e}", file.display()))
}
/// Writes a file unless it already says the same. Returns whether it did.
pub(crate) fn write_new(file: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read_to_string(file).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    write(file, text).map(|()| true)
}

/// Where the driver is for apps that use the checkout `aimer`: the program named by the environment variable
/// `AIMER_DRIVER`, or else what [`driver_build`] makes.
pub fn driver_path(aimer: &Path) -> PathBuf {
    match std::env::var_os("AIMER_DRIVER") {
        Some(d) => PathBuf::from(d),
        None => driver_source(aimer).join("target/debug/driver"),
    }
}

/// The directory of the driver in the checkout `aimer`. Its `rust-toolchain.toml` names the Rust it is written for,
/// which has to be the one of the app as well.
pub fn driver_source(aimer: &Path) -> PathBuf {
    aimer.join("host/hot_driver")
}

/// The command that builds the driver in the checkout `aimer`, with the Rust it is written for.
pub fn driver_build(aimer: &Path) -> Result<Command, String> {
    let source = driver_source(aimer);
    if !source.join("driver/Cargo.toml").is_file() {
        return Err(format!(
            "Hot reload needs its compiler, which is not in {}. Use a newer Aimer, or set AIMER_DRIVER to the compiler.",
            source.display()
        ));
    }
    let mut c = Command::new("cargo");
    // An outer cargo may have set these for the app. The driver is a project of its own.
    c.args(["build", "-p", "driver", "--target-dir"])
        .arg(source.join("target"))
        .env_remove("RUSTFLAGS")
        .env_remove("RUSTUP_TOOLCHAIN")
        .current_dir(&source);
    Ok(c)
}

/// Finds the driver and makes sure that it fits the `rustc` of the project in `project`.
///
/// It is the one at [`driver_path`], which is built if necessary unless `AIMER_DRIVER` names it.
pub fn find_driver(aimer: &Path, project: &Path) -> Result<PathBuf, String> {
    let driver = driver_path(aimer);
    if std::env::var_os("AIMER_DRIVER").is_none() {
        run(driver_build(aimer)?.arg("-q"))
            .map_err(|e| format!("The compiler for hot reload could not be built.\n{e}"))?;
    }
    let version = |program: &Path| {
        let o = Command::new(program).arg("-vV").current_dir(project).output();
        let o = o.map_err(|e| format!("{}: {e}", program.display()))?;
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        Ok::<_, String>(
            text.lines()
                .find_map(|l| l.strip_prefix("commit-hash: ").map(str::to_owned))
                .unwrap_or(text),
        )
    };
    let (ours, theirs) = (version(&driver)?, version(Path::new("rustc"))?);
    if ours != theirs {
        return Err(format!(
            "The compiler for hot reload was built with another Rust ({ours}) than this project uses ({theirs}). Use the same rust-toolchain.toml in both."
        ));
    }
    Ok(driver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_says_only_what_was_asked_for() {
        let compiler = Compiler {
            driver: "driver".into(),
            symbols: "out".into(),
            libraries: Libraries::at(
                vec![("aimer".into(), "/a/libaimer.rmeta".into())],
                ["/deps".into()].into(),
            ),
            flags: vec!["--target".into(), "ios".into()],
        };
        let krate = Crate {
            name: "app".into(),
            source: "src/main.rs".into(),
            edition: "2021".into(),
            flags: vec!["--cfg=feature=\"x\"".into()],
            env: vec![("CARGO_PKG_NAME".into(), "app".into())],
        };
        let c = compiler.command_for(
            &krate,
            &Output {
                module: "app.abc".into(),
                ..Output::default()
            },
        );
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(
            args.join(" "),
            "--edition 2021 --crate-type lib -Awarnings --target ios --extern=aimer=/a/libaimer.rmeta -Ldependency=/deps \
             --crate-name app -Coverflow-checks=on --cfg=feature=\"x\" src/main.rs"
        );
        let env = |name: &str| {
            c.get_envs()
                .find(|(k, _)| *k == name)
                .and_then(|(_, v)| v)
                .map(|v| v.to_string_lossy().into_owned())
        };
        assert_eq!(env("ABC_OUT").as_deref(), Some("app.abc"));
        assert_eq!(
            (env("ABC_PATCH"), env("ABC_LAYOUTS"), env("ABC_CACHE")),
            (None, None, None)
        );
        assert_eq!(env("CARGO_PKG_NAME").as_deref(), Some("app"));
    }

    #[test]
    fn an_equal_file_is_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/b.txt");
        assert_eq!(write_new(&file, "x"), Ok(true));
        assert_eq!(write_new(&file, "x"), Ok(false));
        assert_eq!(write_new(&file, "y"), Ok(true));
    }
}
