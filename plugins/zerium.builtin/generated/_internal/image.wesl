// Shared image contract: logical bounds, raster coverage, and sampling density.
struct ZeriumImage {
    bounds_min: vec2<f32>,
    bounds_size: vec2<f32>,
    raster_min: vec2<f32>,
    raster_size: vec2<f32>,
    density: vec2<f32>,
    _padding: vec2<f32>,
}

fn _image_position(image: ZeriumImage, uv: vec2<f32>) -> vec2<f32> {
    return image.bounds_min + uv * image.bounds_size;
}

struct _ImageLookup {
    pixel: vec2<f32>,
    coverage: vec2<f32>,
    filtered: bool,
    valid: bool,
}

// Sampling decisions use the image's own pixel extent, including when it
// occupies only part of a texture array layer.
fn _image_lookup(image: ZeriumImage, size: vec2<f32>, position: vec2<f32>, filtered: bool) -> _ImageLookup {
    if any(image.bounds_size <= vec2(0.0)) || any(image.raster_size <= vec2(0.0)) {
        return _ImageLookup();
    }
    let pixel = (position - image.raster_min) * image.density;
    let texel = floor(pixel);
    if !filtered || all(abs(pixel - texel - vec2(0.5)) < vec2(0.0001)) {
        let valid = all(texel >= vec2(0.0)) && all(texel < size);
        return _ImageLookup(texel, vec2(1.0), false, valid);
    }
    let coverage = clamp(pixel + vec2(0.5), vec2(0.0), vec2(1.0))
        * clamp(size + vec2(0.5) - pixel, vec2(0.0), vec2(1.0));
    return _ImageLookup(pixel, coverage, true, true);
}

fn _sample_image(
    texture: texture_2d<f32>,
    image: ZeriumImage,
    image_sampler: sampler,
    position: vec2<f32>,
) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(texture));
    let lookup = _image_lookup(image, size, position, true);
    if !lookup.valid { return vec4(0.0); }
    if !lookup.filtered { return textureLoad(texture, vec2<i32>(lookup.pixel), 0); }
    let color = textureSampleLevel(texture, image_sampler, lookup.pixel / size, 0.0);
    return color * lookup.coverage.x * lookup.coverage.y;
}

fn _load_image(texture: texture_2d<f32>, image: ZeriumImage, position: vec2<f32>) -> vec4<f32> {
    let lookup = _image_lookup(image, vec2<f32>(textureDimensions(texture)), position, false);
    if !lookup.valid { return vec4(0.0); }
    return textureLoad(texture, vec2<i32>(lookup.pixel), 0);
}

@group(1) @binding(20)
var _image_sampler: sampler;
