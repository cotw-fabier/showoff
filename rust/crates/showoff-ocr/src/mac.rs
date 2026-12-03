//! Vision (`VNRecognizeTextRequest`) on macOS. Every `unsafe` call of the
//! crate is in this module.
#![allow(unsafe_code)]

use std::ptr;

use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSData, NSDictionary};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::{Alpha, Image, NormRect, OcrError, PixelFormat, Pixels, TextLine, TextRecognizer};

/// Vision's text recognizer: the accurate level, automatic language
/// detection and language correction on. Holds nothing; each call makes its
/// own request, so one value can be used from any thread.
#[derive(Debug, Clone, Copy, Default)]
pub struct VisionRecognizer;

impl TextRecognizer for VisionRecognizer {
    fn recognize(&self, image: Image<'_>) -> Result<Vec<TextLine>, OcrError> {
        autoreleasepool(|_| recognize(image))
    }
}

fn recognize(image: Image<'_>) -> Result<Vec<TextLine>, OcrError> {
    let options = NSDictionary::new();
    let handler = match image {
        Image::Pixels(pixels) => {
            let cg_image = cg_image(&pixels)?;
            // SAFETY: `options` is an empty dictionary of the declared key
            // and value types. The handler retains the CGImage, whose pixel
            // buffer (borrowed from `pixels`) outlives the handler: both are
            // released before this function returns.
            unsafe {
                VNImageRequestHandler::initWithCGImage_options(
                    VNImageRequestHandler::alloc(),
                    &cg_image,
                    &options,
                )
            }
        }
        Image::Encoded(bytes) => {
            if bytes.is_empty() {
                return Err(OcrError::InvalidImage("no bytes".to_owned()));
            }
            VNImageRequestHandler::initWithData_options(
                VNImageRequestHandler::alloc(),
                &NSData::with_bytes(bytes),
                &options,
            )
        }
    };
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setAutomaticallyDetectsLanguage(true);
    request.setUsesLanguageCorrection(true);
    let base: &VNRequest = &request;
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|error| match image {
            // Vision says it could not decode the data; anything else is
            // the engine.
            Image::Encoded(_) => OcrError::InvalidImage(error.localizedDescription().to_string()),
            Image::Pixels(_) => OcrError::Engine(error.localizedDescription().to_string()),
        })?;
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
        // Vision's box is normalised with the origin at the bottom left.
        let bounds = NormRect {
            x: rect.origin.x,
            y: 1.0 - rect.origin.y - rect.size.height,
            w: rect.size.width,
            h: rect.size.height,
        };
        lines.push(TextLine {
            text,
            bounds,
            confidence: best.confidence(),
        });
    }
    Ok(crate::reading_order(lines))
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
    // outlives the provider and the CGImage: the caller releases both (and
    // the Vision handler holding the image) before the borrow ends. No
    // release callback is installed, so CoreGraphics never frees it.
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
