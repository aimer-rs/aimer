//! A library that changed after the symbol table was made must be noticed, even if only a private field did.
use crate::tools::{Fail, command, krate, output, write};
use aimer_hot_build::{Compiler, Libraries, Output};

pub fn run(compiler: &Compiler) -> Fail {
    let dir = compiler.symbols.join("version");
    let _ = std::fs::remove_dir_all(&dir);
    let library = dir.join("libdep.rlib");
    let build_library = |field: &str, value: &str| {
        let text = format!(
            "pub struct S {{ {field} a: u32 }} impl S {{ pub fn new() -> S {{ S {{ {value} a: 1 }} }} pub fn a(&self) -> u32 {{ self.a }} }}"
        );
        write(dir.join("dep.rs"), &text)?;
        let mut c = command(
            "rustc",
            &[
                "-Awarnings",
                "--edition=2024",
                "--crate-type=rlib",
                "--crate-name=dep",
                "-o",
            ],
        );
        output(c.arg(&library).arg(dir.join("dep.rs"))).map(drop)
    };
    let compiler = Compiler {
        symbols: dir.clone(),
        libraries: Libraries::at(vec![("dep".into(), library.clone())], [dir.clone()].into()),
        flags: vec![],
        ..compiler.clone()
    };
    write(
        dir.join("app.rs"),
        "pub fn root() -> u32 { let s = dep::S::new(); s.a() }",
    )?;
    let app = krate("app", &dir.join("app.rs"));
    let to = Output {
        module: dir.join("app.abc"),
        ..Output::default()
    };

    build_library("", "")?;
    compiler.bindgen()?;
    compiler
        .compile(&app, &to)
        .map_err(|e| format!("version: refused the library the table was made from\n{e}"))?;
    std::fs::remove_file(&to.module).map_err(|e| e.to_string())?;
    build_library("b: u64,", "b: 2,")?;
    match compiler.compile(&app, &to) {
        Ok(_) => Err("version: a changed library was not noticed".into()),
        Err(e)
            if to.module.exists() || !e.contains("libraries changed") || !e.contains(": dep.") =>
        {
            Err(format!("version: wrong complaint\n{e}"))
        }
        Err(_) => {
            println!("version: as expected");
            Ok(())
        }
    }
}
