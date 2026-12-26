fn main() {
    let o = std::process::Command::new(std::env::var("RUSTC").unwrap())
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    let sysroot = String::from_utf8(o.stdout).unwrap();
    // Without the `llvm-tools` component, LLVM is only here.
    println!("cargo:rustc-link-search={}/lib", sysroot.trim());
    // Windows looks for libraries in `PATH` instead, see `driver_command` in `aimer_hot_build`.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}/lib", sysroot.trim());
    }
}
