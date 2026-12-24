fn main() {
    // Each platform the checks run on has its own table.
    println!("cargo:rerun-if-env-changed=SYMBOLS");
    let dir = std::env::var("SYMBOLS").unwrap_or("../../out".into());
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join(dir)
        .canonicalize()
        .expect("`cargo xtask` makes the symbol table");
    println!("cargo:rustc-env=AIMER_SYMBOLS={}", dir.display());
    println!("cargo:rerun-if-changed={}/symbols.txt", dir.display());
}
