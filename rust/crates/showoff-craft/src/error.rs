//! The crate's error type.

/// Why the engine adapter could not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum CraftError {
    /// An engine command failed. Names the command, never its payload.
    #[error("engine command `{command}` failed: {message}")]
    Engine {
        /// The FilmCraft command id.
        command: &'static str,
        /// The engine's message.
        message: String,
    },
    /// An engine command answered without the field the adapter needs.
    #[error("engine command `{command}` returned no `{field}`")]
    EngineReply {
        /// The FilmCraft command id.
        command: &'static str,
        /// The missing field.
        field: &'static str,
    },
    /// The base image could not be read by the engine.
    #[error("cannot read the base image: {0}")]
    BaseImage(String),
    /// The document was made for an image of another size.
    #[error(
        "the document is for a {doc_w}x{doc_h} image but the base image is {image_w}x{image_h}"
    )]
    SizeMismatch {
        /// Width in the document.
        doc_w: u32,
        /// Height in the document.
        doc_h: u32,
        /// Width of the image file.
        image_w: u32,
        /// Height of the image file.
        image_h: u32,
    },
    /// The engine planned a frame in a form the preview cannot draw.
    #[error("the engine planned the frame on its fallback path: {0}")]
    Plan(String),
    /// No usable GPU, or the device was lost.
    #[error("GPU: {0}")]
    Gpu(String),
    /// A media file could not be read, or is not in the project.
    #[error("media: {0}")]
    Media(String),
    /// An IOSurface or its Metal texture could not be made.
    #[error("IOSurface: {0}")]
    Surface(String),
}
