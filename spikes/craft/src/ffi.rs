//! C-ABI-shaped sketch of the preview path, for the integrator (`-6`) to wire to a Flutter
//! external texture. Not the final ABI (the real one is non-blocking and goes through
//! `showoff-ffi`); it shows what crosses: an IOSurface per rendered frame, never bytes.
//!
//! ```c
//! typedef struct SoCraftPreview SoCraftPreview;
//! SoCraftPreview *so_craft_preview_demo(uint32_t w, uint32_t h, const char *still, const char *video);
//! // Render the sequence at `ticks` (254016000000 per second); returns IOSurfaceGetID, 0 on failure.
//! uint32_t so_craft_preview_render(SoCraftPreview *, int64_t ticks);
//! // The IOSurfaceRef of the frame last returned (+0, owned by the preview; CFRetain to keep).
//! // Swift: CVPixelBufferCreateWithIOSurface(nil, surface, nil, &pb) -> FlutterTexture.copyPixelBuffer.
//! void *so_craft_preview_surface(SoCraftPreview *);
//! void so_craft_preview_free(SoCraftPreview *);
//! ```
use crate::iosurface::{Blit, SurfaceTarget};
use crate::{Gpu, Session, arc_provider, build_basic, gpu, gpu_finish, plan, session};
use filmcraft_gpu::{GpuCompositor, prepare_with};
use filmcraft_project::ItemId;
use filmcraft_time::Tick;
use std::ffi::{CStr, c_char, c_void};

/// Three surfaces in rotation: the one Flutter is showing is never the one being drawn.
const POOL: usize = 3;

pub struct SoCraftPreview {
    pub g: Gpu,
    pub s: Session,
    pub seq: ItemId,
    pub comp: GpuCompositor,
    blit: Blit,
    targets: Vec<SurfaceTarget>,
    next: usize,
    last: usize,
}

impl SoCraftPreview {
    pub fn new(s: Session, seq: ItemId, w: u32, h: u32) -> Self {
        let g = gpu();
        let comp = GpuCompositor::new(&g.device, &g.queue);
        let blit = Blit::new(&g.device);
        let targets = (0..POOL).map(|_| SurfaceTarget::new(&g.device, w, h)).collect();
        Self { g, s, seq, comp, blit, targets, next: 0, last: 0 }
    }

    /// Composite the frame at `t` into the next IOSurface; returns it once the GPU has finished.
    pub fn render(&mut self, t: Tick) -> &SurfaceTarget {
        self.render_with(t, true)
    }

    /// As `render`; `wait_gpu = false` returns as soon as the work is submitted (spike 1 end to
    /// end uses it to measure whether the wait is needed).
    pub fn render_with(&mut self, t: Tick, wait_gpu: bool) -> &SurfaceTarget {
        let prov = arc_provider(&self.s);
        let p = plan(&self.s, self.seq, t, &self.comp, &prov);
        let prep = prepare_with(&p, self.comp.uploads_raw_16bit());
        let (view, _) = self.comp.composite_prepared(&p, Some(&prep));
        let i = self.next;
        self.next = (i + 1) % POOL;
        self.last = i;
        self.blit.run(&self.g.device, &self.g.queue, &view, &self.targets[i].view);
        // the consumer is another GPU client (Flutter's compositor): hand over only finished frames
        if wait_gpu {
            gpu_finish(&self.g);
        }
        &self.targets[i]
    }

    pub fn last(&self) -> &SurfaceTarget {
        &self.targets[self.last]
    }
}

/// # Safety
/// `still` and `video` are NUL-terminated UTF-8 paths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_preview_demo(w: u32, h: u32, still: *const c_char, video: *const c_char) -> *mut SoCraftPreview {
    let r = std::panic::catch_unwind(|| {
        // SAFETY: the caller's contract.
        let (still, video) = unsafe { (CStr::from_ptr(still).to_string_lossy().into_owned(), CStr::from_ptr(video).to_string_lossy().into_owned()) };
        let mut s = session();
        let b = build_basic(&mut s, w, h, 60.0, &still, &video, 5.0);
        Box::into_raw(Box::new(SoCraftPreview::new(s, b.seq, w, h)))
    });
    r.unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `p` came from `so_craft_preview_demo` and is used from one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_preview_render(p: *mut SoCraftPreview, ticks: i64) -> u32 {
    // SAFETY: the caller's contract.
    let Some(p) = (unsafe { p.as_mut() }) else { return 0 };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.render(Tick(ticks)).id())).unwrap_or(0)
}

/// # Safety
/// As `so_craft_preview_render`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_preview_surface(p: *mut SoCraftPreview) -> *mut c_void {
    // SAFETY: the caller's contract.
    match unsafe { p.as_ref() } {
        Some(p) => (&*p.last().surface as *const objc2_io_surface::IOSurfaceRef).cast_mut().cast(),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `p` came from `so_craft_preview_demo` and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_craft_preview_free(p: *mut SoCraftPreview) {
    if !p.is_null() {
        // SAFETY: the caller's contract.
        drop(unsafe { Box::from_raw(p) });
    }
}
