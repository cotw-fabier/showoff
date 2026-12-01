//! Clicks and keystrokes from synthetic tracks. Keycodes here are
//! synthetic; nothing is ever recorded from a real keyboard.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use showoff_fx::{FRAME_LATENCY_US, geometry, key_label, keystrokes};
use showoff_input::Event;

const SHIFT: u32 = 1 << 17;
const OPTION: u32 = 1 << 19;
const COMMAND: u32 = 1 << 20;

#[test]
fn clicks_carry_button_count_and_release() {
    let mut b = Builder::new(10.0, 10.0, builtin_2x());
    b.click(300.0, (-1000.0, 600.0), 80.0);
    b.push(
        at(500.0),
        Event::Button {
            button: 1,
            down: true,
            clicks: 2,
            x: -900.0,
            y: 700.0,
        },
    );
    let track = b.track();
    let g = geometry(&track, (3024, 1964), None).unwrap();
    let cs = showoff_fx::clicks(&track, &g);
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0].t_us, 300_000 + FRAME_LATENCY_US);
    assert_eq!(cs[0].end_us, Some(380_000 + FRAME_LATENCY_US));
    assert_eq!((cs[0].x, cs[0].y), (1024.0, 284.0));
    assert_eq!((cs[1].button, cs[1].clicks, cs[1].end_us), (1, 2, None));
}

#[test]
fn labels_follow_the_us_layout() {
    assert_eq!(key_label(4, 0), Some(("h".into(), false)));
    assert_eq!(key_label(4, SHIFT), Some(("H".into(), false)));
    assert_eq!(key_label(18, SHIFT), Some(("!".into(), false)));
    assert_eq!(key_label(36, 0), Some(("⏎".into(), false)));
    assert_eq!(key_label(1, COMMAND | SHIFT), Some(("⇧⌘S".into(), true)));
    assert_eq!(key_label(49, OPTION), Some(("⌥Space".into(), true)));
    assert_eq!(key_label(126, COMMAND), Some(("⌘↑".into(), true)));
    // A modifier key alone has no label.
    assert_eq!(key_label(56, SHIFT), None);
}

#[test]
fn typing_runs_shortcuts_and_repeats() {
    let mut b = Builder::new(0.0, 0.0, display_1x());
    // "Hi there⏎" typed at about 8 keys a second.
    let typed: [(u16, u32); 9] = [
        (4, SHIFT),
        (34, 0),
        (49, 0),
        (17, 0),
        (4, 0),
        (14, 0),
        (15, 0),
        (14, 0),
        (36, 0),
    ];
    for (i, (code, flags)) in typed.iter().enumerate() {
        b.key(100.0 + i as f64 * 120.0, *code, *flags);
    }
    // An auto-repeat is not shown.
    b.push(
        at(1100.0),
        Event::Key {
            keycode: 36,
            down: true,
            repeat: true,
            flags: 0,
        },
    );
    // ⌘S 3 s later, then ⌘Z three times.
    b.key(4000.0, 1, COMMAND);
    b.key(6000.0, 6, COMMAND);
    b.key(6300.0, 6, COMMAND);
    b.key(6600.0, 6, COMMAND);
    // Then typing right after a shortcut starts a new line.
    b.key(6800.0, 0, 0);
    let ks = keystrokes(&b.track());
    let texts: Vec<&str> = ks.iter().map(|k| k.text.as_str()).collect();
    assert_eq!(texts, vec!["Hi there⏎", "⌘S", "⌘Z ×3", "a"]);
    assert_eq!(ks[0].t_us, 100_000 + FRAME_LATENCY_US);
    assert_eq!(ks[0].end_us, 1_060_000 + FRAME_LATENCY_US + 1_500_000);
    assert_eq!(ks[1].end_us, 4_000_000 + FRAME_LATENCY_US + 1_500_000);
    // Cut at the next one's start.
    assert_eq!(ks[2].end_us, ks[3].t_us);
}

#[test]
fn no_keys_recorded_no_keystrokes() {
    let mut b = Builder::new(0.0, 0.0, display_1x());
    b.click(100.0, (5.0, 5.0), 50.0);
    assert!(keystrokes(&b.track()).is_empty());
}
