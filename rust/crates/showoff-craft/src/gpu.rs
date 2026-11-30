//! The wgpu device the preview composites on.
//!
//! `showoff-craft` owns the device (spec 5.5): the engine's compositor is
//! built on it, and so are the IOSurface-backed textures the preview hands
//! to Flutter.

use std::sync::{Arc, Mutex, MutexGuard, Weak};

use crate::error::CraftError;

/// A Metal device and its queue.
pub struct Gpu {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    name: String,
    /// Held while anything composites on the device. See [`Gpu::exclusive`].
    busy: Mutex<()>,
}

static SHARED: Mutex<Weak<Gpu>> = Mutex::new(Weak::new());

impl Gpu {
    /// Create a device on the best adapter. Blocks for the few milliseconds
    /// the driver takes.
    pub fn new() -> Result<Self, CraftError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        let adapter =
            filmcraft_gpu::adapter::pick(&adapters, None, wgpu::PowerPreference::HighPerformance)
                .map_err(|e| CraftError::Gpu(format!("no usable adapter: {e}")))?;
        let info = adapter.get_info();
        if info.backend != wgpu::Backend::Metal {
            return Err(CraftError::Gpu(format!(
                "adapter `{}` is not a Metal device",
                info.name
            )));
        }
        let limits = wgpu::Limits {
            max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
            ..Default::default()
        };
        let desc = wgpu::DeviceDescriptor {
            label: Some("showoff-craft"),
            required_features: filmcraft_gpu::optional_features(&adapter),
            required_limits: limits,
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&desc))
            .map_err(|e| CraftError::Gpu(e.to_string()))?;
        Ok(Self {
            device,
            queue,
            name: info.name,
            busy: Mutex::new(()),
        })
    }

    /// The device shared by every preview in the process, created on first
    /// use. It lives as long as something holds the returned `Arc`: when the
    /// last preview closes, the device and everything on it are released,
    /// and the next call makes a new one. Hold the `Arc` to keep it warm.
    pub fn shared() -> Result<Arc<Gpu>, CraftError> {
        let mut slot = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(gpu) = slot.upgrade() {
            return Ok(gpu);
        }
        let gpu = Arc::new(Gpu::new()?);
        *slot = Arc::downgrade(&gpu);
        Ok(gpu)
    }

    /// The adapter's name, for logs.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Largest texture side the device takes; a still wider or taller than
    /// this cannot be previewed.
    pub fn max_texture_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    /// Take the device for one piece of GPU work.
    ///
    /// The engine's compositor brackets its work in wgpu error scopes, and
    /// those are a per-device stack: two threads compositing on one device
    /// at once pop each other's scopes and wgpu panics ("Mismatched
    /// pop_error_scope call"). Every preview therefore holds this lock
    /// while it uses the compositor, so previews on different threads may
    /// share the device.
    pub(crate) fn exclusive(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Block until the GPU has finished everything submitted so far.
    ///
    /// The preview's consumer is another GPU client (Flutter's compositor on
    /// its own Metal device), so a surface is handed over only once its
    /// pixels are really there. M0 measured 115 of 120 frames incomplete
    /// without this wait.
    pub(crate) fn wait(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.queue.on_submitted_work_done(move || {
            let _ = tx.send(());
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let _ = rx.recv();
    }
}
