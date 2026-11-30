//! Q4 / Spike 6: annotations as graphic clips with keyframed position + opacity, region blur and
//! pixelate, a zoom on the video clip, still export, and a cursor sprite with 3600 keyframes.
use craft_spike::*;
use filmcraft_gpu::{GpuCompositor, prepare_with};
use filmcraft_project::{ClipId, Keyframe, ParamValue};
use filmcraft_time::Tick;
use serde_json::{Value, json};
use std::time::Instant;

const W: u32 = 1920;
const H: u32 = 1080;

fn cursor_png(path: &str) {
    // a 48x48 arrow pointer with alpha (white fill, black outline)
    let mut img = image::RgbaImage::new(48, 48);
    let poly: [(f32, f32); 7] = [(2.0, 2.0), (2.0, 38.0), (11.0, 30.0), (18.0, 45.0), (24.0, 42.0), (17.0, 28.0), (29.0, 28.0)];
    let inside = |x: f32, y: f32| {
        let mut c = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (xi, yi) = poly[i];
            let (xj, yj) = poly[j];
            if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
                c = !c;
            }
            j = i;
        }
        c
    };
    for y in 0..48 {
        for x in 0..48 {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            if inside(fx, fy) {
                let edge = [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0)].iter().any(|(dx, dy)| !inside(fx + dx, fy + dy));
                img.put_pixel(x, y, if edge { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([255, 255, 255, 255]) });
            }
        }
    }
    img.save(path).unwrap();
}

fn kf(s: &mut Session, clip: u64, layer: u64, t: f64, props: Value) {
    exec(s, "graphics.set", json!({"clip": clip, "layer": layer, "props": props, "time": secs(t).0, "keyframe": true}));
}

/// Arrow, rectangle, text label and numbered badge as graphic clips; position and opacity keyframed
/// from `t0` to `t1`. Returns the graphic clip ids.
fn annotations(s: &mut Session, dur: f64, t0: f64, t1: f64) -> Vec<u64> {
    let mut clips = vec![];
    // rectangle: stroke only
    let r = exec(s, "graphics.newShape", json!({"shape": "rectangle", "position": [520, 330], "size": [420, 240], "seconds": dur, "time": 0}));
    let (c, l) = (r["clip"].as_u64().unwrap(), r["layer"].as_u64().unwrap());
    exec(s, "graphics.set", json!({"clip": c, "layer": l, "props": {"fill": false, "stroke": true, "stroke_color": "#ff3b30", "stroke_width": 8, "corner_radius": 12}}));
    kf(s, c, l, t0, json!({"position": [420, 330], "opacity": 0}));
    kf(s, c, l, t1, json!({"position": [520, 330], "opacity": 100}));
    clips.push(c);
    // arrow: a closed path (shaft + head), points relative to the layer origin
    let pts = [[0, -10], [220, -10], [220, -34], [300, 0], [220, 34], [220, 10], [0, 10]];
    let r = exec(s, "graphics.newShape", json!({"shape": "path", "position": [900, 700], "points": pts, "seconds": dur, "time": 0}));
    let (c, l) = (r["clip"].as_u64().unwrap(), r["layer"].as_u64().unwrap());
    exec(s, "graphics.set", json!({"clip": c, "layer": l, "props": {"fill_color": "#ffcc00", "stroke": true, "stroke_color": "#000000", "stroke_width": 3, "rotation": -35, "shadow": true}}));
    kf(s, c, l, t0, json!({"position": [800, 800], "opacity": 0}));
    kf(s, c, l, t1, json!({"position": [900, 700], "opacity": 100}));
    clips.push(c);
    // text label with a background plate
    let r = exec(s, "graphics.newText", json!({"text": "Click Export here", "position": [1150, 560], "size": 56, "newClip": true, "seconds": dur, "time": 0}));
    let (c, l) = (r["clip"].as_u64().unwrap(), r["layer"].as_u64().unwrap());
    exec(s, "graphics.set", json!({"clip": c, "layer": l, "props": {"fill_color": "#ffffff", "background": true, "background_color": "#1c1c1e", "background_opacity": 85, "background_size": 18, "background_radius": 14}}));
    kf(s, c, l, t0, json!({"position": [1150, 620], "opacity": 0}));
    kf(s, c, l, t1, json!({"position": [1150, 560], "opacity": 100}));
    clips.push(c);
    // numbered step badge: an ellipse and a digit as two layers of one graphic clip
    let r = exec(s, "graphics.newShape", json!({"shape": "ellipse", "position": [300, 820], "size": [96, 96], "seconds": dur, "time": 0}));
    let (c, l) = (r["clip"].as_u64().unwrap(), r["layer"].as_u64().unwrap());
    exec(s, "graphics.set", json!({"clip": c, "layer": l, "props": {"fill_color": "#0a84ff", "stroke": true, "stroke_color": "#ffffff", "stroke_width": 6}}));
    let r2 = exec(s, "graphics.newText", json!({"text": "1", "position": [300, 842], "size": 64, "clip": c}));
    let l2 = r2["layer"].as_u64().unwrap();
    exec(s, "graphics.set", json!({"clip": c, "layer": l2, "props": {"align": "center", "font_style": "Bold", "fill_color": "#ffffff"}}));
    // the badge moves as one: keyframe the graphic CLIP's Motion/Opacity instead of each layer
    for (t, pos, op) in [(t0, [W as f64 / 2.0 - 120.0, H as f64 / 2.0], 0.0), (t1, [W as f64 / 2.0, H as f64 / 2.0], 100.0)] {
        exec(s, "effects.setParam", json!({"clip": c, "effect": "motion", "param": "position", "value": pos, "time": secs(t).0, "keyframe": true}));
        exec(s, "effects.setParam", json!({"clip": c, "effect": "opacity", "param": "opacity", "value": op, "time": secs(t).0, "keyframe": true}));
    }
    clips.push(c);
    clips
}

fn export_frame(s: &mut Session, t: f64, name: &str) {
    let t0 = Instant::now();
    let r = exec(s, "file.exportFrame", json!({"path": out(name), "format": "png", "time": secs(t).0}));
    println!("file.exportFrame t={t}s -> {name} in {:.1} ms: {r}", ms(t0));
}

fn bench(label: &str, s: &Session, seq: filmcraft_project::ItemId, g: &Gpu, start: f64) {
    let mut comp = GpuCompositor::new(&g.device, &g.queue);
    let prov = arc_provider(s);
    // t in 6..: past the 5 s video, so only the still + graphics + cursor are measured, not decode
    let ft = |i: usize| secs(start + i as f64 / 60.0);
    println!("{label}: plan = {}", plan_kind(&plan(s, seq, ft(0), &comp, &prov)));
    let (mut pl, mut tot, mut cpu) = (vec![], vec![], vec![]);
    for i in 0..240 {
        let t = Instant::now();
        let p = plan(s, seq, ft(i), &comp, &prov);
        pl.push(ms(t));
        let prep = prepare_with(&p, comp.uploads_raw_16bit());
        comp.composite_prepared(&p, Some(&prep));
        gpu_finish(g);
        tot.push(ms(t));
    }
    for i in 0..30 {
        let t = Instant::now();
        let _ = s.try_render_program_at(1.0, ft(i)).unwrap();
        cpu.push(ms(t));
    }
    stats(&format!("{label}: GPU plan_frame (keyframe eval + CPU graphics raster)"), &mut pl);
    stats(&format!("{label}: GPU total per frame"), &mut tot);
    stats(&format!("{label}: CPU render_sequence"), &mut cpu);
}

fn main() {
    let g = gpu();
    std::fs::create_dir_all(out("media")).unwrap();
    cursor_png(&media("cursor.png"));

    // ---------- A: screenshot = one-frame sequence + annotations -> still export
    {
        let mut s = session();
        let r = exec(&mut s, "file.import", json!({"paths": [media("still_4k.png")]}));
        let still = r["items"][0].as_u64().unwrap();
        exec(&mut s, "file.newSequence", json!({"name": "shot", "width": W, "height": H, "fps": 60.0, "video": 1, "audio": 0}));
        exec(&mut s, "timeline.place", json!({"item": still, "track": "V1", "frame": 0, "duration": {"frame": 1}}));
        let one_frame = 1.0 / 60.0;
        let clips = annotations(&mut s, one_frame, 0.0, 0.0);
        let q = s.active_sequence().unwrap();
        println!("A: one-frame sequence: duration {} frame(s), {} video tracks, graphic clips {:?}", q.duration().0 / q.settings.frame_rate.frame_duration().0, q.video_tracks.len(), clips);
        export_frame(&mut s, 0.0, "annot_still.png");
    }

    // ---------- B: video + annotations (animated), zoom, region blur / mosaic
    let mut s = session();
    let b = build_basic(&mut s, W, H, 60.0, &media("still_4k.png"), &media("frag_hevc_1080p60.mp4"), 60.0);
    let t0 = Instant::now();
    let clips = annotations(&mut s, 60.0, 0.5, 1.5);
    println!("B: 4 annotation clips (rect, arrow, label, badge) built through Session::execute in {:.1} ms", ms(t0));
    println!("B: graphics.list badge = {}", exec(&mut s, "graphics.list", json!({"clip": clips[3]})));
    export_frame(&mut s, 1.0, "annot_video_t1.0_mid_animation.png");
    export_frame(&mut s, 2.0, "annot_video_t2.0_settled.png");

    // zoom: scale + position keyframes on the video clip's Motion (ease in/out)
    for (t, scale, pos) in [(2.0, 100.0, [960.0, 540.0]), (3.0, 220.0, [960.0 + 700.0, 540.0 + 300.0])] {
        exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "motion", "param": "scale", "value": scale, "time": secs(t).0, "keyframe": true}));
        exec(&mut s, "effects.setParam", json!({"clip": b.video_clip, "effect": "motion", "param": "position", "value": pos, "time": secs(t).0, "keyframe": true}));
    }
    let r = exec(&mut s, "effects.setInterpolation", json!({"clip": b.video_clip, "effect": "motion", "param": "scale", "mediaTime": secs(2.0).0, "interpolation": "easeOut"}));
    println!("B: zoom keyframes set; setInterpolation -> {r}");
    export_frame(&mut s, 2.5, "zoom_t2.5_halfway.png");
    export_frame(&mut s, 3.5, "zoom_t3.5_zoomed.png");

    // region blur + region pixelate: an effect with a mask limits it to the region
    let mut s2 = session();
    let b2 = build_basic(&mut s2, W, H, 60.0, &media("still_4k.png"), &media("frag_hevc_1080p60.mp4"), 5.0);
    let r = exec(&mut s2, "effects.apply", json!({"clips": [b2.video_clip], "effect": "gaussian_blur"}));
    let bi = r["applied"][0]["index"].as_u64().unwrap();
    exec(&mut s2, "effects.setParam", json!({"clip": b2.video_clip, "effect": bi, "param": "blurriness", "value": 60.0}));
    let r = exec(&mut s2, "masks.add", json!({"clip": b2.video_clip, "effect": bi, "shape": "rectangle", "center": [480, 300], "size": [600, 360]}));
    println!("B: gaussian_blur + rectangle mask -> {r}");
    let r = exec(&mut s2, "effects.apply", json!({"clips": [b2.video_clip], "effect": "mosaic"}));
    let mi = r["applied"][0]["index"].as_u64().unwrap();
    exec(&mut s2, "effects.setParam", json!({"clip": b2.video_clip, "effect": mi, "param": "horizontal", "value": 64.0}));
    exec(&mut s2, "effects.setParam", json!({"clip": b2.video_clip, "effect": mi, "param": "vertical", "value": 36.0}));
    let r = exec(&mut s2, "masks.add", json!({"clip": b2.video_clip, "effect": mi, "shape": "ellipse", "center": [1400, 760], "size": [520, 360]}));
    println!("B: mosaic + ellipse mask -> {r}");
    export_frame(&mut s2, 1.0, "blur_mosaic_regions.png");
    {
        let comp = GpuCompositor::new(&g.device, &g.queue);
        let prov = arc_provider(&s2);
        println!("B: masked blur+mosaic plan on the GPU path = {}", plan_kind(&plan(&s2, b2.seq, secs(1.0), &comp, &prov)));
        let mut v = vec![];
        let mut comp = comp;
        for i in 0..120 {
            let t = Instant::now();
            let p = plan(&s2, b2.seq, secs(1.0 + i as f64 / 60.0), &comp, &prov);
            let prep = prepare_with(&p, comp.uploads_raw_16bit());
            comp.composite_prepared(&p, Some(&prep));
            gpu_finish(&g);
            v.push(ms(t));
        }
        stats("B: 1080p frame with masked blur + masked mosaic, GPU path total", &mut v);
    }

    // ---------- C: cursor sprite, 3600 position keyframes (60 Hz x 60 s)
    let path = |i: usize| -> [f64; 2] {
        let t = i as f64 / 60.0;
        [960.0 + 700.0 * (t * 0.9).sin(), 540.0 + 380.0 * (t * 1.7).cos()]
    };
    bench("C0 without cursor (still + 4 static graphic clips)", &s, b.seq, &g, 6.0);

    // C1: through the façade, one effects.setParam per keyframe
    let mut sa = session();
    let _ba = build_basic(&mut sa, W, H, 60.0, &media("still_4k.png"), &media("frag_hevc_1080p60.mp4"), 60.0);
    let r = exec(&mut sa, "file.import", json!({"paths": [media("cursor.png")]}));
    let cur_item = r["items"][0].as_u64().unwrap();
    let r = exec(&mut sa, "timeline.place", json!({"item": cur_item, "track": "V3", "seconds": 0.0, "duration": {"seconds": 60.0}}));
    let cur_clip = r["clips"][0]["id"].as_u64().or(r["clips"][0].as_u64()).unwrap_or_else(|| panic!("{r}"));
    let t0 = Instant::now();
    for i in 0..3600 {
        let t = Tick(i as i64 * filmcraft_time::TICKS_PER_SECOND / 60);
        exec(&mut sa, "effects.setParam", json!({"clip": cur_clip, "effect": "motion", "param": "position", "value": path(i), "time": t.0, "keyframe": true, "merge": "cursor"}));
    }
    let n = sa.active_sequence().unwrap().find_item(ClipId(cur_clip)).unwrap().1.effects[0].params["position"].keyframes.len();
    println!("C1: 3600 x Session::execute(effects.setParam keyframe) = {:.1} ms ({:.3} ms each); keyframes on clip: {n}; undo entries: {}", ms(t0), ms(t0) / 3600.0, sa.history.undo.len());

    // C2: one undoable edit through Session::edit_sequence (pub API below the command layer)
    let r = exec(&mut s, "file.import", json!({"paths": [media("cursor.png")]}));
    let cur_item = r["items"][0].as_u64().unwrap();
    let r = exec(&mut s, "timeline.place", json!({"item": cur_item, "track": "new", "seconds": 0.0, "duration": {"seconds": 60.0}}));
    let cur_clip = r["clips"][0]["id"].as_u64().or(r["clips"][0].as_u64()).unwrap_or_else(|| panic!("{r}"));
    let t0 = Instant::now();
    s.edit_sequence("Cursor track", |q, _ctx, _st| {
        let (_, it) = q.find_item_mut(ClipId(cur_clip)).expect("cursor clip");
        let m = it.effects.iter_mut().find(|e| e.effect == "motion").expect("motion");
        let p = m.params.get_mut("position").expect("position");
        p.keyframes = (0..3600).map(|i| Keyframe::new(Tick(i as i64 * filmcraft_time::TICKS_PER_SECOND / 60), ParamValue::Vec2(filmcraft_geom_vec(path(i))))).collect();
        Ok(())
    })
    .unwrap();
    println!("C2: 3600 keyframes in one Session::edit_sequence = {:.2} ms", ms(t0));
    let t0 = Instant::now();
    exec(&mut s, "file.saveAs", json!({"path": out("media/cursor_project.fcproj")}));
    println!("C2: project save with 3600 keyframes = {:.1} ms, file {} bytes", ms(t0), std::fs::metadata(out("media/cursor_project.fcproj")).unwrap().len());
    let t0 = Instant::now();
    exec(&mut s, "effects.setParam", json!({"clip": clips[0], "effect": "opacity", "param": "opacity", "value": 95.0}));
    println!("C2: an unrelated edit after the cursor track exists (project clone-on-write) = {:.2} ms", ms(t0));
    bench("C3 with cursor, 3600 keyframes (still + 4 static graphic clips + cursor)", &s, b.seq, &g, 6.0);
    // D: the graphics themselves animating (position + opacity change every frame, t = 10..14 s)
    for (i, c) in clips[..3].iter().enumerate() {
        kf(&mut s, *c, 0, 10.0, json!({"position": [500 + 300 * i, 300 + 200 * i], "opacity": 100}));
        kf(&mut s, *c, 0, 14.0, json!({"position": [900 + 300 * i, 500 + 100 * i], "opacity": 20}));
    }
    bench("D with cursor + 3 graphic clips animating every frame", &s, b.seq, &g, 10.0);
    export_frame(&mut s, 7.0, "cursor_t7.0.png");
    export_frame(&mut s, 7.5, "cursor_t7.5.png");
}

fn filmcraft_geom_vec(p: [f64; 2]) -> filmcraft_geom::Vec2 {
    filmcraft_geom::Vec2::new(p[0], p[1])
}
