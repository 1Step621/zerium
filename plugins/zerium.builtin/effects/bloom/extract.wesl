import package::generated::host::effect::{context, pixel_position, load_input};
import package::generated::host::compute::store;
import package::generated::bloom::props;
import package::helpers::light::highlight;

@compute @workgroup_size(8, 8, 1)
fn compute_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(context().output_size)) {
        return;
    }

    let source = load_input(pixel_position(vec2<i32>(id.xy)));
    store(id.xy, highlight(source, props().threshold));
}
