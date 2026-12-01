//! Process-wide engine registration.

use std::sync::OnceLock;

/// Register the platform's hardware video decoders and encoders
/// (VideoToolbox) with the engine, once per process. Without it the engine
/// decodes HEVC with its own software decoder and cannot export HEVC.
///
/// Called by everything here that opens video; safe to call again. Returns
/// what the platform made available (for logs).
pub fn register() -> &'static str {
    static DONE: OnceLock<&'static str> = OnceLock::new();
    DONE.get_or_init(|| match filmcraft_platform::register() {
        filmcraft_platform::Availability::Available(name) => name,
        filmcraft_platform::Availability::Unavailable(why) => why,
    })
}
