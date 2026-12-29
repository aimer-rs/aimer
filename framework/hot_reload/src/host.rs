use crate::{Root, Source, app, reload, source};
use aimer_quiver::{AimerApp, WindowAttr};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::Duration;

/// How long an app without a file may wait for its code before it shows a window. On a phone the first connection
/// only succeeds after the user allowed it, and the system ends apps that take long to start.
const FIRST: Duration = Duration::from_secs(if cfg!(any(target_os = "macos", target_os = "linux", windows)) {
    10
} else {
    0
});

/// A program that shows an app from bytecode and keeps it up to date.
///
/// The app is a crate, and what it shows is what its `main` starts: interpreted, `main` hands its `AimerApp` to this
/// host instead of starting it. Window and other settings count once, when the program starts. The setup runs again
/// after a restart, and when it or another closure in `main` was edited; the open windows then take the
/// `MacosWindowing` it installs. When only `main` itself changed, it runs again too, but only for the widget.
///
/// `main` has to be in use, which `#[aimer::main]` takes care of. An app without one needs `pub fn root() -> AnyWidget`,
/// and may have `pub fn setup()` and `pub fn window() -> WindowAttr`.
///
/// # Examples
///
/// ```ignore
/// use aimer::hot_reload::{Host, Source, symbols};
///
/// fn main() {
///     Host::new("my_app", symbols!())
///         .module("out/my_app.abc")
///         .source(Source::from_env())
///         .run();
/// }
/// ```
pub struct Host {
    module: PathBuf,
    source: Source,
    app: AimerApp,
    /// Adds the compiled setup to the app.
    setup: Vec<Box<dyn FnOnce(AimerApp) -> AimerApp>>,
}
impl Host {
    /// Starts the interpreter for the crate `name`, which may call the compiled functions in `symbols`.
    ///
    /// # Panics
    /// When the program already has a host: there is one interpreter per process.
    pub fn new(name: &str, symbols: aimer_vm::Symbols) -> Host {
        reload::start(name, symbols);
        Host {
            module: format!("{name}.abc").into(),
            source: Source::None,
            app: AimerApp::new(),
            setup: vec![],
        }
    }
    /// Sets the file with the bytecode to begin with. The default is `<name>.abc` in the working directory. When
    /// there is no such file, an app with a [`Source::Network`] begins with what that sends, and is blank until then.
    pub fn module(mut self, file: impl Into<PathBuf>) -> Host {
        self.module = file.into();
        self
    }
    /// Sets where newer bytecode comes from. The default is nowhere.
    pub fn source(mut self, source: Source) -> Host {
        self.source = source;
        self
    }
    /// Sets the window's title, size and so on, for an app without a `main` or a function `window`.
    pub fn window(mut self, window: WindowAttr) -> Host {
        self.app = self.app.window(window);
        self
    }
    /// Runs compiled code once the platform is ready and before the window exists, like [`AimerApp::setup`].
    pub fn native_setup<R: 'static>(mut self, setup: impl FnOnce() -> R + 'static) -> Host {
        self.setup.push(Box::new(|app| app.setup(setup)));
        self
    }
    /// Loads the app and shows it until it is closed.
    ///
    /// # Panics
    /// When the first bytecode cannot be read or loaded. Later ones that cannot be leave the app as it is.
    pub fn run(mut self) {
        let live = !matches!(self.source, Source::None);
        let begin = std::fs::read(&self.module);
        if let (Err(e), Source::Network { .. }) = (&begin, &self.source)
            && e.kind() == ErrorKind::NotFound
        {
            reload::begin_blank();
            source::say("waiting for the app's code...");
            source::start(self.source);
            if reload::first(FIRST) {
                match app::begin(self.app) {
                    Ok(app) => self.app = app,
                    Err(e) => {
                        source::say(&e);
                        self.app = AimerApp::new();
                        reload::begin_blank()
                    }
                }
            } else {
                source::say("the app is blank until its code arrives")
            }
        } else {
            let file = self.module.display().to_string();
            let bytes = begin.unwrap_or_else(|e| panic!("{file}: {e}"));
            let report = reload::load(&bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
            eprintln!("[reload] first load: {report}");
            self.app = app::begin(self.app).unwrap_or_else(|e| panic!("{file}: {e}"));
            source::start(self.source);
        }
        for setup in self.setup {
            self.app = setup(self.app)
        }
        let root = Root::interpreted();
        self.app.child(if live { root.live() } else { root }).run();
        app::end()
    }
}
