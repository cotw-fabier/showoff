//! Keystroke display: key records to text.
//!
//! Key records exist only when the user turned keys on for the recording.
//! Nothing here logs or prints a keycode. Labels follow the US ANSI layout
//! (virtual keycodes are positions, not characters; the recorder does not
//! store the layout).

use showoff_input::{Event, Track};

use crate::Keystroke;
use crate::time::{TimeMap, sorted};

/// Typed keys closer together than this join one line of text.
const TYPING_GAP_US: i64 = 1_200_000;
/// A keystroke stays up this long after its last key.
const HOLD_US: i64 = 1_500_000;
/// A line of typed text longer than this starts a new one.
const MAX_TEXT_CHARS: usize = 32;

const SHIFT: u32 = 1 << 17;
const CONTROL: u32 = 1 << 18;
const OPTION: u32 = 1 << 19;
const COMMAND: u32 = 1 << 20;

/// What a key is: a character (plain and shifted) or a named key.
enum Kind {
    Char(char, char),
    Named(&'static str),
}

fn kind(keycode: u16) -> Option<Kind> {
    use Kind::{Char as C, Named as N};
    Some(match keycode {
        0 => C('a', 'A'),
        1 => C('s', 'S'),
        2 => C('d', 'D'),
        3 => C('f', 'F'),
        4 => C('h', 'H'),
        5 => C('g', 'G'),
        6 => C('z', 'Z'),
        7 => C('x', 'X'),
        8 => C('c', 'C'),
        9 => C('v', 'V'),
        11 => C('b', 'B'),
        12 => C('q', 'Q'),
        13 => C('w', 'W'),
        14 => C('e', 'E'),
        15 => C('r', 'R'),
        16 => C('y', 'Y'),
        17 => C('t', 'T'),
        18 => C('1', '!'),
        19 => C('2', '@'),
        20 => C('3', '#'),
        21 => C('4', '$'),
        22 => C('6', '^'),
        23 => C('5', '%'),
        24 => C('=', '+'),
        25 => C('9', '('),
        26 => C('7', '&'),
        27 => C('-', '_'),
        28 => C('8', '*'),
        29 => C('0', ')'),
        30 => C(']', '}'),
        31 => C('o', 'O'),
        32 => C('u', 'U'),
        33 => C('[', '{'),
        34 => C('i', 'I'),
        35 => C('p', 'P'),
        37 => C('l', 'L'),
        38 => C('j', 'J'),
        39 => C('\'', '"'),
        40 => C('k', 'K'),
        41 => C(';', ':'),
        42 => C('\\', '|'),
        43 => C(',', '<'),
        44 => C('/', '?'),
        45 => C('n', 'N'),
        46 => C('m', 'M'),
        47 => C('.', '>'),
        49 => C(' ', ' '),
        50 => C('`', '~'),
        65 => C('.', '.'),
        67 => C('*', '*'),
        69 => C('+', '+'),
        75 => C('/', '/'),
        78 => C('-', '-'),
        81 => C('=', '='),
        82 => C('0', '0'),
        83 => C('1', '1'),
        84 => C('2', '2'),
        85 => C('3', '3'),
        86 => C('4', '4'),
        87 => C('5', '5'),
        88 => C('6', '6'),
        89 => C('7', '7'),
        91 => C('8', '8'),
        92 => C('9', '9'),
        36 | 76 => N("⏎"),
        48 => N("⇥"),
        51 => N("⌫"),
        53 => N("⎋"),
        117 => N("⌦"),
        115 => N("↖"),
        119 => N("↘"),
        116 => N("⇞"),
        121 => N("⇟"),
        123 => N("←"),
        124 => N("→"),
        125 => N("↓"),
        126 => N("↑"),
        122 => N("F1"),
        120 => N("F2"),
        99 => N("F3"),
        118 => N("F4"),
        96 => N("F5"),
        97 => N("F6"),
        98 => N("F7"),
        100 => N("F8"),
        101 => N("F9"),
        109 => N("F10"),
        103 => N("F11"),
        111 => N("F12"),
        105 => N("F13"),
        107 => N("F14"),
        113 => N("F15"),
        106 => N("F16"),
        64 => N("F17"),
        79 => N("F18"),
        80 => N("F19"),
        90 => N("F20"),
        _ => return None,
    })
}

/// How a key down with these modifier flags is shown: `("H", false)` for
/// typed text, `("⇧⌘S", true)` for a shortcut. `None` for a key with no
/// label (modifiers alone, unknown codes). US layout.
#[must_use]
pub fn key_label(keycode: u16, flags: u32) -> Option<(String, bool)> {
    let k = kind(keycode)?;
    let shift = flags & SHIFT != 0;
    let shortcut = flags & (COMMAND | CONTROL | OPTION) != 0;
    if !shortcut {
        let text = match k {
            Kind::Char(plain, shifted) => if shift { shifted } else { plain }.to_string(),
            Kind::Named(name) if shift && name == "⇥" => "⇧⇥".to_owned(),
            Kind::Named(name) => name.to_owned(),
        };
        return Some((text, false));
    }
    let mut text = String::new();
    for (bit, sym) in [(CONTROL, '⌃'), (OPTION, '⌥'), (SHIFT, '⇧'), (COMMAND, '⌘')] {
        if flags & bit != 0 {
            text.push(sym);
        }
    }
    match k {
        Kind::Char(' ', _) => text.push_str("Space"),
        Kind::Char(plain, _) => text.extend(plain.to_uppercase()),
        Kind::Named(name) => text.push_str(name),
    }
    Some((text, true))
}

/// Keystrokes from the track's key records, in time order: runs of typed
/// keys become one line (`"Hello⏎"`), a key with ⌘, ⌃ or ⌥ is a shortcut
/// of its own (`"⇧⌘S"`; repeated at once: `"⌘Z ×3"`). Auto-repeats and
/// modifier changes alone are not shown. Each stays up 1.5 s after its last
/// key and ends when the next one starts. Empty when keys were not
/// recorded.
#[must_use]
pub fn keystrokes(track: &Track) -> Vec<Keystroke> {
    let Some(map) = TimeMap::new(track) else {
        return Vec::new();
    };
    struct Run {
        t: i64,
        last: i64,
        text: String,
        shortcut: bool,
        base: String,
        count: u32,
    }
    let mut runs: Vec<Run> = Vec::new();
    for r in sorted(track) {
        let Event::Key {
            keycode,
            down: true,
            repeat: false,
            flags,
        } = r.event
        else {
            continue;
        };
        let t = map.shown_us(r.t_host_ns);
        if t < 0 {
            continue;
        }
        let Some((label, shortcut)) = key_label(keycode, flags) else {
            continue;
        };
        if let Some(run) = runs.last_mut()
            && t - run.last <= TYPING_GAP_US
        {
            if !shortcut && !run.shortcut && run.text.chars().count() < MAX_TEXT_CHARS {
                run.text.push_str(&label);
                run.last = t;
                continue;
            }
            if shortcut && run.shortcut && run.base == label {
                run.count += 1;
                run.text = format!("{label} ×{}", run.count);
                run.last = t;
                continue;
            }
        }
        runs.push(Run {
            t,
            last: t,
            text: label.clone(),
            shortcut,
            base: label,
            count: 1,
        });
    }
    let mut out: Vec<Keystroke> = Vec::with_capacity(runs.len());
    for (i, run) in runs.iter().enumerate() {
        let mut end = run.last + HOLD_US;
        if let Some(next) = runs.get(i + 1) {
            end = end.min(next.t);
        }
        out.push(Keystroke {
            t_us: run.t,
            end_us: end.max(run.t + 1),
            text: run.text.clone(),
        });
    }
    out
}
