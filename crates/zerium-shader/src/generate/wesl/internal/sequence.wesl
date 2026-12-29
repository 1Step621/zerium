import package::generated::_internal::image::{ZeriumImage, _image_lookup, _image_sampler};

// Layers share a physical extent but keep independent composition coordinates.
struct _Layer {
    image: ZeriumImage,
    size: vec2<u32>,
    frame_offset: f32,
    _padding: u32,
}

@group(1) @binding($TEXTURE)
var _layers: texture_2d_array<f32>;

@group(1) @binding($METADATA)
var<storage, read> _metadata: array<_Layer>;

fn _read(index: u32, position: vec2<f32>, filtered: bool) -> vec4<f32> {
    let layer = _metadata[index];
    let size = vec2<f32>(layer.size);
    let lookup = _image_lookup(layer.image, size, position, filtered);
    if !lookup.valid { return vec4(0.0); }
    if !lookup.filtered { return textureLoad(_layers, vec2<i32>(lookup.pixel), i32(index), 0); }
    let pixel = clamp(lookup.pixel, vec2(0.5), size - vec2(0.5));
    let uv = pixel / vec2<f32>(textureDimensions(_layers));
    let color = textureSampleLevel(_layers, _image_sampler, uv, i32(index), 0.0);
    return color * lookup.coverage.x * lookup.coverage.y;
}
