use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Where cargo put the compiled libraries a crate is compiled against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Libraries {
    /// The ones the crate can name, each with that name.
    externs: Vec<(String, PathBuf)>,
    /// Where these find the ones they need themselves.
    directories: BTreeSet<PathBuf>,
    /// Where the members of the workspace are that run from bytecode.
    members: Option<PathBuf>,
}
impl Libraries {
    /// Reads what `cargo build --message-format=json` said. `wanted` holds the name and the cargo package id of each
    /// library the crate can name. With a `target`, libraries that were also built for this computer, for a macro or
    /// a build script, are told apart by it.
    pub fn read(messages: &str, wanted: &[(String, String)], target: Option<&str>) -> Result<Libraries, String> {
        let mut found = Libraries::default();
        for m in messages.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if m["reason"] != "compiler-artifact" {
                continue;
            }
            let files: Vec<&Path> = m["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(Path::new)
                .collect();
            found
                .directories
                .extend(files.iter().filter_map(|f| f.parent()).map(Path::to_path_buf));
            let is = |kind: &str| {
                m["target"]["kind"]
                    .as_array()
                    .is_some_and(|k| k.iter().any(|k| k == kind))
            };
            if is("custom-build") || is("bin") {
                continue;
            }
            let here = |f: &Path| is("proc-macro") || target.is_none_or(|t| f.components().any(|c| c.as_os_str() == t));
            let end = if is("proc-macro") {
                std::env::consts::DLL_EXTENSION
            } else {
                "rmeta"
            };
            let Some(file) = files
                .iter()
                .find(|f| f.extension().is_some_and(|e| e == end) && here(f))
            else {
                continue;
            };
            for (name, _) in wanted.iter().filter(|(_, id)| m["package_id"] == **id) {
                found.externs.push((name.clone(), file.to_path_buf()))
            }
        }
        match wanted
            .iter()
            .find(|(name, _)| !found.externs.iter().any(|(n, _)| n == name))
        {
            Some((name, _)) => Err(format!("cargo did not say where it put the library `{name}`")),
            None => Ok(found),
        }
    }
    /// Libraries at known places, without looking at what cargo did.
    pub fn at(externs: Vec<(String, PathBuf)>, directories: BTreeSet<PathBuf>) -> Libraries {
        Libraries {
            externs,
            directories,
            members: None,
        }
    }
    /// Adds members of the workspace that are compiled by [`Members`](crate::Members) to `directory`. `named` holds, for
    /// each that the crate can name, that name and the member's own.
    pub fn with_members(mut self, directory: &Path, named: &[(String, String)]) -> Libraries {
        for (name, krate) in named {
            self.externs
                .push((name.clone(), crate::members::file(directory, krate)))
        }
        self.directories.insert(directory.into());
        self.members = Some(directory.into());
        self
    }
    /// The directory of the members.
    pub(crate) fn members(&self) -> Option<&Path> {
        self.members.as_deref()
    }
    /// The names a crate can use.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.externs.iter().map(|x| &*x.0)
    }
    /// The arguments of `rustc` that say all this.
    pub fn arguments(&self) -> Vec<String> {
        let externs = self
            .externs
            .iter()
            .map(|(n, f)| format!("--extern={n}={}", f.display()));
        let directories = self.directories.iter().map(|d| format!("-Ldependency={}", d.display()));
        externs.chain(directories).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, kind: &str, files: &[&str]) -> String {
        serde_json::json!({"reason": "compiler-artifact", "package_id": id, "target": {"kind": [kind]}, "filenames": files}).to_string()
    }
    fn wanted(x: &[(&str, &str)]) -> Vec<(String, String)> {
        x.iter().map(|(n, i)| (n.to_string(), i.to_string())).collect()
    }

    #[test]
    fn finds_the_copy_for_the_target_by_the_name_the_crate_uses() {
        let dylib = format!("/t/debug/c/libmac.{}", std::env::consts::DLL_EXTENSION);
        let text = [
            message(
                "serde#1",
                "lib",
                &["/t/debug/a/libserde.rlib", "/t/debug/a/libserde.rmeta"],
            ),
            message(
                "serde#1",
                "lib",
                &["/t/ios/debug/b/libserde.rlib", "/t/ios/debug/b/libserde.rmeta"],
            ),
            message("serde#0", "lib", &["/t/ios/debug/z/libserde.rmeta"]),
            message("mac#1", "proc-macro", &[&dylib]),
            message("mac#1", "custom-build", &["/t/debug/d/build.rmeta"]),
            "not a message".into(),
        ]
        .join("\n");
        let l = Libraries::read(&text, &wanted(&[("de", "serde#1"), ("mac", "mac#1")]), Some("ios")).unwrap();
        let args = l.arguments();
        assert_eq!(
            args[..2],
            [
                "--extern=de=/t/ios/debug/b/libserde.rmeta".to_string(),
                format!("--extern=mac={dylib}")
            ]
        );
        assert!(args.contains(&"-Ldependency=/t/ios/debug/z".to_string()));
    }

    #[test]
    fn says_which_library_is_missing() {
        let text = message("a#1", "lib", &["/t/a/liba.rmeta"]);
        let e = Libraries::read(&text, &wanted(&[("a", "a#1"), ("b", "b#1")]), None).unwrap_err();
        assert!(e.contains("`b`"), "{e}");
    }
}
