//! Export destinations and still-image encoding.
//!
//! - [`encode`] turns a BGRA or RGBA pixel buffer into PNG, JPEG or WebP.
//! - [`Destination`] is where a finished export goes; [`Clipboard`] and
//!   [`FileDest`] are the two v1 destinations and [`Destinations`] is the
//!   table they register in (spec section 5.6).
//!
//! Platform calls (`unsafe`) are confined to the private `sys` module.

mod clipboard;
mod dest;
mod encode;
mod error;
mod file;
mod image;
mod sys;

pub use clipboard::{Clipboard, ClipboardSnapshot, FILE_URL_TYPE};
pub use dest::{Destination, Destinations, Export, Progress, SendFuture, Sent};
pub use encode::{
    DEFAULT_JPEG_QUALITY, EncodeOptions, Format, PngDeflate, PngFilter, PngOptions, encode,
    encode_imageio, encode_with,
};
pub use error::DestError;
pub use file::{
    DEFAULT_NAME_TEMPLATE, FileDest, LocalTime, local_time, render_name, write_new, write_replace,
};
pub use image::{AlphaMode, ColorProfile, Image, ImageRef, PixelFormat};
