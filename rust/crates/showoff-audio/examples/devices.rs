//! Lists CoreAudio input devices and the microphone permission.
//!
//! ```text
//! cargo run -p showoff-audio --example devices [-- --json]
//! ```
//! Never prompts for the microphone.

fn main() {
    let json = std::env::args().any(|a| a == "--json");
    let t = std::time::Instant::now();
    let devs = match showoff_audio::input_devices() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let took = t.elapsed();
    if json {
        let items: Vec<String> = devs
            .iter()
            .map(|d| {
                format!(
                    "{{\"id\":{:?},\"name\":{:?},\"default\":{},\"channels\":{}}}",
                    d.id, d.name, d.default, d.channels
                )
            })
            .collect();
        println!("{{\"inputs\":[{}]}}", items.join(","));
        return;
    }
    println!(
        "input devices ({} in {:.2} ms):",
        devs.len(),
        took.as_secs_f64() * 1e3
    );
    for d in &devs {
        println!(
            "  {} {:<28} ch={} rate={:>6} transport={:<4} uid={}",
            if d.default { "*" } else { " " },
            d.name,
            d.channels,
            d.sample_rate,
            d.transport,
            d.id
        );
    }
    println!("default input: {:?}", showoff_audio::default_input_device());
    println!(
        "microphone permission (this process / its terminal): {}",
        showoff_audio::mic_permission().as_str()
    );
}
