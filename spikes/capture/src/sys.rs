//! Raw C bindings the spike needs from CoreGraphics / CoreFoundation / mach /
//! CoreMedia. Declared by hand: a dozen functions, all stable C ABI.
#![allow(non_upper_case_globals, non_snake_case, dead_code)]

use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MachTimebase {
    pub numer: u32,
    pub denom: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RawCMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RawTimingInfo {
    pub duration: RawCMTime,
    pub pts: RawCMTime,
    pub dts: RawCMTime,
}

pub type CGEventTapCallBack = extern "C" fn(
    proxy: *mut c_void,
    etype: u32,
    event: *mut c_void,
    refcon: *mut c_void,
) -> *mut c_void;

extern "C" {
    pub fn mach_absolute_time() -> u64;
    pub fn mach_timebase_info(info: *mut MachTimebase) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFRunLoopCommonModes: *const c_void;
    pub static kCFRunLoopDefaultMode: *const c_void;
    pub fn CFRelease(cf: *const c_void);
    pub fn CFRunLoopGetCurrent() -> *mut c_void;
    pub fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    pub fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    pub fn CFMachPortCreateRunLoopSource(
        alloc: *const c_void,
        port: *mut c_void,
        order: isize,
    ) -> *mut c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGPreflightScreenCaptureAccess() -> bool;
    pub fn CGRequestScreenCaptureAccess() -> bool;
    pub fn CGPreflightListenEventAccess() -> bool;
    pub fn CGRequestListenEventAccess() -> bool;
    pub fn CGPreflightPostEventAccess() -> bool;

    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        refcon: *mut c_void,
    ) -> *mut c_void;
    pub fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    pub fn CGEventGetTimestamp(event: *mut c_void) -> u64;
    pub fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    pub fn CGEventGetFlags(event: *mut c_void) -> u64;
    pub fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    pub fn CGEventGetDoubleValueField(event: *mut c_void, field: u32) -> f64;
    pub fn CGEventCreate(source: *const c_void) -> *mut c_void;
    pub fn CGEventCreateMouseEvent(
        source: *const c_void,
        mouse_type: u32,
        pos: CGPoint,
        button: u32,
    ) -> *mut c_void;
    pub fn CGEventPost(tap: u32, event: *mut c_void);
    pub fn CGWarpMouseCursorPosition(p: CGPoint) -> i32;
    pub fn CGAssociateMouseAndMouseCursorPosition(connected: bool) -> i32;

    pub fn CGMainDisplayID() -> u32;
    pub fn CGDisplayBounds(display: u32) -> CGRect;
    pub fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    pub fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    pub fn CGDisplayModeGetPixelHeight(mode: *mut c_void) -> usize;
    pub fn CGDisplayModeGetRefreshRate(mode: *mut c_void) -> f64;
    pub fn CGDisplayIsBuiltin(display: u32) -> u32;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    pub fn CMSampleBufferGetSampleTimingInfo(
        sbuf: *mut c_void,
        index: isize,
        out: *mut RawTimingInfo,
    ) -> i32;
    pub fn CMSampleBufferCreateCopyWithNewTiming(
        alloc: *const c_void,
        original: *mut c_void,
        n: isize,
        timing: *const RawTimingInfo,
        out: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
extern "C" {}
#[link(name = "AVFAudio", kind = "framework")]
extern "C" {}
#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {}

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
pub const F_SCROLL_POINT_Y: u32 = 96;
pub const F_SCROLL_POINT_X: u32 = 97;
pub const F_SCROLL_CONTINUOUS: u32 = 88;

pub const TAP_HID: u32 = 0;
pub const TAP_SESSION: u32 = 1;

pub fn timebase() -> MachTimebase {
    use std::sync::OnceLock;
    static TB: OnceLock<MachTimebase> = OnceLock::new();
    *TB.get_or_init(|| {
        let mut tb = MachTimebase::default();
        unsafe { mach_timebase_info(&mut tb) };
        tb
    })
}

pub fn ticks_to_ns(t: u64) -> u64 {
    let tb = timebase();
    ((t as u128) * (tb.numer as u128) / (tb.denom as u128)) as u64
}

/// Host time (mach_absolute_time) in nanoseconds: the one clock everything in
/// the spike is expressed in.
pub fn host_ns() -> u64 {
    ticks_to_ns(unsafe { mach_absolute_time() })
}

pub fn cursor_pos() -> CGPoint {
    unsafe {
        let e = CGEventCreate(std::ptr::null());
        let p = CGEventGetLocation(e);
        CFRelease(e);
        p
    }
}

pub struct DisplayInfo {
    pub id: u32,
    pub bounds: CGRect,
    pub px_w: usize,
    pub px_h: usize,
    pub hz: f64,
    pub builtin: bool,
    pub main: bool,
}

pub fn display_info(id: u32) -> DisplayInfo {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(id);
        let d = DisplayInfo {
            id,
            bounds: CGDisplayBounds(id),
            px_w: CGDisplayModeGetPixelWidth(mode),
            px_h: CGDisplayModeGetPixelHeight(mode),
            hz: CGDisplayModeGetRefreshRate(mode),
            builtin: CGDisplayIsBuiltin(id) != 0,
            main: CGMainDisplayID() == id,
        };
        CFRelease(mode);
        d
    }
}

pub struct Usage {
    pub cpu_s: f64,
    pub footprint: u64,
    pub rss: u64,
}

pub fn usage() -> Usage {
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut ru);
        let cpu_s = ru.ru_utime.tv_sec as f64
            + ru.ru_utime.tv_usec as f64 / 1e6
            + ru.ru_stime.tv_sec as f64
            + ru.ru_stime.tv_usec as f64 / 1e6;
        let mut ri: libc::rusage_info_v4 = std::mem::zeroed();
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            &mut ri as *mut _ as *mut libc::rusage_info_t,
        );
        Usage { cpu_s, footprint: ri.ri_phys_footprint, rss: ri.ri_resident_size }
    }
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    pub fn CVPixelBufferGetIOSurface(pb: *mut c_void) -> *mut c_void;
    pub fn CVPixelBufferGetPixelFormatType(pb: *mut c_void) -> u32;
    pub fn CVPixelBufferGetWidth(pb: *mut c_void) -> usize;
    pub fn CVPixelBufferGetHeight(pb: *mut c_void) -> usize;
}
extern "C" {
    pub fn CMSampleBufferGetImageBuffer(sbuf: *mut c_void) -> *mut c_void;
}
