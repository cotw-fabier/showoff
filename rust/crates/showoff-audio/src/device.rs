//! CoreAudio input devices.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use crate::AudioError;
use crate::sys::{self, AudioObjectID, AudioObjectPropertyAddress};

/// An audio input device, as the contract's `AudioDevice`.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioDevice {
    /// CoreAudio device UID. Stable across reboots and replugging for the
    /// same device; this is also ScreenCaptureKit's
    /// `microphoneCaptureDeviceID` (Finding 1).
    pub id: String,
    /// Name shown to the user.
    pub name: String,
    /// The system default input device.
    pub default: bool,
    /// Input channels over all input streams.
    pub channels: u32,
    /// Nominal sample rate in Hz (0 if unknown).
    pub sample_rate: f64,
    /// CoreAudio transport type as a four-character code (`bltn`, `usb `,
    /// `virt`, `grup` for aggregates, ...), empty if unknown.
    pub transport: String,
}

fn addr(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: sys::kAudioObjectPropertyElementMain,
    }
}

fn check(status: sys::OSStatus, what: &'static str) -> Result<(), AudioError> {
    if status == 0 {
        Ok(())
    } else {
        Err(AudioError::CoreAudio { what, status })
    }
}

fn get_u32(
    obj: AudioObjectID,
    a: AudioObjectPropertyAddress,
    what: &'static str,
) -> Result<u32, AudioError> {
    let mut v: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `v` is a u32 out buffer of `size` bytes; the address is valid
    // for the call.
    let st = unsafe {
        sys::AudioObjectGetPropertyData(
            obj,
            &a,
            0,
            ptr::null(),
            &mut size,
            (&mut v as *mut u32).cast(),
        )
    };
    check(st, what)?;
    Ok(v)
}

fn get_f64(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> Option<f64> {
    let mut v: f64 = 0.0;
    let mut size = size_of::<f64>() as u32;
    // SAFETY: `v` is an f64 out buffer of `size` bytes.
    let st = unsafe {
        sys::AudioObjectGetPropertyData(
            obj,
            &a,
            0,
            ptr::null(),
            &mut size,
            (&mut v as *mut f64).cast(),
        )
    };
    (st == 0).then_some(v)
}

fn get_string(obj: AudioObjectID, selector: u32) -> Option<String> {
    let a = addr(selector, sys::kAudioObjectPropertyScopeGlobal);
    let mut s: sys::CFStringRef = ptr::null();
    let mut size = size_of::<sys::CFStringRef>() as u32;
    // SAFETY: the property is a CFStringRef the HAL copies for us; `s` is a
    // pointer-sized out buffer.
    let st = unsafe {
        sys::AudioObjectGetPropertyData(
            obj,
            &a,
            0,
            ptr::null(),
            &mut size,
            (&mut s as *mut sys::CFStringRef).cast(),
        )
    };
    if st != 0 {
        return None;
    }
    // SAFETY: on success the HAL hands over one reference to `s`.
    unsafe { sys::take_cfstring(s) }
}

/// Number of input channels: the sum over the input-scope stream
/// configuration's buffers. 0 means the device has no input.
fn input_channels(obj: AudioObjectID) -> u32 {
    let a = addr(
        sys::kAudioDevicePropertyStreamConfiguration,
        sys::kAudioObjectPropertyScopeInput,
    );
    let mut size: u32 = 0;
    // SAFETY: `size` is a valid out pointer.
    let st = unsafe { sys::AudioObjectGetPropertyDataSize(obj, &a, 0, ptr::null(), &mut size) };
    if st != 0 || (size as usize) < 4 {
        return 0;
    }
    // An AudioBufferList: u32 count, then {u32 channels, u32 bytes, ptr}.
    // A Vec<u64> keeps it 8-byte aligned for the pointer fields.
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `buf` has at least `size` writable, aligned bytes.
    let st = unsafe {
        sys::AudioObjectGetPropertyData(
            obj,
            &a,
            0,
            ptr::null(),
            &mut size,
            buf.as_mut_ptr().cast::<c_void>(),
        )
    };
    if st != 0 {
        return 0;
    }
    let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).collect();
    let rd = |off: usize| -> Option<u32> {
        bytes
            .get(off..off + 4)
            .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    };
    let n = rd(0).unwrap_or(0) as usize;
    // Buffers start at offset 8 (u32 count + padding for the pointer), each
    // 16 bytes.
    (0..n)
        .filter_map(|i| rd(8 + i * 16))
        .fold(0u32, |acc, c| acc.saturating_add(c))
}

fn device_ids() -> Result<Vec<AudioObjectID>, AudioError> {
    let a = addr(
        sys::kAudioHardwarePropertyDevices,
        sys::kAudioObjectPropertyScopeGlobal,
    );
    let mut size: u32 = 0;
    // SAFETY: `size` is a valid out pointer.
    let st = unsafe {
        sys::AudioObjectGetPropertyDataSize(
            sys::kAudioObjectSystemObject,
            &a,
            0,
            ptr::null(),
            &mut size,
        )
    };
    check(st, "device list size")?;
    let mut ids = vec![0 as AudioObjectID; size as usize / size_of::<AudioObjectID>()];
    let mut size = (ids.len() * size_of::<AudioObjectID>()) as u32;
    // SAFETY: `ids` has `size` writable bytes.
    let st = unsafe {
        sys::AudioObjectGetPropertyData(
            sys::kAudioObjectSystemObject,
            &a,
            0,
            ptr::null(),
            &mut size,
            ids.as_mut_ptr().cast(),
        )
    };
    check(st, "device list")?;
    ids.truncate(size as usize / size_of::<AudioObjectID>());
    Ok(ids)
}

fn default_input_id() -> Option<AudioObjectID> {
    get_u32(
        sys::kAudioObjectSystemObject,
        addr(
            sys::kAudioHardwarePropertyDefaultInputDevice,
            sys::kAudioObjectPropertyScopeGlobal,
        ),
        "default input",
    )
    .ok()
    .filter(|&id| id != sys::kAudioObjectUnknown)
}

fn fourcc_string(v: u32) -> String {
    let b = v.to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        String::from_utf8_lossy(&b).into_owned()
    } else {
        String::new()
    }
}

/// Every device with at least one input channel, in CoreAudio's order.
pub fn input_devices() -> Result<Vec<AudioDevice>, AudioError> {
    let def = default_input_id();
    let mut out = Vec::new();
    for id in device_ids()? {
        let channels = input_channels(id);
        if channels == 0 {
            continue;
        }
        let Some(uid) = get_string(id, sys::kAudioDevicePropertyDeviceUID) else {
            continue;
        };
        let name = get_string(id, sys::kAudioObjectPropertyName).unwrap_or_else(|| uid.clone());
        let sample_rate = get_f64(
            id,
            addr(
                sys::kAudioDevicePropertyNominalSampleRate,
                sys::kAudioObjectPropertyScopeGlobal,
            ),
        )
        .unwrap_or(0.0);
        let transport = get_u32(
            id,
            addr(
                sys::kAudioDevicePropertyTransportType,
                sys::kAudioObjectPropertyScopeGlobal,
            ),
            "transport",
        )
        .map(fourcc_string)
        .unwrap_or_default();
        out.push(AudioDevice {
            id: uid,
            name,
            default: Some(id) == def,
            channels,
            sample_rate,
            transport,
        });
    }
    Ok(out)
}

/// The UID of the system default input device, if there is one.
pub fn default_input_device() -> Option<String> {
    default_input_id().and_then(|id| get_string(id, sys::kAudioDevicePropertyDeviceUID))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_round_trip() {
        assert_eq!(fourcc_string(u32::from_be_bytes(*b"bltn")), "bltn");
        assert_eq!(fourcc_string(u32::from_be_bytes(*b"usb ")), "usb ");
        assert_eq!(fourcc_string(0), "");
    }

    /// Runs against the real HAL; needs no permission. On a machine with no
    /// input device the list is empty, which is also fine.
    #[test]
    fn lists_without_error() -> Result<(), AudioError> {
        let devs = input_devices()?;
        assert!(devs.iter().filter(|d| d.default).count() <= 1);
        for d in &devs {
            assert!(!d.id.is_empty());
            assert!(d.channels > 0);
        }
        Ok(())
    }
}
