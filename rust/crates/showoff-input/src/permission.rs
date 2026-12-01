//! Input Monitoring: what clicks, scrolls and keys need. Cursor position
//! and image need nothing.

use crate::sys;

/// Whether this process may listen to input events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Granted.
    Granted,
    /// Refused in System Settings.
    Denied,
    /// Never asked for (or not determinable).
    Unknown,
}

impl Permission {
    /// The contract's name: `granted`, `denied` or `unknown`.
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Granted => "granted",
            Permission::Denied => "denied",
            Permission::Unknown => "unknown",
        }
    }
}

/// The Input Monitoring status, without prompting.
///
/// `IOHIDCheckAccess` tells the three states apart;
/// `CGPreflightListenEventAccess` only says yes or no and is consulted as a
/// cross-check (a yes from it is a grant).
pub fn permission_status() -> Permission {
    // SAFETY: plain C calls with no arguments that point anywhere.
    let (access, preflight) = unsafe {
        (
            sys::IOHIDCheckAccess(sys::kIOHIDRequestTypeListenEvent),
            sys::CGPreflightListenEventAccess(),
        )
    };
    if preflight || access == sys::kIOHIDAccessTypeGranted {
        Permission::Granted
    } else if access == sys::kIOHIDAccessTypeDenied {
        Permission::Denied
    } else {
        Permission::Unknown
    }
}

/// Asks for Input Monitoring (`CGRequestListenEventAccess`) and returns the
/// status afterwards. The first call for a bundle shows the system prompt;
/// later calls do not. The grant usually takes effect only after the app is
/// relaunched. Call only from a user action.
pub fn request_permission() -> Permission {
    // SAFETY: plain C call, no arguments.
    let granted = unsafe { sys::CGRequestListenEventAccess() };
    if granted {
        Permission::Granted
    } else {
        permission_status()
    }
}
