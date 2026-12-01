//! Prints input device changes (add, remove, default change) as they happen.
//!
//! ```text
//! cargo run -p showoff-audio --example watch [-- --secs 60]
//! ```
//! Plug or unplug a USB mic, or change the input in System Settings, while it
//! runs. `--probe` makes a change itself: after 1 s it creates a *private*
//! aggregate input device (visible to this process only, gone when it
//! exits) over the built-in microphone, and destroys it 1 s later. No system
//! setting is touched.

use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let secs = args
        .iter()
        .position(|a| a == "--secs")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(30.0);
    let t0 = Instant::now();
    let w = showoff_audio::watch_devices(move |c| {
        println!(
            "t={:.2}s change: {} inputs, default {:?}{}",
            t0.elapsed().as_secs_f64(),
            c.inputs.len(),
            c.default,
            if c.default_changed {
                " (default changed)"
            } else {
                ""
            }
        );
        for d in &c.inputs {
            println!(
                "    {} {} ({} ch)",
                if d.default { "*" } else { " " },
                d.name,
                d.channels
            );
        }
    });
    let w = match w {
        Ok(w) => w,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "watching for {secs} s; current default {:?}",
        showoff_audio::default_input_device()
    );
    if args.iter().any(|a| a == "--probe") {
        std::thread::sleep(Duration::from_secs(1));
        match probe::create_private_aggregate() {
            Ok(id) => {
                println!(
                    "t={:.2}s probe: created private aggregate device id {id}",
                    t0.elapsed().as_secs_f64()
                );
                std::thread::sleep(Duration::from_secs(1));
                let st = probe::destroy(id);
                println!(
                    "t={:.2}s probe: destroyed (status {st})",
                    t0.elapsed().as_secs_f64()
                );
            }
            Err(e) => println!("probe failed: {e}"),
        }
    }
    std::thread::sleep(Duration::from_secs_f64(secs));
    drop(w);
    println!("stopped");
}

mod probe {
    //! A private aggregate device, built with toll-free bridged NSDictionary.
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::{CString, c_void};

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioHardwareCreateAggregateDevice(desc: *const c_void, out: *mut u32) -> i32;
        fn AudioHardwareDestroyAggregateDevice(id: u32) -> i32;
    }

    fn ns_string(s: &str) -> Result<*mut AnyObject, String> {
        let c = CString::new(s).map_err(|e| e.to_string())?;
        // SAFETY: `stringWithUTF8String:` takes a NUL-terminated UTF-8 C
        // string and returns an autoreleased NSString (kept alive by the
        // enclosing autorelease pool of the main thread for this short run).
        let p: *mut AnyObject =
            unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] };
        Ok(p)
    }

    fn dict(pairs: &[(*mut AnyObject, *mut AnyObject)]) -> *mut AnyObject {
        let keys: Vec<*mut AnyObject> = pairs.iter().map(|p| p.0).collect();
        let vals: Vec<*mut AnyObject> = pairs.iter().map(|p| p.1).collect();
        // SAFETY: both arrays hold `count` valid object pointers.
        unsafe {
            msg_send![class!(NSDictionary), dictionaryWithObjects: vals.as_ptr(), forKeys: keys.as_ptr(), count: pairs.len()]
        }
    }

    pub fn create_private_aggregate() -> Result<u32, String> {
        let sub = dict(&[(ns_string("uid")?, ns_string("BuiltInMicrophoneDevice")?)]);
        let subs: *mut AnyObject = {
            let v = [sub];
            // SAFETY: one valid object pointer.
            unsafe { msg_send![class!(NSArray), arrayWithObjects: v.as_ptr(), count: 1usize] }
        };
        // SAFETY: `numberWithInt:` returns an autoreleased NSNumber.
        let one: *mut AnyObject = unsafe { msg_send![class!(NSNumber), numberWithInt: 1i32] };
        let desc = dict(&[
            (ns_string("uid")?, ns_string("showoff.audio.watch-probe")?),
            (ns_string("name")?, ns_string("ShowOff watch probe")?),
            (ns_string("private")?, one),
            (ns_string("subdevices")?, subs),
            (ns_string("master")?, ns_string("BuiltInMicrophoneDevice")?),
        ]);
        let mut id = 0u32;
        // SAFETY: `desc` is an NSDictionary, toll-free bridged to the
        // CFDictionaryRef the call expects; `id` is a valid out pointer.
        let st = unsafe { AudioHardwareCreateAggregateDevice(desc as *const c_void, &mut id) };
        if st == 0 {
            Ok(id)
        } else {
            Err(format!("OSStatus {st}"))
        }
    }

    pub fn destroy(id: u32) -> i32 {
        // SAFETY: destroys the aggregate this process created.
        unsafe { AudioHardwareDestroyAggregateDevice(id) }
    }
}
