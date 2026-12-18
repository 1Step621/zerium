@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> color_lut: array<f32>;
@group(0) @binding(2) var<uniform> params: RgbaInput;

@fragment fn fragment_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let point = source_position(position.xy, params.transform);
    let pixel = textureLoad(source, vec2<i32>(point), 0);
    return vec4(scene_rgb(pixel.rgb, params.color), pixel.a);
}
