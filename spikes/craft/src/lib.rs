//! Shared helpers for the FilmCraft embedding spike.
use std::sync::Arc;
use std::time::Instant;

pub use filmcraft_engine::Session;
use filmcraft_project::ItemId;
use filmcraft_render::plan::{FramePlan, plan_frame};
use filmcraft_render::{RenderOptions, SourceProvider};
use filmcraft_time::{TICKS_PER_SECOND, Tick};
use serde_json::{Value, json};

pub fn media(name: &str) -> String {
    format!("{}/out/media/{name}", env!("CARGO_MANIFEST_DIR"))
}
pub fn out(name: &str) -> String {
    format!("{}/out/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// A headless session with the VideoToolbox decoders/encoders registered.
pub fn session() -> Session {
    let hw = filmcraft_platform::register();
    eprintln!("[spike] filmcraft_platform::register() -> {hw:?}");
    Session::default()
}

/// `Session::execute`, panicking with the command id on failure.
pub fn exec(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, p.clone()) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p} failed: {e}"),
    }
}

pub fn secs(t: f64) -> Tick {
    Tick((t * TICKS_PER_SECOND as f64).round() as i64)
}

pub struct Basic {
    pub seq: ItemId,
    pub still_item: u64,
    pub video_item: u64,
    pub still_clip: u64,
    pub video_clip: u64,
}

/// Import a still and a video, make a `w`x`h` sequence, still on V1 and the video above it on V2.
pub fn build_basic(s: &mut Session, w: u32, h: u32, fps: f64, still: &str, video: &str, dur_s: f64) -> Basic {
    let r = exec(s, "file.import", json!({"paths": [still, video]}));
    let items: Vec<u64> = r["items"].as_array().expect("items").iter().map(|v| v.as_u64().unwrap()).collect();
    let r = exec(s, "file.newSequence", json!({"name": "spike", "width": w, "height": h, "fps": fps, "video": 3, "audio": 1}));
    let seq = ItemId(r["sequence"].as_u64().expect("sequence id"));
    let r1 = exec(s, "timeline.place", json!({"item": items[0], "track": "V1", "seconds": 0.0, "duration": {"seconds": dur_s}, "audio": false}));
    let r2 = exec(s, "timeline.place", json!({"item": items[1], "track": "V2", "seconds": 0.0, "audio": false}));
    let clip = |r: &Value| -> u64 {
        r.get("clips").and_then(|c| c.as_array()).and_then(|a| a.first()).and_then(|c| c.get("id").and_then(Value::as_u64).or(c.as_u64())).or(r.get("clip").and_then(Value::as_u64)).unwrap_or_else(|| panic!("no clip id in {r}"))
    };
    Basic { seq, still_item: items[0], video_item: items[1], still_clip: clip(&r1), video_clip: clip(&r2) }
}

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// Our own wgpu device (Metal): the compositor is built on a device the host owns.
pub fn gpu() -> Gpu {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    let adapter = filmcraft_gpu::adapter::pick(&adapters, None, wgpu::PowerPreference::HighPerformance).expect("adapter");
    let info = adapter.get_info();
    eprintln!("[spike] wgpu adapter: {} ({:?}, {:?})", info.name, info.backend, info.device_type);
    let desc = wgpu::DeviceDescriptor { required_features: filmcraft_gpu::optional_features(&adapter), ..Default::default() };
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).expect("device");
    Gpu { instance, adapter, device, queue }
}

pub fn plan_kind(p: &FramePlan) -> String {
    match p {
        FramePlan::Layers { width, height, layers } => format!("Layers {width}x{height} ({} gpu layers)", layers.len()),
        FramePlan::Composite { width, height, steps } => format!("Composite {width}x{height} ({} steps)", steps.len()),
        FramePlan::Image(i) => format!("Image {}x{} (CPU fallback)", i.w, i.h),
    }
}

pub fn plan(s: &Session, seq: ItemId, t: Tick, comp: &filmcraft_gpu::GpuCompositor, sources: &dyn SourceProvider) -> FramePlan {
    plan_frame(&s.project, seq, t, RenderOptions::default(), comp.caps(), sources)
}

/// Block until the GPU has finished everything submitted so far (honest per-frame timing).
pub fn gpu_finish(g: &Gpu) {
    let (tx, rx) = std::sync::mpsc::channel();
    g.queue.on_submitted_work_done(move || {
        let _ = tx.send(());
    });
    let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
    let _ = rx.recv();
}

pub fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

pub fn stats(label: &str, v: &mut Vec<f64>) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    let mean = v.iter().sum::<f64>() / n as f64;
    println!("{label}: n={n} mean={mean:.2} ms  p50={:.2}  p95={:.2}  min={:.2}  max={:.2}", v[n / 2], v[(n * 95 / 100).min(n - 1)], v[0], v[n - 1]);
}

pub fn save_png(path: &str, w: u32, h: u32, rgba: &[u8]) {
    image::save_buffer(path, rgba, w, h, image::ColorType::Rgba8).expect("png");
}

pub fn arc_provider(s: &Session) -> filmcraft_engine::media_pool::PoolProvider {
    s.media.provider(Arc::clone(&s.project), Arc::clone(&s.services))
}
pub mod iosurface;
pub mod ffi;
pub mod player;
