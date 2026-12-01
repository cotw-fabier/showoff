//! The annotation model: objects, the document, commands with undo and redo,
//! step numbering, hit testing, and lowering to an engine-neutral scene.
//!
//! Pure Rust: no engine, no `unsafe`, no I/O. Spec sections 2.4 and 5.4.
//!
//! - [`Document`]: base image size, optional crop, ordered [`Object`]s. All
//!   geometry is in base-image pixels.
//! - [`Command`]: every edit. Apply them through a [`History`] for undo and
//!   redo, or straight to a document with [`Document::apply`].
//! - Step badges store no number; [`Document::step_number`] derives it.
//! - [`Document::object_at`] and [`Document::bounds`] estimate the size of
//!   text. [`Document::bounds_with`] and [`Document::objects_at_with`] take
//!   a [`TextMeasure`]; `showoff-craft` supplies the engine's, and wraps
//!   both as `measured_bounds` and `hit_test` for the editor.
//! - [`lower()`] / [`lower_with()`] turn a document into a [`Scene`], which
//!   `showoff-craft` renders with FilmCraft; [`lower_at()`] draws lasers at
//!   a given time.
//! - [`outline()`] turns one object into a display list of [`Prim`]s (M6:
//!   the live overlay painted by Swift), from the same geometry.
//!
//! # JSON
//!
//! Documents and commands serialise with serde to plain snake_case JSON,
//! tagged on `kind`; colours are `"#rrggbbaa"` strings, rectangles are
//! `{"x","y","w","h"}`, object ids are integers. Style fields may be left
//! out on input and take their defaults; unknown keys are ignored. Video
//! timing (`in_us`, `out_us`, `keys` on an object, see [`Ease`], [`Key`],
//! [`Transform`]) is left out of the JSON when unset, and stills ignore it.
//!
//! ```
//! use showoff_annot::{Command, Document, History};
//! let mut h = History::new(Document::new(800, 600, 2.0));
//! let cmd: Command = serde_json::from_str(
//!     r#"{"kind":"add","shape":{"kind":"step","center":{"x":40,"y":40}}}"#,
//! ).unwrap();
//! let id = h.apply(&cmd).unwrap().unwrap();
//! assert_eq!(h.document().step_number(id), Some(1));
//! assert!(h.undo());
//! assert!(h.document().objects.is_empty());
//! ```

mod color;
mod command;
pub mod display;
mod document;
mod geom;
mod history;
pub mod lower;
mod measure;
mod object;
pub mod outline;
mod timing;

pub use color::Color;
pub use command::{Command, CommandError};
pub use display::{Prim, outline, outline_with};
pub use document::{BaseImage, DOCUMENT_VERSION, Document, DocumentError};
pub use geom::{Point, Rect};
pub use history::{DEFAULT_UNDO_LIMIT, History};
pub use lower::{
    LaserSlice, Scene, laser_layers, laser_slices, lower, lower_at, lower_with, lower_with_at,
};
pub use measure::{EstimatedText, TextExtent, TextMeasure};
pub use object::{
    Arrow, ArrowHead, Blur, CALLOUT_PADDING, Callout, CalloutLayout, Ellipse, Freehand, Highlight,
    LASER_BANDS, LASER_GLOW_ALPHA, LASER_GLOW_RADIUS, LASER_TRAIL_WIDTH, Laser, LaserFrame,
    LaserPoint, Line, Live, Object, ObjectId, Owner, Pixelate, Rectangle, RegionShape, Shape,
    Spotlight, Step, Stroke, TEXT_ASCENT, TEXT_AVG_ADVANCE, TEXT_CAP_HEIGHT, TEXT_LINE_HEIGHT,
    TEXT_PLATE_PADDING, Text, estimate_text_size,
};
pub use timing::{ANIMATED_PROPS, Ease, Key, Transform, evaluate, locate, normalize_keys};
