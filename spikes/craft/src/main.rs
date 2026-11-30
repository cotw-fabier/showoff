//! Link probe: pulls every FilmCraft crate the spike depends on into one binary, and dumps the
//! command registry (id + parameter doc) to out/commands.txt.
use std::io::Write;
fn assert_send<T: Send>() {}
fn main() {
    assert_send::<filmcraft_engine::Session>();
    println!("Session: Send = true (compile-time)");
    let hw = filmcraft_platform::register();
    let s = filmcraft_engine::Session::default();
    let specs = filmcraft_engine::command_specs();
    println!("commands: {}", specs.len());
    println!("hardware decode: {hw:?}");
    println!("gpu backends compiled: {:?}", wgpu::Instance::enabled_backend_features());
    println!("gpu export renderer: {}", filmcraft_gpu::ExportRenderer::new().is_some());
    println!("dirty: {}", s.is_dirty());
    let mut f = std::fs::File::create(craft_spike::out("commands.txt")).unwrap();
    for c in specs {
        writeln!(f, "{}\t{}", c.id, c.params).unwrap();
    }
}
