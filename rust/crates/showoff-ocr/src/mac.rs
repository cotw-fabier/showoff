//! Vision (`VNRecognizeTextRequest`) on macOS. Every `unsafe` call of the
//! crate is in this module.
#![allow(unsafe_code)]

use std::ptr;

use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapInfo, CGColorRenderingIntent,
    CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGInterpolationQuality,
    kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSDictionary};
use objc2_image_io::CGImageSource;
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::{Alpha, Image, NormRect, OcrError, PixelFormat, Pixels, TextLine, TextRecognizer};

/// Below this median line height (box height in pixels of the first pass),
/// Vision splits a line into word-sized pieces and misreads glyphs at their
/// edges: the picture is enlarged and read again. Terminal text at 1x (12 to
/// 16 px boxes) is well below it; the same text at 2x (about 28 px) reads
/// whole either way.
const SMALL_TEXT_PX: f64 = 26.0;
/// The line height the enlarged picture aims at.
const TARGET_TEXT_PX: f64 = 40.0;
/// The most a picture is enlarged.
const MAX_SCALE: f64 = 4.0;
/// The most pixels an enlarged picture may have (a 1080p display enlarged
/// about 2.2 times).
const MAX_SCALED_PIXELS: f64 = 10_000_000.0;
/// A picture this small with no text found is read again at twice the size,
/// since text too small for the first pass leaves no height to go by.
const SMALL_PICTURE_PIXELS: f64 = 1_000_000.0;

/// Vision's text recognizer: the accurate level, automatic language
/// detection and language correction on. Small text is enlarged before it is
/// read, and Vision's pieces are put back together into lines (see
/// [`crate::assemble_lines`]). Holds nothing; each call makes its own
/// request, so one value can be used from any thread.
#[derive(Debug, Clone, Copy, Default)]
pub struct VisionRecognizer;

impl TextRecognizer for VisionRecognizer {
    fn recognize(&self, image: Image<'_>) -> Result<Vec<TextLine>, OcrError> {
        autoreleasepool(|_| recognize(image))
    }
}

fn recognize(image: Image<'_>) -> Result<Vec<TextLine>, OcrError> {
    let picture = match image {
        Image::Pixels(pixels) => cg_image(&pixels)?,
        Image::Encoded(bytes) => decode(bytes)?,
    };
    let (w, h) = (
        CGImage::width(Some(&picture)) as f64,
        CGImage::height(Some(&picture)) as f64,
    );
    if w < 1.0 || h < 1.0 {
        return Err(OcrError::InvalidImage("the image is empty".to_owned()));
    }
    let first = observe(&picture)?;
    let Some(scale) = enlargement(&first, w, h) else {
        return Ok(crate::assemble_lines(first, w / h));
    };
    let second = observe(&*scaled(&picture, w, h, scale)?)?;
    Ok(crate::best_rows(
        crate::assemble_lines(first, w / h),
        crate::assemble_lines(second, w / h),
    ))
}

/// How much to enlarge a `w` x `h` picture whose first reading gave
/// `pieces`, or `None` to keep that reading.
fn enlargement(pieces: &[TextLine], w: f64, h: f64) -> Option<f64> {
    let room = (MAX_SCALED_PIXELS / (w * h)).sqrt().min(MAX_SCALE);
    if room < 1.25 {
        return None;
    }
    if pieces.is_empty() {
        return (w * h <= SMALL_PICTURE_PIXELS).then_some(2.0_f64.min(room));
    }
    let mut heights: Vec<f64> = pieces.iter().map(|p| p.bounds.h * h).collect();
    heights.sort_by(f64::total_cmp);
    let median = heights[heights.len() / 2];
    if median >= SMALL_TEXT_PX || median <= 0.0 {
        return None;
    }
    let scale = (TARGET_TEXT_PX / median).min(room);
    (scale >= 1.25).then_some(scale)
}

/// Run Vision on `picture`. The pieces come back as Vision gives them: boxes
/// as fractions of the picture, origin at the top left, in no useful order.
fn observe(picture: &CGImage) -> Result<Vec<TextLine>, OcrError> {
    let options = NSDictionary::new();
    // SAFETY: `options` is an empty dictionary of the declared key and value
    // types. The handler retains the CGImage; any pixel buffer it borrows
    // (see `cg_image`) outlives the handler, which is released before
    // `recognize` returns.
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            picture,
            &options,
        )
    };
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setAutomaticallyDetectsLanguage(true);
    request.setUsesLanguageCorrection(true);
    // Read text of any size: the size cut-off is ours (`enlargement`).
    request.setMinimumTextHeight(0.0);
    let base: &VNRequest = &request;
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|error| OcrError::Engine(error.localizedDescription().to_string()))?;
    let Some(observations) = request.results() else {
        return Ok(Vec::new());
    };
    let mut lines = Vec::with_capacity(observations.count());
    for observation in observations.iter() {
        let Some(best) = observation.topCandidates(1).firstObject() else {
            continue;
        };
        let text = best.string().to_string();
        if text.trim().is_empty() {
            continue;
        }
        // SAFETY: a plain getter returning a CGRect by value; the
        // observation is alive for the call.
        let rect = unsafe { observation.boundingBox() };
        // Vision's box is normalised with the origin at the bottom left, and
        // can stray a hair outside the picture: clamp it to 0..1.
        let left = rect.origin.x.clamp(0.0, 1.0);
        let right = (rect.origin.x + rect.size.width).clamp(0.0, 1.0);
        let top = (1.0 - rect.origin.y - rect.size.height).clamp(0.0, 1.0);
        let bottom = (1.0 - rect.origin.y).clamp(0.0, 1.0);
        let bounds = NormRect {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        };
        lines.push(TextLine {
            text,
            bounds,
            confidence: best.confidence(),
        });
    }
    Ok(lines)
}

/// The first image in an encoded file.
fn decode(bytes: &[u8]) -> Result<CFRetained<CGImage>, OcrError> {
    if bytes.is_empty() {
        return Err(OcrError::InvalidImage("no bytes".to_owned()));
    }
    let data = CFData::from_bytes(bytes);
    // SAFETY: a valid CFData; no options.
    let source = unsafe { CGImageSource::with_data(&data, None) }
        .ok_or_else(|| OcrError::InvalidImage("not an image file".to_owned()))?;
    // SAFETY: a valid image source; index 0 is checked by ImageIO, which
    // returns null when there is no image; no options.
    unsafe { source.image_at_index(0, None) }
        .ok_or_else(|| OcrError::InvalidImage("the image file cannot be decoded".to_owned()))
}

/// `picture` drawn `scale` times larger with high-quality interpolation,
/// into opaque sRGB.
fn scaled(picture: &CGImage, w: f64, h: f64, scale: f64) -> Result<CFRetained<CGImage>, OcrError> {
    let (sw, sh) = ((w * scale).round() as usize, (h * scale).round() as usize);
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    let space = CGColorSpace::with_name(Some(srgb))
        .ok_or_else(|| OcrError::Engine("no sRGB colour space".to_owned()))?;
    // SAFETY: a null buffer asks CoreGraphics to allocate and own one of
    // `sh` rows of `sw * 4` bytes (stride 0 means "work it out"); 8 bits x 4
    // channels, RGBX, is a supported combination.
    let context = unsafe {
        CGBitmapContextCreate(
            ptr::null_mut(),
            sw,
            sh,
            8,
            0,
            Some(&space),
            CGImageAlphaInfo::NoneSkipLast.0,
        )
    }
    .ok_or_else(|| OcrError::Engine("CGBitmapContextCreate failed".to_owned()))?;
    let ctx = Some(&*context);
    // Transparent parts of the picture land on white.
    CGContext::set_rgb_fill_color(ctx, 1.0, 1.0, 1.0, 1.0);
    let all = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(sw as f64, sh as f64));
    CGContext::fill_rect(ctx, all);
    CGContext::set_interpolation_quality(ctx, CGInterpolationQuality::High);
    CGContext::draw_image(ctx, all, Some(picture));
    CGBitmapContextCreateImage(ctx)
        .ok_or_else(|| OcrError::Engine("CGBitmapContextCreateImage failed".to_owned()))
}

/// A CGImage over the caller's pixels, without copying them.
fn cg_image(pixels: &Pixels<'_>) -> Result<CFRetained<CGImage>, OcrError> {
    pixels.validate()?;
    let (w, h) = (pixels.width as usize, pixels.height as usize);
    let len = pixels.stride * (h - 1) + w * 4;
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    let space = CGColorSpace::with_name(Some(srgb))
        .ok_or_else(|| OcrError::Engine("no sRGB colour space".to_owned()))?;
    // CGImageAlphaInfo values, then kCGBitmapByteOrder32Little for BGRA.
    let alpha = match (pixels.format, pixels.alpha) {
        (PixelFormat::Bgra8, Alpha::Premultiplied) => 2, // PremultipliedFirst
        (PixelFormat::Bgra8, Alpha::Straight) => 4,      // First
        (PixelFormat::Bgra8, Alpha::Opaque) => 6,        // NoneSkipFirst
        (PixelFormat::Rgba8, Alpha::Premultiplied) => 1, // PremultipliedLast
        (PixelFormat::Rgba8, Alpha::Straight) => 3,      // Last
        (PixelFormat::Rgba8, Alpha::Opaque) => 5,        // NoneSkipLast
    };
    let order = match pixels.format {
        PixelFormat::Bgra8 => 2 << 12,
        PixelFormat::Rgba8 => 0,
    };
    // SAFETY: `pixels.data` is valid for `len` bytes (validated above) and
    // outlives the provider and the CGImage: `recognize` releases both (and
    // the Vision handlers and the enlarged copy drawn from the image) before
    // the borrow ends. No release callback is installed, so CoreGraphics
    // never frees it.
    let provider = unsafe {
        CGDataProvider::with_data(ptr::null_mut(), pixels.data.as_ptr().cast(), len, None)
    }
    .ok_or_else(|| OcrError::Engine("CGDataProviderCreateWithData failed".to_owned()))?;
    // SAFETY: the geometry matches the provider's buffer (8 bits x 4
    // channels, `stride` bytes a row, `len` bytes in all); `decode` may be
    // null.
    unsafe {
        CGImage::new(
            w,
            h,
            8,
            32,
            pixels.stride,
            Some(&space),
            CGBitmapInfo(alpha | order),
            Some(&provider),
            ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or_else(|| OcrError::Engine("CGImageCreate failed".to_owned()))
}

#[cfg(test)]
#[path = "mac_tests.rs"]
mod tests;
