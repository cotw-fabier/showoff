// The screencapturekit crate links a Swift bridge that uses Swift
// Concurrency; the binary needs an rpath to the OS Swift runtime.
fn main() {
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
