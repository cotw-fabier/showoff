//! Prints the parameter schema of the effects the spike cares about (from `effects.list`).
use craft_spike::*;
use serde_json::json;
fn main() {
    let mut s = Session::default();
    let r = exec(&mut s, "effects.list", json!({"kind": "Video", "detail": true}));
    let want: Vec<String> = std::env::args().skip(1).collect();
    let list = r.as_array().cloned().or_else(|| r.get("effects").and_then(|e| e.as_array().cloned())).unwrap_or_default();
    println!("{} video effects", list.len());
    let mut ids = vec![];
    for e in &list {
        let id = e["id"].as_str().unwrap_or("?");
        ids.push(id.to_string());
        if want.iter().any(|w| w == id) {
            println!("{}", serde_json::to_string(e).unwrap());
        }
    }
    println!("{}", ids.join(" "));
}
