import package::generated::host::render::{ZeriumVertex, vertex};
import package::generated::host::effect::{uv_to_position, sample_input, sample_source};
import package::generated::host::temporal::info;

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> ZeriumVertex {
    return vertex(vertex_index);
}

@fragment
fn fragment_main(input: ZeriumVertex) -> @location(0) vec4<f32> {
    let position = uv_to_position(input.uv);
    let sample = sample_input(position);
    let mean = sample_source(position);
    return mean + (sample - mean) / f32(info().sample_index + 1u);
}
