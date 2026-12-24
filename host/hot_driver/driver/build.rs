fn main() {
    let o = std::process::Command::new(std::env::var("RUSTC").unwrap())
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    let sysroot = String::from_utf8(o.stdout).unwrap();
    // Without the `llvm-tools` component, LLVM is only here.
    println!("cargo:rustc-link-search={}/lib", sysroot.trim());
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}/lib", sysroot.trim());
}
