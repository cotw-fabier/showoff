//! Times `probe_media` on a file:
//! `cargo run --release -p showoff-craft --example probe -- FILE`.

#![allow(clippy::unwrap_used)]

fn main() {
    let path = std::env::args().nth(1).unwrap();
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let p = showoff_craft::probe_media(std::path::Path::new(&path)).unwrap();
        println!("{:.2} ms {p:?}", t.elapsed().as_secs_f64() * 1e3);
    }
}
