//! Pass the linker script to the linker with an absolute path (the linker's
//! cwd is not the package dir).

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    println!("cargo:rustc-link-arg=-T{}/pump.ld", manifest);
    println!("cargo:rerun-if-changed=pump.ld");
}
