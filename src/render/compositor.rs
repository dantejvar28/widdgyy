// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fast video compositor.
//!
//! The normal Vello path rasterizes the whole scene (video included) every
//! time a frame arrives. That is unnecessary for the common wallpaper layout:
//! a background video plus a small static overlay. This compositor uploads the
//! newest NV12 planes to two textures, converts YUV to RGB in a fragment
//! shader, then blends a cached Vello overlay texture on top. Vello only runs
//! when the overlay changes (clock/API/resize), not at video frame rate.

use std::sync::Arc;

use super::filter::Scissor;
use crate::media::VideoFrameData;
use vello::peniko::ImageData;
use wgpu::{
    BindGroup, BindGroupEntry, BindGroupLayout, BindGroupLayoutEntry, BindingResource, BindingType,
    BlendComponent, BlendFactor, BlendOperation, BlendState, Buffer, BufferUsages,
    ColorTargetState, ColorWrites, CommandEncoder, Device, Extent3d, FragmentState,
    MultisampleState, PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, Texture, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
    VertexState,
};

/// Distinct blur radii that can be resolved per frame.
pub const MAX_SHADOW_SLOTS: usize = 4;
/// Shadows composited per frame, in paint order.
pub const MAX_SHADOW_ITEMS: usize = 16;
/// Header vec4 plus one (placement, colour) vec4 pair per shadow.
const SHADOW_UNIFORM_BYTES: u64 = 16 + 32 * MAX_SHADOW_ITEMS as u64;
/// Three matrix rows plus the alpha multiplier, one vec4 each.
const IMAGE_UNIFORM_BYTES: u64 = 64;

/// One CSS text shadow for the overlay pass.
#[derive(Clone, Copy, Debug)]
pub struct ShadowItem {
    /// Blur slot whose coverage is used.
    pub slot: usize,
    /// Offset in pixels.
    pub offset: [f32; 2],
    /// Straight-alpha colour.
    pub color: [f32; 4],
}

pub struct VideoFrame {
    pub data: Arc<VideoFrameData>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One static background image and its composed CSS colour filter.
pub struct ImageFrame {
    pub data: Arc<ImageData>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// `(uid, media revision)`; the texture is re-uploaded only when it changes.
    pub key: (u64, u64),
    pub color: super::color_filter::ColorFilter,
}

/// The background painted by the fast compositor: a video quad or a static
/// image quad. Both feed the same backdrop blur path.
pub enum BackgroundFrame<'a> {
    Video(&'a VideoFrame),
    Image(&'a ImageFrame),
}

impl BackgroundFrame<'_> {
    fn rect(&self) -> (f32, f32, f32, f32) {
        match self {
            Self::Video(video) => (video.x, video.y, video.width, video.height),
            Self::Image(image) => (image.x, image.y, image.width, image.height),
        }
    }
}

fn intersect_scissor(a: Scissor, b: Scissor) -> Option<Scissor> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .min(b.y.saturating_add(b.height));
    (x1 > x0 && y1 > y0).then_some(Scissor {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

pub struct Compositor {
    width: u32,
    height: u32,
    overlay_bind_group_layout: BindGroupLayout,
    video_bind_group_layout: BindGroupLayout,
    sampler: Sampler,
    video_pipeline: RenderPipeline,
    image_bind_group_layout: BindGroupLayout,
    image_pipeline: RenderPipeline,
    overlay_pipeline: RenderPipeline,
    backdrop_bind_group_layout: BindGroupLayout,
    backdrop_pipeline: RenderPipeline,
    backdrop_bind_group: Option<BindGroup>,
    overlay_texture: Texture,
    overlay_view: TextureView,
    overlay_bind_group: BindGroup,
    shadow_uniform: Buffer,
    shadow_textures: Vec<Texture>,
    shadow_views: Vec<TextureView>,
    shadow_count: usize,
    video_y_texture: Option<Texture>,
    video_uv_texture: Option<Texture>,
    video_bind_group: Option<BindGroup>,
    image_texture: Option<Texture>,
    image_view: Option<TextureView>,
    image_bind_group: Option<BindGroup>,
    image_key: Option<(u64, u64)>,
    image_uniform: Buffer,
}

impl Compositor {
    pub fn new(device: &Device, format: TextureFormat, width: u32, height: u32) -> Self {
        let overlay_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("widdgyy overlay shader"),
            source: ShaderSource::Wgsl(include_str!("compositor.wgsl").into()),
        });
        let video_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("widdgyy NV12 video shader"),
            source: ShaderSource::Wgsl(include_str!("video.wgsl").into()),
        });
        let image_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("widdgyy RGBA image shader"),
            source: ShaderSource::Wgsl(include_str!("image.wgsl").into()),
        });

        let overlay_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("widdgyy overlay bind group layout"),
                entries: &[
                    BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Texture {
                            sample_type: TextureSampleType::Float { filterable: true },
                            view_dimension: TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Sampler(SamplerBindingType::Filtering),
                        count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(SHADOW_UNIFORM_BYTES),
                        },
                        count: None,
                    },
                    shadow_slot_layout_entry(3),
                    shadow_slot_layout_entry(4),
                    shadow_slot_layout_entry(5),
                    shadow_slot_layout_entry(6),
                ],
            });
        let backdrop_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("widdgyy backdrop bind group layout"),
                entries: &[
                    texture_entry(0),
                    texture_entry(1),
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Sampler(SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let video_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("widdgyy video bind group layout"),
                entries: &[
                    BindGroupLayoutEntry {
                        binding: 0,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Texture {
                            sample_type: TextureSampleType::Float { filterable: true },
                            view_dimension: TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Texture {
                            sample_type: TextureSampleType::Float { filterable: true },
                            view_dimension: TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Sampler(SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let image_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("widdgyy image bind group layout"),
                entries: &[
                    texture_entry(0),
                    BindGroupLayoutEntry {
                        binding: 1,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Sampler(SamplerBindingType::Filtering),
                        count: None,
                    },
                    BindGroupLayoutEntry {
                        binding: 2,
                        visibility: ShaderStages::FRAGMENT,
                        ty: BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(IMAGE_UNIFORM_BYTES),
                        },
                        count: None,
                    },
                ],
            });

        let overlay_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("widdgyy overlay pipeline layout"),
            bind_group_layouts: &[Some(&overlay_bind_group_layout)],
            immediate_size: 0,
        });
        let video_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("widdgyy video pipeline layout"),
            bind_group_layouts: &[Some(&video_bind_group_layout)],
            immediate_size: 0,
        });
        let image_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("widdgyy image pipeline layout"),
            bind_group_layouts: &[Some(&image_bind_group_layout)],
            immediate_size: 0,
        });

        let video_pipeline = make_pipeline(
            device,
            &video_pipeline_layout,
            &video_shader,
            format,
            BlendState::REPLACE,
            "widdgyy NV12 video quad",
        );
        let image_pipeline = make_pipeline(
            device,
            &image_pipeline_layout,
            &image_shader,
            format,
            BlendState::REPLACE,
            "widdgyy RGBA image quad",
        );
        let overlay_pipeline = make_pipeline(
            device,
            &overlay_pipeline_layout,
            &overlay_shader,
            format,
            BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
                    operation: BlendOperation::Add,
                },
            },
            "widdgyy overlay quad",
        );
        let backdrop_pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("widdgyy backdrop pipeline layout"),
            bind_group_layouts: &[Some(&backdrop_bind_group_layout)],
            immediate_size: 0,
        });
        let backdrop_pipeline = make_pipeline_with_fragment(
            device,
            &backdrop_pipeline_layout,
            &overlay_shader,
            format,
            BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::SrcAlpha,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::OneMinusSrcAlpha,
                    operation: BlendOperation::Add,
                },
            },
            "widdgyy backdrop quad",
            "fs_backdrop",
        );
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("widdgyy compositor sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let (overlay_texture, overlay_view) = create_overlay_texture(device, width, height);
        let shadow_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("widdgyy shadow uniform"),
            size: SHADOW_UNIFORM_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let image_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("widdgyy image colour uniform"),
            size: IMAGE_UNIFORM_BYTES,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (shadow_textures, shadow_views) = create_shadow_slots(device, width, height);
        let overlay_bind_group = create_overlay_bind_group(
            device,
            &overlay_bind_group_layout,
            &overlay_view,
            &sampler,
            &shadow_uniform,
            &shadow_views,
        );

        Self {
            width,
            height,
            overlay_bind_group_layout,
            video_bind_group_layout,
            sampler,
            video_pipeline,
            image_bind_group_layout,
            image_pipeline,
            overlay_pipeline,
            backdrop_bind_group_layout,
            backdrop_pipeline,
            backdrop_bind_group: None,
            overlay_texture,
            overlay_view,
            overlay_bind_group,
            shadow_uniform,
            shadow_textures,
            shadow_views,
            shadow_count: 0,
            video_y_texture: None,
            video_uv_texture: None,
            video_bind_group: None,
            image_texture: None,
            image_view: None,
            image_bind_group: None,
            image_key: None,
            image_uniform,
        }
    }

    pub fn resize(&mut self, device: &Device, width: u32, height: u32) {
        if width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        let (overlay_texture, overlay_view) = create_overlay_texture(device, width, height);
        self.overlay_texture = overlay_texture;
        self.overlay_view = overlay_view;
        let (shadow_textures, shadow_views) = create_shadow_slots(device, width, height);
        self.shadow_textures = shadow_textures;
        self.shadow_views = shadow_views;
        self.overlay_bind_group = create_overlay_bind_group(
            device,
            &self.overlay_bind_group_layout,
            &self.overlay_view,
            &self.sampler,
            &self.shadow_uniform,
            &self.shadow_views,
        );
    }

    pub fn overlay_view(&self) -> &TextureView {
        &self.overlay_view
    }

    /// Blurred shadow coverage for one blur radius. Filled by the offscreen
    /// blur pass before `set_shadows` references it.
    pub fn shadow_slot_view(&self, slot: usize) -> &TextureView {
        &self.shadow_views[slot]
    }

    /// Upload the shadow list for the next composite, in paint order (later
    /// items are drawn on top). Offsets are in CSS pixels and are converted to
    /// physical texture pixels with `render_scale`.
    pub fn set_shadows(&mut self, queue: &Queue, items: &[ShadowItem], render_scale: f64) {
        let count = items.len().min(MAX_SHADOW_ITEMS);
        let scale = render_scale as f32;
        let mut data = Vec::with_capacity(SHADOW_UNIFORM_BYTES as usize / 4);
        data.extend_from_slice(&[count as f32, 0.0, 0.0, 0.0]);
        for item in items.iter().take(count) {
            let [r, g, b, a] = item.color;
            data.extend_from_slice(&[
                item.offset[0] * scale / self.width as f32,
                item.offset[1] * scale / self.height as f32,
                item.slot as f32,
                0.0,
                r,
                g,
                b,
                a,
            ]);
        }
        data.resize(SHADOW_UNIFORM_BYTES as usize / 4, 0.0);
        queue.write_buffer(&self.shadow_uniform, 0, &f32_bytes(&data));
        self.shadow_count = count;
    }

    /// Upload the newest video frame. `encode` reuses the prepared bind group.
    pub fn prepare_video(&mut self, device: &Device, queue: &Queue, video: Option<&VideoFrame>) {
        if let Some(video) = video {
            self.upload_video(device, queue, video);
        }
    }

    /// Upload a static background image when its key changed and refresh the
    /// composed colour-filter uniform. `encode` reuses the prepared bind group.
    pub fn prepare_image(&mut self, device: &Device, queue: &Queue, image: Option<&ImageFrame>) {
        if let Some(image) = image {
            self.upload_image(device, queue, image);
        }
    }

    /// Draw the prepared background into an offscreen target so it can be
    /// blurred. `render_scale` converts CSS to physical pixels and `mask_scale`
    /// shrinks the result to the backdrop texture resolution.
    pub fn render_background_to(
        &self,
        device: &Device,
        queue: &Queue,
        target: &TextureView,
        background: &BackgroundFrame<'_>,
        render_scale: f32,
        mask_scale: f32,
        region: Option<Scissor>,
    ) {
        let prepared = match background {
            BackgroundFrame::Video(_) => self
                .video_bind_group
                .as_ref()
                .map(|bind_group| (&self.video_pipeline, bind_group)),
            BackgroundFrame::Image(_) => self
                .image_bind_group
                .as_ref()
                .map(|bind_group| (&self.image_pipeline, bind_group)),
        };
        let Some((pipeline, bind_group)) = prepared else {
            return;
        };
        let (frame_x, frame_y, frame_width, frame_height) = background.rect();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("widdgyy backdrop background"),
        });
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("widdgyy backdrop background pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let width = self.width as f32 * mask_scale;
            let height = self.height as f32 * mask_scale;
            let scale = render_scale * mask_scale;
            let x = (frame_x * scale).clamp(0.0, width);
            let y = (frame_y * scale).clamp(0.0, height);
            let draw_width = (frame_width * scale).min(width - x).max(0.0);
            let draw_height = (frame_height * scale).min(height - y).max(0.0);
            if draw_width > 0.0 && draw_height > 0.0 {
                let background_scissor = Scissor {
                    x: x as u32,
                    y: y as u32,
                    width: (draw_width.ceil() as u32).max(1),
                    height: (draw_height.ceil() as u32).max(1),
                };
                let scissor = match region {
                    Some(region) => intersect_scissor(background_scissor, region),
                    None => Some(background_scissor),
                };
                if let Some(scissor) = scissor {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, bind_group, &[]);
                    pass.set_viewport(x, y, draw_width, draw_height, 0.0, 1.0);
                    pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        queue.submit(Some(encoder.finish()));
    }

    /// Enable the backdrop pass with the blurred video and panel mask.
    pub fn set_backdrop(
        &mut self,
        device: &Device,
        blurred_view: &TextureView,
        mask_view: &TextureView,
    ) {
        self.backdrop_bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("widdgyy backdrop bind group"),
            layout: &self.backdrop_bind_group_layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(blurred_view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(mask_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&self.sampler),
                },
            ],
        }));
    }

    pub fn clear_backdrop(&mut self) {
        self.backdrop_bind_group = None;
    }

    pub fn encode(
        &mut self,
        _device: &Device,
        _queue: &Queue,
        encoder: &mut CommandEncoder,
        target: &TextureView,
        background: Option<BackgroundFrame<'_>>,
        render_scale: f64,
    ) {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("widdgyy composite"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        if let Some(background) = background {
            let prepared = match &background {
                BackgroundFrame::Video(_) => self
                    .video_bind_group
                    .as_ref()
                    .map(|bind_group| (&self.video_pipeline, bind_group)),
                BackgroundFrame::Image(_) => self
                    .image_bind_group
                    .as_ref()
                    .map(|bind_group| (&self.image_pipeline, bind_group)),
            };
            if let Some((pipeline, bind_group)) = prepared {
                let (frame_x, frame_y, frame_width, frame_height) = background.rect();
                let scale = render_scale as f32;
                let x = (frame_x * scale).max(0.0).min(self.width as f32);
                let y = (frame_y * scale).max(0.0).min(self.height as f32);
                let width = (frame_width * scale).min(self.width as f32 - x).max(0.0);
                let height = (frame_height * scale).min(self.height as f32 - y).max(0.0);
                if width > 0.0 && height > 0.0 {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, bind_group, &[]);
                    pass.set_viewport(x, y, width, height, 0.0, 1.0);
                    pass.set_scissor_rect(x as u32, y as u32, width as u32, height as u32);
                    pass.draw(0..3, 0..1);
                }
            }
        }

        if let Some(bind_group) = &self.backdrop_bind_group {
            pass.set_pipeline(&self.backdrop_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_viewport(0.0, 0.0, self.width as f32, self.height as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, self.width, self.height);
            pass.draw(0..3, 0..1);
        }

        pass.set_pipeline(&self.overlay_pipeline);
        pass.set_bind_group(0, &self.overlay_bind_group, &[]);
        pass.set_viewport(0.0, 0.0, self.width as f32, self.height as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, self.width, self.height);
        pass.draw(0..3, 0..1);
    }

    fn upload_video(&mut self, device: &Device, queue: &Queue, video: &VideoFrame) {
        let data = &video.data;
        let width = data.width.max(1);
        let height = data.height.max(1);
        let uv_width = width.div_ceil(2);
        let uv_height = height.div_ceil(2);
        let needs_texture = self
            .video_y_texture
            .as_ref()
            .is_none_or(|texture| texture.width() != width || texture.height() != height);
        if needs_texture {
            let y_texture = create_plane_texture(
                device,
                "widdgyy video Y plane",
                width,
                height,
                TextureFormat::R8Unorm,
            );
            let uv_texture = create_plane_texture(
                device,
                "widdgyy video UV plane",
                uv_width,
                uv_height,
                TextureFormat::Rg8Unorm,
            );
            let y_view = y_texture.create_view(&TextureViewDescriptor::default());
            let uv_view = uv_texture.create_view(&TextureViewDescriptor::default());
            let bind_group = create_video_bind_group(
                device,
                &self.video_bind_group_layout,
                &y_view,
                &uv_view,
                &self.sampler,
            );
            self.video_y_texture = Some(y_texture);
            self.video_uv_texture = Some(uv_texture);
            self.video_bind_group = Some(bind_group);
        }

        if let (Some(y_texture), Some(uv_texture)) = (&self.video_y_texture, &self.video_uv_texture)
        {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: y_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data.buffer[data.y_offset..],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(data.y_stride),
                    rows_per_image: Some(height),
                },
                Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: uv_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data.buffer[data.uv_offset..],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(data.uv_stride),
                    rows_per_image: Some(uv_height),
                },
                Extent3d {
                    width: uv_width,
                    height: uv_height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn upload_image(&mut self, device: &Device, queue: &Queue, image: &ImageFrame) {
        let width = image.data.width.max(1);
        let height = image.data.height.max(1);
        let needs_texture = self.image_key != Some(image.key)
            || self
                .image_texture
                .as_ref()
                .is_none_or(|texture| texture.width() != width || texture.height() != height);
        if needs_texture {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("widdgyy background image"),
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor::default());
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                image.data.data.data(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let bind_group = create_image_bind_group(
                device,
                &self.image_bind_group_layout,
                &view,
                &self.sampler,
                &self.image_uniform,
            );
            self.image_texture = Some(texture);
            self.image_view = Some(view);
            self.image_bind_group = Some(bind_group);
            self.image_key = Some(image.key);
        }

        let filter = &image.color;
        let mut values = Vec::with_capacity(16);
        for row in 0..3 {
            values.extend_from_slice(&[
                filter.matrix[row * 3],
                filter.matrix[row * 3 + 1],
                filter.matrix[row * 3 + 2],
                filter.offset[row],
            ]);
        }
        values.extend_from_slice(&[filter.alpha, 0.0, 0.0, 0.0]);
        queue.write_buffer(&self.image_uniform, 0, &f32_bytes(&values));
    }
}

fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn make_pipeline(
    device: &Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: TextureFormat,
    blend: BlendState,
    label: &'static str,
) -> RenderPipeline {
    make_pipeline_with_fragment(device, layout, shader, format, blend, label, "fs_main")
}

fn make_pipeline_with_fragment(
    device: &Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: TextureFormat,
    blend: BlendState,
    label: &'static str,
    fragment_entry: &'static str,
) -> RenderPipeline {
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        fragment: Some(FragmentState {
            module: shader,
            entry_point: Some(fragment_entry),
            targets: &[Some(ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Shadow slots hold blurred coverage (premultiplied white) for one blur
/// radius each; the overlay pass tints them with the shadow colours.
fn create_shadow_slots(
    device: &Device,
    width: u32,
    height: u32,
) -> (Vec<Texture>, Vec<TextureView>) {
    (0..MAX_SHADOW_SLOTS)
        .map(|index| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("widdgyy shadow slot"),
                size: Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&TextureViewDescriptor {
                label: Some(if index == 0 {
                    "shadow slot 0"
                } else {
                    "shadow slot"
                }),
                ..Default::default()
            });
            (texture, view)
        })
        .unzip()
}

fn shadow_slot_layout_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn create_overlay_texture(device: &Device, width: u32, height: u32) -> (Texture, TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("widdgyy overlay target"),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
}

fn create_plane_texture(
    device: &Device,
    label: &str,
    width: u32,
    height: u32,
    format: TextureFormat,
) -> Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn create_overlay_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    view: &TextureView,
    sampler: &Sampler,
    shadow_uniform: &Buffer,
    shadow_views: &[TextureView],
) -> BindGroup {
    let mut entries = vec![
        BindGroupEntry {
            binding: 0,
            resource: BindingResource::TextureView(view),
        },
        BindGroupEntry {
            binding: 1,
            resource: BindingResource::Sampler(sampler),
        },
        BindGroupEntry {
            binding: 2,
            resource: shadow_uniform.as_entire_binding(),
        },
    ];
    for (index, shadow_view) in shadow_views.iter().enumerate() {
        entries.push(BindGroupEntry {
            binding: 3 + index as u32,
            resource: BindingResource::TextureView(shadow_view),
        });
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("widdgyy overlay bind group"),
        layout,
        entries: &entries,
    })
}

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn create_video_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    y_view: &TextureView,
    uv_view: &TextureView,
    sampler: &Sampler,
) -> BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("widdgyy video bind group"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(y_view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(uv_view),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_image_bind_group(
    device: &Device,
    layout: &BindGroupLayout,
    view: &TextureView,
    sampler: &Sampler,
    color_uniform: &Buffer,
) -> BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("widdgyy image bind group"),
        layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: color_uniform.as_entire_binding(),
            },
        ],
    })
}
