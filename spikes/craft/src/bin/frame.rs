//! Q2: project built in code, edits through Session::execute, composited frame at a time,
//! on the CPU reference path and on the wgpu path, at 1080p and 4K.
use craft_spike::*;
use filmcraft_gpu::{GpuCompositor, prepare_with};
use serde_json::json;
use std::time::Instant;

fn main() {
    let g = gpu();
    for (w, h, video, tag) in [(1920u32, 1080u32, "frag_hevc_1080p60.mp4", "1080p"), (3840, 2160, "frag_hevc_4k60.mp4", "4k")] {
        println!("\n=== {tag}: sequence {w}x{h}@60, still on V1, HEVC video on V2 (scaled 60 %) ===");
        let mut s = session();
        let t0 = Instant::now();
        let b = build_basic(&mut s, w, h, 60.0, &media("still_4k.png"), &media(video), 5.0);
        // an edit through the façade: scale the video down so the still shows around it
        exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "motion", "param": "scale", "value": 60.0}));
        exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "opacity", "param": "opacity", "value": 90.0}));
        println!("project built in {:.1} ms; undo stack has edits: {}", ms(t0), s.history.can_undo());
        let n = 120;
        let frame_t = |i: usize| secs(1.0 + i as f64 / 60.0);

        // --- CPU reference path (Session::try_render_program_at -> filmcraft_render::render_sequence)
        let mut cpu = vec![];
        let mut cpu_img = None;
        for i in 0..30 {
            let t = Instant::now();
            let img = s.try_render_program_at(1.0, frame_t(i)).expect("cpu render");
            cpu.push(ms(t));
            if i == 0 {
                cpu_img = Some(img);
            }
        }
        let img = cpu_img.unwrap();
        save_png(&out(&format!("frame_{tag}_cpu.png")), img.w as u32, img.h as u32, &img.over_black_rgba8());
        stats(&format!("{tag} CPU render_sequence (decode+composite, f32 image)"), &mut cpu);

        // --- GPU path: plan_frame -> GpuCompositor::composite on OUR device, no readback
        let mut comp = GpuCompositor::new(&g.device, &g.queue);
        let prov = arc_provider(&s);
        let first = plan(&s, b.seq, frame_t(0), &comp, &prov);
        println!("{tag} plan at t=1s: {}", plan_kind(&first));
        let (mut plan_ms, mut comp_ms, mut total_ms) = (vec![], vec![], vec![]);
        // a second session-independent pass: fresh decode positions (frames 30.. so the GOP cache from the CPU pass is not reused)
        for i in 30..30 + n {
            let t = Instant::now();
            let p = plan(&s, b.seq, frame_t(i), &comp, &prov);
            let tp = ms(t);
            let t2 = Instant::now();
            let prep = prepare_with(&p, comp.uploads_raw_16bit());
            let (_view, _size) = comp.composite_prepared(&p, Some(&prep));
            gpu_finish(&g);
            comp_ms.push(ms(t2));
            plan_ms.push(tp);
            total_ms.push(ms(t));
        }
        stats(&format!("{tag} GPU plan_frame (incl. video decode)"), &mut plan_ms);
        stats(&format!("{tag} GPU upload+composite+wait (no readback)"), &mut comp_ms);
        stats(&format!("{tag} GPU total per frame"), &mut total_ms);

        // paused frame (same time again): uploads cached
        let p = plan(&s, b.seq, frame_t(40), &comp, &prov);
        let mut again = vec![];
        for _ in 0..60 {
            let t = Instant::now();
            comp.composite(&p);
            gpu_finish(&g);
            again.push(ms(t));
        }
        stats(&format!("{tag} GPU re-composite of a cached frame"), &mut again);

        // readback cost, for comparison (what a CPU hand-off to Flutter would pay)
        let mut rb = vec![];
        let mut px = None;
        for _ in 0..20 {
            let t = Instant::now();
            px = comp.read_output();
            rb.push(ms(t));
        }
        stats(&format!("{tag} GPU read_output (RGBA8 readback)"), &mut rb);
        let p0 = plan(&s, b.seq, frame_t(0), &comp, &prov);
        comp.composite(&p0);
        let (rw, rh, px0) = comp.read_output().expect("readback");
        let _ = px;
        save_png(&out(&format!("frame_{tag}_gpu.png")), rw, rh, &px0);
        // CPU/GPU agreement
        let cpu8 = img.over_black_rgba8();
        let maxdiff = cpu8.iter().zip(px0.iter()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let n_px = (cpu8.len() / 4) as f64;
        let mean = cpu8.iter().zip(px0.iter()).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / cpu8.len() as f64;
        let over = cpu8.chunks_exact(4).zip(px0.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 4)).count() as f64;
        println!("{tag} GPU vs CPU at t=1s: mean abs channel diff {mean:.4}, max {maxdiff}, pixels differing by more than 4/255: {:.3} % (edges of the scaled layer: different resampling filters)", 100.0 * over / n_px);
        let st = exec(&mut s, "perf.stats", json!({}));
        println!("{tag} decode stats: hardware={} framesDecoded={}", st["decode"]["hardware"], st["decode"]["framesDecoded"]);
    }
}
