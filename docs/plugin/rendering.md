# Rendering and shaders

[Plugin API v1](README.md) · [Properties](properties.md) · **Rendering** · [Inputs](inputs.md)

## Visual property contract

Each item's `render.properties` lists the property IDs used by its shaders,
bounds, and visual inputs, in shader ABI order. Use `[]` for none. Missing or
duplicate IDs and visual input references outside the list are rejected.

Only these properties are evaluated for visuals and exposed to shaders. Keep
purely audio controls outside the list; shared audio/visual properties are
evaluated independently at each consumer's sample times. Effect passes consume the
effect's full property list.

## Generated WESL API

Generate interfaces with `zerium plugin generate path/to/plugin`. Sources import
host functions and owner interfaces explicitly:

```wesl
import package::generated::host::item::{context, quad_corner};
import package::generated::shape::{ZeriumProps, props};
```

| Host module | Purpose |
| --- | --- |
| `package::generated::host::item` | Item context, placement, and quad geometry |
| `package::generated::host::effect` | Effect context, coordinates, images, and color helpers |
| `package::generated::host::render` | Fullscreen vertex type and helper |
| `package::generated::host::compute` | Storage texture output via `store` |
| `package::generated::host::temporal` | Sample information via `info` |

Common math and color helpers live in `package::generated::support::util`.
The `_internal` namespace is private. Each shader owner has a property module at
`package::generated::<entity_id>` and an image module per named input at
`package::generated::<entity_id>::inputs::<input_id>`. Effects that only forward or translate
an input have no generated WESL modules.

Module paths follow the source directory: `filters::blur` resolves to
`filters/blur.wesl`; imports within the bundle start with `package::`.
The top-level `generated` namespace is reserved. Item and effect IDs must be
distinct across both kinds; entity IDs, input IDs, and module components must be
non-reserved WGSL identifiers.

Regenerate after adding or removing a shader, changing IDs, property types,
the order or membership of
`render.properties`, input order, owner kind, or the host API. Labels, defaults,
enum choices, and array length limits do not require regeneration.

### Property access

```wesl
let properties = props(instance_index); // item
let properties = props();               // effect
```

A shader without shader-visible properties has no `ZeriumProps` or `props`.
Tuples use fields `v0`, `v1`, and so on. Arrays use `properties.<id>_len` and
`get_<id>(properties, index)`, imported from the owner's module.

Double-precision (`f64`) values, files, strings and paths have no shader fields.
Input capabilities turn file, string and path content into textures.
Mixed tuples preserve the other scalars' original `vN` indices.
Properties and arrays containing only CPU values are omitted.

### Context and coordinates

`context()` returns physical `output_size`, fixed `composition_size`, logical
`surface_size`, and pixel density `composition_scale`. Import it from `host::item`
or `host::effect` for the current pass. Composition coordinates are centered:
positive X points right and positive Y down.

Item geometry helpers are `placement_center`, `quad_corner`, and `quad_position`.
Rotation and color helpers (`rotate`, `srgb`, `scene_color`) live in
`support::util`. Use generated sampling functions for images; plugin code does
not bind textures or samplers.

## Render surfaces and bounds

Items declare `render.shader` and `render.bounds`. Effects declare ordered
`render.passes` with bounds on each shader pass. Both may declare `render.inputs`.
Items without visual output can omit `render`. Item `vertex_count` defaults to
six and effect `render.scale` defaults to one.

Bounds describe logical content in composition pixels, independently of texture
resolution. Scene bounds are the union of children; scene boundaries do not clip
content. Shader passes receive complete images and render their declared output
extent. Camera views and final output clip to their viewports; plain render
results keep offscreen content. Each intermediate image must fit the GPU texture
limit at its sampling density, including effects on widely separated children.

```json
{
  "type": "render",
  "shader": { "module": "expand" },
  "bounds": {
    "script": "#{ min: [input.min.x - p.get(\"radius\"), input.min.y - p.get(\"radius\")], max: [input.max.x + p.get(\"radius\"), input.max.y + p.get(\"radius\")] }"
  }
}
```

`bounds.script` is a Rhai script returning `#{ min: [x, y], max: [x, y] }`.
Plugin validation compiles the script. Zerium checks the returned rectangle
when rendering with the actual inputs and property values.
An item's initial `input` is the viewport; an effect's is the incoming image.
The shader must draw within its bounds. Invalid, reversed, non-finite, or failed
results stop rendering with a diagnostic identifying the owner/pass.

| Script input | Contents |
| --- | --- |
| `input`, `source`, `viewport` | Rectangles with `min`, `max`, `center`, and `size`; each point has `x` and `y` |
| `p.get(id)` | Standalone scalar |
| `p.get(id, element_index, component_index)` | Scalar at zero-based integer coordinates. Non-array properties use element `0`; single-component values use component `0`. |
| `p.array_len(id)` | Number of elements in an array property |
| `images.<id>` | Named image rectangle |
| `o.<id>` | Numeric pass override; use `o["0"]` for a numeric ID |

For example, `p.get("position", 0, 0)` reads a tuple's first component,
`p.get("points", 2, 1)` reads the third point's second component, and
`p.get("fonts", 0, 0)` reads the first entry of a string array. Reading an
unknown property or an out-of-range coordinate reports a script error.

Booleans remain booleans, integers and enums remain integers, colors are
four-component arrays, and text is a string. Inputs are read-only and every
execution starts with a fresh scope. Scripts support local bindings, functions,
conditionals, arrays, maps, and loops, plus math such as `abs`, `sin`, `cos`,
`min`, `max`, `exp2`, `pow`, `lerp`, and `clamp`. Execution is bounded to 50,000
operations and 32 call levels, with no imports or dynamic `eval`.

For ordinary passes, `source` is the first pass's input. A [reduction](#reducing-a-sequence)
uses the union of available samples for its bounds inputs. Later passes use
the reduced image as `source`.

### Placement and projection

Reading a `path` property returns a Rhai `Path` value. Use
`path.point_at(progress, width, height)` to sample a position relative to the
center of the path's box. The result has `x` and `y` components in composition
pixels. All three arguments accept finite integers or floats.

```rhai
let path = p.get("path");
let midpoint = path.point_at(50, 320, 240);
[midpoint.x, midpoint.y]
```

The method scales the path to the supplied width and height before measuring
arc length. Progress is a percentage clamped to 0–100 and includes the closing
edge. An empty path returns zero offset. A path with no length returns its
first point relative to the center.

[`follow_path`](../../plugins/zerium.builtin/effects/follow_path/effect.json)
adds the sampled offset to the effect position and subtracts `input.center`
to get the displacement for the [translation pass](#translation).

`placement_center(position, size, origin)` matches the WESL item helper. It uses
unpadded size and origin `0` (start), `1` (center), or `2` (end):

```text
placement_center(p.get("position", 0, 0), p.get("size", 0, 0), p.get("origin", 0, 0))
    - abs(p.get("size", 0, 0)) / 2.0
```

Use component `1` for the vertical axis. Numbers may be integers or floats.
Origin must be an integer in range.

`projected_rect(min, max, rotation, center, focal, near_ratio)` returns the same
bounds map. Pass arrays for the corners, XYZ rotation in degrees, and rotation
center, then focal length and near clip ratio. Match the shader's projection and
near depth; see the bundled [3D rotation shader](../../plugins/zerium.builtin/effects/rotate_3d/render.wesl)
and its [declaration](../../plugins/zerium.builtin/effects/rotate_3d/effect.json).

## Image sampling

Images pair a texture with metadata: logical `bounds_min`/`bounds_size`, raster
coverage `raster_min`/`raster_size`, and pixels per composition unit in `density`.
Outside pixels are transparent, including bilinear filtering at raster edges.

Named image modules expose:

```wesl
import package::generated::image::inputs::source::{info, position, sample, sample_uv, load};

let descriptor = info();
let center = position(vec2(0.5)); // normalized logical image coordinates
let color = sample(center);     // composition coordinates, bilinear
let normalized = sample_uv(uv); // logical image UVs, bilinear
let exact = load(center);        // composition coordinates, nearest texel
```

Effect passes access the previous pass as `input` and the original image entering
the effect as `source`, through `package::generated::host::effect`:

| Named-image function | Previous pass | Original source |
| --- | --- | --- |
| `info` | `input_info` | `source_info` |
| `position` | `input_position` | `source_position` |
| `sample` | `sample_input` | `sample_source` |
| `sample_uv` | `sample_input_uv` | `sample_source_uv` |
| `load` | `load_input` | `load_source` |

Named inputs have separate modules, so they can also be called `input` or
`source`. WESL import aliases distinguish multiple images. Media and text use
centered native pixel bounds; render results already use scene coordinates.

### Output coordinates

`host::effect::uv_to_position` and `host::effect::pixel_position` map surface
UVs and integer pixels to composition coordinates. Item shaders use
`item::pixel_position(fragment_position.xy)`. The engine uses logical output
bounds for planning and supplies the raster surface to the shader. Use
`input_reference_uv` or `source_reference_uv` for coordinates relative to
the corresponding input image.

`host::render` provides `ZeriumVertex` and `vertex` for fullscreen passes.
Compute passes write through `host::compute::store(pixel, color)`.
Color helpers `straight`, `over`, and `premul` live in `host::effect`.

## Effects and passes

Effects declare either a nonempty `render.passes` array or a single named
`render.output`. A render, compute or translate pass can select a single named
image using `input`. By default it receives the preceding pass's result, or the
current upstream image for the first pass. A [reduction](#reducing-a-sequence)
selects an image sequence. The last pass supplies the effect's output.

An example compute pass uses the default input.

```json
{
  "render": {
    "passes": [{
      "type": "compute",
      "shader": { "module": "blur" },
      "dispatch": ["width", "height", "one"],
      "bounds": {
        "script": "#{ min: [input.min.x - 10, input.min.y], max: [input.max.x + 10, input.max.y] }"
      },
      "overrides": { "direction_x": 1, "direction_y": 0 }
    }]
  }
}
```

Render entry points default to `vertex_main` and `fragment_main`; compute defaults
to `compute_main`. Workgroup size comes from `@workgroup_size`. Dispatch dimensions
are `width`, `height`, `max_dimension`, or `one`, rounded up to workgroups.

Pass `overrides` set WGSL `override` declarations by name or the decimal string
of an explicit `@id`. Values convert to the declared scalar type; booleans use
`0` or `1`. Omitted values use shader defaults:

```wesl
override direction_x: f32 = 1.0;
override direction_y: f32 = 0.0;
```

### Translation

A `translate` pass moves the current image by a vector in composition pixels.
Its Rhai script uses the [bounds script inputs](#render-surfaces-and-bounds)
and must return two finite numbers in the order `[dx, dy]`.

```json
{
  "type": "translate",
  "offset": {
    "script": "[p.get(\"offset\", 0, 0), p.get(\"offset\", 0, 1)]"
  }
}
```

Zerium shifts the image's logical bounds and raster coverage together.
The next pass sees the moved image as `input`. The effect's `source` stays
in its original position. Consecutive translations add up before sampling.
The pass needs no shader, bounds declaration, or intermediate texture.

### Updating older effects

Move a former `sample` pass's `sampling` field to an `upstream` input. Select
that input with `render.output` for a pure time remap, or with the next pass's
`input` field for further processing. For a former `temporal` pass, generate
the offsets in `samples.script`, select the sequence in a `reduce` pass and
move `reducer` to `shader`. Regenerate the WESL interfaces after these changes.

### Forwarding one image

`render.output` forwards a named single image directly. The bundled
[Time Remap](../../plugins/zerium.builtin/effects/time_remap/effect.json)
selects an [upstream input](inputs.md#upstream-images) at a normalized progress
and needs no shader or intermediate image.

```json
{
  "render": {
    "inputs": [{
      "id": "remapped",
      "type": "upstream",
      "sampling": { "type": "progress", "progress": "progress" }
    }],
    "output": "remapped"
  }
}
```

### Reducing a sequence

A `reduce` pass folds a named [image sequence](inputs.md#image-sequences-in-effects)
in declaration order. The fragment shader reads the current sample through
`sample_input` and the accumulated result through `sample_source`. The initial
accumulator is transparent. Each invocation produces the next accumulator.
The renderer can recycle intermediate textures after their final read.

```json
{
  "render": {
    "inputs": [{
      "id": "history",
      "type": "upstream",
      "samples": { "script": "[-1.5, 0, 1.5]" }
    }],
    "passes": [{
      "type": "reduce",
      "input": "history",
      "shader": { "module": "effects::motion_blur::reduce" },
      "bounds": {
        "script": "#{ min: [input.min.x, input.min.y], max: [input.max.x, input.max.y] }"
      }
    }]
  }
}
```

Bounds use the union of the available samples for both `input` and `source`.
All steps share the same output extent. The final accumulator becomes both
`input` and `source` for the next pass. Reducers may use named single images.
Use a render or compute pass for indexed access to a sequence.

`host::temporal::info()` returns the zero-based `sample_index`, `sample_count`,
signed `frame_offset`, and `sample_progress` equal to
`(sample_index + 0.5) / sample_count`. See the bundled
[Motion Blur declaration](../../plugins/zerium.builtin/effects/motion_blur/effect.json)
and [averaging shader](../../plugins/zerium.builtin/effects/motion_blur/reduce.wesl).

### Indexed access

Render and compute shaders import a named sequence just like a single image.
The generated functions take a zero-based `u32` index. This fragment selects
a different instant for each horizontal position.

```wesl
import package::generated::slit_scan::inputs::history::{count, sample};
import package::generated::host::effect::uv_to_position;
import package::generated::host::render::ZeriumVertex;

@fragment
fn fragment_main(input: ZeriumVertex) -> @location(0) vec4<f32> {
    let index = min(u32(input.uv.x * f32(count())), count() - 1u);
    return sample(index, uv_to_position(input.uv));
}
```

| Function | Result |
| --- | --- |
| `count()` | Number of samples, including transparent and repeated entries |
| `frame_offset(index)` | Signed offset in frames |
| `info(index)` | Logical bounds, raster coverage and density for this image |
| `sample(index, position)` | Bilinear sample in composition coordinates |
| `sample_uv(index, uv)` | Bilinear sample relative to this image's logical bounds |
| `load(index, position)` | Nearest texel in composition coordinates |

Out-of-range indices return transparent pixels or zero metadata. Each sequence
used by `sample`, `sample_uv` or `load` needs one GPU array layer per entry.
Layers share the largest width and height in that pass. The GPU layer limit
and available memory apply. Reading only `count`, `frame_offset` or `info`
uses no array layers for that sequence. A reduction can process images one
at a time in the order specified by the script.
