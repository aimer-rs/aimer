fn main() {
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("out")
        .canonicalize()
        .expect("`cargo xtask` makes the symbol table");
    println!("cargo:rustc-env=AIMER_SYMBOLS={}", dir.display());
    println!("cargo:rerun-if-changed={}/symbols.txt", dir.display());
    // The headless comparison has no Swift launcher, whose functions Aimer mentions but does not call without a window.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        println!("cargo:rustc-link-arg-bin=counter=-Wl,-undefined,dynamic_lookup")
    }
}
