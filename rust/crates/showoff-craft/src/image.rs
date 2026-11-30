//! A rendered still.

/// Pixels of a rendered still: straight (not premultiplied) sRGB RGBA, 8
/// bits a channel, rows top to bottom, no padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// `width_px * height_px * 4` bytes, RGBA.
    pub rgba: Vec<u8>,
}

impl Image {
    /// The pixel at (`x`, `y`) as `[r, g, b, a]`, or `None` outside the
    /// image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width_px || y >= self.height_px {
            return None;
        }
        let i = (y as usize * self.width_px as usize + x as usize) * 4;
        self.rgba.get(i..i + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }
}
