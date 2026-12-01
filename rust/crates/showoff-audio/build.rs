//! Link arguments for this crate's examples and tests.

fn main() {
    // The `mic_switch` example links `screencapturekit`, whose Swift bridge
    // needs an rpath to the OS Swift runtime or the binary dies at launch
    // with `Library not loaded: @rpath/libswift_Concurrency.dylib`.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rerun-if-changed=build.rs");
}
