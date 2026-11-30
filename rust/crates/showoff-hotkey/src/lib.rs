//! Global shortcut registration (spec section 5.7).
//!
//! On macOS this is Carbon `RegisterEventHotKey` through the `global-hotkey`
//! crate. It needs no permission. The manager must be created, used and
//! dropped on the platform main thread, and the press callback arrives there
//! too, so every operation hops to the main dispatch queue. The host process
//! must be running a main run loop (the Flutter runner does; `showoff-cli`
//! does not, and reports `Unsupported`-style timeouts instead of hanging).

use showoff_types::{CoreError, HotkeyBinding};

/// Called on the platform main thread for every press, with the binding id.
/// Keep it short: hand off to a channel.
pub type PressHandler = Box<dyn Fn(&str) + Send + Sync + 'static>;

/// Install the press handler. Call once, before the first [`register`].
/// A second call replaces the handler.
pub fn set_press_handler(handler: PressHandler) {
    imp::set_press_handler(handler);
}

/// Register a global shortcut.
///
/// Fails with `InvalidArgument` if the accelerator does not parse,
/// `AlreadyExists` if the id is in use, and `Platform` if the system refuses
/// the combination (another app in this session holds it through the same
/// API, for instance).
pub async fn register(binding: HotkeyBinding) -> Result<(), CoreError> {
    imp::register(binding).await
}

/// Remove a shortcut registered with [`register`]. `NotFound` if the id is
/// not registered.
pub async fn unregister(id: String) -> Result<(), CoreError> {
    imp::unregister(id).await
}

/// Check that `accelerator` is a key combination [`register`] would accept,
/// without registering anything. `InvalidArgument` if it is not.
pub fn validate_accelerator(accelerator: &str) -> Result<(), CoreError> {
    imp::validate(accelerator)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::str::FromStr;
    use std::sync::OnceLock;
    use std::time::Duration;

    use dispatch2::DispatchQueue;
    use global_hotkey::hotkey::HotKey;
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use parking_lot::RwLock;
    use showoff_types::{CoreError, ErrorCode, HotkeyBinding};
    use tokio::sync::oneshot;

    use super::PressHandler;

    /// How long to wait for the main queue before deciding nothing drains it.
    const MAIN_QUEUE_TIMEOUT: Duration = Duration::from_secs(2);

    static HANDLER: OnceLock<RwLock<Option<PressHandler>>> = OnceLock::new();
    /// Carbon hotkey id to binding id. Read on the main thread by the press
    /// callback, written on the main thread by register and unregister.
    static IDS: OnceLock<RwLock<HashMap<u32, String>>> = OnceLock::new();

    fn handler() -> &'static RwLock<Option<PressHandler>> {
        HANDLER.get_or_init(|| RwLock::new(None))
    }

    fn ids() -> &'static RwLock<HashMap<u32, String>> {
        IDS.get_or_init(|| RwLock::new(HashMap::new()))
    }

    struct MainState {
        manager: GlobalHotKeyManager,
        by_binding: HashMap<String, HotKey>,
    }

    thread_local! {
        /// Lives on the main thread only; `GlobalHotKeyManager` is not `Send`.
        static MAIN: RefCell<Option<MainState>> = const { RefCell::new(None) };
    }

    pub(super) fn set_press_handler(new: PressHandler) {
        *handler().write() = Some(new);
    }

    fn on_event(event: GlobalHotKeyEvent) {
        if event.state != HotKeyState::Pressed {
            return;
        }
        let Some(binding) = ids().read().get(&event.id).cloned() else {
            return;
        };
        if let Some(handler) = handler().read().as_ref() {
            handler(&binding);
        }
    }

    /// Run `work` on the main thread with the lazily created manager.
    async fn on_main<T, F>(work: F) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut MainState) -> Result<T, CoreError> + Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        DispatchQueue::main().exec_async(move || {
            let result = MAIN.with(|cell| {
                let mut slot = cell.borrow_mut();
                if slot.is_none() {
                    let manager = GlobalHotKeyManager::new().map_err(|e| {
                        CoreError::new(ErrorCode::Platform, format!("hotkey manager: {e}"))
                    })?;
                    GlobalHotKeyEvent::set_event_handler(Some(on_event));
                    *slot = Some(MainState {
                        manager,
                        by_binding: HashMap::new(),
                    });
                }
                match slot.as_mut() {
                    Some(state) => work(state),
                    None => Err(CoreError::new(ErrorCode::Internal, "hotkey state missing")),
                }
            });
            // The caller may have timed out and gone; that is not an error here.
            let _ = tx.send(result);
        });
        match tokio::time::timeout(MAIN_QUEUE_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CoreError::new(
                ErrorCode::Internal,
                "main-thread hotkey task dropped",
            )),
            Err(_) => Err(CoreError::new(
                ErrorCode::Unsupported,
                "the main dispatch queue is not being drained; global shortcuts need a host \
                 process with a main run loop",
            )),
        }
    }

    fn parse(accelerator: &str) -> Result<HotKey, CoreError> {
        HotKey::from_str(accelerator).map_err(|e| {
            CoreError::new(
                ErrorCode::InvalidArgument,
                format!("accelerator {accelerator:?}: {e}"),
            )
        })
    }

    pub(super) fn validate(accelerator: &str) -> Result<(), CoreError> {
        parse(accelerator).map(|_| ())
    }

    pub(super) async fn register(binding: HotkeyBinding) -> Result<(), CoreError> {
        let hotkey = parse(&binding.accelerator)?;
        on_main(move |state| {
            if state.by_binding.contains_key(&binding.id) {
                return Err(CoreError::new(
                    ErrorCode::AlreadyExists,
                    format!("shortcut id {:?} is already registered", binding.id),
                ));
            }
            state.manager.register(hotkey).map_err(|e| {
                CoreError::new(
                    ErrorCode::Platform,
                    format!("register {:?}: {e}", binding.accelerator),
                )
            })?;
            ids().write().insert(hotkey.id(), binding.id.clone());
            state.by_binding.insert(binding.id, hotkey);
            Ok(())
        })
        .await
    }

    pub(super) async fn unregister(id: String) -> Result<(), CoreError> {
        on_main(move |state| {
            let Some(hotkey) = state.by_binding.remove(&id) else {
                return Err(CoreError::new(
                    ErrorCode::NotFound,
                    format!("shortcut id {id:?} is not registered"),
                ));
            };
            ids().write().remove(&hotkey.id());
            state
                .manager
                .unregister(hotkey)
                .map_err(|e| CoreError::new(ErrorCode::Platform, format!("unregister {id:?}: {e}")))
        })
        .await
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use showoff_types::{CoreError, ErrorCode, HotkeyBinding};

    use super::PressHandler;

    pub(super) fn set_press_handler(_handler: PressHandler) {}

    pub(super) fn validate(accelerator: &str) -> Result<(), CoreError> {
        if accelerator.trim().is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "accelerator is empty",
            ));
        }
        Ok(())
    }

    fn unsupported() -> CoreError {
        CoreError::new(
            ErrorCode::Unsupported,
            "global shortcuts are macOS-only until M7",
        )
    }

    pub(super) async fn register(_binding: HotkeyBinding) -> Result<(), CoreError> {
        Err(unsupported())
    }

    pub(super) async fn unregister(_id: String) -> Result<(), CoreError> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use showoff_types::ErrorCode;

    #[test]
    fn accelerators_are_validated_without_registering() {
        assert!(validate_accelerator("cmd+shift+2").is_ok());
        #[cfg(target_os = "macos")]
        for bad in ["not a key", "cmd+", "", "cmd+shift+2+3"] {
            let err = validate_accelerator(bad).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn a_bad_accelerator_is_rejected_before_touching_the_system() {
        let err = register(HotkeyBinding {
            id: "x".into(),
            accelerator: "not a key".into(),
        })
        .await
        .unwrap_err();
        #[cfg(target_os = "macos")]
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(err.code, ErrorCode::Unsupported);
    }
}
