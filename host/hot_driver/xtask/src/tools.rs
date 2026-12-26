//! Running programs and looking at what they say.
use aimer_hot_build::{Built, Compiler, Crate, Event, Libraries, Reload, Server, Session, find_driver};
use serde_json::Value;
use std::hash::{BuildHasher, RandomState};
use std::net::Ipv4Addr;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// What went wrong, for people.
pub type Fail<T = ()> = Result<T, String>;

pub const INTEL: &str = "x86_64-unknown-linux-gnu";
/// Whether the checks of this computer are for x86-64. With the variable `INTEL` they are on AArch64 Linux too, where
/// QEMU has to run the programs and cargo has to know a linker for them.
pub fn intel() -> bool {
    cfg!(target_os = "linux") && (cfg!(target_arch = "x86_64") || std::env::var_os("INTEL").is_some())
}

/// The directory `host/hot_driver`.
pub fn root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent()
        .expect("xtask is in `hot_driver`")
        .to_path_buf()
}
/// The checkout of Aimer this is part of.
pub fn aimer() -> PathBuf {
    root()
        .ancestors()
        .nth(2)
        .expect("`hot_driver` is in `aimer/host`")
        .to_path_buf()
}
/// A program or library of the checks.
pub fn test(name: &str) -> PathBuf {
    root().join("tests").join(name)
}
/// The driver, built if necessary.
pub fn driver() -> Fail<PathBuf> {
    find_driver(&aimer(), &root())
}
pub fn command(program: impl AsRef<Path>, args: &[&str]) -> Command {
    let mut c = Command::new(program.as_ref());
    c.args(args);
    c
}
/// Cargo as it runs in `directory`, without what this process inherited from the one that started it.
pub fn cargo(directory: &Path, args: &[&str]) -> Command {
    let mut c = command("cargo", args);
    for (name, _) in std::env::vars() {
        if name.starts_with("CARGO_") && name != "CARGO_HOME" {
            c.env_remove(name);
        }
    }
    c.current_dir(directory);
    c
}
/// Runs to the end, whatever that is.
pub fn finish(c: &mut Command) -> Fail<Output> {
    c.output()
        .map_err(|e| format!("{}: {e}", c.get_program().display()))
}
/// The output of a program that must succeed.
pub fn output(c: &mut Command) -> Fail<String> {
    let o = finish(c)?;
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    match o.status.success() {
        true => Ok(out),
        false => Err(format!(
            "{c:?}: {}\n{}{}",
            o.status,
            tail(&out),
            tail(&String::from_utf8_lossy(&o.stderr))
        )),
    }
}
/// The end of a long text.
fn tail(s: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(40)..]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}
pub fn read(file: impl AsRef<Path>) -> Fail<String> {
    std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.as_ref().display()))
}
pub fn write(file: impl AsRef<Path>, text: &str) -> Fail {
    let file = file.as_ref();
    let dir = file.parent().expect("a file is in a directory");
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(file, text))
        .map_err(|e| format!("{}: {e}", file.display()))
}
/// Says how two texts differ.
pub fn same(what: &str, expected: &str, is: &str) -> Fail {
    if expected == is {
        println!("{what}: as expected");
        return Ok(());
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (expected.lines().collect(), is.lines().collect());
    let at = a
        .iter()
        .zip(&b)
        .position(|(a, b)| a != b)
        .unwrap_or(a.len().min(b.len()));
    let line = |x: &[&str]| x.get(at).copied().unwrap_or("nothing").to_owned();
    Err(format!(
        "{what}, line {}\n  expected: {}\n  is:       {}",
        at + 1,
        line(&a),
        line(&b)
    ))
}
/// Replaces texts that must each be there exactly once.
pub fn sub(text: &str, pairs: &[(&str, &str)]) -> Fail<String> {
    pairs.iter().try_fold(text.to_owned(), |t, (old, new)| {
        match t.matches(old).count() {
            1 => Ok(t.replace(old, new)),
            n => Err(format!("`{old}` is there {n} times")),
        }
    })
}
/// Runs independent jobs at the same time, and reports the first failure after all are done.
pub fn at_once<T: Sync>(jobs: &[T], run: impl Fn(&T) -> Fail + Sync) -> Fail {
    let next = std::sync::atomic::AtomicUsize::new(0);
    // Every compiler has four threads itself.
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get() / 2)
        .clamp(1, jobs.len().max(1));
    let work = || {
        let mut result = Ok(());
        while let Some(job) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            result = result.and(run(job))
        }
        result
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter()
            .map(|t| t.join().unwrap_or(Err("a job panicked".into())))
            .fold(Ok(()), Fail::and)
    })
}

/// A crate that is a single file, or begins with it.
pub fn krate(name: &str, source: &Path) -> Crate {
    Crate {
        name: name.into(),
        source: source.into(),
        edition: "2024".into(),
        flags: vec![],
        env: vec![],
    }
}
/// Serves an app while `scenario` edits its source, which happens on this thread. The scenario gets the server and
/// what is heard from it.
pub fn serve<T>(
    session: &Session,
    scenario: impl FnOnce(&Server, &Receiver<Event>) -> Fail<T>,
) -> Fail<T> {
    let first = session.first()?;
    let (send, events) = channel();
    let send = Mutex::new(send);
    // Nobody listens any more once the scenario is over.
    let tell = move |e| {
        drop(
            send.lock()
                .expect("nothing panics while holding it")
                .send(e),
        )
    };
    let secret = format!("{:x}", RandomState::new().hash_one(std::process::id()));
    let server =
        Server::start(&[Ipv4Addr::LOCALHOST.into()], secret, tell).map_err(|e| e.to_string())?;
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            session.run(
                &server,
                first,
                Reload {
                    on_save: true,
                    asked: &|| false,
                },
                || !over.load(Relaxed),
                |built| match built {
                    Built::Compiled { time } => {
                        println!("  compiled in {:.2} s", time.as_secs_f64())
                    }
                    Built::Failed(e) => {
                        println!("  not compiled: {}", e.lines().next().unwrap_or(""))
                    }
                    Built::Sending | Built::NothingNew | Built::StillBroken => {}
                },
            )
        });
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| scenario(&server, &events)));
        over.store(true, Relaxed);
        result.unwrap_or(Err("the scenario panicked".into()))
    })
}
/// Whether `done` becomes true in time.
pub fn wait(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20))
    }
}

/// A package with a program that runs bytecode, and what is needed to compile for it.
pub struct Package {
    pub directory: PathBuf,
    pub target: Option<&'static str>,
    pub compiler: Compiler,
}
impl Package {
    /// Builds the libraries `names` of the package in `directory` and lists what they export.
    pub fn prepare(
        directory: PathBuf,
        names: &[&str],
        target: Option<&'static str>,
    ) -> Fail<Package> {
        let driver = driver()?;
        let out = directory.join("out");
        for f in ["symbols.txt", "symbols.s"] {
            if !out.join(f).exists() {
                write(out.join(f), "")?
            }
        }
        let metadata = output(&mut cargo(&directory, &["metadata", "--format-version=1"]))?;
        let metadata: Value =
            serde_json::from_str(&metadata).map_err(|e| format!("cargo metadata: {e}"))?;
        let nodes = metadata["resolve"]["nodes"].as_array();
        let node = nodes
            .into_iter()
            .flatten()
            .find(|n| n["id"] == metadata["resolve"]["root"]);
        let deps = node
            .and_then(|n| n["deps"].as_array())
            .ok_or("the package has no dependencies")?;
        let wanted: Vec<(String, String)> = deps
            .iter()
            .filter_map(|d| {
                Some((
                    d["name"].as_str()?.to_owned(),
                    d["pkg"].as_str()?.to_owned(),
                ))
            })
            .filter(|(n, _)| names.contains(&&**n))
            .collect();
        let mut build = cargo(
            &directory,
            &["build", "--message-format=json-render-diagnostics"],
        );
        build.args(wanted.iter().flat_map(|(_, id)| ["-p", id]));
        let mut flags = vec![];
        if let Some(t) = target {
            build.args(["--target", t]);
            flags = vec!["--target".into(), t.into()]
        }
        let libraries = Libraries::read(&output(&mut build)?, &wanted, target)?;
        let compiler = Compiler {
            driver,
            symbols: out,
            libraries,
            flags,
        };
        compiler.bindgen()?;
        Ok(Package {
            directory,
            target,
            compiler,
        })
    }
    pub fn out(&self, file: &str) -> PathBuf {
        self.compiler.symbols.join(file)
    }
    /// Builds a program of the package and returns where it is.
    pub fn build(&self, program: &str) -> Fail<PathBuf> {
        let mut c = cargo(&self.directory, &["build", "-q", "--bin", program]);
        c.args(self.target.iter().flat_map(|t| ["--target", t]));
        output(&mut c)?;
        Ok(self
            .directory
            .join("target")
            .join(self.target.unwrap_or(""))
            .join("debug")
            .join(format!("{program}{}", std::env::consts::EXE_SUFFIX)))
    }
}

/// The simulator to use, for `xcrun simctl`.
pub fn simulator() -> Fail<String> {
    let device = std::env::var("DEVICE").unwrap_or("booted".into());
    match finish(&mut command(
        "xcrun",
        &["simctl", "getenv", &device, "HOME"],
    ))?
    .status
    .success()
    {
        true => Ok(device),
        false => Err("no simulator is booted; `xcrun simctl boot <device>` does that".into()),
    }
}
