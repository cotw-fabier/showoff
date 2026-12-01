//! Link arguments for this crate's own tests and examples.

fn main() {
    // `screencapturekit`'s Swift bridge needs an rpath to the OS Swift
    // runtime in every final binary (`showoff-ffi` and `showoff-cli` carry
    // the same line).
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rerun-if-changed=build.rs");
}
