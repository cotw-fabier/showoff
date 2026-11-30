//! Q3: the composited frame lands in an IOSurface with no CPU readback. Drives the C-ABI sketch
//! (`craft_spike::ffi`) the way a host would, then checks the surface contents.
use craft_spike::ffi::*;
use craft_spike::iosurface::SurfaceTarget;
use craft_spike::*;
use std::ffi::CString;
use std::time::Instant;

// What the consumer side does with the id (another process or framework would do the same).
#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceLookup(id: u32) -> *mut std::ffi::c_void;
    fn IOSurfaceGetWidth(s: *mut std::ffi::c_void) -> usize;
    fn IOSurfaceGetHeight(s: *mut std::ffi::c_void) -> usize;
    fn IOSurfaceGetPixelFormat(s: *mut std::ffi::c_void) -> u32;
    fn IOSurfaceGetID(s: *mut std::ffi::c_void) -> u32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(p: *mut std::ffi::c_void);
}

fn main() {
    for (w, h, video, tag) in [(1920u32, 1080u32, "frag_hevc_1080p60.mp4", "1080p"), (3840, 2160, "frag_hevc_4k60.mp4", "4k")] {
        println!("\n=== {tag} ===");
        let (still, video) = (CString::new(media("still_4k.png")).unwrap(), CString::new(media(video)).unwrap());
        // SAFETY: valid C strings; the handle is used on this thread and freed below.
        unsafe {
            let p = so_craft_preview_demo(w, h, still.as_ptr(), video.as_ptr());
            assert!(!p.is_null());
            // the same edit as the frame bench, so both layers show
            let clip = (*p).s.active_sequence().unwrap().video_tracks[1].items[0].id.0;
            exec(&mut (*p).s, "effects.setParam", serde_json::json!({"clip": clip, "effect": "motion", "param": "scale", "value": 60.0}));

            let id = so_craft_preview_render(p, secs(1.0).0);
            let looked = IOSurfaceLookup(id);
            let fmt = IOSurfaceGetPixelFormat(looked).to_be_bytes();
            println!("so_craft_preview_render -> IOSurfaceID {id}; IOSurfaceLookup: {}x{} '{}' ; IOSurfaceGetID(so_craft_preview_surface) == id: {}", IOSurfaceGetWidth(looked), IOSurfaceGetHeight(looked), String::from_utf8_lossy(&fmt), IOSurfaceGetID(so_craft_preview_surface(p)) == id);
            CFRelease(looked);

            // verification: the IOSurface bytes against the compositor's own readback
            let (rw, rh, reference) = (*p).comp.read_output().expect("readback");
            let surf = (*p).last().read_rgba();
            let differing = surf.chunks_exact(4).zip(reference.chunks_exact(4)).filter(|(a, b)| a != b).count();
            println!("IOSurface vs GpuCompositor::read_output ({rw}x{rh}): {differing} differing pixels of {}", rw * rh);
            let pts = [(10, 10), (w / 2, h / 2), (w / 4 + 40, h / 4 + 40), (w - 10, h - 10)];
            for ((x, y), px) in pts.iter().zip((*p).last().read_pixels(&pts)) {
                let o = ((y * rw + x) * 4) as usize;
                println!("  pixel ({x},{y}): IOSurface rgba={px:?}  reference rgba={:?}", &reference[o..o + 4]);
            }
            save_png(&out(&format!("iosurface_{tag}.png")), w, h, &surf);

            // per-frame cost through the FFI entry point: decode + plan + upload + composite + blit + wait
            let mut v = vec![];
            let mut ids = std::collections::BTreeSet::new();
            for i in 0..180 {
                let t = Instant::now();
                ids.insert(so_craft_preview_render(p, secs(1.5 + i as f64 / 60.0).0));
                v.push(ms(t));
            }
            stats(&format!("{tag} so_craft_preview_render (decode+composite+blit into IOSurface, GPU finished)"), &mut v);
            println!("{tag} surface ids in rotation: {ids:?}");

            // the blit alone
            let g = &(*p).g;
            let blit = craft_spike::iosurface::Blit::new(&g.device);
            let extra = SurfaceTarget::new(&g.device, w, h);
            let pl = plan(&(*p).s, (*p).seq, secs(1.0), &(*p).comp, &arc_provider(&(*p).s));
            let (view, _) = (*p).comp.composite(&pl);
            gpu_finish(g);
            let mut v = vec![];
            for _ in 0..120 {
                let t = Instant::now();
                blit.run(&g.device, &g.queue, &view, &extra.view);
                gpu_finish(g);
                v.push(ms(t));
            }
            stats(&format!("{tag} blit RGBA8 output -> BGRA8 IOSurface alone"), &mut v);

            // the CPU alternative: readback, then copy into the surface
            let (mut rb, mut up) = (vec![], vec![]);
            for _ in 0..40 {
                let t = Instant::now();
                let (_, _, px) = (*p).comp.read_output().unwrap();
                rb.push(ms(t));
                let t = Instant::now();
                extra.upload_rgba(&px);
                up.push(ms(t));
            }
            stats(&format!("{tag} CPU alternative: read_output"), &mut rb);
            stats(&format!("{tag} CPU alternative: lock + RGBA->BGRA copy into IOSurface"), &mut up);
            so_craft_preview_free(p);
        }
    }
}
