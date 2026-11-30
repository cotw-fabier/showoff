//! IOSurface-backed wgpu render targets, and a blit of the compositor's output into them.
//!
//! `GpuCompositor::composite` returns a `wgpu::TextureView` of a texture the compositor owns
//! (`Rgba8Unorm`, sRGB-encoded bytes). Flutter's external texture wants a BGRA IOSurface /
//! CVPixelBuffer. The two formats differ, so a texture-to-texture copy is not allowed; one
//! full-screen draw converts on the GPU. No pixel crosses to the CPU.
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth};
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};

pub struct SurfaceTarget {
    pub surface: CFRetained<IOSurfaceRef>,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

impl SurfaceTarget {
    /// A BGRA8 IOSurface wrapped as an `MTLTexture` and imported into `device` as a wgpu texture.
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        // SAFETY: plain CoreFoundation / IOSurface / Metal calls with valid arguments; the wgpu
        // texture descriptor below matches the Metal texture exactly (format, size, usage).
        unsafe {
            let keys: [&CFString; 4] = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat];
            let nums = [CFNumber::new_i32(width as i32), CFNumber::new_i32(height as i32), CFNumber::new_i32(4), CFNumber::new_i32(i32::from_be_bytes(*b"BGRA"))];
            let vals: Vec<&CFType> = nums.iter().map(|n| -> &CFType { n.as_ref() }).collect();
            let dict = CFDictionary::<CFString, CFType>::from_slices(&keys, &vals);
            let surface = IOSurfaceRef::new(dict.as_opaque()).expect("IOSurfaceCreate");

            let desc = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::BGRA8Unorm, width as usize, height as usize, false);
            desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            desc.setStorageMode(MTLStorageMode::Shared);
            let hal_dev = device.as_hal::<wgpu_hal::api::Metal>().expect("the wgpu device is not on Metal");
            let mtl = hal_dev.raw_device().newTextureWithDescriptor_iosurface_plane(&desc, &surface, 0).expect("newTextureWithDescriptor:iosurface:plane:");
            drop(hal_dev);
            let hal_tex = wgpu_hal::metal::Device::texture_from_raw(mtl, wgpu::TextureFormat::Bgra8Unorm, MTLTextureType::Type2D, 1, 1, wgpu_hal::CopyExtent { width, height, depth: 1 }, None);
            let texture = device.create_texture_from_hal::<wgpu_hal::api::Metal>(
                hal_tex,
                &wgpu::TextureDescriptor {
                    label: Some("iosurface-target"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            Self { surface, texture, view, width, height }
        }
    }

    /// `IOSurfaceGetID`: what crosses the FFI (look it up with `IOSurfaceLookup`, or pass the ref).
    pub fn id(&self) -> u32 {
        self.surface.id()
    }

    /// Test check only: lock the surface and read BGRA pixels back as RGBA at the given points.
    pub fn read_pixels(&self, points: &[(u32, u32)]) -> Vec<[u8; 4]> {
        // SAFETY: the surface is locked read-only for the duration of the reads, and every offset
        // is inside `height * bytes_per_row`.
        unsafe {
            assert_eq!(self.surface.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()), 0);
            let base = self.surface.base_address().as_ptr() as *const u8;
            let stride = self.surface.bytes_per_row();
            let out = points
                .iter()
                .map(|&(x, y)| {
                    let p = base.add(y as usize * stride + x as usize * 4);
                    [*p.add(2), *p.add(1), *p, *p.add(3)]
                })
                .collect();
            self.surface.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
            out
        }
    }

    /// Test check only: the whole surface as RGBA8.
    pub fn read_rgba(&self) -> Vec<u8> {
        // SAFETY: as `read_pixels`.
        unsafe {
            assert_eq!(self.surface.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()), 0);
            let base = self.surface.base_address().as_ptr() as *const u8;
            let stride = self.surface.bytes_per_row();
            let mut out = Vec::with_capacity((self.width * self.height * 4) as usize);
            for y in 0..self.height as usize {
                let row = std::slice::from_raw_parts(base.add(y * stride), self.width as usize * 4);
                for px in row.chunks_exact(4) {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
            self.surface.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
            out
        }
    }

    /// The CPU alternative, for the cost comparison: copy an RGBA8 frame into the surface as BGRA.
    pub fn upload_rgba(&self, rgba: &[u8]) {
        // SAFETY: the surface is locked for writing; rows are `width * 4` bytes inside the stride.
        unsafe {
            assert_eq!(self.surface.lock(IOSurfaceLockOptions::empty(), std::ptr::null_mut()), 0);
            let base = self.surface.base_address().as_ptr() as *mut u8;
            let stride = self.surface.bytes_per_row();
            let w = self.width as usize * 4;
            for y in 0..self.height as usize {
                let dst = std::slice::from_raw_parts_mut(base.add(y * stride), w);
                let src = &rgba[y * w..(y + 1) * w];
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
            self.surface.unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut());
        }
    }
}

/// One full-screen draw: compositor output (RGBA8) -> IOSurface texture (BGRA8).
pub struct Blit {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

impl Blit {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit"),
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
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("blit"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Bgra8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, bgl }
    }

    pub fn run(&self, device: &wgpu::Device, queue: &wgpu::Queue, src: &wgpu::TextureView, dst: &wgpu::TextureView) {
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("blit"), layout: &self.bgl, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }] });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("blit") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: dst, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}
