use crate::{Compiler, Crate, Members, Output, Server, Watch};
use aimer_bytecode::Program;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the source files are looked at.
const LOOK: Duration = Duration::from_millis(50);

/// Compiles an app again and again, and keeps its running copies up to date.
pub struct Session {
    pub compiler: Compiler,
    pub app: Crate,
    /// What else runs from bytecode. The compiler's libraries name those the app uses.
    pub members: Members,
    /// The directory for what is written.
    pub output: PathBuf,
    /// The app's source files.
    pub sources: Vec<PathBuf>,
}
/// How a compilation ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Built {
    /// The apps get the program next, or once it is asked for.
    Compiled { time: Duration },
    /// The apps get the last compiled program now. What became of it is told by the [`Event`](crate::Event)s.
    Sending,
    /// The apps go on with the last version, because of these errors.
    Failed(String),
    /// A reload was asked for, but the apps have the newest version.
    NothingNew,
    /// A reload was asked for, but the source does not compile.
    StillBroken,
}
/// When the apps get what was compiled. Every edit is compiled right away in any case, so that nothing is left to wait
/// for when somebody asks.
#[derive(Clone, Copy)]
pub struct Reload<'a> {
    /// After every edit.
    pub on_save: bool,
    /// When this returns `true`, which it should do once for every time somebody asks.
    pub asked: &'a dyn Fn() -> bool,
}
/// What there is to send.
enum Next {
    Nothing,
    Ready(Program),
    /// The newest source does not compile. An older one that did is not what anybody wants to see any more.
    Broken,
}
impl Session {
    /// Compiles the app for a copy that is started afterwards. Edits from here on are noticed by [`Session::run`].
    pub fn first(&self) -> Result<(Program, Watch), String> {
        let watch = self.watch();
        let program = self.compile(false)?;
        if !["main", "root"]
            .iter()
            .any(|f| program.has(&format!("{}::{f}", self.app.name)))
        {
            return Err(format!(
                "Hot reload shows what the app's `main` starts, and there is none that is marked. Add this to {}:

    #[aimer::main]
    fn main() {{
        AimerApp::new().child(MyApp::new()).run()
    }}",
                self.app.source.display()
            ));
        }
        Ok((program, watch))
    }
    fn watch(&self) -> Watch {
        let members = self.members.sources().map(PathBuf::from);
        Watch::new(self.sources.iter().cloned().chain(members).collect())
    }
    fn compile(&self, patch: bool) -> Result<Program, String> {
        self.members.build(&self.compiler)?;
        let module = self.output.join(format!("{}.abc", self.app.name));
        let to = Output {
            layouts: Some(self.output.join("layouts")),
            cache: Some(self.output.join("cache.abc")),
            module: module.clone(),
            patch,
        };
        self.compiler.compile(&self.app, &to)?;
        Program::new(std::fs::read(&module).map_err(|e| format!("{}: {e}", module.display()))?)
    }
    /// Publishes `first`, and then compiles the app after every edit, as long as `go_on` says so. The result is
    /// published when `reload` says.
    pub fn run(
        &self,
        server: &Server,
        first: (Program, Watch),
        reload: Reload,
        go_on: impl Fn() -> bool,
        tell: impl Fn(Built),
    ) {
        self.follow(first, reload, go_on, tell, |program| server.publish(program))
    }
    fn follow(
        &self,
        (program, mut watch): (Program, Watch),
        reload: Reload,
        go_on: impl Fn() -> bool,
        tell: impl Fn(Built),
        publish: impl Fn(Program),
    ) {
        let mut published = program.version();
        publish(program);
        let mut next = Next::Nothing;
        while go_on() {
            // Asked first, looked second: an edit saved before somebody asked is part of the answer.
            let asked = (reload.asked)();
            let changed = watch.changed();
            if changed {
                let start = Instant::now();
                next = match self.compile(true) {
                    Ok(program) => {
                        tell(Built::Compiled { time: start.elapsed() });
                        Next::Ready(program)
                    }
                    Err(e) => {
                        tell(Built::Failed(e));
                        Next::Broken
                    }
                };
            }
            if asked || reload.on_save {
                match std::mem::replace(&mut next, Next::Nothing) {
                    // Edits may have taken each other back.
                    Next::Ready(program) if program.version() != published => {
                        published = program.version();
                        tell(Built::Sending);
                        publish(program)
                    }
                    Next::Broken => {
                        next = Next::Broken;
                        if asked {
                            tell(Built::StillBroken)
                        }
                    }
                    _ if asked => tell(Built::NothingNew),
                    _ => {}
                }
            }
            if !changed {
                std::thread::sleep(LOOK)
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::Libraries;
    use aimer_bytecode::{Module, Ser, seal};
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// The source of an app is its module here, and this only copies it.
    const DRIVER: &str =
        "#!/bin/sh\nfor source; do :; done\ngrep -q broken \"$source\" && exit 1\ncp \"$source\" \"$ABC_OUT\"\n";

    fn module(layout: u64) -> Vec<u8> {
        let mut body = vec![];
        Module {
            types: vec![("app::State".into(), layout)],
            ..Module::default()
        }
        .w(&mut body);
        seal("", &body)
    }
    fn version(layout: u64) -> u64 {
        Program::new(module(layout)).unwrap().version()
    }
    fn session(dir: &Path) -> Session {
        let driver = dir.join("driver");
        std::fs::write(&driver, DRIVER).unwrap();
        std::fs::set_permissions(&driver, PermissionsExt::from_mode(0o755)).unwrap();
        let source = dir.join("app.rs");
        std::fs::write(&source, module(1)).unwrap();
        Session {
            compiler: Compiler {
                driver,
                symbols: dir.into(),
                libraries: Libraries::at(vec![], Default::default()),
                flags: vec![],
            },
            app: Crate {
                name: "app".into(),
                source: source.clone(),
                edition: "2024".into(),
                flags: vec![],
                env: vec![],
            },
            members: Members::default(),
            output: dir.into(),
            sources: vec![source],
        }
    }
    /// Does one of `steps` after the other, each with a number of its own for the file. Returns what was told, with
    /// what was published in between.
    fn follow(ask: bool, steps: &[Step]) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let s = session(dir.path());
        let first = (s.compile(false).unwrap(), s.watch());
        let (log, asked, step, quiet) = (RefCell::new(vec![]), Cell::new(false), Cell::new(0), Cell::new(0));
        let go_on = || {
            // Two calls without news in between: the last step had its effect.
            let now = log.borrow().len();
            if quiet.replace(now) != now {
                return true;
            }
            let Some(next) = steps.get(step.replace(step.get() + 1)) else {
                return false;
            };
            match next {
                Step::Save(layout) => std::fs::write(&s.app.source, module(*layout)).unwrap(),
                Step::Break => std::fs::write(&s.app.source, "broken").unwrap(),
                Step::Ask => asked.set(true),
                Step::SaveAndAsk(layout) => {
                    std::fs::write(&s.app.source, module(*layout)).unwrap();
                    asked.set(true)
                }
            }
            true
        };
        let was_asked = || asked.take();
        let reload = Reload {
            on_save: !ask,
            asked: &was_asked,
        };
        let tell = |built| {
            log.borrow_mut().push(match built {
                Built::Compiled { .. } => "compiled".into(),
                // `publish` tells what.
                Built::Sending => return,
                Built::Failed(_) => "failed".into(),
                Built::NothingNew => "nothing new".into(),
                Built::StillBroken => "still broken".into(),
            })
        };
        let names = [1, 2, 3].map(version);
        let publish = |p: Program| {
            let n = names.iter().position(|v| *v == p.version()).unwrap() + 1;
            log.borrow_mut().push(format!("sent {n}"))
        };
        s.follow(first, reload, go_on, tell, publish);
        log.into_inner()
    }
    enum Step {
        Save(u64),
        Break,
        Ask,
        SaveAndAsk(u64),
    }
    use Step::*;

    #[test]
    fn an_edit_is_compiled_at_once_and_sent_when_asked_for() {
        assert_eq!(follow(true, &[Save(2)]), ["sent 1", "compiled"]);
        assert_eq!(follow(true, &[Save(2), Ask]), ["sent 1", "compiled", "sent 2"]);
        assert_eq!(follow(true, &[SaveAndAsk(2)]), ["sent 1", "compiled", "sent 2"]);
    }
    #[test]
    fn only_the_newest_of_several_edits_is_sent() {
        let log = follow(true, &[Save(2), Save(3), Ask, Ask]);
        assert_eq!(log, ["sent 1", "compiled", "compiled", "sent 3", "nothing new"]);
    }
    #[test]
    fn asking_without_an_edit_or_after_taking_it_back_sends_nothing() {
        assert_eq!(follow(true, &[Ask]), ["sent 1", "nothing new"]);
        let log = follow(true, &[Save(2), Save(1), Ask]);
        assert_eq!(log, ["sent 1", "compiled", "compiled", "nothing new"]);
    }
    #[test]
    fn source_that_does_not_compile_is_never_replaced_by_an_older_one() {
        let log = follow(true, &[Save(2), Break, Ask, Ask, Save(3), Ask]);
        let expected = [
            "sent 1",
            "compiled",
            "failed",
            "still broken",
            "still broken",
            "compiled",
            "sent 3",
        ];
        assert_eq!(log, expected);
    }
    #[test]
    fn asking_is_answered_when_every_edit_is_sent_too() {
        assert_eq!(follow(false, &[SaveAndAsk(2)]), ["sent 1", "compiled", "sent 2"]);
        let log = follow(false, &[Save(2), Ask, Break, Ask]);
        assert_eq!(
            log,
            ["sent 1", "compiled", "sent 2", "nothing new", "failed", "still broken"]
        );
    }
    #[test]
    fn without_asking_every_edit_is_sent() {
        let log = follow(false, &[Save(2), Break, Save(3)]);
        assert_eq!(log, ["sent 1", "compiled", "sent 2", "failed", "compiled", "sent 3"]);
    }
}
