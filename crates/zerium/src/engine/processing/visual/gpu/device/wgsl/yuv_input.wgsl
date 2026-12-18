@group(0) @binding(0) var y_plane: texture_2d<u32>;
@group(0) @binding(1) var u_plane: texture_2d<u32>;
@group(0) @binding(2) var v_plane: texture_2d<u32>;
@group(0) @binding(3) var<storage, read> color_lut: array<f32>;
@group(0) @binding(4) var<uniform> params: YuvInput;

fn load_plane(plane: texture_2d<u32>, position: vec2<i32>) -> f32 {
    let limit = vec2<i32>(textureDimensions(plane)) - vec2(1);
    return f32(textureLoad(plane, clamp(position, vec2(0), limit), 0).r);
}

// Integer textures preserve 10/12/16-bit samples without requiring optional
// filterable R16Unorm support. Chroma interpolation is done explicitly.
fn sample_chroma(plane: texture_2d<u32>, position: vec2<f32>) -> f32 {
    let base = vec2<i32>(floor(position));
    let weight = fract(position);
    let top = mix(load_plane(plane, base), load_plane(plane, base + vec2(1, 0)), weight.x);
    let bottom = mix(load_plane(plane, base + vec2(0, 1)), load_plane(plane, base + vec2(1, 1)), weight.x);
    return mix(top, bottom, weight.y);
}

@fragment
fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let conversion = params.conversion;
    let point = source_position(position.xy, params.transform);
    let chroma_position = (point - conversion.chroma.zw) / conversion.chroma.xy;
    let samples = vec3(
        load_plane(y_plane, vec2<i32>(point)),
        sample_chroma(u_plane, chroma_position),
        sample_chroma(v_plane, chroma_position),
    );
    return yuv_to_scene(samples, conversion);
}
