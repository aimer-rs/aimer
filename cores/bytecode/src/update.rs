//! What is written to files and sent to running programs: a [`Module`], or what makes one into another.
use crate::{Dyn, FNV, HashMap, HashSet, Module, Quick, Ref, Ser, fnv};
use std::hash::Hasher;
use std::path::Path;

const MAGIC: &[u8; 8] = b"AimerVM\n";
/// Changes with the files that define the format, so nobody has to remember to raise a number.
const FORMAT: u64 = format_of(include_bytes!("lib.rs"), include_bytes!("update.rs"));
/// In the place of a base: the module is whole.
const WHOLE: u64 = 0;

const fn format_of(library: &[u8], update: &[u8]) -> u64 {
    text_hash(text_hash(FNV, library), update)
}
/// Continues a hash with a text. Git may have changed the ends of its lines on Windows, which does not count.
const fn text_hash(mut hash: u64, text: &[u8]) -> u64 {
    let mut i = 0;
    while i < text.len() {
        if text[i] != b'\r' {
            hash = fnv(hash, &[text[i]]);
        }
        i += 1;
    }
    hash
}

/// Whether this crate reads what the version of it with its package in `directory` writes, and the other way round.
/// `None` when there is no such package.
///
/// # Examples
///
/// ```
/// use aimer_bytecode::has_format_of;
/// use std::path::Path;
///
/// assert_eq!(has_format_of(Path::new(env!("CARGO_MANIFEST_DIR"))), Some(true));
/// assert_eq!(has_format_of(Path::new("/nowhere")), None);
/// ```
pub fn has_format_of(directory: &Path) -> Option<bool> {
    let read = |file: &str| std::fs::read(directory.join("src").join(file)).ok();
    Some(format_of(&read("lib.rs")?, &read("update.rs")?) == FORMAT)
}

/// New code for a program, from [`open`].
pub struct Update {
    /// Names the module the program has afterwards.
    pub version: u64,
    /// The version this is a change of. `None` when it needs nothing but itself.
    pub base: Option<u64>,
    /// Everything there is or, for a change, everything that is not the same in the base.
    pub module: Module,
    /// Functions of the base that are gone.
    pub removed: Vec<String>,
}

fn write(libraries: &str, version: u64, base: u64, body: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(body.len() + libraries.len() + 64);
    o.extend_from_slice(MAGIC);
    FORMAT.w(&mut o);
    version.w(&mut o);
    base.w(&mut o);
    (body.len() as u64).w(&mut o);
    libraries.to_owned().w(&mut o);
    o.extend_from_slice(body);
    o
}
/// Puts the header before a written [`Module`]. `libraries` names the compiled libraries it may call into,
/// see [`libraries`](crate::libraries).
pub fn seal(libraries: &str, body: &[u8]) -> Vec<u8> {
    let mut h = Quick::default();
    h.write(libraries.as_bytes());
    h.write(body);
    write(libraries, h.finish().max(1), WHOLE, body)
}
struct Parts<'a> {
    version: u64,
    base: u64,
    libraries: String,
    body: &'a [u8],
}
fn parts(bytes: &[u8]) -> Result<Parts<'_>, String> {
    let Some(mut i) = bytes.strip_prefix(MAGIC) else {
        return Err("this is not bytecode of AimerVM".into());
    };
    let incomplete = || "the bytecode is incomplete".to_string();
    if i.len() < 36 {
        return Err(incomplete());
    }
    if u64::r(&mut i) != FORMAT {
        return Err("the bytecode was made for another version of AimerVM; build the driver and this program from the same sources, then compile again".into());
    }
    let (version, base, body) = (u64::r(&mut i), u64::r(&mut i), u64::r(&mut i));
    let name = u32::from_le_bytes(i[..4].try_into().expect("the length was checked")) as usize;
    if i.len() < 4 + name {
        return Err(incomplete());
    }
    let libraries = String::r(&mut i);
    if (i.len() as u64) < body {
        return Err(incomplete());
    }
    if i.len() as u64 > body {
        return Err("the bytecode is followed by something else".into());
    }
    Ok(Parts {
        version,
        base,
        libraries,
        body: i,
    })
}
/// Splits what [`seal`] made into the libraries' name and the module. `Err` says why that is not possible.
pub fn unseal(bytes: &[u8]) -> Result<(String, &[u8]), String> {
    let p = parts(bytes)?;
    if p.base != WHOLE {
        return Err("the bytecode is only a change of another module".into());
    }
    Ok((p.libraries, p.body))
}
/// Reads what [`seal`] or [`Program::since`] made. `Err` says why these bytes cannot be used in a program with
/// these `libraries`.
pub fn open(bytes: &[u8], libraries: &str) -> Result<Update, String> {
    let p = parts(bytes)?;
    if p.libraries != libraries {
        return Err("the bytecode was compiled against other libraries than this program was built with; run bindgen, then build this program and the bytecode again".into());
    }
    let mut body = p.body;
    let module = Module::r(&mut body);
    let whole = p.base == WHOLE;
    Ok(Update {
        version: p.version,
        base: (!whole).then_some(p.base),
        module,
        removed: if whole { vec![] } else { Ser::r(&mut body) },
    })
}

/// A compiled program on the computer that compiles it, which works out what a running copy lacks. That way a
/// phone neither receives nor reads what it already has.
///
/// # Examples
///
/// ```
/// use aimer_bytecode::{Module, Program, Ser, open, seal};
///
/// let compiled = |layout| {
///     let mut body = vec![];
///     Module { types: vec![("app::State".into(), layout)], ..Module::default() }.w(&mut body);
///     seal("# libraries", &body)
/// };
/// let old = Program::new(compiled(1)).unwrap();
/// let new = Program::new(compiled(2)).unwrap();
///
/// let change = open(&new.since(&old), "# libraries").unwrap();
/// assert_eq!((change.base, change.version), (Some(old.version()), new.version()));
/// assert_eq!(change.module.types, [("app::State".to_string(), 2)]);
/// ```
pub struct Program {
    bytes: Vec<u8>,
    version: u64,
    libraries: String,
    module: Module,
}
impl Program {
    /// Reads what [`seal`] made, and keeps it. `Err` says why that is not possible.
    pub fn new(bytes: Vec<u8>) -> Result<Program, String> {
        let (libraries, mut body) = unseal(&bytes)?;
        let module = Module::r(&mut body);
        Ok(Program {
            version: parts(&bytes)?.version,
            libraries,
            module,
            bytes,
        })
    }
    /// Names exactly this module. Equal modules have equal versions.
    pub fn version(&self) -> u64 {
        self.version
    }
    /// Whether there is a function with this path, for example `app::root`.
    pub fn has(&self, path: &str) -> bool {
        self.module.funcs.iter().any(|f| {
            f.name
                .strip_prefix(path)
                .is_some_and(|r| r.is_empty() || r.starts_with(" : "))
        })
    }
    /// The whole program, for one that has nothing yet.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// What a program that runs `old` needs to run this. The whole program when it was built with other libraries,
    /// so that it says so itself.
    pub fn since(&self, old: &Program) -> Vec<u8> {
        if self.libraries != old.libraries {
            return self.bytes.clone();
        }
        let (new, old_) = (&self.module, &old.module);
        let hashes: HashMap<&str, (u64, u64)> = old_.funcs.iter().map(|f| (&*f.name, (f.hash, f.places))).collect();
        let kept: HashSet<&str> = new.funcs.iter().map(|f| &*f.name).collect();
        let module = Module {
            funcs: differing(&new.funcs, |f| hashes.get(&*f.name) == Some(&(f.hash, f.places))),
            datas: changed(&new.datas, &old_.datas, |d| &d.name),
            dyns: dyns(&new.dyns, &old_.dyns),
            thunks: changed(&new.thunks, &old_.thunks, |t| &t.func),
            types: changed(&new.types, &old_.types, |t| &t.0),
            tails: changed(&new.tails, &old_.tails, |t| &t.0),
        };
        let removed: Vec<String> = old_
            .funcs
            .iter()
            .filter(|f| !kept.contains(&*f.name))
            .map(|f| f.name.clone())
            .collect();
        let mut body = vec![];
        module.w(&mut body);
        removed.w(&mut body);
        write(&self.libraries, self.version, old.version, &body)
    }
}
fn differing<T: Clone>(new: &[T], same: impl Fn(&T) -> bool) -> Vec<T> {
    new.iter().filter(|x| !same(x)).cloned().collect()
}
fn changed<T: Clone + PartialEq>(new: &[T], old: &[T], name: fn(&T) -> &str) -> Vec<T> {
    let old: HashMap<&str, &T> = old.iter().map(|x| (name(x), x)).collect();
    differing(new, |x| old.get(name(x)) == Some(&x))
}
/// A vtable that grows moves, so the ones that hold its address must be linked again.
fn dyns(new: &[Dyn], old: &[Dyn]) -> Vec<Dyn> {
    let mut names: HashSet<String> = changed(new, old, |d| &d.name).into_iter().map(|d| d.name).collect();
    loop {
        let before = names.len();
        for d in new {
            let holds = |r: &Option<Ref>| matches!(r, Some(Ref::Dyn(n)) if names.contains(n));
            if !names.contains(&d.name) && d.methods.iter().any(holds) {
                names.insert(d.name.clone());
            }
        }
        if names.len() == before {
            break;
        }
    }
    differing(new, |d| !names.contains(&d.name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Data, Func, Thunk, libraries};

    #[test]
    fn another_source_is_another_format() {
        let dir = std::env::temp_dir().join(format!("aimer-format-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), include_bytes!("lib.rs")).unwrap();
        assert_eq!(has_format_of(&dir), None);
        std::fs::write(dir.join("src/update.rs"), include_bytes!("update.rs")).unwrap();
        assert_eq!(has_format_of(&dir), Some(true));
        // As Git writes it on Windows.
        let windows = include_str!("lib.rs").replace('\n', "\r\n");
        std::fs::write(dir.join("src/lib.rs"), windows).unwrap();
        assert_eq!(has_format_of(&dir), Some(true));
        std::fs::write(dir.join("src/update.rs"), "// older").unwrap();
        assert_eq!(has_format_of(&dir), Some(false));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    fn bytes(m: &Module) -> Vec<u8> {
        let mut body = vec![];
        m.w(&mut body);
        seal("# aaaa", &body)
    }
    fn sealed() -> Vec<u8> {
        bytes(&Module {
            types: vec![("counter::State".into(), 7)],
            ..Module::default()
        })
    }
    fn error(bytes: &[u8], libraries: &str) -> String {
        open(bytes, libraries).err().expect("an error")
    }
    fn func(name: &str, hash: u64) -> Func {
        Func {
            name: name.into(),
            hash,
            ..Func::default()
        }
    }
    fn data(name: &str, bytes: &[u8]) -> Data {
        Data {
            name: name.into(),
            align: 1,
            bytes: bytes.into(),
            relocs: vec![],
        }
    }
    fn vtable(name: &str, methods: &[Option<Ref>]) -> Dyn {
        Dyn {
            name: name.into(),
            trait_: String::new(),
            size: 0,
            align: 1,
            drop: None,
            methods: methods.into(),
            library: false,
        }
    }
    fn change(old: &Module, new: &Module) -> Update {
        let (old, new) = [old, new].map(|m| Program::new(bytes(m)).unwrap()).into();
        let u = open(&new.since(&old), "# aaaa").unwrap();
        assert_eq!((u.base, u.version), (Some(old.version()), new.version()));
        u
    }

    #[test]
    fn opens_what_it_sealed() {
        let u = open(&sealed(), "# aaaa").unwrap();
        assert_eq!(u.module.types, [("counter::State".to_string(), 7)]);
        assert_eq!(u.base, None);
        assert_ne!(u.version, WHOLE);
    }
    #[test]
    fn names_the_libraries_of_a_table() {
        assert_eq!(libraries("# aaaa\n# crate x 1\n_f\n"), "# aaaa");
        assert_eq!(libraries("_f\n# aaaa\n"), "");
        assert_eq!(libraries(""), "");
    }
    #[test]
    fn refuses_other_libraries() {
        assert!(error(&sealed(), "# bbbb").contains("other libraries"));
        assert!(error(&sealed(), "").contains("other libraries"));
    }
    #[test]
    fn refuses_other_formats() {
        let mut b = sealed();
        b[8] ^= 1;
        assert!(error(&b, "# aaaa").contains("another version"));
    }
    #[test]
    fn refuses_every_incomplete_or_longer_file() {
        let b = sealed();
        for n in 0..b.len() {
            error(&b[..n], "# aaaa");
        }
        assert!(error(&b[..b.len() - 1], "# aaaa").contains("incomplete"));
        error(&[&b[..], &[0]].concat(), "# aaaa");
    }
    #[test]
    fn refuses_other_files() {
        for b in [
            &b""[..],
            b"hello",
            &[0; 64],
            b"\x7fELF and so on, long enough for a header",
        ] {
            assert!(error(b, "# aaaa").contains("not bytecode"));
        }
    }
    #[test]
    fn a_change_holds_only_what_differs() {
        let old = Module {
            funcs: vec![func("same", 1), func("edited", 2), func("gone", 3)],
            datas: vec![data("a", b"x"), data("b", b"y")],
            thunks: vec![Thunk {
                func: "same".into(),
                abi: vec![1],
            }],
            types: vec![("S".into(), 1), ("T".into(), 1)],
            ..Module::default()
        };
        let new = Module {
            funcs: vec![func("new", 9), func("edited", 4), func("same", 1)],
            datas: vec![data("b", b"yy"), data("a", b"x")],
            thunks: vec![
                Thunk {
                    func: "same".into(),
                    abi: vec![1],
                },
                Thunk {
                    func: "new".into(),
                    abi: vec![],
                },
            ],
            types: vec![("S".into(), 1), ("T".into(), 2)],
            ..Module::default()
        };
        let u = change(&old, &new);
        let names: Vec<&str> = u.module.funcs.iter().map(|f| &*f.name).collect();
        assert_eq!(names, ["new", "edited"]);
        assert_eq!(u.removed, ["gone"]);
        assert_eq!(u.module.datas, [data("b", b"yy")]);
        assert_eq!(
            u.module.thunks,
            [Thunk {
                func: "new".into(),
                abi: vec![]
            }]
        );
        assert_eq!(u.module.types, [("T".to_string(), 2)]);
    }
    #[test]
    fn nothing_changed_is_an_empty_change() {
        let m = Module {
            funcs: vec![func("f", 1)],
            dyns: vec![vtable("d", &[None])],
            ..Module::default()
        };
        let u = change(&m, &m);
        assert!(u.module.funcs.is_empty() && u.module.dyns.is_empty() && u.removed.is_empty());
    }
    #[test]
    fn vtables_that_hold_a_changed_one_come_along() {
        let to = |n: &str| Some(Ref::Dyn(n.into()));
        // `far` points at `near`, which points at the one that grows.
        let rest = [
            vtable("far", &[to("near")]),
            vtable("near", &[to("grows")]),
            vtable("apart", &[None]),
        ];
        let with = |d: Dyn| Module {
            dyns: rest.iter().cloned().chain([d]).collect(),
            ..Module::default()
        };
        let u = change(&with(vtable("grows", &[None])), &with(vtable("grows", &[None, None])));
        let names: Vec<&str> = u.module.dyns.iter().map(|d| &*d.name).collect();
        assert_eq!(names, ["far", "near", "grows"]);
    }
    #[test]
    fn functions_are_found_by_their_path() {
        let funcs = vec![
            func("app::root : fn() -> X", 1),
            func("app::plain", 1),
            func("app::rooted : fn()", 1),
        ];
        let p = Program::new(bytes(&Module {
            funcs,
            ..Module::default()
        }))
        .unwrap();
        assert!(p.has("app::root") && p.has("app::plain"));
        assert!(!p.has("app::roo") && !p.has("root"));
    }
    #[test]
    fn a_change_is_no_program() {
        let p = Program::new(sealed()).unwrap();
        let q = Program::new(bytes(&Module::default())).unwrap();
        assert!(Program::new(p.since(&q)).err().unwrap().contains("only a change"));
    }
    #[test]
    fn other_libraries_get_everything() {
        let p = Program::new(sealed()).unwrap();
        let other = Program::new(seal("# bbbb", unseal(&sealed()).unwrap().1)).unwrap();
        assert_ne!(p.version(), other.version());
        assert_eq!(p.since(&other), p.bytes());
    }
}
