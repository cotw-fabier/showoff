//! IOSurface-backed render targets and the one draw that copies the
//! compositor's output into them.
//!
//! This is the only module in the crate with `unsafe`. It is needed for
//! three things, all at the OS boundary: creating an IOSurface, wrapping it
//! as a Metal texture and importing that into wgpu, and reading a surface's
//! bytes back (tests and tools only; the preview path never does).
//!
//! The compositor's output is `Rgba8Unorm`; Flutter's external texture
//! wants a BGRA IOSurface. The formats differ, so a texture-to-texture copy
//! is not legal: one full-screen draw converts on the GPU. No pixel crosses
//! to the CPU.
#![allow(unsafe_code)]

use std::ffi::c_void;

use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_surface::{
    IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight,
    kIOSurfacePixelFormat, kIOSurfaceWidth,
};
use objc2_metal::{
    MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTextureDescriptor, MTLTextureType,
    MTLTextureUsage,
};

use crate::error::CraftError;
use crate::image::Image;

/// A BGRA IOSurface holding a rendered frame. Cloning retains the surface;
/// dropping releases it.
///
/// The preview keeps three and reuses them in turn, so a surface handed out
/// by an update stays untouched for the next two updates and is overwritten
/// by the third. Flutter always shows the most recent one.
#[derive(Clone)]
pub struct Surface {
    surface: CFRetained<IOSurfaceRef>,
    width_px: u32,
    height_px: u32,
}

// SAFETY: an IOSurface is a kernel-backed, reference-counted object that
// Apple documents as usable from any thread (it exists to be shared across
// threads and processes); retain and release are atomic. `Surface` exposes
// no interior access except `read_rgba`, which takes the surface's own lock.
unsafe impl Send for Surface {}
// SAFETY: as above; shared references only read ids, sizes and locked bytes.
unsafe impl Sync for Surface {}

impl Surface {
    /// Width in pixels.
    pub fn width_px(&self) -> u32 {
        self.width_px
    }

    /// Height in pixels.
    pub fn height_px(&self) -> u32 {
        self.height_px
    }

    /// `IOSurfaceGetID`: a process-global id (`IOSurfaceLookup` finds it).
    pub fn id(&self) -> u32 {
        self.surface.id()
    }

    /// The `IOSurfaceRef`, borrowed (+0): valid while this `Surface` or a
    /// clone of it is alive. `CFRetain` it to keep it longer.
    pub fn as_ptr(&self) -> *mut c_void {
        let r: &IOSurfaceRef = &self.surface;
        std::ptr::from_ref(r).cast_mut().cast()
    }

    /// The `IOSurfaceRef`, retained (+1): the caller owns one reference and
    /// must `CFRelease` it. This is what `so_surface_take` returns.
    pub fn into_retained_ptr(self) -> *mut c_void {
        CFRetained::into_raw(self.surface).as_ptr().cast()
    }

    /// Copy the surface's pixels out as RGBA. A CPU readback: for tests,
    /// thumbnails and tools, never for the preview itself.
    pub fn read_rgba(&self) -> Result<Image, CraftError> {
        let (w, h) = (self.width_px as usize, self.height_px as usize);
        let mut rgba = Vec::with_capacity(w * h * 4);
        // SAFETY: the surface is locked read-only for the whole read and
        // unlocked on every path. `base_address` is valid while locked, and
        // every row read is `w * 4` bytes starting at `y * bytes_per_row`,
        // inside the `h * bytes_per_row` bytes the surface owns (checked
        // against `allocation_size` first).
        unsafe {
            if self
                .surface
                .lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut())
                != 0
            {
                return Err(CraftError::Surface("IOSurfaceLock failed".into()));
            }
            let stride = self.surface.bytes_per_row();
            if stride < w * 4 || self.surface.alloc_size() < stride * h {
                self.surface
                    .unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
                return Err(CraftError::Surface(
                    "the surface is smaller than its declared size".into(),
                ));
            }
            let base = self
                .surface
                .base_address()
                .as_ptr()
                .cast::<u8>()
                .cast_const();
            for y in 0..h {
                let row = std::slice::from_raw_parts(base.add(y * stride), w * 4);
                for px in row.as_chunks::<4>().0 {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
            self.surface
                .unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
        }
        Ok(Image {
            width_px: self.width_px,
            height_px: self.height_px,
            rgba,
        })
    }
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surface")
            .field("id", &self.id())
            .field("width_px", &self.width_px)
            .field("height_px", &self.height_px)
            .finish()
    }
}

/// An IOSurface with the wgpu texture view that renders into it.
struct Target {
    surface: Surface,
    view: wgpu::TextureView,
    // Keeps the Metal texture (and through it the wgpu resource) alive.
    _texture: wgpu::Texture,
}

impl Target {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Result<Self, CraftError> {
        let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else {
            return Err(CraftError::Surface(format!(
                "{width}x{height} is too large"
            )));
        };
        if w == 0 || h == 0 {
            return Err(CraftError::Surface("a surface cannot be empty".into()));
        }
        let keys: [&CFString; 4] = unsafe {
            // SAFETY: these are immutable CFString constants exported by
            // IOSurface.framework, valid for the life of the process.
            [
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfacePixelFormat,
            ]
        };
        let numbers = [
            CFNumber::new_i32(w),
            CFNumber::new_i32(h),
            CFNumber::new_i32(4),
            CFNumber::new_i32(i32::from_be_bytes(*b"BGRA")),
        ];
        let values: Vec<&CFType> = numbers.iter().map(|n| -> &CFType { n.as_ref() }).collect();
        let properties = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: `properties` is a valid CFDictionary of CFString keys and
        // CFNumber values, which is what IOSurfaceCreate takes; it returns
        // null (None) on failure, handled below.
        let surface = unsafe { IOSurfaceRef::new(properties.as_opaque()) }.ok_or_else(|| {
            CraftError::Surface(format!("IOSurfaceCreate failed for {width}x{height}"))
        })?;

        // SAFETY: plain Metal descriptor setup with valid enum values.
        let desc = unsafe {
            let d = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                width as usize,
                height as usize,
                false,
            );
            d.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            d.setStorageMode(MTLStorageMode::Shared);
            d
        };
        // SAFETY: `as_hal` hands out the raw Metal device behind `device`
        // for the duration of the guard; nothing is done with it but one
        // texture allocation.
        let hal_device = unsafe { device.as_hal::<wgpu_hal::api::Metal>() }
            .ok_or_else(|| CraftError::Surface("the wgpu device is not on Metal".into()))?;
        // The descriptor's format (BGRA8) and size match the surface's (four
        // bytes per element, same width and height) and plane 0 is its only
        // plane; Metal returns nil (None) if it refuses.
        let raw = hal_device
            .raw_device()
            .newTextureWithDescriptor_iosurface_plane(&desc, &surface, 0);
        drop(hal_device);
        let raw =
            raw.ok_or_else(|| CraftError::Surface("Metal refused to wrap the IOSurface".into()))?;
        // SAFETY: `raw` is a live 2D BGRA8 Metal texture with one mip and
        // one sample, exactly as described to wgpu-hal here and to wgpu in
        // the descriptor below (format, size, usage). wgpu takes ownership
        // of the Metal texture, which itself retains the IOSurface.
        let texture = unsafe {
            let hal_texture = wgpu_hal::metal::Device::texture_from_raw(
                raw,
                wgpu::TextureFormat::Bgra8Unorm,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu_hal::CopyExtent {
                    width,
                    height,
                    depth: 1,
                },
                None,
            );
            device.create_texture_from_hal::<wgpu_hal::api::Metal>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("showoff-preview-surface"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            )
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Self {
            surface: Surface {
                surface,
                width_px: width,
                height_px: height,
            },
            view,
            _texture: texture,
        })
    }
}

/// How many surfaces a pool rotates through (spec 4.1: three).
pub(crate) const POOL_SIZE: usize = 3;

/// Three surfaces of one size, drawn into in turn.
pub(crate) struct SurfacePool {
    targets: Vec<Target>,
    next: usize,
    size: (u32, u32),
}

impl SurfacePool {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Result<Self, CraftError> {
        let targets = (0..POOL_SIZE)
            .map(|_| Target::new(device, width, height))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            targets,
            next: 0,
            size: (width, height),
        })
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The surface to draw the next frame into, with its view. Advances the
    /// rotation.
    pub(crate) fn next(&mut self) -> (&wgpu::TextureView, Surface) {
        let i = self.next;
        self.next = (i + 1) % self.targets.len();
        (&self.targets[i].view, self.targets[i].surface.clone())
    }
}

/// One full-screen draw: compositor output (RGBA8) into a surface (BGRA8).
pub(crate) struct Blit {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl Blit {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("showoff-blit"),
            source: wgpu::ShaderSource::Wgsl(
                "@group(0) @binding(0) var src: texture_2d<f32>;
                 @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                     let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                     return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
                 }
                 @fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
                     return textureLoad(src, vec2<i32>(pos.xy), 0);
                 }"
                .into(),
            ),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("showoff-blit"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("showoff-blit"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("showoff-blit"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout }
    }

    /// Submit the draw from `src` into `dst`. Does not wait for the GPU.
    pub(crate) fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
    ) {
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("showoff-blit"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(src),
            }],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("showoff-blit"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("showoff-blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
    }
}
