//! Helpers shared by the example and the tests: a synthetic screenshot, a
//! sample document with every object kind, PNG reading and writing.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use showoff_annot::*;

/// A deterministic fake screenshot: a light desktop, a white "window" with
/// a title bar, rows of dark "text", a colour ramp and a block of noise.
pub fn fake_screenshot(w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut seed = 0x1234_5678u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    let (wx0, wy0, wx1, wy1) = (w / 12, h / 10, w - w / 12, h - h / 10);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let mut c = [(200 + x * 40 / w) as u8, (214 + y * 30 / h) as u8, 235];
            if x >= wx0 && x < wx1 && y >= wy0 && y < wy1 {
                c = [255, 255, 255];
                if y < wy0 + 28 {
                    c = [232, 232, 236];
                }
            }
            px[i..i + 3].copy_from_slice(&c);
            px[i + 3] = 255;
        }
    }
    // rows of "text": dark runs of random length, two pixels of stem and gap
    let line_h = 22;
    let mut y = wy0 + 50;
    while y + line_h < wy1.saturating_sub(h / 4) {
        let mut x = wx0 + 24;
        while x + 40 < wx1 - 24 {
            let word = 20 + u32::from(rnd()) % 70;
            for yy in y..y + 12 {
                for xx in x..(x + word).min(wx1 - 24) {
                    if (xx / 2) % 2 == 0 || yy % 6 == 0 {
                        let i = ((yy * w + xx) * 4) as usize;
                        px[i..i + 3].copy_from_slice(&[40, 42, 54]);
                    }
                }
            }
            x += word + 12;
        }
        y += line_h;
    }
    // a ramp and a block of noise near the bottom of the window
    let by0 = wy1.saturating_sub(h / 5);
    for y in by0..wy1.saturating_sub(10) {
        for x in wx0 + 24..wx1 - 24 {
            let i = ((y * w + x) * 4) as usize;
            let t = (x - wx0 - 24) * 255 / (wx1 - wx0 - 48).max(1);
            let c = if x < w / 2 {
                [t as u8, (255 - t) as u8, 128]
            } else {
                [rnd(), rnd(), rnd()]
            };
            px[i..i + 3].copy_from_slice(&c);
        }
    }
    px
}

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(rgba)
        .expect("png data");
}

pub fn read_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let dec = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(path).expect("open png"),
    ));
    let mut reader = dec.read_info().expect("png info");
    let mut buf = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut buf).expect("png frame");
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgba, png::BitDepth::Eight),
        "expected RGBA8"
    );
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

pub fn add(doc: &mut Document, shape: impl Into<Shape>) -> ObjectId {
    doc.apply(&Command::Add {
        shape: shape.into(),
        index: None,
    })
    .expect("add")
    .expect("id")
}

/// One object of every kind, laid out for a `w` x `h` image.
pub fn sample_document(w: u32, h: u32, scale: f64) -> Document {
    let (fw, fh) = (f64::from(w), f64::from(h));
    let p = |x: f64, y: f64| Point::new(x * fw, y * fh);
    let r = |x: f64, y: f64, rw: f64, rh: f64| Rect::new(x * fw, y * fh, rw * fw, rh * fh);
    let u = (fw.min(fh) / 600.0).max(0.5); // size unit
    let mut d = Document::new(w, h, scale);
    add(
        &mut d,
        Blur {
            radius: 8.0 * u,
            ..Blur::new(r(0.12, 0.20, 0.30, 0.10))
        },
    );
    add(
        &mut d,
        Pixelate {
            cell_size: (10.0 * u).round(),
            ..Pixelate::new(r(0.55, 0.20, 0.30, 0.10))
        },
    );
    add(
        &mut d,
        Spotlight {
            corner_radius: 12.0 * u,
            dim: 0.5,
            ..Spotlight::new(r(0.10, 0.34, 0.50, 0.22))
        },
    );
    add(
        &mut d,
        Spotlight {
            shape: RegionShape::Ellipse,
            dim: 0.5,
            ..Spotlight::new(r(0.52, 0.40, 0.22, 0.22))
        },
    );
    add(&mut d, Highlight::new(r(0.14, 0.375, 0.30, 0.045)));
    add(
        &mut d,
        Rectangle {
            corner_radius: 8.0 * u,
            stroke: Stroke {
                width: 4.0 * u,
                ..Stroke::default()
            },
            ..Rectangle::new(r(0.62, 0.62, 0.22, 0.12))
        },
    );
    add(
        &mut d,
        Rectangle {
            fill: Some(Color::BLUE.with_alpha(90)),
            stroke: Stroke {
                color: Color::BLUE,
                width: 3.0 * u,
            },
            ..Rectangle::new(r(0.14, 0.62, 0.12, 0.10))
        },
    );
    add(
        &mut d,
        Ellipse {
            stroke: Stroke {
                color: Color::rgb(0x34, 0xc7, 0x59),
                width: 5.0 * u,
            },
            ..Ellipse::new(r(0.30, 0.61, 0.14, 0.12))
        },
    );
    add(
        &mut d,
        Arrow {
            stroke: Stroke {
                width: 6.0 * u,
                ..Stroke::default()
            },
            ..Arrow::new(p(0.86, 0.30), p(0.72, 0.42))
        },
    );
    add(
        &mut d,
        Arrow {
            head: ArrowHead::Open,
            stroke: Stroke {
                color: Color::BLUE,
                width: 4.0 * u,
            },
            ..Arrow::new(p(0.50, 0.80), p(0.60, 0.70))
        },
    );
    add(
        &mut d,
        Line {
            stroke: Stroke {
                color: Color::BLACK,
                width: 3.0 * u,
            },
            opacity: 0.6,
            ..Line::new(p(0.14, 0.76), p(0.44, 0.76))
        },
    );
    let wave: Vec<Point> = (0..=60)
        .map(|i| {
            let t = f64::from(i) / 60.0;
            p(
                0.14 + 0.30 * t,
                0.84 + 0.03 * (t * 18.0).sin() + 0.02 * (t * 5.0).cos(),
            )
        })
        .collect();
    add(
        &mut d,
        Freehand {
            stroke: Stroke {
                color: Color::rgb(0xaf, 0x52, 0xde),
                width: 5.0 * u,
            },
            ..Freehand::new(wave)
        },
    );
    add(
        &mut d,
        Text {
            font_size: 26.0 * u,
            ..Text::new(p(0.14, 0.125), "Plain text, \"straight\" quotes")
        },
    );
    add(
        &mut d,
        Text {
            font_size: 20.0 * u,
            color: Color::WHITE,
            background: Some(Color::rgba(28, 28, 30, 220)),
            ..Text::new(p(0.62, 0.78), "Text on a plate\nsecond line")
        },
    );
    add(
        &mut d,
        Callout {
            font_size: 18.0 * u,
            ..Callout::new(
                r(0.70, 0.46, 0.20, 0.09),
                p(0.66, 0.60),
                "A callout whose text wraps inside its box",
            )
        },
    );
    add(
        &mut d,
        Step {
            radius: 18.0 * u,
            ..Step::new(p(0.11, 0.36))
        },
    );
    add(
        &mut d,
        Step {
            radius: 18.0 * u,
            fill: Color::BLUE,
            ..Step::new(p(0.53, 0.42))
        },
    );
    add(
        &mut d,
        Step {
            radius: 18.0 * u,
            fill: Color::BLACK,
            ..Step::new(p(0.61, 0.64))
        },
    );
    d
}

/// `n` drawn objects (no image effects) of mixed kinds on a grid.
pub fn grid_document(w: u32, h: u32, n: usize) -> (Document, Vec<ObjectId>) {
    let mut d = Document::new(w, h, 2.0);
    let cols = (n as f64).sqrt().ceil().max(1.0) as usize;
    let rows = n.div_ceil(cols).max(1);
    let (cw, ch) = (f64::from(w) / cols as f64, f64::from(h) / rows as f64);
    let mut ids = Vec::new();
    for i in 0..n {
        let (cx, cy) = ((i % cols) as f64 * cw, (i / cols) as f64 * ch);
        let cell = Rect::new(
            cx + cw * 0.15,
            cy + ch * 0.15,
            (cw * 0.7).min(360.0),
            (ch * 0.7).min(220.0),
        );
        let shape: Shape = match i % 9 {
            0 => Arrow::new(
                Point::new(cell.x, cell.y),
                Point::new(cell.right(), cell.bottom()),
            )
            .into(),
            1 => Rectangle {
                corner_radius: 10.0,
                ..Rectangle::new(cell)
            }
            .into(),
            2 => Ellipse::new(cell).into(),
            3 => Text::new(Point::new(cell.x, cell.y), "Sample label").into(),
            4 => Step::new(cell.center()).into(),
            5 => Line::new(
                Point::new(cell.x, cell.bottom()),
                Point::new(cell.right(), cell.y),
            )
            .into(),
            6 => Callout::new(
                Rect::new(cell.x, cell.y, cell.w, cell.h * 0.6),
                Point::new(cell.x + 10.0, cell.bottom()),
                "Look at this",
            )
            .into(),
            7 => Freehand::new(
                (0..40)
                    .map(|k| {
                        Point::new(
                            cell.x + cell.w * f64::from(k) / 40.0,
                            cell.center().y + cell.h * 0.4 * (f64::from(k) * 0.5).sin(),
                        )
                    })
                    .collect(),
            )
            .into(),
            _ => Highlight::new(Rect::new(cell.x, cell.y, cell.w, 30.0)).into(),
        };
        ids.push(add(&mut d, shape));
    }
    (d, ids)
}
