//! Link arguments for this crate's own tests and examples.

fn main() {
    // The `screencapturekit` crate links a Swift bridge that uses Swift
    // Concurrency. Every final binary needs an rpath to the OS Swift runtime
    // or it dies at launch with
    // `Library not loaded: @rpath/libswift_Concurrency.dylib`.
    // A library cannot pass link arguments to its dependents, so
    // `showoff-ffi` and `showoff-cli` need the same line in their build
    // scripts.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rerun-if-changed=build.rs");
}
