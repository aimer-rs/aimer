use crate::{Compiler, Crate, Output, Server, Watch};
use aimer_bytecode::Program;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the source files are looked at.
const LOOK: Duration = Duration::from_millis(50);

/// Compiles an app again and again, and keeps its running copies up to date.
pub struct Session {
    pub compiler: Compiler,
    pub app: Crate,
    /// The directory for what is written.
    pub output: PathBuf,
    /// The source files.
    pub sources: Vec<PathBuf>,
}
/// How a compilation ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Built {
    /// The apps get the program next.
    Compiled { time: Duration },
    /// The apps go on with the last version, because of these errors.
    Failed(String),
}
impl Session {
    /// Compiles the app for a copy that is started afterwards. Edits from here on are noticed by [`Session::run`].
    pub fn first(&self) -> Result<(Program, Watch), String> {
        let watch = Watch::new(self.sources.clone());
        let program = self.compile(false)?;
        if !["main", "root"].iter().any(|f| program.has(&format!("{}::{f}", self.app.name))) {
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
    fn compile(&self, patch: bool) -> Result<Program, String> {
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
    /// Publishes `first` and then the app after every edit, as long as `go_on` says so.
    pub fn run(&self, server: &Server, first: (Program, Watch), go_on: impl Fn() -> bool, tell: impl Fn(Built)) {
        let (program, mut watch) = first;
        server.publish(program);
        while go_on() {
            if !watch.changed() {
                std::thread::sleep(LOOK);
                continue;
            }
            let start = Instant::now();
            match self.compile(true) {
                Ok(program) => {
                    tell(Built::Compiled { time: start.elapsed() });
                    server.publish(program)
                }
                Err(e) => tell(Built::Failed(e)),
            }
        }
    }
}
