//! Every `unsafe` call this crate makes: ImageIO and CoreGraphics for
//! encoding and colour profiles, and `localtime_r`. The pasteboard calls are
//! safe bindings but live here too, so the platform surface is one file.
#![allow(unsafe_code)]

use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CFURL,
    CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext,
    CGDataProvider, CGImage, CGImageAlphaInfo, kCGColorSpaceDisplayP3, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSData, NSString};
use objc2_image_io::{
    CGImageDestination, CGImageSource, kCGImageDestinationLossyCompressionQuality,
    kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceShouldCache, kCGImageSourceThumbnailMaxPixelSize,
};

use crate::decode::Decoded;
use crate::error::DestError;
use crate::image::{AlphaMode, ColorProfile, Image, ImageRef, PixelFormat};

/// A calendar time in the user's time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    /// Four-digit year.
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    /// 0 to 23.
    pub hour: u32,
    /// 0 to 59.
    pub minute: u32,
    /// 0 to 60.
    pub second: u32,
}

/// Breaks a Unix time into the user's local calendar time.
pub(crate) fn local_time(unix_secs: i64) -> Option<LocalTime> {
    let t: libc::time_t = unix_secs;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid for the call; `localtime_r` writes
    // only into `tm` and is the thread-safe variant.
    let filled = unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) };
    if filled.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` returned non-null, so it initialised `tm`; the
    // buffer was zeroed beforehand in any case, and all-zero is a valid `tm`.
    let tm = unsafe { tm.assume_init() };
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: u32::try_from(tm.tm_mon + 1).ok()?,
        day: u32::try_from(tm.tm_mday).ok()?,
        hour: u32::try_from(tm.tm_hour).ok()?,
        minute: u32::try_from(tm.tm_min).ok()?,
        second: u32::try_from(tm.tm_sec).ok()?,
    })
}

fn color_space(color: &ColorProfile) -> Option<CFRetained<CGColorSpace>> {
    // SAFETY: the two names are immutable CFString constants exported by
    // CoreGraphics, valid for the life of the process.
    let (srgb, p3) = unsafe { (kCGColorSpaceSRGB, kCGColorSpaceDisplayP3) };
    match color {
        ColorProfile::Unspecified | ColorProfile::Srgb => CGColorSpace::with_name(Some(srgb)),
        ColorProfile::DisplayP3 => CGColorSpace::with_name(Some(p3)),
        ColorProfile::Icc(bytes) => {
            let data = CFData::from_bytes(bytes);
            let data: &CFType = data.as_ref();
            // SAFETY: the argument is a CFData, one of the two types the
            // function accepts; it copies what it needs before returning.
            unsafe { CGColorSpace::with_icc_data(Some(data)) }
                .or_else(|| CGColorSpace::with_name(Some(srgb)))
        }
    }
}

/// The system's Display P3 ICC profile, fetched once.
pub(crate) fn display_p3_icc() -> Option<&'static [u8]> {
    static ICC: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    ICC.get_or_init(|| {
        let space = color_space(&ColorProfile::DisplayP3)?;
        let data = CGColorSpace::icc_data(Some(&space))?;
        Some(data.to_vec())
    })
    .as_deref()
}

/// Encodes through ImageIO. `uti` names the format; `quality` is 0 to 1 for
/// lossy formats.
pub(crate) fn imageio_encode(
    image: ImageRef<'_>,
    uti: &str,
    quality: Option<f64>,
) -> Result<Vec<u8>, String> {
    image.validate().map_err(|e| e.to_string())?;
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let len = image.stride * (h - 1) + w * 4;
    let space = color_space(image.color).ok_or("no colour space")?;
    // CGImageAlphaInfo values, then kCGBitmapByteOrder32Little for BGRA.
    let alpha = match (image.format, image.alpha) {
        (PixelFormat::Bgra8, AlphaMode::Premultiplied) => 2, // PremultipliedFirst
        (PixelFormat::Bgra8, AlphaMode::Straight) => 4,      // First
        (PixelFormat::Bgra8, AlphaMode::Opaque) => 6,        // NoneSkipFirst
        (PixelFormat::Rgba8, AlphaMode::Premultiplied) => 1, // PremultipliedLast
        (PixelFormat::Rgba8, AlphaMode::Straight) => 3,      // Last
        (PixelFormat::Rgba8, AlphaMode::Opaque) => 5,        // NoneSkipLast
    };
    let order = match image.format {
        PixelFormat::Bgra8 => 2 << 12,
        PixelFormat::Rgba8 => 0,
    };
    // SAFETY: `image.data` is valid for `len` bytes (validated above) and
    // outlives the provider: the provider, the CGImage and the destination
    // are all released before this function returns, and no release
    // callback is installed, so CoreGraphics never frees the buffer.
    let provider = unsafe {
        CGDataProvider::with_data(ptr::null_mut(), image.data.as_ptr().cast(), len, None)
    }
    .ok_or("CGDataProviderCreateWithData failed")?;
    // SAFETY: geometry matches the provider's buffer (8 bits x 4 channels,
    // `stride` bytes per row, `len` bytes in total); `decode` may be null.
    let cg_image = unsafe {
        CGImage::new(
            w,
            h,
            8,
            32,
            image.stride,
            Some(&space),
            CGBitmapInfo(alpha | order),
            Some(&provider),
            ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or("CGImageCreate failed")?;
    let out = CFMutableData::new(None, 0).ok_or("CFDataCreateMutable failed")?;
    let uti = CFString::from_str(uti);
    // SAFETY: `out` is a growable CFMutableData and `uti` a CFString; no
    // options dictionary is passed.
    let dest = unsafe { CGImageDestination::with_data(&out, &uti, 1, None) }
        .ok_or("ImageIO cannot write this type")?;
    let properties = quality.map(|q| {
        let number = CFNumber::new_f64(q.clamp(0.0, 1.0));
        // SAFETY: the key is an immutable CFString constant exported by ImageIO.
        let key = unsafe { kCGImageDestinationLossyCompressionQuality };
        CFDictionary::<CFString, CFNumber>::from_slices(&[key], &[&*number])
    });
    // SAFETY: the dictionary, when present, maps a CFString key to a
    // CFNumber, which is what ImageIO expects for this key.
    unsafe { dest.add_image(&cg_image, properties.as_deref().map(|d| d.as_opaque())) };
    // SAFETY: exactly one image was added, matching the count given above.
    if !unsafe { dest.finalize() } {
        return Err("CGImageDestinationFinalize failed".into());
    }
    Ok(out.to_vec())
}

/// Decodes an image file through ImageIO into sRGB RGBA pixels, orientation
/// applied, refusing one with a side over `max_side` before decoding.
pub(crate) fn imageio_decode(path: &Path, max_side: u32) -> Result<Decoded, DestError> {
    let unsupported =
        |why: &str| DestError::UnsupportedFormat(format!("{}: {why}", path.display()));
    let url = CFURL::from_file_path(path).ok_or_else(|| unsupported("not a file URL"))?;
    // SAFETY: `url` is a file CFURL; no options dictionary is passed.
    let source = unsafe { CGImageSource::with_url(&url, None) }
        .ok_or_else(|| unsupported("ImageIO cannot open it"))?;
    // SAFETY: `source` is a valid image source.
    let (count, uti) = unsafe { (source.count(), source.r#type()) };
    let uti = uti.map(|t| t.to_string()).unwrap_or_default();
    if count == 0 || uti.is_empty() {
        return Err(unsupported("not an image"));
    }
    // HEIC can hold several; the primary one is what Finder shows. GIF and
    // animated WebP: the first frame.
    // SAFETY: `source` is a valid image source with at least one image.
    let index = unsafe { source.primary_image_index() }.min(count - 1);
    // SAFETY: `index` is below `count`; no options are passed.
    let properties = unsafe { source.properties_at_index(index, None) }
        .ok_or_else(|| unsupported("no image properties"))?;
    // SAFETY: an image's property dictionary has CFString keys and CF values.
    let properties: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(properties) };
    let side = |key: &CFString| {
        properties
            .get(key)
            .and_then(|value| value.downcast::<CFNumber>().ok())
            .and_then(|number| number.as_i64())
            .unwrap_or(0)
    };
    // SAFETY: immutable CFString constants exported by ImageIO.
    let (width_key, height_key) =
        unsafe { (kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight) };
    let (w, h) = (side(width_key), side(height_key));
    if w <= 0 || h <= 0 {
        return Err(unsupported("no pixel size"));
    }
    if w > i64::from(max_side) || h > i64::from(max_side) {
        return Err(DestError::TooLarge(format!(
            "{}: {w}x{h} px, at most {max_side} a side",
            path.display()
        )));
    }
    // A "thumbnail" as large as the image is the image decoded with its
    // EXIF orientation applied.
    let yes: &CFType = CFBoolean::new(true).as_ref();
    let no: &CFType = CFBoolean::new(false).as_ref();
    let size = CFNumber::new_i64(w.max(h));
    // SAFETY: immutable CFString constants exported by ImageIO.
    let keys = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCache,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let values: [&CFType; 4] = [yes, yes, no, size.as_ref()];
    let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: `index` is below `count`; the options map CFString keys to the
    // CFBoolean and CFNumber values ImageIO documents for them.
    let image = unsafe { source.thumbnail_at_index(index, Some(options.as_opaque())) }
        .ok_or_else(|| unsupported("ImageIO could not decode it"))?;
    let (width, height) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
    let limit = max_side as usize;
    if width == 0 || height == 0 || width > limit || height > limit {
        return Err(DestError::TooLarge(format!(
            "{}: decoded as {width}x{height} px",
            path.display()
        )));
    }
    let opaque = matches!(
        CGImage::alpha_info(Some(&image)),
        CGImageAlphaInfo::None | CGImageAlphaInfo::NoneSkipFirst | CGImageAlphaInfo::NoneSkipLast
    );
    let space = color_space(&ColorProfile::Srgb).ok_or_else(|| unsupported("no sRGB space"))?;
    let stride = width * 4;
    let mut data = vec![0u8; stride * height];
    {
        // SAFETY: `data` holds `stride * height` bytes, matching the
        // geometry (8 bits x 4 channels, RGBA premultiplied-last); it
        // outlives the context, released at the end of this block.
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                width,
                height,
                8,
                stride,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .ok_or_else(|| unsupported("CGBitmapContextCreate failed"))?;
        let rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as f64, height as f64),
        );
        CGContext::draw_image(Some(&context), rect, Some(&image));
    }
    let alpha = if opaque {
        AlphaMode::Opaque
    } else {
        AlphaMode::Premultiplied
    };
    let w = u32::try_from(width).map_err(|_| unsupported("width"))?;
    let h = u32::try_from(height).map_err(|_| unsupported("height"))?;
    let image = Image::new(w, h, PixelFormat::Rgba8, alpha, data)?.with_color(ColorProfile::Srgb);
    Ok(Decoded { image, uti })
}

/// One pasteboard item: each representation's type and bytes.
pub(crate) type PasteboardItem = Vec<(String, Vec<u8>)>;

fn write_items(items: &[PasteboardItem]) -> Result<(), String> {
    let pasteboard = NSPasteboard::generalPasteboard();
    let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
    for representations in items {
        let item = NSPasteboardItem::new();
        for (uti, bytes) in representations {
            let data = NSData::with_bytes(bytes);
            if !item.setData_forType(&data, &NSString::from_str(uti)) {
                return Err(format!("pasteboard item refused type {uti}"));
            }
        }
        objects.push(ProtocolObject::from_retained(item));
    }
    pasteboard.clearContents();
    if objects.is_empty() {
        return Ok(());
    }
    if pasteboard.writeObjects(&NSArray::from_retained_slice(&objects)) {
        Ok(())
    } else {
        Err("NSPasteboard writeObjects returned false".into())
    }
}

/// Replaces the general pasteboard's contents.
pub(crate) fn pasteboard_write(items: &[PasteboardItem]) -> Result<(), String> {
    autoreleasepool(|_| write_items(items))
}

/// Copies everything on the general pasteboard.
pub(crate) fn pasteboard_read() -> Vec<PasteboardItem> {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        let Some(items) = pasteboard.pasteboardItems() else {
            return Vec::new();
        };
        items
            .iter()
            .map(|item| {
                item.types()
                    .iter()
                    .filter_map(|ty| {
                        let data = item.dataForType(&ty)?;
                        Some((ty.to_string(), data.to_vec()))
                    })
                    .collect()
            })
            .collect()
    })
}

/// The pasteboard's change counter.
pub(crate) fn pasteboard_change_count() -> i64 {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount() as i64)
}

/// A `file://` URL string for a path, percent-encoded as Foundation would.
pub(crate) fn file_url(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                url.push(byte as char);
            }
            other => url.push_str(&format!("%{other:02X}")),
        }
    }
    url
}
