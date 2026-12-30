# Plugin API v1

[Documentation](../README.md) · **Plugin API v1** · [Architecture](../architecture/README.md)

Each plugin has a `plugin.json` metadata file. Zerium automatically discovers
one declaration per `items/*/item.json` or `effects/*/effect.json`. Use the
entry ID as the directory name to keep declarations next to their WESL sources.

```text
com.example.plugin/
├── plugin.json
├── items/
│   └── shape/
│       ├── item.json
│       └── render.wesl
└── generated/
```

Generate the interfaces after changing the shader contract, then validate the
complete bundle:

```sh
zerium plugin generate path/to/plugin
zerium plugin validate path/to/plugin
```

Both commands default to the current directory. Distribute `generated/` with the
plugin and regenerate it rather than editing it manually.

## Minimal plugin

Save the metadata as `plugin.json` in the plugin root.

```json
{
  "$schema": "https://raw.githubusercontent.com/1Step621/zerium/refs/heads/main/plugins/plugin.schema.json",
  "api_version": 1,
  "id": "com.example.plugin"
}
```

Create `items/shape/item.json`. Shader module paths start at the plugin root.

```json
{
  "$schema": "https://raw.githubusercontent.com/1Step621/zerium/refs/heads/main/plugins/item.schema.json",
  "id": "shape",
  "label": { "en-US": "Shape", "ja-JP": "図形" },
  "category": "shape",
  "icon": "square",
  "render": {
    "properties": [],
    "shader": { "module": "items::shape::render" },
    "bounds": {
      "script": "#{ min: [viewport.min.x, viewport.min.y], max: [viewport.max.x, viewport.max.y] }"
    }
  }
}
```

Create `items/shape/render.wesl` alongside the declaration.

```wesl
import package::generated::host::item::quad_corner;
import package::generated::support::util::scene_color;

@vertex
fn vertex_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return vec4(quad_corner(vertex_index), 0.0, 1.0);
}

@fragment
fn fragment_main() -> @location(0) vec4<f32> {
    return scene_color(vec4(1.0, 0.3, 0.1, 1.0));
}
```

This draws a viewport-sized quad. Generate and validate the bundle with the
commands above.

## Manifest rules

`api_version` must be `1`. Define at least one item or effect. Either directory
can be omitted when unused. The `id` in each declaration identifies the entry.
For editor validation, point `$schema` at [item.schema.json](../../plugins/item.schema.json)
or [effect.schema.json](../../plugins/effect.schema.json). For offline use, keep
both files alongside [plugin.schema.json](../../plugins/plugin.schema.json).
See the bundled [rectangle](../../plugins/zerium.builtin/items/rectangle/item.json)
and [opacity](../../plugins/zerium.builtin/effects/opacity/effect.json) examples.

Validation rejects unknown fields, invalid defaults, unresolved references,
and shader mismatches. Detailed-guide examples are declaration fragments.

Labels are BCP 47 locale maps. Lookup uses a case-insensitive exact match,
`en-US`, then the first translation by locale key; regional tags do not fall back
to language-only tags. Categories are host-defined and group entries across
plugins. Use the [JSON schema](../../plugins/plugin.schema.json) for allowed
categories and field definitions.

Items and effects require an `icon` ID from the application's bundled UI icons,
such as `square`, `media-video`, or `color-wheel`. The ID is the SVG filename
without `icons/` or `.svg`, and is case-sensitive. The application checks that the
icon exists when loading plugins and through `zerium plugin validate`. The same
icon is used in the addition picker and, for items, on the timeline.

## Catalog categories

Categories describe the operation's purpose. Their order is shared by every plugin
in the addition picker. Item categories are `shape`, `text`, `media`, `scene`
(cameras and render-result references), and `other`.

| Effect category | Purpose | Built-in examples |
| --- | --- | --- |
| `transform` | Placement, size, orientation, and arrangement | Translate, rotation, follow path, tile layers |
| `distortion` | Warp image geometry | Wave warp, fisheye, corner pin, displacement map |
| `color` | Adjust or remap colors and tones | Exposure, levels, gradient map, posterize |
| `fill` | Apply a fill or outline | Color gradients, noise fill, outline |
| `blur` | Blur image details | Gaussian blur, motion blur, lens blur |
| `light` | Add light, shading, or shadows | Glow, bloom, light rays, drop shadow, vignette |
| `texture` | Change image detail or simulate a visual texture | Pixelate, dither, sharpen, halftone, glitch, grunge |
| `mask` | Remove image regions or change transparency | Crop, rounded corners, opacity, layer mask, chroma key |
| `transition` | Reveal or hide the image for an entrance or exit | Wipe, noise dissolve |
| `time` | Change which source time is sampled | Time remap |
| `other` | Operations outside the categories above | Custom plugin operations |

## Authoring guides

| Guide | Contents |
| --- | --- |
| [Properties and editor features](properties.md) | Scalar and collection types, animation settings, and preview/timeline editing |
| [Rendering and shaders](rendering.md) | Generated WESL API, image coordinates, output bounds, and effect passes |
| [Visual and audio inputs](inputs.md) | Media readers, playback, text, numbers, render results, and camera views |

The [bundled plugin](../../plugins/zerium.builtin/) provides complete examples.
For runtime ownership, see [Plugin loading and validation](../architecture/runtime.md#plugin-loading-and-validation).

## Breaking changes

`api_version` stays fixed at `1`. The loader expects the current schema.

### Files and IDs

Move each object from the old `items` and `effects` arrays into its own
`items/<id>/item.json` or `effects/<id>/effect.json` file. Remove both arrays
from `plugin.json`. Keep existing IDs and shader module paths.

### Properties

- Replace `"type": "tuple"` and `"elements": [...]` with `"tuple": [...]`.
- For `"type": "array"`, move `min_items`, `max_items`, and the list of
  initial values in `default` into an `array` object. Move the contents of
  `element` up to the property and remove the array type tag. Convert any
  tuple there using the same rule.
- Omit `animatable` on file, string, boolean, and enum scalars. Only
  `f32`, `f64`, `i32`, and `u32` accept `constraints`.

Write array defaults as [ordered elements](properties.md#arrays) and update bounds
scripts to use [coordinate-based property reads](rendering.md#render-surfaces-and-bounds).
Replace `()` in either coordinate with `0`.

### Effects

Move a former `sample` pass's `sampling` field to an `upstream` input. Select
that input with `render.output` for a pure time remap, or with the next pass's
`input` field for further processing. For a former `temporal` pass, generate
the offsets in `samples.script`, select the sequence in a `reduce` pass and
move `reducer` to `shader`. Regenerate the WESL interfaces after these changes.

### Playback

Items with [playback](inputs.md#playback-and-audio) must declare a `source_duration`
reference to a positive `f64` property in seconds. Give it a default such as
`5`, set `scene_bindable` to `false` and omit `animatable`. Zerium updates the
timeline length when the source duration or playback speed changes.

Project-file migrations preserve old playback timing for the bundled video,
audio, and image-sequence items. Old projects using custom playback declarations
require a separate migration by the plugin author.
