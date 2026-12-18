@group(0) @binding(0)
var source: texture_2d<f32>;
@group(0) @binding(1)
var source_sampler: sampler;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corners = array<vec2<f32>, 3>(
        vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0),
    );
    let corner = corners[index];
    return VertexOutput(
        vec4(corner, 0.0, 1.0),
        corner * vec2(0.5, -0.5) + vec2(0.5),
    );
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(source, source_sampler, input.uv);
    return vec4(color.rgb * color.a, color.a);
}

// Scene white is 203 cd/m². Reinhard compression on linear luminance keeps
// the shadow slope at one and reserves headroom for specular highlights.
fn tone_map_sdr(rgb: vec3<f32>) -> vec3<f32> {
    let luminance = max(dot(rgb, vec3(0.2126, 0.7152, 0.0722)), 0.0);
    let scale = 1.0 / (1.0 + luminance);
    let gray = luminance * scale;
    let chroma = (rgb - vec3(luminance)) * scale;

    // BT.2020 primaries can land outside BT.709. Reduce chroma only until
    // the most saturated channel fits, preserving hue and mapped luminance.
    let high = max(max(chroma.r, chroma.g), chroma.b);
    let low = min(min(chroma.r, chroma.g), chroma.b);
    let saturation = min(1.0, min((1.0 - gray) / max(high, 1e-7), gray / max(-low, 1e-7)));
    return vec3(gray) + chroma * saturation;
}

@fragment
fn hdr_to_sdr(input: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(source, source_sampler, input.uv);
    return vec4(tone_map_sdr(color.rgb) * color.a, color.a);
}
