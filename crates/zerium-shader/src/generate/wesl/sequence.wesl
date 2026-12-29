import package::generated::_internal::image::{ZeriumImage, _image_position};
import package::generated::_internal::sequence::{_metadata, _read};

@group(1) @binding($RANGE)
var<uniform> _range: vec2<u32>;

fn count() -> u32 {
    return _range.y;
}

fn frame_offset(index: u32) -> f32 {
    if index >= count() { return 0.0; }
    return _metadata[_range.x + index].frame_offset;
}

fn info(index: u32) -> ZeriumImage {
    if index >= count() { return ZeriumImage(); }
    return _metadata[_range.x + index].image;
}

fn sample(index: u32, position: vec2<f32>) -> vec4<f32> {
    if index >= count() { return vec4(0.0); }
    return _read(_range.x + index, position, true);
}

fn sample_uv(index: u32, uv: vec2<f32>) -> vec4<f32> {
    return sample(index, _image_position(info(index), uv));
}

fn load(index: u32, position: vec2<f32>) -> vec4<f32> {
    if index >= count() { return vec4(0.0); }
    return _read(_range.x + index, position, false);
}
