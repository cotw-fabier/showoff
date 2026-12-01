//! A watch on the input device list and the default input device.

use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::AudioError;
use crate::device::{AudioDevice, default_input_device, input_devices};
use crate::sys::{self, AudioObjectID, AudioObjectPropertyAddress};

/// What changed, with the full new list (what `audio.devices` sends).
#[derive(Clone, Debug, PartialEq)]
pub struct DevicesChanged {
    /// Every input device now present.
    pub inputs: Vec<AudioDevice>,
    /// UID of the default input now, if any.
    pub default: Option<String>,
    /// The default input device is a different one than before. A recorder
    /// following the default re-targets the mic when this is set.
    pub default_changed: bool,
}

type Callback = Box<dyn Fn(&DevicesChanged) + Send + Sync>;

struct Inner {
    active: AtomicBool,
    cb: Mutex<Option<Callback>>,
    last: Mutex<(Vec<AudioDevice>, Option<String>)>,
}

/// Registered listeners. Dropping it stops the callbacks.
pub struct Watch {
    inner: &'static Inner,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("active", &self.inner.active.load(Ordering::Relaxed))
            .finish()
    }
}

const SELECTORS: [u32; 2] = [
    sys::kAudioHardwarePropertyDevices,
    sys::kAudioHardwarePropertyDefaultInputDevice,
];

fn addr(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: sys::kAudioObjectPropertyScopeGlobal,
        mElement: sys::kAudioObjectPropertyElementMain,
    }
}

/// Tells the HAL to deliver property notifications on its own thread rather
/// than on the main run loop, so a watch works in a process whose main
/// thread does not run CoreAudio's run loop (the CLI, tests) and does not
/// depend on the app's main thread being free. Process-wide, once.
pub(crate) fn hal_own_thread() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let a = addr(sys::kAudioHardwarePropertyRunLoop);
        let null: *const c_void = ptr::null();
        // SAFETY: the property takes a CFRunLoopRef; NULL is documented to
        // mean "use the HAL's own thread". `null` lives across the call.
        let _ = unsafe {
            sys::AudioObjectSetPropertyData(
                sys::kAudioObjectSystemObject,
                &a,
                0,
                ptr::null(),
                size_of::<*const c_void>() as u32,
                (&null as *const *const c_void).cast(),
            )
        };
    });
}

unsafe extern "C-unwind" fn listener(
    _obj: AudioObjectID,
    _n: u32,
    _addrs: *const AudioObjectPropertyAddress,
    data: *mut c_void,
) -> sys::OSStatus {
    // SAFETY: `data` is the `&'static Inner` registered in `watch_devices`;
    // it is never freed.
    let inner: &Inner = unsafe { &*(data as *const Inner) };
    let _ = catch_unwind(AssertUnwindSafe(|| notify(inner)));
    0
}

fn notify(inner: &Inner) {
    if !inner.active.load(Ordering::Acquire) {
        return;
    }
    let Ok(inputs) = input_devices() else {
        return;
    };
    let default = default_input_device();
    let change = {
        let mut last = inner.last.lock();
        if last.0 == inputs && last.1 == default {
            return;
        }
        let default_changed = last.1 != default;
        *last = (inputs.clone(), default.clone());
        DevicesChanged {
            inputs,
            default,
            default_changed,
        }
    };
    if let Some(cb) = inner.cb.lock().as_ref() {
        cb(&change);
    }
}

/// Calls `cb` on a CoreAudio thread whenever an input device is added or
/// removed or the default input changes. Duplicate notifications (the HAL
/// sends several per plug) are folded: `cb` runs only when the list or the
/// default actually differ from what it last reported.
pub fn watch_devices(
    cb: impl Fn(&DevicesChanged) + Send + Sync + 'static,
) -> Result<Watch, AudioError> {
    hal_own_thread();
    let initial = (input_devices()?, default_input_device());
    // Leaked on purpose: the HAL may still be inside `listener` with this
    // pointer while `Drop` removes the registration, and it gives no way to
    // wait for that. Drop clears the callback (freeing what it captured);
    // only this small shell stays.
    let inner: &'static Inner = Box::leak(Box::new(Inner {
        active: AtomicBool::new(true),
        cb: Mutex::new(Some(Box::new(cb))),
        last: Mutex::new(initial),
    }));
    let data = inner as *const Inner as *mut c_void;
    for (i, sel) in SELECTORS.iter().enumerate() {
        let a = addr(*sel);
        // SAFETY: `listener` matches the proc signature; `data` stays valid
        // forever (leaked above).
        let st = unsafe {
            sys::AudioObjectAddPropertyListener(sys::kAudioObjectSystemObject, &a, listener, data)
        };
        if st != 0 {
            for sel in &SELECTORS[..i] {
                let a = addr(*sel);
                // SAFETY: removes the registration made just above.
                unsafe {
                    sys::AudioObjectRemovePropertyListener(
                        sys::kAudioObjectSystemObject,
                        &a,
                        listener,
                        data,
                    )
                };
            }
            inner.active.store(false, Ordering::Release);
            *inner.cb.lock() = None;
            return Err(AudioError::CoreAudio {
                what: "add property listener",
                status: st,
            });
        }
    }
    Ok(Watch { inner })
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.inner.active.store(false, Ordering::Release);
        let data = self.inner as *const Inner as *mut c_void;
        for sel in SELECTORS {
            let a = addr(sel);
            // SAFETY: removes the registrations made in `watch_devices`
            // with the same proc and client data.
            unsafe {
                sys::AudioObjectRemovePropertyListener(
                    sys::kAudioObjectSystemObject,
                    &a,
                    listener,
                    data,
                )
            };
        }
        *self.inner.cb.lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_starts_and_stops() -> Result<(), AudioError> {
        let w = watch_devices(|_| {})?;
        drop(w);
        Ok(())
    }
}
