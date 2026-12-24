fn main() {
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("out")
        .canonicalize()
        .expect("`cargo xtask` makes the symbol table");
    println!("cargo:rustc-env=AIMER_SYMBOLS={}", dir.display());
    println!("cargo:rerun-if-changed={}/symbols.txt", dir.display());
}
