//! Microphone permission (TCC), through `AVCaptureDevice`.
//!
//! Grants are per bundle: a binary run from a terminal inherits the
//! terminal's grant, the signed app has its own. The app needs
//! `NSMicrophoneUsageDescription` in its Info.plist and, when sandboxed or
//! hardened, the `com.apple.security.device.audio-input` entitlement, or
//! the request crashes / is denied without a prompt.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, msg_send};

/// Permission status as the contract spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Allowed.
    Granted,
    /// Refused by the user, or restricted by policy.
    Denied,
    /// Never asked: a request will show the system prompt.
    Unknown,
}

impl Permission {
    /// `"granted"`, `"denied"` or `"unknown"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Granted => "granted",
            Permission::Denied => "denied",
            Permission::Unknown => "unknown",
        }
    }
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    /// `AVMediaType` constant (an `NSString *`).
    static AVMediaTypeAudio: &'static AnyObject;
}

fn capture_device_class() -> &'static AnyClass {
    class!(AVCaptureDevice)
}

/// `AVAuthorizationStatus` -> `Permission`.
fn map_status(raw: isize) -> Permission {
    match raw {
        3 => Permission::Granted,    // authorized
        1 | 2 => Permission::Denied, // restricted, denied
        _ => Permission::Unknown,    // notDetermined
    }
}

/// Current microphone permission. Never prompts.
pub fn mic_permission() -> Permission {
    // SAFETY: `authorizationStatusForMediaType:` is a class method taking an
    // AVMediaType and returning NSInteger; `AVMediaTypeAudio` is a valid
    // static NSString from AVFoundation.
    let raw: isize = unsafe {
        msg_send![capture_device_class(), authorizationStatusForMediaType: AVMediaTypeAudio]
    };
    map_status(raw)
}

/// Asks for microphone access and waits up to `timeout` for the answer.
///
/// If the status is already decided this returns it at once and shows
/// nothing. If it is `Unknown`, the system prompt appears (for the calling
/// bundle) and this waits for the user; on timeout it returns the status at
/// that moment (still `Unknown`), and the prompt stays up. Call it only on
/// a user action (turning the mic on), never at launch.
pub fn request_mic_permission(timeout: Duration) -> Permission {
    let now = mic_permission();
    if now != Permission::Unknown {
        return now;
    }
    let (tx, rx) = mpsc::channel::<bool>();
    let block = RcBlock::new(move |granted: Bool| {
        let _ = tx.send(granted.as_bool());
    });
    // SAFETY: `requestAccessForMediaType:completionHandler:` takes an
    // AVMediaType and a `void (^)(BOOL)` block; AVFoundation copies the
    // block, so dropping our reference after the call is fine.
    let _: () = unsafe {
        msg_send![
            capture_device_class(),
            requestAccessForMediaType: AVMediaTypeAudio,
            completionHandler: &*block
        ]
    };
    match rx.recv_timeout(timeout) {
        Ok(true) => Permission::Granted,
        Ok(false) => Permission::Denied,
        Err(_) => mic_permission(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_mapping() {
        assert_eq!(map_status(0), Permission::Unknown);
        assert_eq!(map_status(1), Permission::Denied);
        assert_eq!(map_status(2), Permission::Denied);
        assert_eq!(map_status(3), Permission::Granted);
        assert_eq!(Permission::Granted.as_str(), "granted");
    }

    /// Reads the status only; never prompts.
    #[test]
    fn status_reads() {
        let p = mic_permission();
        assert!(matches!(
            p,
            Permission::Granted | Permission::Denied | Permission::Unknown
        ));
    }
}
