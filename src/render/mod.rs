// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Painting and GPU presentation.

pub mod box_painter;
pub mod color_filter;
pub mod compositor;
pub mod effects_painter;
pub mod engine;
pub mod filter;
pub mod media;
pub mod media_painter;
pub mod painter;
pub mod text_painter;

pub use color_filter::ColorFilter;
pub use compositor::{BackgroundFrame, Compositor, ImageFrame, VideoFrame};

/// One CSS text shadow ready for the GPU: standard deviation of the blur,
/// offset in pixels and straight-alpha colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowDraw {
    pub sigma: f32,
    pub offset: [f32; 2],
    pub color: [f32; 4],
}
pub use engine::GpuRenderer;
pub use filter::{FilterLayer, SpatialFilter, has_spatial_filter, root_spatial_filter};
pub use media::MediaStore;
pub use painter::Painter;
