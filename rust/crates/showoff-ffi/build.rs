//! Link arguments for this crate's test binaries and the `showoff_ffi` dynamic library.
fn main() {
    // `showoff-capture` links ScreenCaptureKit's Swift bridge; every final
    // binary needs an rpath to the OS Swift runtime (see that crate's
    // build.rs). A library cannot pass link arguments on, so each crate that
    // produces a binary repeats the line.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rerun-if-changed=build.rs");
}
