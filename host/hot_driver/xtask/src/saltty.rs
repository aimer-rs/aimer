//! Saltty, a real app, from its sibling checkout. Its source is read in place and never written.
use crate::tools::{
    Fail, Package, aimer, command, finish, krate, output, read, same, serve, test, write,
};
use aimer_hot_build::{Crate, Event, Members, Output, Session};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Saltty {
    pub package: Package,
    pub program: PathBuf,
    /// The user's checkout.
    pub original: PathBuf,
}
impl Saltty {
    /// Where the checkout is, or should be.
    pub fn place() -> PathBuf {
        std::env::var_os("SALTTY").map_or_else(|| aimer().join("../Saltty"), PathBuf::from)
    }
    pub fn prepare() -> Fail<Saltty> {
        let original = Saltty::place();
        let original = original
            .canonicalize()
            .map_err(|e| format!("{}: {e}", original.display()))?;
        let names = ["aimer", "portable_pty", "unicode_width", "vte"];
        let package = Package::prepare(test("saltty"), &names, None)?;
        let program = package.build("saltty-host")?;
        Ok(Saltty {
            package,
            program,
            original,
        })
    }
    /// A copy to edit, named so that several can be used at once.
    pub fn copy(&self, name: &str) -> Fail<PathBuf> {
        let to = self.package.out(name);
        let mut c = command(
            "rsync",
            &[
                "-a",
                "--delete",
                "--checksum",
                "--exclude",
                "target",
                "--exclude",
                ".git",
            ],
        );
        output(
            c.arg(format!("{}/", self.original.display()))
                .arg(format!("{}/", to.display())),
        )?;
        Ok(to)
    }
    /// The crate in the Saltty checkout `source`. `name` tells its root module apart from others in use.
    pub fn app(&self, source: &Path, name: &str) -> Fail<Crate> {
        let file = self.package.out(&format!("app_{name}.rs"));
        let text = read(self.package.directory.join("app.rs"))?;
        write(
            &file,
            &text.replace("@SALTTY@", &source.display().to_string()),
        )?;
        let env = [
            ("MANIFEST_DIR", source.display().to_string().as_str()),
            ("PKG_NAME", "saltty"),
            ("PKG_VERSION", "0.1.0"),
            ("CRATE_NAME", "saltty"),
        ]
        .map(|(k, v)| (format!("CARGO_{k}"), v.into()))
        .into();
        Ok(Crate {
            env,
            ..krate("saltty", &file)
        })
    }
    /// What compiles this checkout again and again.
    pub fn session(&self, source: &Path) -> Fail<Session> {
        let output = self.package.out("session");
        std::fs::create_dir_all(&output).map_err(|e| e.to_string())?;
        Ok(Session {
            compiler: self.package.compiler.clone(),
            app: self.app(source, "session")?,
            members: Members::default(),
            output,
            sources: vec![source.join("src")],
        })
    }
    /// Compiles `source` to `out/<name>.abc`, as a patch of the module compiled before or as a new one.
    pub fn compile(&self, source: &Path, name: &str, patch: bool) -> Fail {
        let to = Output {
            module: self.package.out(&format!("{name}.abc")),
            layouts: Some(self.package.out("saltty.layouts")),
            cache: Some(self.package.out("cache.abc")),
            patch,
        };
        self.package
            .compiler
            .compile(&self.app(source, "saltty")?, &to)
            .map(drop)
    }
    /// The program in one of its modes, with a home of its own so that nobody's settings are touched.
    pub fn host(&self, source: &Path, arguments: &[&str]) -> Fail<Command> {
        let home = self.package.out("home");
        std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
        let mut c = command(&self.program, arguments);
        c.current_dir(source)
            .env("HOME", home)
            .env("SHELL", "/bin/sh")
            .env("ENV", "")
            .env("PS1", "ready> ");
        Ok(c)
    }
}
/// Runs the same scripted session from bytecode and compiled.
pub fn compare() -> Fail {
    println!("== Saltty, headless");
    let s = Saltty::prepare()?;
    let source = s.original.clone();
    s.compile(&source, "saltty", false)?;
    let run = |mode| {
        let o = finish(&mut s.host(&source, &[mode])?)?;
        print!(
            "{}",
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .map(|l| format!("  {mode}: {l}\n"))
                .collect::<String>()
        );
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
            .ok_or(format!("{mode}: {}", o.status))
    };
    let (compiled, ours) = (run("native")?, run("headless")?);
    if !ours.contains("answer=42") {
        return Err(format!("the shell in Saltty did not answer:\n{ours}"));
    }
    same("Saltty", &compiled, &ours)
}
pub fn window() -> Fail {
    let s = Saltty::prepare()?;
    let session = s.session(&s.original)?;
    serve(&session, |server, events| {
        let mut app = s
            .host(&s.original, &["window"])?
            .env("RELOAD", server.address())
            .spawn()
            .map_err(|e| e.to_string())?;
        println!(
            "Save a file in {}/src to change the app.",
            s.original.display()
        );
        // The app writes what it does with new code itself.
        for e in events {
            if e == Event::Disconnected {
                break;
            }
        }
        app.wait().map(drop).map_err(|e| e.to_string())
    })
}
