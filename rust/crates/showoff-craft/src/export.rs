//! Rendering a still for export.

use std::path::Path;

use showoff_annot::Document;

use crate::error::CraftError;
use crate::image::Image;
use crate::project::StillProject;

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
