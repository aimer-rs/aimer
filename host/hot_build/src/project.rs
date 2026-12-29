use crate::compile::write_new;
use crate::{Crate, Libraries, Member, Members};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use toml::{Table, Value as Toml};

/// The name of the program that runs the app's bytecode.
const HOST: &str = "aimer_hot_host";
/// What the interpreter consists of. Unoptimized it would be many times slower.
const FAST: [&str; 3] = ["aimer_bytecode", "aimer_hot_reload", "aimer_vm"];

/// What the program that runs the app's bytecode is, to the launcher of a platform.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A static library, which is linked into the launcher.
    Static,
    /// A library the launcher loads.
    Shared,
    /// A program of its own.
    Program,
}
impl Kind {
    fn of(triple: &str) -> Kind {
        match triple {
            t if t.ends_with("-android") => Kind::Shared,
            t if t.contains("-linux-") || t.contains("-windows-") => Kind::Program,
            _ => Kind::Static,
        }
    }
    /// Its first source file.
    fn source(self) -> &'static str {
        match self {
            Kind::Program => "src/main.rs",
            _ => "src/lib.rs",
        }
    }
}

/// An app and the small program that runs it from bytecode.
///
/// The program is a package of its own in the app's build output, with the app's dependencies, features, profiles
/// and lock file. So cargo builds the libraries once for both, and the app's own files are not touched.
pub struct Project {
    /// The app's package.
    package: Value,
    /// Where the `aimer` library of the app is.
    aimer: PathBuf,
    /// Where cargo puts its output.
    target_directory: PathBuf,
    /// The directory of the small program.
    host: PathBuf,
    /// The platform to build for.
    triple: String,
    /// The features of the app that are on.
    features: Vec<String>,
    /// The name and package id of each library the app can name.
    libraries: Vec<(String, String)>,
    /// The members of the app's workspace that run from bytecode too, each after those it uses.
    members: Vec<Part>,
}
/// A package that runs from bytecode besides the app.
#[derive(Clone, Debug)]
struct Part {
    id: String,
    package: Value,
    features: Vec<String>,
    /// The name and package id of each library it can name.
    libraries: Vec<(String, String)>,
}
impl Project {
    /// Reads the package `name` of the project in `directory` and writes the program for the platform `triple`.
    /// The app's features in `features` are on besides its default ones.
    pub fn prepare(directory: &Path, name: &str, triple: &str, features: &[String]) -> Result<Project, String> {
        let about = metadata(directory, &["--no-deps".into()])?;
        let mut packages = about["packages"].as_array().into_iter().flatten();
        let package = packages
            .find(|p| p["name"] == name)
            .ok_or_else(|| format!("there is no package `{name}` here"))?
            .clone();
        let path = |v: &Value| PathBuf::from(v.as_str().unwrap_or_default());
        let (target_directory, root) = (path(&about["target_directory"]), path(&about["workspace_root"]));
        let host = target_directory.join("aimer-hot").join(name).join(triple);
        let root_manifest: Table = read_toml(&root.join("Cargo.toml"))?;

        let manifest = manifest(&package, &root_manifest, &root, features, Kind::of(triple))?;
        write_new(
            &host.join("Cargo.toml"),
            &toml::to_string(&manifest).map_err(|e| e.to_string())?,
        )?;
        write_new(&host.join("build.rs"), BUILD)?;
        let source = host.join(Kind::of(triple).source());
        if !source.exists() {
            // Cargo wants a file before it tells what the libraries are.
            write_new(&source, "")?;
        }
        for f in ["symbols.txt", "symbols.s"] {
            if !host.join("out").join(f).exists() {
                write_new(&host.join("out").join(f), "")?;
            }
        }
        // The same versions as the app. Cargo drops what is not needed.
        if let Ok(lock) = std::fs::read_to_string(root.join("Cargo.lock")) {
            write_new(&host.join("Cargo.lock"), &lock)?;
        }

        let whole = metadata(&host, &["--filter-platform".into(), triple.into()])?;
        let nodes = whole["resolve"]["nodes"].as_array();
        let node = nodes
            .into_iter()
            .flatten()
            .find(|n| n["id"] == whole["resolve"]["root"]);
        let node = node.ok_or("cargo did not resolve the program")?;
        let libraries = dependencies(node);
        write_new(&source, &program(&crate_name(&package)?, &libraries))?;
        let id = &libraries
            .iter()
            .find(|(n, _)| n == "aimer")
            .ok_or("the app does not depend on `aimer`")?
            .1;
        let all = whole["packages"].as_array();
        let aimer = all
            .into_iter()
            .flatten()
            .find(|p| p["id"] == **id)
            .map(|p| path(&p["manifest_path"]));
        let aimer = aimer
            .and_then(|m| m.parent().map(Path::to_path_buf))
            .ok_or("cargo does not know where `aimer` is")?;
        // An older Aimer has a compiler that knows nothing of members.
        let members = if crate::driver_source(&aimer).join("driver/src/own.rs").is_file() {
            let manifests = about["packages"].as_array().into_iter().flatten();
            parts(&whole, id, &manifests.map(|p| text(&p["manifest_path"])).collect())
        } else {
            vec![]
        };
        Ok(Project {
            aimer,
            features: strings(&node["features"]),
            members,
            libraries,
            triple: triple.into(),
            package,
            target_directory,
            host,
        })
    }
    /// The checkout of Aimer the app uses, for [`find_driver`](crate::find_driver).
    pub fn aimer(&self) -> &Path {
        &self.aimer
    }
    /// The directory for everything that is made for this app.
    pub fn output(&self) -> PathBuf {
        self.host.join("out")
    }
    /// The directory with the app's source files.
    pub fn sources(&self) -> Result<PathBuf, String> {
        Ok(directory_of(&source_of(&self.package)?))
    }
    /// The command that builds all libraries. What it writes to its output is for [`Project::libraries`].
    pub fn build_libraries(&self) -> Command {
        let mut c = self.cargo("build");
        for (_, id) in &self.libraries {
            c.arg("-p").arg(id);
        }
        c
    }
    /// Reads the output of a successful [`Project::build_libraries`].
    pub fn libraries(&self, messages: &str) -> Result<Libraries, String> {
        self.libraries_of(messages, &self.libraries)
    }
    /// The members of the workspace that run from bytecode, as the app does. `messages` is what
    /// [`Project::libraries`] reads too.
    ///
    /// These are the ones the app depends on, except for
    /// - a macro, or a package with a build script, and all that either depends on;
    /// - one that a library from outside of the workspace depends on, or Aimer;
    /// - one whose manifest says `hot-reload = false` in `[package.metadata.aimer]`, and all it depends on.
    pub fn members(&self, messages: &str) -> Result<Members, String> {
        let list = self.members.iter().map(|m| {
            let krate = crate_of(&m.package, &m.features)?;
            Ok(Member {
                sources: directory_of(&krate.source),
                krate,
                libraries: self.libraries_of(messages, &m.libraries)?,
                needs: (0..self.members.len())
                    .filter(|i| m.libraries.iter().any(|(_, id)| *id == self.members[*i].id))
                    .collect(),
            })
        });
        Ok(Members::new(self.members_output(), list.collect::<Result<_, String>>()?))
    }
    fn members_output(&self) -> PathBuf {
        self.output().join("members")
    }
    /// Tells the libraries cargo compiled from the members that run from bytecode.
    fn libraries_of(&self, messages: &str, wanted: &[(String, String)]) -> Result<Libraries, String> {
        let (mut compiled, mut members) = (vec![], vec![]);
        for (name, id) in wanted {
            match self.members.iter().find(|m| m.id == *id) {
                Some(m) => members.push((name.clone(), crate_name(&m.package)?)),
                None => compiled.push((name.clone(), id.clone())),
            }
        }
        let l = Libraries::read(messages, &compiled, Some(&self.triple))?;
        Ok(if self.members.is_empty() {
            l
        } else {
            l.with_members(&self.members_output(), &members)
        })
    }
    /// The command that builds the program for the same launcher the app has: as a program on Linux and Windows, as a shared
    /// library on Android, and else as a static one, for which it writes the flags for the linker to
    /// [`Project::link_flags`].
    pub fn build_host(&self) -> Command {
        let mut c = self.cargo("rustc");
        match Kind::of(&self.triple) {
            Kind::Program => c.args(["--bin", HOST]),
            Kind::Shared => c.args(["--lib", "--crate-type", "cdylib"]),
            Kind::Static => c
                .args(["--lib", "--crate-type", "staticlib", "--", "--print"])
                .arg(format!("native-static-libs={}", self.link_flags().display())),
        };
        c
    }
    /// The library or program [`Project::build_host`] makes.
    pub fn host_library(&self) -> PathBuf {
        let name = match Kind::of(&self.triple) {
            Kind::Program if self.triple.contains("-windows-") => format!("{HOST}.exe"),
            Kind::Program => HOST.to_owned(),
            Kind::Shared => format!("lib{HOST}.so"),
            Kind::Static => format!("lib{HOST}.a"),
        };
        self.target_directory.join(&self.triple).join("debug").join(name)
    }
    /// The file with the flags the linker needs for [`Project::host_library`].
    pub fn link_flags(&self) -> PathBuf {
        self.output().join("native-static-libs.txt")
    }
    fn cargo(&self, what: &str) -> Command {
        let mut c = Command::new("cargo");
        c.args([
            what,
            "--message-format=json-diagnostic-rendered-ansi",
            "--target",
            &self.triple,
        ]);
        c.arg("--target-dir").arg(&self.target_directory);
        c.current_dir(&self.host);
        c
    }
    /// The app as a crate to compile.
    pub fn app(&self) -> Result<Crate, String> {
        crate_of(&self.package, &self.features)
    }
}
/// What cargo would compile a package's library as, with these features.
fn crate_of(p: &Value, features: &[String]) -> Result<Crate, String> {
    let target = root(p)?;
    let mut env: Vec<(String, OsString)> = vec![];
    let mut set = |name: &str, value: String| env.push((name.into(), value.into()));
    let version = text(&p["version"]);
    let (numbers, pre) = version
        .split('+')
        .next()
        .unwrap_or("")
        .split_once('-')
        .unwrap_or((&version, ""));
    for (name, number) in ["MAJOR", "MINOR", "PATCH"].iter().zip(numbers.split('.')) {
        set(&format!("CARGO_PKG_VERSION_{name}"), number.into())
    }
    set("CARGO_PKG_VERSION_PRE", pre.into());
    set("CARGO_PKG_VERSION", version.clone());
    for name in [
        "name",
        "description",
        "homepage",
        "repository",
        "license",
        "rust_version",
    ] {
        set(&format!("CARGO_PKG_{}", name.to_uppercase()), text(&p[name]))
    }
    let authors: Vec<String> = p["authors"].as_array().into_iter().flatten().map(text).collect();
    set("CARGO_PKG_AUTHORS", authors.join(":"));
    set("CARGO_CRATE_NAME", crate_name(p)?);
    let manifest = text(&p["manifest_path"]);
    set(
        "CARGO_MANIFEST_DIR",
        Path::new(&manifest)
            .parent()
            .unwrap_or(Path::new(""))
            .display()
            .to_string(),
    );
    set("CARGO_MANIFEST_PATH", manifest);
    Ok(Crate {
        name: crate_name(p)?,
        source: source_of(p)?,
        edition: text(&target["edition"]),
        flags: features.iter().map(|f| format!("--cfg=feature=\"{f}\"")).collect(),
        env,
    })
}
/// The file with the root module of a package.
fn source_of(package: &Value) -> Result<PathBuf, String> {
    root(package).map(|t| PathBuf::from(text(&t["src_path"])))
}
fn directory_of(source: &Path) -> PathBuf {
    source.parent().unwrap_or(Path::new(".")).to_path_buf()
}
fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_owned))
        .collect()
}
/// The name and package id of each library that the package of a node of `cargo metadata` can name.
fn dependencies(node: &Value) -> Vec<(String, String)> {
    let ordinary = |d: &&Value| {
        let kinds = d["dep_kinds"].as_array();
        kinds.into_iter().flatten().any(|k| k["kind"].is_null())
    };
    let all = node["deps"].as_array().into_iter().flatten();
    all.filter(ordinary)
        .map(|d| (text(&d["name"]), text(&d["pkg"])))
        .collect()
}
/// Which packages run from bytecode besides the app, in the order to compile them. `whole` is what `cargo metadata`
/// tells about the program around the app, `aimer` the id of that package, and `manifests` those of the workspace.
fn parts(whole: &Value, aimer: &str, manifests: &HashSet<String>) -> Vec<Part> {
    let list = |v: &'static str, of: &Value| -> Vec<Value> { of[v].as_array().cloned().unwrap_or_default() };
    let packages: HashMap<String, Value> = list("packages", whole)
        .into_iter()
        .map(|p| (text(&p["id"]), p))
        .collect();
    let nodes: HashMap<String, Value> = list("nodes", &whole["resolve"])
        .into_iter()
        .map(|n| (text(&n["id"]), n))
        .collect();
    let is = |id: &str, kinds: &[&str]| {
        list("targets", &packages[id])
            .iter()
            .any(|t| strings(&t["kind"]).iter().any(|k| kinds.contains(&&**k)))
    };
    let member = |id: &str| manifests.contains(&text(&packages[id]["manifest_path"]));
    // In Aimer's own workspace nearly everything would be one.
    if member(aimer) {
        return vec![];
    }
    // All that is in the program, each after what it uses. A macro is not, nor what it is made of.
    fn visit(id: &str, needs: &dyn Fn(&str) -> Vec<String>, seen: &mut HashSet<String>, order: &mut Vec<String>) {
        if seen.insert(id.into()) {
            for d in needs(id) {
                visit(&d, needs, seen, order)
            }
            order.push(id.into())
        }
    }
    let needs = |id: &str| -> Vec<String> {
        let all = dependencies(&nodes[id]).into_iter().map(|d| d.1);
        all.filter(|d| !is(d, &["proc-macro"])).collect()
    };
    let program = text(&whole["resolve"]["root"]);
    let mut order = vec![];
    visit(&program, &needs, &mut HashSet::new(), &mut order);
    order.pop();
    // Compiled code cannot use what is not compiled. Users come before what they use here.
    let mut compiled: HashSet<String> = HashSet::new();
    for id in order.iter().rev() {
        let able = member(id)
            && is(id, &["lib", "rlib", "dylib"])
            && !is(id, &["custom-build"])
            && packages[id]["metadata"]["aimer"]["hot-reload"] != false;
        if !able {
            compiled.insert(id.clone());
        }
        if compiled.contains(id) {
            compiled.extend(needs(id))
        }
    }
    order.retain(|id| !compiled.contains(id));
    order
        .into_iter()
        .map(|id| Part {
            package: packages[&id].clone(),
            features: strings(&nodes[&id]["features"]),
            libraries: dependencies(&nodes[&id]).into_iter().filter(|d| !d.0.is_empty()).collect(),
            id,
        })
        .collect()
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
/// The library of a package, or else its program: an app's root module.
fn root(package: &Value) -> Result<&Value, String> {
    let targets = || package["targets"].as_array().into_iter().flatten();
    let is = |t: &Value, kinds: &[&str]| {
        t["kind"]
            .as_array()
            .is_some_and(|k| k.iter().any(|k| kinds.iter().any(|x| k == x)))
    };
    targets()
        .find(|t| is(t, &["lib", "rlib", "cdylib", "staticlib", "dylib"]))
        .or_else(|| targets().find(|t| is(t, &["bin"])))
        .ok_or_else(|| {
            format!(
                "the package `{}` has neither a library nor a program",
                text(&package["name"])
            )
        })
}
fn crate_name(package: &Value) -> Result<String, String> {
    Ok(text(&root(package)?["name"]).replace('-', "_"))
}
fn metadata(directory: &Path, more: &[String]) -> Result<Value, String> {
    let mut c = Command::new("cargo");
    c.args(["metadata", "--format-version=1"])
        .args(more)
        .current_dir(directory);
    let o = c.output().map_err(|e| format!("cargo: {e}"))?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).into_owned());
    }
    serde_json::from_slice(&o.stdout).map_err(|e| format!("cargo metadata: {e}"))
}
fn read_toml(file: &Path) -> Result<Table, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    text.parse().map_err(|e| format!("{}: {e}", file.display()))
}

/// The manifest of the program for the app `package`, whose workspace has the manifest `root` in `directory`.
/// The features in `on` become default ones, because cargo accepts none by name when it builds only libraries.
fn manifest(package: &Value, root: &Table, directory: &Path, on: &[String], kind: Kind) -> Result<Table, String> {
    let mut m = Table::new();
    let mut about = Table::new();
    for (k, v) in [("name", HOST), ("version", "0.0.0"), ("edition", "2024")] {
        about.insert(k.into(), v.into());
    }
    about.insert("publish".into(), false.into());
    m.insert("package".into(), about.into());
    // Not part of the app's workspace.
    m.insert("workspace".into(), Table::new().into());
    if kind != Kind::Program {
        let lib = Table::from_iter([("crate-type".to_owned(), Toml::from(vec!["staticlib"]))]);
        m.insert("lib".into(), lib.into());
    }

    for d in package["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["kind"].is_null())
    {
        let (name, dependency) = dependency(d)?;
        let place = match d["target"].as_str() {
            None => &mut m,
            Some(t) => table(table(&mut m, "target")?, t)?,
        };
        self::table(place, "dependencies")?.insert(name, dependency.into());
    }
    let mut features = Table::new();
    for (name, on) in package["features"].as_object().into_iter().flatten() {
        let on: Vec<Toml> = on.as_array().into_iter().flatten().map(|f| text(f).into()).collect();
        features.insert(name.clone(), on.into());
    }
    let default = features.entry("default").or_insert_with(|| Toml::Array(vec![]));
    default
        .as_array_mut()
        .expect("cargo lists features")
        .extend(on.iter().map(|f| f.as_str().into()));
    m.insert("features".into(), features.into());

    if let Some(patch) = root.get("patch") {
        let mut patch = patch.clone();
        absolute(&mut patch, directory);
        m.insert("patch".into(), patch);
    }
    if let Some(profile) = root.get("profile") {
        m.insert("profile".into(), profile.clone());
    }
    let dev = table(table(&mut m, "profile")?, "dev")?;
    for name in FAST {
        let p = table(table(dev, "package")?, name)?;
        p.insert("opt-level".into(), 3.into());
        // Else the interpreter checks its pointers at every instruction.
        p.insert("debug-assertions".into(), false.into());
    }
    Ok(m)
}
fn table<'a>(t: &'a mut Table, name: &str) -> Result<&'a mut Table, String> {
    let entry = t.entry(name).or_insert_with(|| Table::new().into());
    entry
        .as_table_mut()
        .ok_or_else(|| format!("`{name}` in Cargo.toml is not a table"))
}
/// Makes paths in `[patch]` independent of where the manifest is.
fn absolute(v: &mut Toml, directory: &Path) {
    let Some(t) = v.as_table_mut() else { return };
    for (name, v) in t.iter_mut() {
        match v {
            Toml::String(p) if name == "path" => *p = directory.join(&*p).display().to_string(),
            v => absolute(v, directory),
        }
    }
}
/// A line of `[dependencies]` for what `cargo metadata` tells about one.
fn dependency(d: &Value) -> Result<(String, Table), String> {
    let mut t = Table::new();
    let package = text(&d["name"]);
    let name = d["rename"].as_str().map_or_else(|| package.clone(), str::to_owned);
    let mut features: Vec<Toml> = d["features"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| text(f).into())
        .collect();
    if name == "aimer" {
        features.push("hot-reload".into());
    }
    if name != package {
        t.insert("package".into(), package.into());
    }
    if let Some(path) = d["path"].as_str() {
        t.insert("path".into(), path.into());
    } else if let Some(source) = d["source"].as_str().and_then(|s| s.strip_prefix("git+")) {
        let source = source.split('#').next().unwrap_or(source);
        let (url, query) = source.split_once('?').unwrap_or((source, ""));
        t.insert("git".into(), url.into());
        if let Some((kind @ ("rev" | "tag" | "branch"), value)) = query.split_once('=') {
            t.insert(kind.into(), decode(value).into());
        }
    } else if let Some(registry) = d["registry"].as_str() {
        t.insert("registry-index".into(), registry.into());
    }
    match d["req"].as_str() {
        None | Some("*") if t.contains_key("path") || t.contains_key("git") => {}
        req => {
            t.insert("version".into(), req.unwrap_or("*").into());
        }
    }
    t.insert("features".into(), features.into());
    if d["uses_default_features"] == false {
        t.insert("default-features".into(), false.into());
    }
    if d["optional"] == true {
        t.insert("optional".into(), true.into());
    }
    Ok((name, t))
}
/// Undoes `%2F` and the like, which cargo writes into the address of a git repository.
fn decode(s: &str) -> String {
    let mut out = vec![];
    let mut rest = s.as_bytes();
    while let [b, tail @ ..] = rest {
        let code = tail
            .get(..2)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        (rest, _) = match (b, code) {
            (b'%', Some(c)) => (&tail[2..], out.push(c)),
            _ => (tail, out.push(*b)),
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}
const BUILD: &str = "// Written by `aimer run --hot`.
fn main() {
    let out = format!(\"{}/out\", std::env::var(\"CARGO_MANIFEST_DIR\").unwrap());
    println!(\"cargo:rustc-env=AIMER_SYMBOLS={out}\");
    println!(\"cargo:rerun-if-changed={out}/symbols.txt\");
}
";
/// The program around the app. rustc leaves out libraries that a program does not mention, but the bytecode may call
/// any the app has, and the list of symbols refers to them all.
fn program(app: &str, libraries: &[(String, String)]) -> String {
    let names = libraries.iter().map(|(name, _)| name).filter(|n| !n.is_empty());
    let link: String = names.map(|n| format!("extern crate {n} as _;\n")).collect();
    format!(
        "// Written by `aimer run --hot`. Runs the app `{app}` from the bytecode the developer's computer sends.
use aimer::hot_reload::{{Host, Source, symbols}};

{link}
#[aimer::main]
fn main() {{
    Host::new({app:?}, symbols!()).source(Source::from_env()).run()
}}
"
    )
}
/// Runs `command`, one of a [`Project`], and returns its output. For callers without a use for its progress.
pub(crate) fn output(command: &mut Command) -> Result<String, String> {
    let o = command.output().map_err(|e| format!("cargo: {e}"))?;
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if o.status.success() {
        return Ok(out);
    }
    let messages = out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let errors: String = messages
        .filter(|m| m["message"]["level"] == "error")
        .map(|m| text(&m["message"]["rendered"]))
        .collect();
    Err(if errors.is_empty() {
        String::from_utf8_lossy(&o.stderr).into_owned()
    } else {
        errors
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_dependency_keeps_everything_that_was_said_about_it() {
        let line = |d: Value| {
            let (name, table) = dependency(&d).unwrap();
            (name, table)
        };
        let cases = [
            (
                json!({"name": "aimer", "req": "^26", "features": ["icons"], "uses_default_features": true}),
                "aimer",
                r#"version = "^26"
features = ["icons", "hot-reload"] "#,
            ),
            (
                json!({"name": "a-b", "rename": "c", "req": "*", "path": "/x/a-b", "features": [], "uses_default_features": false, "optional": true}),
                "c",
                r#"package = "a-b"
path = "/x/a-b"
features = []
default-features = false
optional = true "#,
            ),
            (
                json!({"name": "g", "req": "*", "source": "git+https://h/g.git?branch=a%2Fb#123", "features": []}),
                "g",
                r#"git = "https://h/g.git"
branch = "a/b"
features = [] "#,
            ),
        ];
        for (d, name, text) in cases {
            assert_eq!(line(d), (name.to_owned(), text.parse().unwrap()))
        }
    }

    #[test]
    fn the_manifest_has_the_apps_dependencies_and_a_fast_interpreter() {
        let package = json!({"name": "app", "features": {"default": ["x"], "x": [], "y": []}, "dependencies": [
            {"name": "aimer", "req": "*", "path": "/aimer", "features": []},
            {"name": "test", "req": "1", "kind": "dev", "features": []},
            {"name": "mac", "req": "1", "target": "cfg(target_os = \"macos\")", "features": []},
        ]});
        let root: Table = "[patch.crates-io]\nx = { path = \"../x\" }\n[profile.dev.package.simd]\nopt-level = 2\n"
            .parse()
            .unwrap();
        let m = manifest(&package, &root, Path::new("/w"), &["y".into()], Kind::Static).unwrap();
        let v = Toml::from(m);
        assert_eq!(
            v["dependencies"].as_table().unwrap().keys().collect::<Vec<_>>(),
            ["aimer"]
        );
        assert_eq!(
            v["target"]["cfg(target_os = \"macos\")"]["dependencies"]["mac"]["version"].as_str(),
            Some("1")
        );
        assert_eq!(v["features"]["default"], Toml::from(vec!["x", "y"]));
        assert_eq!(
            v["patch"]["crates-io"]["x"]["path"].as_str().map(Path::new),
            Some(Path::new("/w/../x"))
        );
        assert_eq!(
            v["profile"]["dev"]["package"]["simd"]["opt-level"].as_integer(),
            Some(2)
        );
        assert_eq!(
            v["profile"]["dev"]["package"]["aimer_vm"]["opt-level"].as_integer(),
            Some(3)
        );
        assert_eq!(
            v["profile"]["dev"]["package"]["aimer_vm"]["debug-assertions"].as_bool(),
            Some(false)
        );
        assert!(v.get("lib").is_some());
    }

    #[test]
    fn the_launcher_decides_what_the_program_is() {
        for (triple, kind) in [
            ("aarch64-apple-darwin", Kind::Static),
            ("aarch64-apple-ios-sim", Kind::Static),
            ("aarch64-linux-android", Kind::Shared),
            ("x86_64-linux-android", Kind::Shared),
            ("aarch64-unknown-linux-gnu", Kind::Program),
            ("x86_64-unknown-linux-gnu", Kind::Program),
            ("aarch64-pc-windows-msvc", Kind::Program),
            ("x86_64-pc-windows-msvc", Kind::Program),
        ] {
            assert_eq!(Kind::of(triple), kind, "{triple}")
        }
        let package = json!({"name": "app", "features": {}, "dependencies": []});
        let m = manifest(&package, &Table::new(), Path::new("/w"), &[], Kind::Program).unwrap();
        // Cargo would look for the source of a library.
        assert!(!m.contains_key("lib"));
        assert_eq!(Kind::Program.source(), "src/main.rs");
    }

    #[test]
    fn the_program_links_every_library_the_app_can_name() {
        let libraries = ["aimer", "portable_pty", "renamed"].map(|n| (n.to_owned(), String::new()));
        let p = program("app", &libraries);
        for (name, _) in &libraries {
            assert!(p.contains(&format!("\nextern crate {name} as _;\n")), "{name}: {p}");
        }
        // A dependency that is only a program has no name to refer to.
        assert!(!program("app", &[(String::new(), String::new())]).contains("extern"));
    }

    #[test]
    fn a_library_counts_before_a_program() {
        let target = |kind: &str, name: &str| json!({"kind": [kind], "name": name});
        let package = |t: &[Value]| json!({"name": "p", "targets": t});
        let both = package(&[target("bin", "tool"), target("cdylib", "my-app")]);
        assert_eq!(crate_name(&both).as_deref(), Ok("my_app"));
        assert_eq!(crate_name(&package(&[target("bin", "tool")])).as_deref(), Ok("tool"));
        assert!(
            crate_name(&package(&[target("test", "t")]))
                .unwrap_err()
                .contains("neither")
        );
    }

    #[test]
    fn members_run_from_bytecode_unless_compiled_code_needs_them() {
        // Each package with what it is and what it uses. The first ones are the workspace.
        let all: [(&str, &str, &[&str]); 11] = [
            ("top", "lib", &["base", "aimer", "macros", "serde"]),
            ("base", "lib", &[]),
            ("scripted", "custom-build", &["below"]),
            ("below", "lib", &[]),
            ("macros", "proc-macro", &["base"]),
            ("off", "lib", &["below_off"]),
            ("below_off", "lib", &[]),
            ("patched", "lib", &[]),
            ("host", "bin", &["base", "top", "scripted", "off", "serde", "aimer", "patched"]),
            ("aimer", "lib", &[]),
            ("serde", "lib", &["patched"]),
        ];
        let packages: Vec<Value> = all
            .iter()
            .map(|(n, kind, _)| {
                let kinds = if *kind == "custom-build" { vec!["lib", kind] } else { vec![*kind] };
                let targets: Vec<Value> = kinds.iter().map(|k| json!({"kind": [k], "name": n})).collect();
                json!({"id": n, "name": n, "manifest_path": n, "targets": targets,
                       "metadata": {"aimer": {"hot-reload": *n != "off"}}})
            })
            .collect();
        let nodes: Vec<Value> = all
            .iter()
            .map(|(n, _, needs)| {
                let deps: Vec<Value> =
                    needs.iter().map(|d| json!({"name": d, "pkg": d, "dep_kinds": [{"kind": null}]})).collect();
                json!({"id": n, "features": [], "deps": deps})
            })
            .collect();
        let whole = json!({"packages": packages, "resolve": {"root": "host", "nodes": nodes}});
        let mut workspace: HashSet<String> = all[..8].iter().map(|p| p.0.to_owned()).collect();
        let found = |w: &HashSet<String>| parts(&whole, "aimer", w).into_iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(found(&workspace), ["base", "top"]);
        workspace.insert("aimer".into());
        assert!(found(&workspace).is_empty(), "Aimer's own workspace");
    }
}
