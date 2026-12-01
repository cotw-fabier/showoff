//! The C functions this crate calls: CoreGraphics events and taps,
//! CoreFoundation run loops, IOKit's HID access check and the mach clock.
//! Declared by hand; all are stable C ABI. Types are opaque pointers.

#![allow(non_upper_case_globals, non_snake_case, missing_docs)]

use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MachTimebase {
    pub numer: u32,
    pub denom: u32,
}

pub type CGEventRef = *mut c_void;
pub type CFMachPortRef = *mut c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;

pub type CGEventTapCallBack = extern "C" fn(
    proxy: *mut c_void,
    etype: u32,
    event: CGEventRef,
    refcon: *mut c_void,
) -> CGEventRef;

unsafe extern "C" {
    pub fn mach_absolute_time() -> u64;
    pub fn mach_timebase_info(info: *mut MachTimebase) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFRunLoopCommonModes: *const c_void;
    pub static kCFRunLoopDefaultMode: *const c_void;
    pub fn CFRelease(cf: *const c_void);
    pub fn CFRetain(cf: *const c_void) -> *const c_void;
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: *const c_void);
    pub fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    pub fn CFRunLoopStop(rl: CFRunLoopRef);
    pub fn CFMachPortCreateRunLoopSource(
        alloc: *const c_void,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    pub fn CFMachPortInvalidate(port: CFMachPortRef);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGPreflightListenEventAccess() -> bool;
    pub fn CGRequestListenEventAccess() -> bool;

    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        refcon: *mut c_void,
    ) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventGetTimestamp(event: CGEventRef) -> u64;
    pub fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    pub fn CGEventGetFlags(event: CGEventRef) -> u64;
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    pub fn CGEventGetDoubleValueField(event: CGEventRef, field: u32) -> f64;
    pub fn CGEventCreate(source: *const c_void) -> CGEventRef;
}

// Event constructors and posting, for tests and the example's synthetic
// pointer motion. Never used to post key events.
#[allow(dead_code)]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventCreateMouseEvent(
        source: *const c_void,
        mouse_type: u32,
        pos: CGPoint,
        button: u32,
    ) -> CGEventRef;
    pub fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        keycode: u16,
        key_down: bool,
    ) -> CGEventRef;
    pub fn CGEventCreateScrollWheelEvent2(
        source: *const c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    pub fn CGEventSetLocation(event: CGEventRef, pos: CGPoint);
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    pub fn CGEventPost(tap: u32, event: CGEventRef);
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    /// `IOHIDCheckAccess(kIOHIDRequestTypeListenEvent)`: granted, denied or
    /// not yet decided, without prompting.
    pub fn IOHIDCheckAccess(request_type: u32) -> u32;
}

// The AppKit framework itself, for NSCursor (objc2-app-kit declares the
// classes; linking is ours to ask for).
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

// IOHIDRequestType / IOHIDAccessType (IOKit/hidsystem/IOHIDLib.h).
pub const kIOHIDRequestTypeListenEvent: u32 = 1;
pub const kIOHIDAccessTypeGranted: u32 = 0;
pub const kIOHIDAccessTypeDenied: u32 = 1;

// CGEventType
pub const EV_LDOWN: u32 = 1;
pub const EV_LUP: u32 = 2;
pub const EV_RDOWN: u32 = 3;
pub const EV_RUP: u32 = 4;
pub const EV_MOVED: u32 = 5;
pub const EV_LDRAG: u32 = 6;
pub const EV_RDRAG: u32 = 7;
pub const EV_KEYDOWN: u32 = 10;
pub const EV_KEYUP: u32 = 11;
pub const EV_FLAGS: u32 = 12;
pub const EV_SCROLL: u32 = 22;
pub const EV_ODOWN: u32 = 25;
pub const EV_OUP: u32 = 26;
pub const EV_ODRAG: u32 = 27;
pub const EV_TAP_DISABLED_TIMEOUT: u32 = 0xFFFF_FFFE;
pub const EV_TAP_DISABLED_USER: u32 = 0xFFFF_FFFF;

// CGEventField
pub const F_CLICK_STATE: u32 = 1;
pub const F_BUTTON: u32 = 3;
pub const F_AUTOREPEAT: u32 = 8;
pub const F_KEYCODE: u32 = 9;
pub const F_SCROLL_CONTINUOUS: u32 = 88;
pub const F_SCROLL_POINT_Y: u32 = 96;
pub const F_SCROLL_POINT_X: u32 = 97;

// CGEventTapLocation / CGEventTapPlacement / CGEventTapOptions
pub const TAP_HID: u32 = 0;
pub const TAP_SESSION: u32 = 1;
pub const TAP_HEAD_INSERT: u32 = 0;
pub const TAP_LISTEN_ONLY: u32 = 1;

/// The mach timebase, read once.
pub fn timebase() -> MachTimebase {
    use std::sync::OnceLock;
    static TB: OnceLock<MachTimebase> = OnceLock::new();
    *TB.get_or_init(|| {
        let mut tb = MachTimebase::default();
        // SAFETY: `tb` is a valid, writable MachTimebase for the call.
        let status = unsafe { mach_timebase_info(&mut tb) };
        if status != 0 || tb.denom == 0 {
            // Apple Silicon's documented value; never seen to fail.
            tb = MachTimebase {
                numer: 125,
                denom: 3,
            };
        }
        tb
    })
}

/// Host time (`mach_absolute_time`) in nanoseconds: the clock of SCK frame
/// timestamps and `CGEventGetTimestamp`.
pub fn host_ns() -> u64 {
    let tb = timebase();
    // SAFETY: no arguments, no preconditions.
    let ticks = unsafe { mach_absolute_time() };
    (u128::from(ticks) * u128::from(tb.numer) / u128::from(tb.denom)) as u64
}

/// The pointer position now, in global display points (top-left origin).
/// Needs no permission.
pub fn cursor_position() -> Option<CGPoint> {
    // SAFETY: CGEventCreate(NULL) returns a new event we own, or NULL.
    let event = unsafe { CGEventCreate(std::ptr::null()) };
    if event.is_null() {
        return None;
    }
    // SAFETY: `event` is a valid CGEvent until the CFRelease below.
    let point = unsafe { CGEventGetLocation(event) };
    // SAFETY: we own `event` (Create rule) and release it once.
    unsafe { CFRelease(event) };
    Some(point)
}
