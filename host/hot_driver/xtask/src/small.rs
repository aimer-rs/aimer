//! The checks on small programs that use only the library `mini`.
use crate::tools::{Fail, INTEL, at_once, cargo, command, driver, finish, intel, krate, output, read, root, same, simulator, test, write};
use crate::{android, diff, version, windows};
use aimer_hot_build::{Compiler, Libraries, Member, Members, Output};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    /// This computer.
    Here,
    /// This computer, with everything built for AddressSanitizer.
    Asan,
    Simulator,
    /// The Android device or emulator that adb is connected to, with this Rust target.
    Android(&'static str),
    /// Another computer or a virtual machine, see [`windows`].
    Windows,
}
impl Place {
    fn target(self) -> &'static str {
        match self {
            Place::Simulator => "aarch64-apple-ios-sim",
            Place::Android(target) => target,
            Place::Windows => "aarch64-pc-windows-msvc",
            _ if intel() => INTEL,
            _ if cfg!(target_os = "linux") => "aarch64-unknown-linux-gnu",
            _ if cfg!(all(windows, target_arch = "x86_64")) => "x86_64-pc-windows-msvc",
            _ if cfg!(windows) => "aarch64-pc-windows-msvc",
            _ => "aarch64-apple-darwin",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Place::Here if cfg!(target_os = "linux") => "linux",
            Place::Here if cfg!(windows) => "windows",
            Place::Here => "mac",
            Place::Asan => "asan",
            Place::Simulator => "simulator",
            Place::Android(_) => "android",
            Place::Windows => "windows",
        }
    }
}
/// Everything built for one place, in directories of its own.
struct Setup {
    place: Place,
    compiler: Compiler,
    out: PathBuf,
}
impl Setup {
    fn new(place: Place) -> Fail<Setup> {
        // A plain `cargo build` of the host uses the table for this computer.
        let out = if place == Place::Here {
            root().join("out")
        } else {
            root().join("out").join(place.name())
        };
        let mut flags: Vec<String> = vec!["--target".into(), place.target().into()];
        if place == Place::Asan {
            flags.push("-Zsanitizer=address".into())
        }
        let mut s = Setup {
            place,
            compiler: Compiler {
                driver: driver()?,
                symbols: out.clone(),
                libraries: Libraries::default(),
                flags,
            },
            out,
        };
        let id = output(&mut cargo(&root(), &["pkgid", "-p", "mini"]))?;
        let messages = output(
            s.cargo("mini")?
                .arg("--message-format=json-render-diagnostics"),
        )?;
        s.compiler.libraries = Libraries::read(
            &messages,
            &[("mini".into(), id.trim().into())],
            Some(place.target()),
        )?;
        s.compiler.bindgen()?;
        output(&mut s.cargo("host")?)?;
        Ok(s)
    }
    fn target_directory(&self) -> PathBuf {
        match self.place {
            Place::Asan => root().join("target/asan"),
            _ => root().join("target"),
        }
    }
    fn cargo(&self, package: &str) -> Fail<Command> {
        let mut c = cargo(
            &root(),
            &[
                "build",
                "-q",
                "-p",
                package,
                "--target",
                self.place.target(),
            ],
        );
        c.arg("--target-dir")
            .arg(self.target_directory())
            .env("SYMBOLS", &self.out);
        if self.place == Place::Asan {
            // For `-Z` on a stable compiler.
            c.env("RUSTC_BOOTSTRAP", "1")
                .env("RUSTFLAGS", "-Zsanitizer=address -Awarnings");
        }
        if let Place::Android(target) = self.place {
            android::build(&mut c, target)?;
        }
        if self.place == Place::Windows {
            windows::build(&mut c, self.place.target())?;
        }
        Ok(c)
    }
    fn compile(&self, name: &str, source: &Path, to: &Output) -> Fail<String> {
        self.compiler
            .compile(&krate(name, source), to)
            .map_err(|e| format!("{} did not compile\n{e}", source.display()))
    }
    fn program(&self) -> PathBuf {
        self.target_directory()
            .join(self.place.target())
            .join(if self.place.target().contains("-windows-") { "debug/host.exe" } else { "debug/host" })
    }
    /// The host in one of its modes. With `changes`, it gets only the changes between two versions.
    fn host(&self, mode: &str, changes: bool) -> Fail<Command> {
        let program = self.program();
        let mut c = match self.place {
            Place::Simulator => {
                let mut c = command("xcrun", &["simctl", "spawn", &simulator()?]);
                c.arg(program);
                c
            }
            // It takes its files and its environment from there.
            Place::Android(_) => return android::run(mode, changes),
            Place::Windows => return windows::run(mode, changes),
            _ => Command::new(program),
        };
        if cfg!(target_os = "linux") && self.place == Place::Asan {
            // Only there it looks for leaks too. What a finished thread and `Vm::restart` leave behind is on purpose.
            c.env("ASAN_OPTIONS", "detect_leaks=0");
        }
        if changes {
            c.env("CHANGES", "1").env("SIMCTL_CHILD_CHANGES", "1");
        }
        c.arg(mode).arg(&self.out);
        Ok(c)
    }
}

/// Programs compiled one after the other as one editing session: the first is a fresh build, the others are patches.
struct Session {
    name: &'static str,
    /// The file with the record of layouts. Sessions run at the same time, so each needs its own.
    layouts: Option<String>,
    sources: Vec<String>,
}
fn sessions() -> Vec<Session> {
    let session = |name, layouts: Option<&str>, sources: &[&str]| Session {
        name,
        layouts: layouts.map(str::to_owned),
        sources: sources.iter().map(|s| s.to_string()).collect(),
    };
    let mut all = vec![
        session("features", None, &["features"]),
        session("bench", None, &["bench"]),
        session("app", None, &["app_v1"]),
        session("app", None, &["app_v2"]),
        session("app", None, &["app_v3_layout"]),
        session(
            "tail",
            Some("tail"),
            &["tail_v1", "tail_v2", "tail_v3", "tail_const"],
        ),
        session("tail", Some("tail_race"), &["tail_race_v1", "tail_race_v2"]),
        session(
            "en",
            Some("enum"),
            &["enum_v1", "enum_v2", "enum_v3", "enum_gone"],
        ),
        session(
            "gen_",
            Some("gen"),
            &["gen_v1", "gen_v2", "gen_v3", "gen_nodefault"],
        ),
    ];
    for n in ["callback", "same", "generic", "frame", "thread", "enum", "async"] {
        all.push(Session {
            name: "stale",
            layouts: Some(format!("stale_{n}")),
            sources: ["v1", "v2"].map(|v| format!("stale_{n}_{v}")).into(),
        })
    }
    all
}
impl Setup {
    fn session(&self, s: &Session) -> Fail {
        for (i, source) in s.sources.iter().enumerate() {
            let to = Output {
                module: self.out.join(format!("{source}.abc")),
                layouts: s.layouts.as_ref().map(|l| self.out.join(format!("{l}.layouts"))),
                cache: None,
                patch: i > 0,
            };
            self.compile(s.name, &user(source), &to)?;
        }
        Ok(())
    }
    /// Every function of this program is one line further down.
    fn moved_down(&self) -> Fail {
        let source = self.out.join("app_moved.rs");
        write(source.clone(), &format!("\n{}", read(user("app_v1"))?))?;
        let to = Output {
            module: self.out.join("app_moved.abc"),
            ..Output::default()
        };
        self.compile("app", &source, &to).map(drop)
    }
    /// An app with two members of its workspace, one of which only the other one uses, and edits of that one.
    fn members(&self) -> Fail {
        let place = self.out.join("members");
        let named = |names: &[&str]| -> Libraries {
            let names: Vec<_> = names.iter().map(|n| (n.to_string(), n.to_string())).collect();
            self.compiler.libraries.clone().with_members(&place, &names)
        };
        let source = |name: &str| self.out.join(format!("sources/{name}/lib.rs"));
        let member = |name: &str, uses: &[&str], needs: &[usize]| Member {
            krate: krate(name, &source(name)),
            libraries: named(uses),
            sources: self.out.join("sources").join(name),
            needs: needs.into(),
        };
        let members = Members::new(
            place.clone(),
            vec![member("member_deep", &[], &[]), member("member", &["member_deep"], &[0])],
        );
        let compiler = Compiler {
            libraries: named(&["member"]),
            ..self.compiler.clone()
        };
        for f in ["member.abc", "member.abc.types"] {
            let _ = std::fs::remove_file(self.out.join(f));
        }
        write(source("member_deep"), &read(user("member_deep"))?)?;
        for (i, version) in ["member_v1", "member_v2", "member_v3"].iter().enumerate() {
            write(source("member"), &read(user(version))?)?;
            members.build(&compiler)?;
            let to = |name: &str, cache| Output {
                module: self.out.join(format!("{name}.abc")),
                layouts: Some(self.out.join(format!("{name}.layouts"))),
                cache,
                patch: i > 0,
            };
            let app = krate("member_app", &user("member_app"));
            // What is kept from the version before must not show.
            let (with, without) = (to(version, Some(self.out.join("member.abc"))), to("member_plain", None));
            compiler.compile(&app, &with)?;
            compiler.compile(&app, &without)?;
            if let Some(l) = diff::files(&without.module, &with.module)?.lines.first() {
                return Err(format!("{version} differs with a cache: {l}"));
            }
        }
        Ok(())
    }
    /// The edit is refused when it is loaded, so it must not become part of the record `tail` goes on with.
    fn refused_edit(&self) -> Fail {
        let to = |module: &str, patch| Output {
            module: self.out.join(module),
            layouts: Some(self.out.join("nodefault.layouts")),
            cache: None,
            patch,
        };
        self.compile("tail", &user("tail_v1"), &to("nodefault_base.abc", false))?;
        self.compile(
            "tail",
            &user("tail_nodefault"),
            &to("tail_nodefault.abc", true),
        )
        .map(drop)
    }
}
fn user(source: &str) -> PathBuf {
    test(&format!("user/{source}.rs"))
}

pub fn run(place: Place) -> Fail {
    println!("== small programs, {}", place.name());
    let setup = Setup::new(place)?;
    type Job = Box<dyn Fn(&Setup) -> Fail + Send + Sync>;
    let mut jobs: Vec<Job> = vec![Box::new(Setup::refused_edit), Box::new(Setup::moved_down), Box::new(Setup::members)];
    jobs.extend(
        sessions()
            .into_iter()
            .map(|s| Box::new(move |setup: &Setup| setup.session(&s)) as Job),
    );
    at_once(&jobs, |job| job(&setup))?;
    if let Place::Android(_) = place {
        android::push(&setup.program(), &setup.out)?;
    }
    if place == Place::Windows {
        windows::push(&setup.program(), &setup.out)?;
    }

    let modes = ["features", "reload", "tail", "stale", "enum", "generic", "member"];
    // The modes that load one version over another do it again with only the changes between them.
    let runs: Vec<(&str, bool)> = modes
        .iter()
        .map(|m| (*m, false))
        .chain(modes[1..].iter().map(|m| (*m, true)))
        .collect();
    let mut result = Ok(());
    for (mode, changes) in runs {
        result = result.and(setup.mode(mode, changes));
    }
    if place != Place::Simulator {
        // `simctl spawn` does not pass the signal on.
        result = result.and(setup.aborts());
    }
    if place == Place::Here {
        result = result
            .and(setup.shared_cache())
            .and(version::run(&setup.compiler));
    }
    result
}
impl Setup {
    fn mode(&self, mode: &str, changes: bool) -> Fail {
        let name = if changes {
            format!("{mode}, only changes")
        } else {
            mode.to_owned()
        };
        let o = finish(&mut self.host(mode, changes)?)?;
        let (text, errors) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        write(
            self.out.join(format!(
                "{mode}{}.txt",
                if changes { "_changes" } else { "" }
            )),
            &format!("{text}{errors}"),
        )?;
        for l in text.lines().filter(|l| {
            l.starts_with("FAIL") || l.contains("match native") || l.starts_with("stack overflow")
        }) {
            println!("{}", l.chars().take(900).collect::<String>())
        }
        if let Some(e) = errors
            .lines()
            .chain(text.lines())
            .find(|l| l.contains("ERROR: Address"))
        {
            return Err(format!("{name}: {e}"));
        }
        if !o.status.success() {
            return Err(format!(
                "{name}: {}\n{}",
                o.status,
                text.lines().last().unwrap_or("")
            ));
        }
        let expected = match mode {
            "features" => return Ok(()),
            "reload" if changes => {
                return same(
                    &name,
                    &read(self.out.join("reload.txt"))?,
                    &format!("{text}{errors}"),
                );
            }
            "reload" => {
                if !text.contains("moved down: [] edited, some moved: true") {
                    return Err(format!("{name}: a line added at the top counts as an edit of what is below"));
                }
                // The edit arrives after two of the four rounds.
                let running = text.lines().last().unwrap_or("").trim();
                return match running == "long_running: 10 10 20 20 3000 3000 4000 4000" {
                    true => Ok(println!("{name}: a running loop gets the edit")),
                    false => Err(format!("{name}: a running loop did not get the edit\n  {running}")),
                };
            }
            "generic" => "gen",
            m => m,
        };
        // The sizes of new code are different with every compiler.
        let text: String = text.lines().map(|l| without_size(l) + "\n").collect();
        let expected = read(test(&format!("user/{expected}_expected.txt")))?;
        if !self.place.target().contains("-apple-") {
            // The standard library is another one there, with more or fewer functions around the same program.
            let plain = |t: &str| t.lines().map(|l| without_counts(l) + "\n").collect::<String>();
            return same(&name, &plain(&expected), &plain(&text));
        }
        same(&name, &expected, &text)
    }
    /// A panic in a destructor during a panic must end the program.
    fn aborts(&self) -> Fail {
        let status = finish(self.host("features", false)?.arg("aborts_in_drop"))?.status;
        let aborted = if self.place.target().contains("-windows-") {
            // Windows ends a program that asks for it with this. SSH passes on the last byte.
            let fail_fast = 0xC000_0409_u32;
            let code = if self.place == Place::Windows { fail_fast & 0xFF } else { fail_fast };
            status.code() == Some(code as i32)
        } else {
            let abort = 6;
            signal(status) == Some(abort) || status.code() == Some(128 + abort)
        };
        match aborted {
            true => Ok(()),
            false => Err(format!(
                "a panic in a destructor during a panic ended the program with {status}"
            )),
        }
    }
    /// Different programs that share a cache must each get what they get without it. An entry point that another
    /// program needed may come along unused. A missing one would crash compiled code.
    fn shared_cache(&self) -> Fail {
        let cache = self.out.join("share.abc");
        let _ = std::fs::remove_file(&cache);
        let _ = std::fs::remove_file(self.out.join("share.abc.types"));
        for program in ["cache_direct", "cache_dyn", "cache_dyn", "cache_direct"] {
            let compile = |name: &str, cache: Option<PathBuf>| {
                let to = Output {
                    module: self.out.join(name),
                    cache,
                    ..Output::default()
                };
                self.compile("cached", &user(program), &to)
                    .map(|_| to.module)
            };
            let (a, b) = (
                compile("plain.abc", None)?,
                compile("shared.abc", Some(cache.clone()))?,
            );
            if let Some(l) = diff::files(&a, &b)?
                .lines
                .iter()
                .find(|l| !l.starts_with("only in the second: entry "))
            {
                return Err(format!("{program} differs with a cache: {l}"));
            }
        }
        println!("cache: as expected");
        Ok(())
    }
}
/// The signal that ended a program here.
fn signal(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}
/// Makes `1 replaced, 2 new, 3 unchanged` end after what was replaced.
fn without_counts(line: &str) -> String {
    match line.split_once(" replaced, ") {
        Some((replaced, counts)) if counts.ends_with(" unchanged") => format!("{replaced} replaced"),
        _ => line.to_owned(),
    }
}
/// Cuts `, 123 bytes of new code []` off.
fn without_size(line: &str) -> String {
    let cut = line.strip_suffix(" bytes of new code []").and_then(|l| {
        let (rest, size) = l.rsplit_once(", ")?;
        size.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| rest.to_owned())
    });
    cut.unwrap_or_else(|| line.to_owned())
}

pub fn bench(place: Place) -> Fail {
    let setup = Setup::new(place)?;
    setup.session(&Session {
        name: "bench",
        layouts: None,
        sources: vec!["bench".into()],
    })?;
    if let Place::Android(_) = place {
        android::push(&setup.program(), &setup.out)?;
    }
    if place == Place::Windows {
        windows::push(&setup.program(), &setup.out)?;
    }
    print!("{}", output(&mut setup.host("bench", false)?)?);
    Ok(())
}
pub fn compile_programs(name: &str, files: &[&str]) -> Fail {
    let setup = Setup::new(Place::Here)?;
    for f in files {
        let stem = Path::new(f)
            .file_stem()
            .ok_or("that is no file")?
            .to_string_lossy();
        let to = Output {
            module: setup.out.join(format!("{stem}.abc")),
            ..Output::default()
        };
        print!("{}", setup.compile(name, Path::new(f), &to)?);
        println!("{}", to.module.display())
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_sessions_write_the_same_file() {
        let all = sessions();
        let mut files: Vec<_> = all.iter().filter_map(|s| s.layouts.as_ref()).collect();
        let n = files.len();
        files.sort();
        files.dedup();
        assert_eq!(files.len(), n)
    }

    #[test]
    fn only_the_size_of_new_code_is_cut_off() {
        assert_eq!(
            without_size("v2: 1 replaced, 0 new, 3 unchanged, 47 bytes of new code []"),
            "v2: 1 replaced, 0 new, 3 unchanged"
        );
        for l in [
            "v2: 1 replaced, 47 bytes of new code [\"f\"]",
            "x, y bytes of new code []",
            "",
        ] {
            assert_eq!(without_size(l), l)
        }
    }
}
