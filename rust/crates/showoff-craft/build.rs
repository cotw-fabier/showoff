//! Link arguments for this crate's tests and examples.

fn main() {
    // `showoff-audio` (the preview's sound) links `screencapturekit`, whose
    // Swift bridge needs an rpath to the OS Swift runtime, or a test binary
    // dies at launch with `Library not loaded: @rpath/libswift_Concurrency.dylib`.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rerun-if-changed=build.rs");
}
