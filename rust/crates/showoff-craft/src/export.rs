//! Export: a still to pixels ([`render_still`]), and an edited video to a
//! file ([`export`]: MP4, GIF, animated WebP, M4A or WAV; wave
//! 20261130221546 decisions 10 and 11).
//!
//! The media export goes through the engine's own exporter
//! (`filmcraft-export`, the code behind `file.exportMedia`): a preset is
//! turned into `file.exportMedia` parameters and resolved by the engine's
//! parser, frames are composited by the GPU export renderer registered here
//! ([`register_export`]), and progress and cancel come from the engine
//! job's shared state. Animated WebP (which the engine does not have) and
//! GIF (whose engine encoder is slow and stores whole frames) take the
//! engine's rendered frames (a raw Targa sequence handed over in memory)
//! and are written by [`crate::AnimatedWebp`] and [`AnimatedGif`].

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use showoff_annot::Document;

use crate::error::CraftError;
use crate::image::Image;
use crate::project::StillProject;

mod frames;
mod gif;
mod media;

use crate::video::project::VideoProject;
pub use gif::{AnimatedGif, GifError};
use media::export_sequence;
pub use media::{
    ExportError, ExportFormat, ExportPreset, VideoCodec, animation_tolerance, output_size,
    register_export,
};

/// Export `project`'s sequence with `preset` to `path` (the caller picks
/// the name; [`ExportFormat::extension`] gives the extension).
///
/// Blocks until the file is written: call it from the engine worker or a
/// job thread. `progress(fraction, eta_seconds)` is called about four times
/// a second from this thread. Setting `cancel` stops the export within a
/// batch of frames and returns [`ExportError::Cancelled`]; a partial file
/// is removed. The export reads a snapshot of the project taken when it
/// starts, through its own media decoders, so the preview and later edits
/// do not affect it.
pub fn export(
    project: &VideoProject,
    preset: &ExportPreset,
    path: &Path,
    progress: impl Fn(f64, Option<f64>),
    cancel: &AtomicBool,
) -> Result<PathBuf, ExportError> {
    export_sequence(
        project.session(),
        project.sequence(),
        preset,
        path,
        progress,
        cancel,
    )
}

/// Render `doc` over the image at `base` at full pixel size (the crop, or
/// the whole image).
///
/// Uses the engine's CPU reference renderer, the one behind its own still
/// export: no GPU is needed and the result does not depend on the machine.
/// Pixels nothing is drawn on come out equal to the source PNG's, alpha
/// included. The preview's GPU path agrees with this to within one 8-bit
/// step (see the crate's tests).
///
/// Blocks for the whole render (about 10 ms a megapixel plus the PNG
/// decode); call it from a worker.
pub fn render_still(doc: &Document, base: &Path) -> Result<Image, CraftError> {
    StillProject::open(doc, base)?.render_cpu()
}

impl StillProject {
    /// Render the still on the engine's CPU path.
    pub(crate) fn render_cpu(&self) -> Result<Image, CraftError> {
        let image = self
            .session()
            .try_render_program_at(1.0, self.time())
            .map_err(|e| CraftError::Engine {
                command: "render",
                message: e.to_string(),
            })?;
        let (w, h) = self.output_size();
        if (image.w, image.h) != (w as usize, h as usize) {
            return Err(CraftError::Plan(format!(
                "the engine rendered {}x{}, expected {w}x{h}",
                image.w, image.h
            )));
        }
        Ok(Image {
            width_px: w,
            height_px: h,
            rgba: image.to_rgba8(),
        })
    }
}

#[cfg(test)]
mod tests;
