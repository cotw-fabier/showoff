//! Hand-declared CoreGraphics, CoreFoundation and AppKit calls.
//!
//! Everything `unsafe` that is not ScreenCaptureKit lives here, behind safe
//! functions. The declarations follow the macOS 26 SDK headers
//! (`CGDirectDisplay.h`, `CGWindow.h`, `CGColorSpace.h`, `CFNumber.h`).

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};

use crate::geometry::Rect;

type CFTypeRef = *const c_void;
type CFIndex = isize;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

const K_CG_WINDOW_LIST_OPTION_ALL: u32 = 0;
const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
const K_CG_WINDOW_LIST_OPTION_INCLUDING_WINDOW: u32 = 1 << 3;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const K_CG_NULL_WINDOW_ID: u32 = 0;
const K_CF_NUMBER_SINT32_TYPE: CFIndex = 3;
const K_CF_NUMBER_FLOAT64_TYPE: CFIndex = 6;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    safe fn CGPreflightScreenCaptureAccess() -> bool;
    safe fn CGRequestScreenCaptureAccess() -> bool;
    safe fn CGMainDisplayID() -> u32;
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    safe fn CGDisplayMirrorsDisplay(display: u32) -> u32;
    safe fn CGDisplayIsAsleep(display: u32) -> u32;
    safe fn CGDisplayBounds(display: u32) -> CGRect;
    safe fn CGDisplayIsBuiltin(display: u32) -> u32;
    safe fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeGetWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut c_void);
    safe fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
    fn CGColorSpaceCreateWithName(name: CFTypeRef) -> *mut c_void;
    fn CGColorSpaceCopyICCData(space: *mut c_void) -> CFTypeRef;
    fn CGColorSpaceRelease(space: *mut c_void);

    static kCGWindowNumber: CFTypeRef;
    static kCGWindowLayer: CFTypeRef;
    static kCGWindowOwnerPID: CFTypeRef;
    static kCGWindowAlpha: CFTypeRef;
    static kCGColorSpaceSRGB: CFTypeRef;
    static kCGColorSpaceDisplayP3: CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, the_type: CFIndex, value: *mut c_void) -> u8;
    fn CFDataGetLength(data: CFTypeRef) -> CFIndex;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
}

// `NSScreen` lives in AppKit; linking the framework makes the class available.
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

/// Whether this process may capture the screen. Never prompts.
pub(crate) fn preflight_screen_capture() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Asks for Screen Recording. Prompts at most once per TCC client.
pub(crate) fn request_screen_capture() -> bool {
    CGRequestScreenCaptureAccess()
}

/// The display that holds the menu bar.
pub(crate) fn main_display() -> u32 {
    CGMainDisplayID()
}

/// Whether the displays are asleep (the main display stands for all: they
/// sleep and wake together).
pub(crate) fn displays_asleep() -> bool {
    CGDisplayIsAsleep(CGMainDisplayID()) != 0
}

/// Live geometry of one display, straight from CoreGraphics.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayInfo {
    pub id: u32,
    /// Global frame in points, origin top-left of the main display.
    pub frame: Rect,
    /// Pixels per point of the current mode.
    pub scale: f64,
    pub builtin: bool,
}

/// Ids of the displays that can be captured: online, and not a mirror of
/// another display.
///
/// The *online* list, not the *active* one: while the displays sleep the
/// active list is empty, yet the desktop still exists and can be captured.
pub(crate) fn displays() -> Vec<u32> {
    let mut ids = [0u32; 32];
    let mut count = 0u32;
    // SAFETY: `ids` has room for the 32 entries announced as `max`, and
    // `count` is a valid out pointer; CoreGraphics writes at most `max` ids.
    let err = unsafe { CGGetOnlineDisplayList(32, ids.as_mut_ptr(), &raw mut count) };
    if err != 0 {
        return Vec::new();
    }
    ids.iter()
        .take(count as usize)
        .copied()
        .filter(|id| CGDisplayMirrorsDisplay(*id) == 0)
        .collect()
}

/// Geometry and scale of a display, `None` if it is not in [`displays`].
pub(crate) fn display_info(id: u32) -> Option<DisplayInfo> {
    if !displays().contains(&id) {
        return None;
    }
    let b = CGDisplayBounds(id);
    let mode = CGDisplayCopyDisplayMode(id);
    let scale = if mode.is_null() {
        1.0
    } else {
        // SAFETY: `mode` is a non-null CGDisplayModeRef we own (Copy rule);
        // it is read twice and released exactly once.
        let (px, pt) = unsafe {
            let px = CGDisplayModeGetPixelWidth(mode);
            let pt = CGDisplayModeGetWidth(mode);
            CGDisplayModeRelease(mode);
            (px, pt)
        };
        if px == 0 || pt == 0 {
            1.0
        } else {
            // Display sizes are far below 2^52.
            #[allow(clippy::cast_precision_loss)]
            let scale = px as f64 / pt as f64;
            scale
        }
    };
    Some(DisplayInfo {
        id,
        frame: Rect::new(b.x, b.y, b.w, b.h),
        scale,
        builtin: CGDisplayIsBuiltin(id) != 0,
    })
}

/// One entry of the WindowServer's on-screen window list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CgWindow {
    pub id: u32,
    pub layer: i32,
    pub pid: i32,
    pub alpha: f64,
}

/// A CoreFoundation object we own, released on drop.
struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `self.0` is non-null (checked at construction) and carries
        // the one retain this wrapper owns.
        unsafe { CFRelease(self.0) }
    }
}

/// On-screen windows of every process, **front to back**, desktop elements
/// left out. Needs no permission (titles are not read here).
pub(crate) fn on_screen_windows() -> Vec<CgWindow> {
    window_list(
        K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
        K_CG_NULL_WINDOW_ID,
    )
}

/// Whether this process has any window at all, on screen or not.
pub(crate) fn own_windows_exist() -> bool {
    let pid = std::process::id().cast_signed();
    window_list(K_CG_WINDOW_LIST_OPTION_ALL, K_CG_NULL_WINDOW_ID)
        .iter()
        .any(|w| w.pid == pid)
}

/// Whether a window with this id still exists (on screen, minimised, on
/// another Space or hidden: anything but closed).
pub(crate) fn window_exists(id: u32) -> bool {
    window_list(K_CG_WINDOW_LIST_OPTION_INCLUDING_WINDOW, id)
        .iter()
        .any(|w| w.id == id)
}

fn window_list(option: u32, relative_to: u32) -> Vec<CgWindow> {
    let array = CGWindowListCopyWindowInfo(option, relative_to);
    if array.is_null() {
        return Vec::new();
    }
    let array = Owned(array);
    // SAFETY: `array.0` is a live CFArray of CFDictionary owned by `array`
    // for the whole block. Values returned by the Get functions are borrowed
    // from it and not used after it. The key statics are CFStrings exported
    // by CoreGraphics and valid for the life of the process. Each number is
    // null-checked before it is read into a correctly sized local.
    unsafe {
        let count = CFArrayGetCount(array.0);
        let mut out = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(array.0, i);
            if dict.is_null() {
                continue;
            }
            let int = |key: CFTypeRef| -> Option<i32> {
                let n = CFDictionaryGetValue(dict, key);
                let mut v = 0i32;
                let ok = !n.is_null()
                    && CFNumberGetValue(n, K_CF_NUMBER_SINT32_TYPE, (&raw mut v).cast()) != 0;
                ok.then_some(v)
            };
            let Some(id) = int(kCGWindowNumber) else {
                continue;
            };
            let alpha = {
                let n = CFDictionaryGetValue(dict, kCGWindowAlpha);
                let mut v = 1.0f64;
                if !n.is_null() {
                    CFNumberGetValue(n, K_CF_NUMBER_FLOAT64_TYPE, (&raw mut v).cast());
                }
                v
            };
            out.push(CgWindow {
                id: id.cast_unsigned(),
                layer: int(kCGWindowLayer).unwrap_or(0),
                pid: int(kCGWindowOwnerPID).unwrap_or(0),
                alpha,
            });
        }
        out
    }
}

/// `NSScreen.localizedName` for every screen, keyed by display id.
///
/// This is the only public source of a display's name. The SDK annotates
/// `NSScreen` as main-actor; this reads it from whatever thread asks, because
/// a synchronous hop to the main queue deadlocks in a process whose main
/// thread runs no run loop (the CLI). It is a read of immutable strings and
/// the caller keeps the result, so it runs once per display seen. Returns an
/// empty map if AppKit has no screens (no window server connection).
pub(crate) fn screen_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    autoreleasepool(|_| {
        let (Some(screen_cls), Some(string_cls)) =
            (AnyClass::get(c"NSScreen"), AnyClass::get(c"NSString"))
        else {
            return;
        };
        // SAFETY: every selector below exists on the receiver's class with
        // the argument and return types written here (`+[NSScreen screens]`
        // returns NSArray; `count` NSUInteger; `objectAtIndex:` an object;
        // `deviceDescription` NSDictionary; `objectForKey:` an object, here
        // the NSNumber stored under NSScreenNumber; `unsignedIntValue` u32;
        // `localizedName` NSString; `UTF8String` a NUL-terminated buffer that
        // lives as long as the string, which we hold while copying it). The
        // C string passed to `stringWithUTF8String:` is NUL-terminated.
        unsafe {
            let screens: Option<Retained<AnyObject>> = msg_send![screen_cls, screens];
            let key: Option<Retained<AnyObject>> =
                msg_send![string_cls, stringWithUTF8String: c"NSScreenNumber".as_ptr()];
            let (Some(screens), Some(key)) = (screens, key) else {
                return;
            };
            let count: usize = msg_send![&*screens, count];
            for i in 0..count {
                let screen: Option<Retained<AnyObject>> = msg_send![&*screens, objectAtIndex: i];
                let Some(screen) = screen else { continue };
                let desc: Option<Retained<AnyObject>> = msg_send![&*screen, deviceDescription];
                let Some(desc) = desc else { continue };
                let number: Option<Retained<AnyObject>> = msg_send![&*desc, objectForKey: &*key];
                let Some(number) = number else { continue };
                let id: u32 = msg_send![&*number, unsignedIntValue];
                let name: Option<Retained<AnyObject>> = msg_send![&*screen, localizedName];
                let Some(name) = name else { continue };
                let utf8: *const c_char = msg_send![&*name, UTF8String];
                if !utf8.is_null() {
                    out.insert(id, CStr::from_ptr(utf8).to_string_lossy().into_owned());
                }
            }
        }
    });
    out
}

/// Which CoreGraphics colour space to ask for.
#[derive(Clone, Copy)]
pub(crate) enum NamedSpace {
    Srgb,
    DisplayP3,
}

/// The ICC profile of a named colour space, as CoreGraphics ships it.
pub(crate) fn icc_profile(space: NamedSpace) -> Option<Vec<u8>> {
    // SAFETY: the name statics are CFStrings exported by CoreGraphics. The
    // colour space and the data are null-checked, owned by us (Create / Copy
    // rule) and released exactly once. The byte pointer is valid for
    // `CFDataGetLength` bytes while the data object is alive, and is copied
    // before the release.
    unsafe {
        let name = match space {
            NamedSpace::Srgb => kCGColorSpaceSRGB,
            NamedSpace::DisplayP3 => kCGColorSpaceDisplayP3,
        };
        let cs = CGColorSpaceCreateWithName(name);
        if cs.is_null() {
            return None;
        }
        let data = CGColorSpaceCopyICCData(cs);
        CGColorSpaceRelease(cs);
        if data.is_null() {
            return None;
        }
        let data = Owned(data);
        let len = usize::try_from(CFDataGetLength(data.0)).ok()?;
        let ptr = CFDataGetBytePtr(data.0);
        if ptr.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

/// Adds one retain to a CoreFoundation object and returns it.
///
/// # Safety
/// `ptr` must be a live, non-null CoreFoundation (or toll-free bridged)
/// object.
pub(crate) unsafe fn cf_retain(ptr: *mut c_void) -> *mut c_void {
    // SAFETY: guaranteed by the caller.
    unsafe { CFRetain(ptr.cast_const()).cast_mut() }
}
