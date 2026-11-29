// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

// Straight-alpha RGBA background image with composed CSS colour filters.

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    return VertexOutput(vec4<f32>(positions[index], 0.0, 1.0), uvs[index]);
}

// One composed CSS colour filter: each RGB row plus its offset, and the alpha
// multiplier. The CPU composes the whole filter list into these values.
struct ColorParams {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    extra: vec4<f32>,
};

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var<uniform> params: ColorParams;

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(source, source_sampler, input.uv);
    let rgb = vec3<f32>(
        dot(params.row0.xyz, texel.rgb) + params.row0.w,
        dot(params.row1.xyz, texel.rgb) + params.row1.w,
        dot(params.row2.xyz, texel.rgb) + params.row2.w,
    );
    return vec4<f32>(
        clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)),
        clamp(texel.a * params.extra.x, 0.0, 1.0),
    );
}
