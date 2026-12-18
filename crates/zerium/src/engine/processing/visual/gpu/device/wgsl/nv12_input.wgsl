@group(0) @binding(0) var luma: texture_2d<f32>;
@group(0) @binding(1) var chroma: texture_2d<f32>;
@group(0) @binding(2) var<storage, read> color_lut: array<f32>;
@group(0) @binding(3) var<uniform> params: YuvInput;

fn uv_sample(point: vec2<i32>) -> vec2<f32> {
    let size = vec2<i32>(textureDimensions(chroma));
    return textureLoad(chroma, clamp(point, vec2(0), size - vec2(1)), 0).rg * 255.;
}

@fragment fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let conversion = params.conversion;
    let point = source_position(position.xy, params.transform);
    let pixel = vec2<i32>(point);
    let xy = (point - conversion.chroma.zw) / conversion.chroma.xy;
    let base = vec2<i32>(floor(xy));
    let weight = fract(xy);
    let uv = mix(mix(uv_sample(base), uv_sample(base + vec2(1, 0)), weight.x),
                 mix(uv_sample(base + vec2(0, 1)), uv_sample(base + vec2(1, 1)), weight.x), weight.y);
    return yuv_to_scene(vec3(textureLoad(luma, pixel, 0).r * 255., uv), conversion);
}
