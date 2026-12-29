use crate::{Compiler, Crate, Libraries, watch};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// A member of the app's workspace that runs from bytecode, as the app does.
#[derive(Clone, Debug)]
pub struct Member {
    pub krate: Crate,
    /// What it is compiled against. The members among them are named with [`Libraries::with_members`].
    pub libraries: Libraries,
    /// The directory with its source files.
    pub sources: PathBuf,
    /// Which of the members before it in the list it uses.
    pub needs: Vec<usize>,
}
/// The members of the app's workspace that run from bytecode.
///
/// Each is compiled to a file with its types and all its code, which the app is compiled against. That is done again
/// only for a member that was edited, and for those that use it.
#[derive(Debug, Default)]
pub struct Members {
    directory: PathBuf,
    /// Every one comes after those it uses.
    list: Vec<Member>,
    /// The state of the source files each was compiled from. `None` if that has to be done.
    built: Mutex<Vec<Option<u64>>>,
}
impl Members {
    /// `directory` is for what they are compiled to, and for nothing else.
    pub fn new(directory: PathBuf, list: Vec<Member>) -> Members {
        let built = Mutex::new(vec![None; list.len()]);
        Members { directory, list, built }
    }
    /// The names of the crates.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|m| &*m.krate.name)
    }
    /// The directories with their source files.
    pub fn sources(&self) -> impl Iterator<Item = &Path> {
        self.list.iter().map(|m| &*m.sources)
    }
    /// Compiles those that changed since the last call. The error holds the compiler's messages.
    pub fn build(&self, compiler: &Compiler) -> Result<(), String> {
        if self.list.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.directory).map_err(|e| format!("{}: {e}", self.directory.display()))?;
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        for (i, m) in self.list.iter().enumerate() {
            // Looked at before it is compiled, so that an edit in the meantime is noticed the next time.
            let now = watch::look(std::slice::from_ref(&m.sources));
            if built[i] == Some(now) {
                continue;
            }
            // Before anything can fail: those that use it are out of date from here on.
            self.forget(i, &mut built);
            let to = file(&self.directory, &m.krate.name);
            compiler.compile_member(m, &to)?;
            built[i] = Some(now)
        }
        Ok(())
    }
    /// Forgets that a member was compiled, and all that use it.
    fn forget(&self, i: usize, built: &mut [Option<u64>]) {
        built[i] = None;
        for (j, m) in self.list.iter().enumerate().skip(i + 1) {
            if m.needs.iter().any(|n| *n >= i && built[*n].is_none()) {
                built[j] = None
            }
        }
    }
}
/// Where a member is compiled to.
pub(crate) fn file(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!("lib{name}.rmeta"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Notes which crate it is asked for, and fails for a source that says so.
    const DRIVER: &str = "#!/bin/sh\nfor source; do :; done\ngrep -q broken \"$source\" && exit 1\n\
                          basename \"$ABC_METADATA\" >> \"$(dirname \"$0\")/log\"\n";

    #[test]
    fn only_an_edited_member_and_those_that_use_it_are_compiled() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        std::fs::write(at("driver"), DRIVER).unwrap();
        std::fs::set_permissions(at("driver"), PermissionsExt::from_mode(0o755)).unwrap();
        let member = |name: &str, needs: &[usize]| {
            std::fs::create_dir(at(name)).unwrap();
            std::fs::write(at(name).join("lib.rs"), "").unwrap();
            Member {
                krate: Crate {
                    name: name.into(),
                    source: at(name).join("lib.rs"),
                    edition: "2024".into(),
                    flags: vec![],
                    env: vec![],
                },
                libraries: Libraries::default(),
                sources: at(name),
                needs: needs.into(),
            }
        };
        let list = vec![member("a", &[]), member("b", &[]), member("c", &[0]), member("d", &[2])];
        let members = Members::new(at("out"), list);
        let compiler = Compiler {
            driver: at("driver"),
            symbols: dir.path().into(),
            libraries: Libraries::default(),
            flags: vec![],
        };
        let build = || {
            let _ = std::fs::remove_file(at("log"));
            let ok = members.build(&compiler).is_ok();
            let log = std::fs::read_to_string(at("log")).unwrap_or_default();
            (ok, log.replace("lib", "").replace(".rmeta\n", " "))
        };
        let edit = |name: &str, text: &str| std::fs::write(at(name).join("lib.rs"), text).unwrap();
        assert_eq!(build(), (true, "a b c d ".into()));
        assert_eq!(build(), (true, "".into()));
        edit("b", "1");
        assert_eq!(build(), (true, "b ".into()));
        edit("a", "1");
        assert_eq!(build(), (true, "a c d ".into()));
        // Those that use a broken one wait for it, even if it becomes what it was.
        edit("a", "broken");
        assert_eq!(build(), (false, "".into()));
        assert_eq!(build(), (false, "".into()));
        edit("a", "22");
        assert_eq!(build(), (true, "a c d ".into()));
        // One in the middle fails after the one below was compiled.
        edit("a", "333");
        edit("c", "broken");
        assert_eq!(build(), (false, "a ".into()));
        edit("c", "1");
        assert_eq!(build(), (true, "c d ".into()));
    }
}
