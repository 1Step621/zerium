// Source transfer functions are tabulated by GStreamer. Preserve linear HDR
// values and negative working-space components through the RGBA16Float target.
struct VideoColor {
    red: vec4<f32>,
    green: vec4<f32>,
    blue: vec4<f32>,
    luminance: vec4<f32>,
};

fn decode_channel(encoded: f32) -> f32 {
    let position = clamp(encoded, 0.0, 1.0) * f32(arrayLength(&color_lut) - 1u);
    let first = u32(position);
    let last = min(first + 1u, arrayLength(&color_lut) - 1u);
    return mix(color_lut[first], color_lut[last], fract(position));
}

fn scene_rgb(encoded: vec3<f32>, color: VideoColor) -> vec3<f32> {
    var linear = vec3(decode_channel(encoded.r), decode_channel(encoded.g), decode_channel(encoded.b));
    if color.luminance.w != 0.0 {
        let luminance = max(dot(linear, color.luminance.xyz), 0.0);
        linear *= pow(luminance, 0.2) * (1000.0 / 203.0);
    }
    return vec3(dot(color.red.xyz, linear), dot(color.green.xyz, linear), dot(color.blue.xyz, linear));
}

struct SourceTransform {
    row_x: vec4<f32>,
    row_y: vec4<f32>,
};

struct YuvConversion {
    offset: vec4<f32>,
    scale: vec4<f32>,
    red: vec4<f32>,
    green: vec4<f32>,
    blue: vec4<f32>,
    chroma: vec4<f32>,
    color: VideoColor,
};

struct YuvInput {
    transform: SourceTransform,
    conversion: YuvConversion,
};

struct RgbaInput {
    transform: SourceTransform,
    color: VideoColor,
};

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let positions = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(positions[index], 0.0, 1.0);
}

// Resolve the display pixel center before chroma subsampling.
fn source_position(position: vec2<f32>, transform: SourceTransform) -> vec2<f32> {
    let p = vec3(position, 1.);
    return vec2(dot(transform.row_x.xyz, p), dot(transform.row_y.xyz, p));
}

fn yuv_to_scene(samples: vec3<f32>, conversion: YuvConversion) -> vec4<f32> {
    let yuv = (samples - conversion.offset.xyz) * conversion.scale.xyz;
    let rgb = vec3(dot(conversion.red.xyz, yuv), dot(conversion.green.xyz, yuv), dot(conversion.blue.xyz, yuv));
    return vec4(scene_rgb(rgb, conversion.color), 1.0);
}
