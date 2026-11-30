//! Hello-world FFI for the native-assets question (spike 2, question 7).

#[no_mangle]
pub extern "C" fn spike_add(a: i32, b: i32) -> i32 {
    a + b
}

/// Returns a static NUL-terminated string naming the rustc that built this.
#[no_mangle]
pub extern "C" fn spike_hello() -> *const core::ffi::c_char {
    concat!("hello from rust, profile=", env!("SPIKE_PROFILE"), "\0").as_ptr().cast()
}
