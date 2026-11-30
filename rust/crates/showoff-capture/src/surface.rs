//! A retained IOSurface holding captured pixels, and CPU access to them.

use std::ffi::c_void;

use screencapturekit::cm::IOSurface;

use crate::CaptureError;
use crate::geometry::PixelRect;

/// `'BGRA'`: 8 bits per channel, byte order B, G, R, A.
const FOURCC_BGRA: u32 = 0x4247_5241;

/// A retained `IOSurface` with captured pixels.
///
/// The pixels are 8-bit BGRA with premultiplied alpha, in GPU-shareable
/// memory. A capture of a display or a region is [opaque](Surface::is_opaque):
/// its alpha bytes are to be ignored. Nothing is copied until [`Surface::to_rgba8`] or
/// [`Surface::with_bgra`] is called. The surface is released on drop; it is
/// never recycled by the capture backend, so it can be kept as long as
/// needed.
pub struct Surface {
    inner: IOSurface,
    width_px: u32,
    height_px: u32,
    opaque: bool,
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("id", &self.inner.id())
            .field("width_px", &self.width_px)
            .field("height_px", &self.height_px)
            .field("opaque", &self.opaque)
            .finish()
    }
}

impl Surface {
    /// Wraps a surface produced by the capture backend.
    pub(crate) fn new(inner: IOSurface, opaque: bool) -> Result<Self, CaptureError> {
        if inner.pixel_format() != FOURCC_BGRA {
            return Err(CaptureError::Backend(format!(
                "captured surface has pixel format {:#010x}, expected BGRA",
                inner.pixel_format()
            )));
        }
        let (Ok(width_px), Ok(height_px)) =
            (u32::try_from(inner.width()), u32::try_from(inner.height()))
        else {
            return Err(CaptureError::Backend(
                "captured surface is too large".into(),
            ));
        };
        Ok(Self {
            inner,
            width_px,
            height_px,
            opaque,
        })
    }

    /// Whether the image is opaque by definition (a display or a region).
    ///
    /// The alpha bytes of such a surface are **not** all 255: the
    /// WindowServer leaves a few lower values where applications draw
    /// translucent content (measured: 12 to 18 pixels of a 3440x1440
    /// desktop, alpha 238). Draw it as opaque (`CALayer.isOpaque`, BGRX).
    /// The byte accessors here already return 255.
    #[must_use]
    pub fn is_opaque(&self) -> bool {
        self.opaque
    }

    /// Width in pixels.
    #[must_use]
    pub fn width_px(&self) -> u32 {
        self.width_px
    }

    /// Height in pixels.
    #[must_use]
    pub fn height_px(&self) -> u32 {
        self.height_px
    }

    /// Bytes from the start of one row to the start of the next. At least
    /// `4 * width_px`, usually more (rows are padded).
    #[must_use]
    pub fn bytes_per_row(&self) -> usize {
        self.inner.bytes_per_row()
    }

    /// The system-wide `IOSurfaceID`, for looking the surface up from another
    /// process or API (`IOSurfaceLookup`).
    #[must_use]
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    /// The `IOSurfaceRef`, borrowed: valid while `self` is alive, not
    /// retained for the caller.
    #[must_use]
    pub fn as_ptr(&self) -> *mut c_void {
        self.inner.as_ptr()
    }

    /// A **+1 retained** `IOSurfaceRef` for handing across the C ABI
    /// (`so_surface_take`). The receiver owns that retain and must balance it
    /// with `CFRelease` (in Swift: `Unmanaged<IOSurfaceRef>.fromOpaque(p)
    /// .takeRetainedValue()`). `self` keeps its own retain.
    #[must_use]
    pub fn to_retained_ptr(&self) -> *mut c_void {
        // SAFETY: `as_ptr` is a live, non-null IOSurfaceRef for as long as
        // `self.inner` exists, and IOSurfaceRef is a CoreFoundation type.
        unsafe { crate::sys::cf_retain(self.inner.as_ptr()) }
    }

    /// Calls `f` with the surface's bytes locked for reading: the whole
    /// allocation and the row stride. Row `y` starts at `y * stride`; a pixel
    /// is `[b, g, r, a]`, alpha premultiplied. These are the raw bytes: on
    /// an [opaque](Surface::is_opaque) surface ignore `a`.
    ///
    /// # Errors
    /// [`CaptureError::Backend`] if the surface cannot be locked.
    pub fn with_bgra<R>(&self, f: impl FnOnce(&[u8], usize) -> R) -> Result<R, CaptureError> {
        let guard = self
            .inner
            .lock_read_only()
            .map_err(|code| CaptureError::Backend(format!("IOSurfaceLock failed: {code}")))?;
        let stride = guard.bytes_per_row();
        // SAFETY: the read lock is held until `guard` drops at the end of
        // this function, after `f` returns, so the mapping stays valid and
        // in place. A captured still is written once by the WindowServer
        // before it is handed to us and nothing writes to it afterwards.
        let bytes = unsafe { guard.as_slice() }
            .ok_or_else(|| CaptureError::Backend("surface has no base address".into()))?;
        let needed = stride
            .checked_mul(self.height_px as usize)
            .filter(|n| *n <= bytes.len() && stride >= 4 * self.width_px as usize);
        if needed.is_none() {
            return Err(CaptureError::Backend(
                "surface layout is not packed BGRA".into(),
            ));
        }
        Ok(f(bytes, stride))
    }

    /// Copies the pixels out as tightly packed RGBA, 8 bits per channel,
    /// **straight (not premultiplied) alpha**, top row first: what a PNG
    /// encoder wants. `4 * width_px * height_px` bytes. Alpha is 255
    /// throughout for an [opaque](Surface::is_opaque) surface.
    ///
    /// # Errors
    /// [`CaptureError::Backend`] if the surface cannot be locked.
    pub fn to_rgba8(&self) -> Result<Vec<u8>, CaptureError> {
        let (w, h) = (self.width_px as usize, self.height_px as usize);
        self.with_bgra(|bytes, stride| {
            let mut out = vec![0u8; w * h * 4];
            for (src, dst) in bytes.chunks(stride).zip(out.chunks_exact_mut(w * 4)) {
                if self.opaque {
                    bgrx_to_rgba(&src[..w * 4], dst);
                } else {
                    bgra_premul_to_rgba_straight(&src[..w * 4], dst);
                }
            }
            out
        })
    }

    /// Copies the pixels out as tightly packed BGRA with premultiplied alpha,
    /// as captured, minus the row padding. Alpha is 255 throughout for an
    /// [opaque](Surface::is_opaque) surface.
    ///
    /// # Errors
    /// [`CaptureError::Backend`] if the surface cannot be locked.
    pub fn to_bgra8_premultiplied(&self) -> Result<Vec<u8>, CaptureError> {
        let (w, h) = (self.width_px as usize, self.height_px as usize);
        self.with_bgra(|bytes, stride| {
            let mut out = Vec::with_capacity(w * h * 4);
            for src in bytes.chunks(stride).take(h) {
                out.extend_from_slice(&src[..w * 4]);
            }
            if self.opaque {
                for px in out.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
            out
        })
    }

    /// The smallest rectangle holding every pixel that is not fully
    /// transparent, or `None` if the whole surface is transparent.
    pub(crate) fn alpha_bounds(&self) -> Result<Option<PixelRect>, CaptureError> {
        let (w, h) = (self.width_px as usize, self.height_px as usize);
        self.with_bgra(|bytes, stride| alpha_bounds(bytes, stride, w, h))
    }

    /// Copies `rect` into a new surface of exactly that size.
    pub(crate) fn crop(&self, rect: PixelRect) -> Result<Self, CaptureError> {
        let inside = rect.w > 0
            && rect.h > 0
            && rect
                .x
                .checked_add(rect.w)
                .is_some_and(|r| r <= self.width_px)
            && rect
                .y
                .checked_add(rect.h)
                .is_some_and(|b| b <= self.height_px);
        if !inside {
            return Err(CaptureError::Backend(
                "crop rectangle is outside the surface".into(),
            ));
        }
        let (x, y, w, h) = (
            rect.x as usize,
            rect.y as usize,
            rect.w as usize,
            rect.h as usize,
        );
        let out = IOSurface::create(w, h, FOURCC_BGRA, 4)
            .ok_or_else(|| CaptureError::Backend("IOSurface allocation failed".into()))?;
        self.with_bgra(|bytes, stride| {
            let mut guard = out
                .lock_read_write()
                .map_err(|code| CaptureError::Backend(format!("IOSurfaceLock failed: {code}")))?;
            let out_stride = guard.bytes_per_row();
            let (Some(base), true) = (guard.base_address_mut(), out_stride >= w * 4) else {
                return Err(CaptureError::Backend(
                    "new surface has no usable memory".into(),
                ));
            };
            for row in 0..h {
                let src = &bytes[(y + row) * stride + x * 4..][..w * 4];
                // SAFETY: `out` is a w x h BGRA surface we just created and
                // hold locked for writing; row `row < h` starts at
                // `row * out_stride` and has at least `w * 4` bytes
                // (`out_stride >= w * 4`, checked above). `src` is a
                // different allocation, so the ranges cannot overlap.
                unsafe {
                    base.add(row * out_stride)
                        .copy_from_nonoverlapping(src.as_ptr(), w * 4);
                }
            }
            Ok(())
        })??;
        Self::new(out, self.opaque)
    }
}

/// Bounding box of the pixels whose alpha is not zero, in a BGRA buffer of
/// `w` x `h` pixels with `stride` bytes per row.
fn alpha_bounds(bytes: &[u8], stride: usize, w: usize, h: usize) -> Option<PixelRect> {
    let alpha = |x: usize, y: usize| bytes[y * stride + x * 4 + 3];
    let row_has = |y: usize| (0..w).any(|x| alpha(x, y) != 0);
    let top = (0..h).find(|y| row_has(*y))?;
    let bottom = (top..h).rev().find(|y| row_has(*y))?;
    // Each row only has to beat the best edge found so far, so the scan
    // touches little more than the transparent margins.
    let (mut left, mut right) = (w, 0);
    for y in top..=bottom {
        if let Some(x) = (0..left).find(|x| alpha(*x, y) != 0) {
            left = x;
        }
        if let Some(x) = (right..w).rev().find(|x| alpha(*x, y) != 0) {
            right = x;
        }
    }
    let px = |v: usize| u32::try_from(v).ok();
    Some(PixelRect {
        x: px(left)?,
        y: px(top)?,
        w: px(right.checked_sub(left)? + 1)?,
        h: px(bottom - top + 1)?,
    })
}

/// Converts one row, ignoring the source alpha. Same lengths, multiples of 4.
fn bgrx_to_rgba(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
    {
        *d = [s[2], s[1], s[0], 255];
    }
}

/// Converts one row. `src` and `dst` have the same length, a multiple of 4.
fn bgra_premul_to_rgba_straight(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
    {
        let a = s[3];
        if a == 255 {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        } else if a == 0 {
            d.fill(0);
        } else {
            let a16 = u16::from(a);
            let un = |c: u8| -> u8 {
                let v = (u16::from(c) * 255 + a16 / 2) / a16;
                // Clamped to 255 on the line itself.
                #[allow(clippy::cast_possible_truncation)]
                let v = v.min(255) as u8;
                v
            };
            d[0] = un(s[2]);
            d[1] = un(s[1]);
            d[2] = un(s[0]);
            d[3] = a;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_pixels_only_swap_channels() {
        let src = [10, 20, 30, 255, 0, 0, 0, 255];
        let mut dst = [0u8; 8];
        bgra_premul_to_rgba_straight(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn premultiplied_is_undone() {
        // Half-transparent white, premultiplied: (128,128,128,128).
        let src = [128, 128, 128, 128, 0, 0, 64, 128, 9, 9, 9, 0];
        let mut dst = [0u8; 12];
        bgra_premul_to_rgba_straight(&src, &mut dst);
        assert_eq!(&dst[0..4], &[255, 255, 255, 128]);
        assert_eq!(&dst[4..8], &[128, 0, 0, 128]);
        assert_eq!(&dst[8..12], &[0, 0, 0, 0]);
    }

    #[test]
    fn opaque_rows_ignore_alpha() {
        let src = [10, 20, 30, 238, 1, 2, 3, 0];
        let mut dst = [0u8; 8];
        bgrx_to_rgba(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn out_of_gamut_premultiplied_clamps() {
        let src = [200, 200, 200, 100];
        let mut dst = [0u8; 4];
        bgra_premul_to_rgba_straight(&src, &mut dst);
        assert_eq!(dst, [255, 255, 255, 100]);
    }

    #[test]
    fn alpha_bounds_finds_the_content() {
        // 5x4, stride 24 (one pixel of padding), content at x 1..=3, y 1..=2.
        let (w, h, stride) = (5, 4, 24);
        let mut bytes = vec![0u8; stride * h];
        for (x, y) in [(1, 2), (3, 1), (2, 1)] {
            bytes[y * stride + x * 4 + 3] = 7;
        }
        // Padding bytes must be ignored.
        bytes[20 + 3] = 255;
        assert_eq!(
            alpha_bounds(&bytes, stride, w, h),
            Some(PixelRect {
                x: 1,
                y: 1,
                w: 3,
                h: 2
            })
        );
        assert_eq!(alpha_bounds(&vec![0u8; stride * h], stride, w, h), None);
        let full = vec![255u8; stride * h];
        assert_eq!(
            alpha_bounds(&full, stride, w, h),
            Some(PixelRect {
                x: 0,
                y: 0,
                w: 5,
                h: 4
            })
        );
    }

    #[test]
    fn crop_copies_exactly_the_rectangle() {
        let io = IOSurface::create(4, 3, FOURCC_BGRA, 4).expect("create");
        {
            let mut guard = io.lock_read_write().expect("lock");
            let stride = guard.bytes_per_row();
            let ptr = guard.base_address_mut().expect("base");
            for y in 0..3u8 {
                for x in 0..4u8 {
                    // SAFETY (test): inside the locked 4x3 BGRA allocation.
                    unsafe {
                        let px = ptr.add(usize::from(y) * stride + usize::from(x) * 4);
                        px.copy_from_nonoverlapping([x, y, 0, 255].as_ptr(), 4);
                    }
                }
            }
        }
        let surface = Surface::new(io, false).expect("bgra");
        let cut = surface
            .crop(PixelRect {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
            })
            .expect("crop");
        assert_eq!((cut.width_px(), cut.height_px()), (2, 2));
        let bgra = cut.to_bgra8_premultiplied().expect("bytes");
        assert_eq!(
            bgra,
            [1, 1, 0, 255, 2, 1, 0, 255, 1, 2, 0, 255, 2, 2, 0, 255]
        );
        assert!(
            surface
                .crop(PixelRect {
                    x: 3,
                    y: 0,
                    w: 2,
                    h: 1
                })
                .is_err()
        );
        assert_eq!(
            surface.alpha_bounds().expect("bounds"),
            Some(PixelRect {
                x: 0,
                y: 0,
                w: 4,
                h: 3
            })
        );
    }

    #[test]
    fn surface_round_trip_and_retain() {
        // Needs no permission: a surface we create ourselves.
        let Some(io) = IOSurface::create(3, 2, FOURCC_BGRA, 4) else {
            panic!("IOSurface::create failed");
        };
        {
            let mut guard = io.lock_read_write().expect("lock");
            let stride = guard.bytes_per_row();
            let ptr = guard.base_address_mut().expect("base");
            // SAFETY (test): the surface is locked for writing and row 1,
            // pixel 2 lies inside its 3x2 BGRA allocation.
            unsafe {
                let px = ptr.add(stride + 2 * 4);
                px.copy_from_nonoverlapping([1u8, 2, 3, 255].as_ptr(), 4);
            }
        }
        let surface = Surface::new(io, false).expect("bgra");
        assert_eq!((surface.width_px(), surface.height_px()), (3, 2));
        let rgba = surface.to_rgba8().expect("rgba");
        assert_eq!(rgba.len(), 3 * 2 * 4);
        assert_eq!(&rgba[(3 + 2) * 4..(3 + 2) * 4 + 4], &[3, 2, 1, 255]);
        let bgra = surface.to_bgra8_premultiplied().expect("bgra");
        assert_eq!(&bgra[(3 + 2) * 4..(3 + 2) * 4 + 4], &[1, 2, 3, 255]);

        let extra = surface.to_retained_ptr();
        assert_eq!(extra, surface.as_ptr());
        // SAFETY (test): balances the retain taken on the line above.
        drop(unsafe { IOSurface::from_raw(extra) });
    }
}
