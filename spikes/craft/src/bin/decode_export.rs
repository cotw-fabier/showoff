//! Q5 + Q6: fragmented hardware HEVC import/decode (complete and truncated mid-fragment), and
//! export through the engine's exporter with and without hardware encode.
use craft_spike::*;
use filmcraft_media::FrameRequest;
use filmcraft_project::ItemId;
use filmcraft_time::{TICKS_PER_SECOND, Tick};
use serde_json::json;
use std::time::Instant;

fn pixel_kind(f: &filmcraft_frame::VideoFrame) -> &'static str {
    match &f.data {
        filmcraft_frame::PixelData::Rgba8(_) => "Rgba8 (CPU memory)",
        filmcraft_frame::PixelData::RgbaF32(_) => "RgbaF32 (CPU memory)",
        filmcraft_frame::PixelData::Yuv8 { .. } => "Yuv8 planar (CPU memory)",
        filmcraft_frame::PixelData::Yuv16 { .. } => "Yuv16 planar (CPU memory)",
    }
}

fn hw(s: &mut Session) -> serde_json::Value {
    exec(s, "perf.stats", json!({}))["decode"]["hardware"].clone()
}

/// Import `file`, decode every frame in order; returns (frames decoded ok, fps).
fn decode_all(file: &str, hardware: bool) -> (usize, f64) {
    println!("\n--- {file} (hardware decoding {}) ---", if hardware { "auto" } else { "off" });
    let mut s = session();
    // process-global switch (what Settings > Playback > Hardware decoding drives)
    filmcraft_codecs::hw::set_hardware_decoding(hardware);
    let t = Instant::now();
    let r = match s.execute("file.import", json!({"paths": [media(file)]})) {
        Ok(r) => r,
        Err(e) => {
            println!("file.import FAILED: {e}");
            return (0, 0.0);
        }
    };
    let Some(id) = r["items"].get(0).and_then(|v| v.as_u64()) else {
        println!("file.import returned no item: {r}");
        return (0, 0.0);
    };
    let item = ItemId(id);
    let info = s.project.item(item).unwrap().as_media().unwrap().info.clone();
    let v = info.video.as_ref().expect("video stream");
    let dur_s = info.duration.0 as f64 / TICKS_PER_SECOND as f64;
    println!("file.import ok in {:.1} ms: {}x{} codec={:?} rate={:?} duration={dur_s:.3} s", ms(t), v.width, v.height, v.codec, v.frame_rate);
    let frames = (dur_s * 60.0).round() as usize;
    let src = s.source(item).expect("source");
    let t = Instant::now();
    let (mut ok, mut first_err, mut kind) = (0, None, "");
    for i in 0..frames {
        match src.video_frame(FrameRequest::full(Tick(i as i64 * TICKS_PER_SECOND / 60))) {
            Ok(f) => {
                ok += 1;
                kind = pixel_kind(&f);
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some((i, e.to_string()));
                }
            }
        }
    }
    let el = t.elapsed().as_secs_f64();
    let fps = ok as f64 / el;
    println!("sequential decode: {ok}/{frames} frames in {:.1} ms = {fps:.1} fps; frame data = {kind}; first error = {first_err:?}", el * 1000.0);
    println!("decode hardware stats: {}", hw(&mut s));
    // random access: seek into the middle of GOPs
    let mut seeks = vec![];
    for k in [137usize, 22, 171, 95, 3, 160, 61, 118] {
        if k < frames {
            let t = Instant::now();
            let _ = src.video_frame(FrameRequest::full(Tick(k as i64 * TICKS_PER_SECOND / 60)));
            seeks.push(ms(t));
        }
    }
    if !seeks.is_empty() {
        stats("random single-frame fetch (seek: decode from the GOP start, 60-frame GOPs)", &mut seeks);
    }
    (ok, fps)
}

fn export(format: &str, hw_enc: &str, gpu: &str, w: u32, h: u32, video: &str, secs_len: f64) {
    let mut s = session();
    let b = build_basic(&mut s, w, h, 60.0, &media("still_4k.png"), &media(video), secs_len);
    exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "motion", "param": "scale", "value": 80.0}));
    exec(&mut s, "graphics.newText", json!({"text": "ShowOff export", "position": [80, 160], "size": 96, "seconds": secs_len, "time": 0}));
    let name = format!("media/export_{format}_{hw_enc}_gpu{gpu}_{h}p.mp4");
    filmcraft_gpu::export_renderer::timing::reset();
    let _ = std::fs::remove_file(out(&name));
    let t = Instant::now();
    let r = s.execute("file.exportMedia", json!({"path": out(&name), "format": format, "hardwareEncoding": hw_enc, "gpuRendering": gpu, "bitrateKbps": 20000, "audio": false, "wait": true}));
    let el = t.elapsed().as_secs_f64();
    match r {
        Ok(r) => {
            let frames = (secs_len * 60.0).round();
            let size = std::fs::metadata(out(&name)).map(|m| m.len()).unwrap_or(0);
            println!("export {format} {w}x{h} hardwareEncoding={hw_enc} gpuRendering={gpu}: {:.2} s for {frames} frames = {:.1} fps ({:.2}x realtime), {size} bytes", el, frames / el, secs_len / el);
            println!("  result: {}", serde_json::to_string(&r).unwrap().chars().take(900).collect::<String>());
            let gt = filmcraft_gpu::export_renderer::timing::get();
            println!("  frames composited by the GPU export renderer: {} (submit {:?}, map_wait {:?}, convert {:?})", gt.frames, gt.submit, gt.map_wait, gt.convert);
        }
        Err(e) => println!("export {format} {w}x{h} hardwareEncoding={hw_enc} FAILED after {el:.2} s: {e}"),
    }
}

fn main() {
    // the CLI's wiring: exports composite on the GPU when a frame renderer is registered
    struct R(filmcraft_gpu::ExportRenderer);
    impl filmcraft_export::FrameRenderer for R {
        fn render(&mut self, p: &filmcraft_project::Project, seq: ItemId, t: Tick, o: filmcraft_render::RenderOptions, src: &dyn filmcraft_render::SourceProvider) -> Option<filmcraft_render::Image> {
            self.0.render(p, seq, t, o, src)
        }
        fn caps(&self) -> filmcraft_render::plan::DeviceCaps {
            self.0.caps()
        }
        fn render_rgba8(&mut self, p: &filmcraft_project::Project, seq: ItemId, t: Tick, o: filmcraft_render::RenderOptions, src: &dyn filmcraft_render::SourceProvider) -> Option<(usize, usize, Vec<u8>)> {
            self.0.render_rgba8(p, seq, t, o, src)
        }
    }
    filmcraft_export::register_frame_renderer(|| filmcraft_gpu::ExportRenderer::new().map(|r| Box::new(R(r)) as Box<dyn filmcraft_export::FrameRenderer>));

    let what = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    if what == "all" || what == "decode" {
        decode_all("frag_hevc_4k60.mp4", true);
        decode_all("frag_hevc_4k60.mp4", false);
        decode_all("frag_hevc_1080p60.mp4", true);
        decode_all("frag_hevc_4k60_truncated.mp4", true);
    }
    filmcraft_codecs::hw::set_hardware_decoding(true);
    if what == "all" || what == "export" {
        println!("\n--- export ---");
        export("hevc", "auto", "auto", 1920, 1080, "frag_hevc_1080p60.mp4", 5.0);
        export("hevc", "auto", "off", 1920, 1080, "frag_hevc_1080p60.mp4", 5.0);
        export("h264", "auto", "auto", 1920, 1080, "frag_hevc_1080p60.mp4", 5.0);
        export("h264", "off", "auto", 1920, 1080, "frag_hevc_1080p60.mp4", 5.0);
        export("hevc", "auto", "auto", 3840, 2160, "frag_hevc_4k60.mp4", 5.0);
        export("hevc", "auto", "off", 3840, 2160, "frag_hevc_4k60.mp4", 5.0);
        export("h264", "auto", "auto", 3840, 2160, "frag_hevc_4k60.mp4", 5.0);
    }
}
