//! Vision against generated pictures: known text is drawn into a bitmap with
//! CoreText, read back, and compared. Nothing comes from the screen or from
//! the user's files.

use objc2_core_foundation::{CFAttributedString, CFDictionary, CFString, CFType, kCFBooleanTrue};
use objc2_core_text::{
    CTFont, CTLine, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName,
};

use super::*;
use crate::{TextRecognizer, joined};

/// Text to draw: what, where its top-left corner goes (points from the top
/// left of the picture) and how tall.
struct Draw<'a> {
    text: &'a str,
    x: f64,
    top: f64,
    size: f64,
}

const W: usize = 1200;
const H: usize = 600;

/// A white `W` x `H` picture, opaque RGBA, with each text drawn in black.
fn picture(draws: &[Draw<'_>]) -> Vec<u8> {
    let stride = W * 4;
    let mut data = vec![0u8; stride * H];
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    let space = CGColorSpace::with_name(Some(srgb)).unwrap();
    {
        // SAFETY: `data` holds `stride * H` bytes, matching the geometry (8
        // bits x 4 channels, RGBX); it outlives the context, released at
        // the end of this block.
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                W,
                H,
                8,
                stride,
                Some(&space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }
        .unwrap();
        let ctx = Some(&*context);
        CGContext::set_rgb_fill_color(ctx, 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(
            ctx,
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(W as f64, H as f64)),
        );
        for draw in draws {
            // SAFETY: a font by name; a null matrix means identity.
            let font = unsafe {
                CTFont::with_name(&CFString::from_str("Helvetica"), draw.size, ptr::null())
            };
            // SAFETY: an immutable CFString constant exported by CoreText.
            let key = unsafe { kCTFontAttributeName };
            let attributes = CFDictionary::<CFString, CTFont>::from_slices(&[key], &[&*font]);
            // SAFETY: the attributes map the font attribute to a CTFont, which
            // is what CoreText expects; both are copied by the call.
            let string = unsafe {
                CFAttributedString::new(
                    None,
                    Some(&CFString::from_str(draw.text)),
                    Some(attributes.as_opaque()),
                )
            }
            .unwrap();
            // SAFETY: a valid attributed string, copied by the call.
            let line = unsafe { CTLine::with_attributed_string(&string) };
            // CoreGraphics puts the origin at the bottom left; the baseline
            // sits about 80 % of the size below the top.
            let baseline = H as f64 - draw.top - draw.size * 0.8;
            CGContext::set_text_position(ctx, draw.x, baseline);
            // SAFETY: draws into the live bitmap context above.
            unsafe { line.draw(&context) };
        }
    }
    data
}

fn rgba(data: &[u8]) -> Pixels<'_> {
    Pixels {
        width: W as u32,
        height: H as u32,
        stride: W * 4,
        format: PixelFormat::Rgba8,
        alpha: Alpha::Opaque,
        data,
    }
}

fn two_lines() -> Vec<u8> {
    picture(&[
        Draw {
            text: "The quick brown fox",
            x: 120.0,
            top: 100.0,
            size: 56.0,
        },
        Draw {
            text: "jumps over the lazy dog",
            x: 120.0,
            top: 300.0,
            size: 56.0,
        },
    ])
}

fn texts(lines: &[TextLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn reads_known_text_from_rgba_pixels() {
    let data = two_lines();
    let lines = VisionRecognizer
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
    assert_eq!(
        joined(&lines),
        "The quick brown fox\njumps over the lazy dog"
    );
    // The boxes are where the text was drawn, origin at the top left.
    let (first, second) = (&lines[0].bounds, &lines[1].bounds);
    let near = |a: f64, b: f64| (a - b).abs() < 0.04;
    assert!(near(first.x, 120.0 / W as f64), "{first:?}");
    assert!(near(second.x, 120.0 / W as f64), "{second:?}");
    assert!(
        first.y > 100.0 / H as f64 - 0.04 && first.y < 0.3,
        "{first:?}"
    );
    assert!(second.y > 0.45 && second.y < 0.6, "{second:?}");
    for line in &lines {
        let b = line.bounds;
        assert!(b.w > 0.2 && b.w < 0.9 && b.h > 0.03 && b.h < 0.25, "{b:?}");
        assert!(line.confidence > 0.3 && line.confidence <= 1.0);
    }
}

#[test]
fn reads_bgra_pixels() {
    let mut data = two_lines();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let pixels = Pixels {
        format: PixelFormat::Bgra8,
        alpha: Alpha::Premultiplied,
        ..rgba(&data)
    };
    let lines = VisionRecognizer.recognize(Image::Pixels(pixels)).unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
}

#[test]
fn reads_an_encoded_png() {
    let data = two_lines();
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, W as u32, H as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let opaque: Vec<u8> = data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
        writer.write_image_data(&opaque).unwrap();
    }
    let lines = VisionRecognizer
        .recognize(Image::Encoded(&png_bytes))
        .unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
}

#[test]
fn two_columns_read_row_by_row() {
    let data = picture(&[
        Draw {
            text: "Monday",
            x: 100.0,
            top: 120.0,
            size: 48.0,
        },
        Draw {
            text: "Breakfast",
            x: 700.0,
            top: 124.0,
            size: 48.0,
        },
        Draw {
            text: "Tuesday",
            x: 100.0,
            top: 360.0,
            size: 48.0,
        },
        Draw {
            text: "Dinner",
            x: 700.0,
            top: 356.0,
            size: 48.0,
        },
    ]);
    let lines = crate::system()
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert_eq!(texts(&lines), ["Monday", "Breakfast", "Tuesday", "Dinner"]);
}

#[test]
fn a_blank_picture_has_no_lines() {
    let data = picture(&[]);
    let lines = VisionRecognizer
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert!(lines.is_empty());
}

#[test]
fn bad_input_is_refused() {
    assert!(matches!(
        VisionRecognizer.recognize(Image::Encoded(b"not an image")),
        Err(OcrError::InvalidImage(_))
    ));
    assert!(matches!(
        VisionRecognizer.recognize(Image::Encoded(&[])),
        Err(OcrError::InvalidImage(_))
    ));
    let short = [0u8; 8];
    assert!(matches!(
        VisionRecognizer.recognize(Image::Pixels(rgba(&short))),
        Err(OcrError::InvalidImage(_))
    ));
}

// ------------------------------------------------- small terminal text

/// One run of terminal text: the words and whether they are bold or
/// coloured.
#[derive(Clone, Copy)]
enum Run<'a> {
    Plain(&'a str),
    Bold(&'a str),
    Blue(&'a str),
}

/// What the bug report's region showed: a dark terminal, small monospace
/// text, bold lead-ins and one coloured phrase. Nine visual lines.
const TERMINAL: &[&[Run<'static>]] = &[
    &[Run::Bold("Worth knowing")],
    &[
        Run::Plain("- "),
        Run::Bold("Bar lag in scripted runs:"),
        Run::Plain(" the bar sometimes redrew late after an injected key,"),
    ],
    &[Run::Plain(
        "  once not until the next key. The agent did not see it with a real keyboard. If the",
    )],
    &[Run::Plain(
        "  bar ever seems a beat behind your keypress, tell me.",
    )],
    &[
        Run::Plain("- "),
        Run::Bold("Wider bar:"),
        Run::Plain(" it is now 702 pt in Screenshot (was 570) and 879 pt with video armed."),
    ],
    &[
        Run::Plain("- "),
        Run::Bold("Tests:"),
        Run::Plain(" I reran the Rust tests (types 49, core 108, api 8, ocr 10), analyze, and"),
    ],
    &[Run::Plain(
        "  the Flutter tests (229) after the first package. The Swift tests (90 of 90) are",
    )],
    &[
        Run::Plain("  the agents' result. "),
        Run::Blue("make check"),
        Run::Plain(" still stops at the real-core Dart capture tests,"),
    ],
    &[Run::Plain("  which time out on this machine.")],
];

/// The terminal text drawn at `scale` (2 for a Retina display): light grey
/// and white Menlo at 13.5 pt (8 px a character, as in the bug report) with
/// 15 pt lines on near black, as BGRA premultiplied pixels, the way a
/// capture delivers them. Returns the pixels and the picture's size.
fn terminal(scale: f64) -> (Vec<u8>, usize, usize) {
    let (w, h) = ((720.0 * scale) as usize, (150.0 * scale) as usize);
    let stride = w * 4;
    let mut data = vec![0u8; stride * h];
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    let space = CGColorSpace::with_name(Some(srgb)).unwrap();
    {
        // SAFETY: `data` holds `stride * h` bytes, matching the geometry (8
        // bits x 4 channels, RGBX); it outlives the context, released at
        // the end of this block.
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                w,
                h,
                8,
                stride,
                Some(&space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }
        .unwrap();
        let ctx = Some(&*context);
        CGContext::set_rgb_fill_color(ctx, 0.11, 0.11, 0.12, 1.0);
        CGContext::fill_rect(
            ctx,
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)),
        );
        let size = 13.5 * scale;
        let line_height = 15.0 * scale;
        for (row, runs) in TERMINAL.iter().enumerate() {
            let baseline = h as f64 - (4.0 * scale + line_height * (row as f64 + 0.75));
            let mut x = 6.0 * scale;
            for run in *runs {
                let (text, font, colour) = match *run {
                    Run::Plain(t) => (t, "Menlo-Regular", (0.85, 0.85, 0.85)),
                    Run::Bold(t) => (t, "Menlo-Bold", (1.0, 1.0, 1.0)),
                    Run::Blue(t) => (t, "Menlo-Regular", (0.55, 0.6, 1.0)),
                };
                CGContext::set_rgb_fill_color(ctx, colour.0, colour.1, colour.2, 1.0);
                x += draw_run(&context, text, font, size, x, baseline);
            }
        }
    }
    // RGBX to BGRA, opaque, so premultiplied is the same bytes.
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    (data, w, h)
}

/// Draw `text` in the context's fill colour with its baseline at
/// `baseline` (points from the bottom). Returns how far it advanced.
fn draw_run(context: &CGContext, text: &str, font: &str, size: f64, x: f64, baseline: f64) -> f64 {
    // SAFETY: a font by name; a null matrix means identity.
    let font = unsafe { CTFont::with_name(&CFString::from_str(font), size, ptr::null()) };
    // SAFETY: immutable CFString and CFBoolean constants exported by
    // CoreText and CoreFoundation.
    let (font_key, colour_key, yes) = unsafe {
        (
            kCTFontAttributeName,
            kCTForegroundColorFromContextAttributeName,
            kCFBooleanTrue.unwrap(),
        )
    };
    let font_value: &CFType = font.as_ref();
    let yes_value: &CFType = yes.as_ref();
    let attributes = CFDictionary::<CFString, CFType>::from_slices(
        &[font_key, colour_key],
        &[font_value, yes_value],
    );
    // SAFETY: the attributes map the font attribute to a CTFont and the
    // colour-from-context attribute to a CFBoolean, which is what CoreText
    // expects; both are copied by the call.
    let string = unsafe {
        CFAttributedString::new(
            None,
            Some(&CFString::from_str(text)),
            Some(attributes.as_opaque()),
        )
    }
    .unwrap();
    // SAFETY: a valid attributed string, copied by the call.
    let line = unsafe { CTLine::with_attributed_string(&string) };
    CGContext::set_text_position(Some(context), x, baseline);
    // SAFETY: draws into a live bitmap context; the bounds call writes
    // nothing through its null out-pointers.
    unsafe {
        line.draw(context);
        line.typographic_bounds(ptr::null_mut(), ptr::null_mut(), ptr::null_mut())
    }
}

/// The terminal text as it should come back: one line per visual line,
/// indentation dropped.
fn terminal_lines() -> Vec<String> {
    TERMINAL
        .iter()
        .map(|runs| {
            runs.iter()
                .map(|run| match *run {
                    Run::Plain(t) | Run::Bold(t) | Run::Blue(t) => t,
                })
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .collect()
}

/// Halve a picture, each pixel the mean of four: text as a 1x display
/// shows it, soft edges and all.
fn halve(data: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let (hw, hh) = (w / 2, h / 2);
    let mut out = vec![0u8; hw * hh * 4];
    for y in 0..hh {
        for x in 0..hw {
            for c in 0..4 {
                let at =
                    |dx: usize, dy: usize| u32::from(data[((2 * y + dy) * w + 2 * x + dx) * 4 + c]);
                let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                out[(y * hw + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (out, hw, hh)
}

fn read_bgra((data, w, h): (Vec<u8>, usize, usize)) -> Vec<TextLine> {
    let pixels = Pixels {
        width: w as u32,
        height: h as u32,
        stride: w * 4,
        format: PixelFormat::Bgra8,
        alpha: Alpha::Premultiplied,
        data: &data,
    };
    VisionRecognizer.recognize(Image::Pixels(pixels)).unwrap()
}

/// Debug aid: `SHOWOFF_OCR_DUMP=1` prints what came back (generated text
/// only).
fn dump(label: &str, lines: &[TextLine]) {
    if std::env::var_os("SHOWOFF_OCR_DUMP").is_some() {
        for line in lines {
            eprintln!(
                "{label} {:?} {:?} {:.2}",
                line.text, line.bounds, line.confidence
            );
        }
    }
}

/// A line without its list marker: Vision sometimes drops a leading "- ",
/// which is a recognition slip, not a broken line.
fn loose(text: &str) -> &str {
    text.trim_start_matches(['-', '\u{2022}', ' '])
}

/// How many single-character edits turn `a` into `b`.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diagonal + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// Nine lines back, in order, each the line drawn give or take its list
/// marker and two misread characters ("Lag" for "lag", "ot" for "of": the
/// engine's slips, not broken lines), and the boxes in reading order, one
/// row each.
fn assert_terminal(lines: &[TextLine]) {
    let expected = terminal_lines();
    let got: Vec<&str> = lines.iter().map(|l| loose(&l.text)).collect();
    let want: Vec<&str> = expected.iter().map(|l| loose(l)).collect();
    let close = got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| edits(g, w) <= 2);
    assert!(close, "got {got:#?}\nwant {want:#?}");
    for pair in lines.windows(2) {
        let (a, b) = (pair[0].bounds, pair[1].bounds);
        assert!(a.center_y() < b.center_y(), "{a:?} then {b:?}");
        assert!(b.y > a.y + a.h * 0.4, "rows overlap: {a:?} then {b:?}");
    }
    for line in lines {
        assert!(line.bounds.x < 0.06, "{:?} starts late", line.bounds);
        assert!(line.confidence > 0.3 && line.confidence <= 1.0);
    }
}

#[test]
fn small_terminal_text_at_1x_reads_as_whole_lines() {
    // The bug report's size: read as it is, Vision loses words and whole
    // runs of this text ("- Wider bar: it is", "api 8, ocr 10), analyze,
    // and") and splits lines into pieces.
    let (data, w, h) = terminal(2.0);
    let lines = read_bgra(halve(&data, w, h));
    dump("1x", &lines);
    assert_terminal(&lines);
}

#[test]
fn small_terminal_text_at_2x_reads_as_whole_lines() {
    let lines = read_bgra(terminal(2.0));
    dump("2x", &lines);
    assert_terminal(&lines);
}
