# Properties and editor features

[Plugin API v1](README.md) · **Properties** · [Rendering](rendering.md) · [Inputs](inputs.md)

## Properties

Properties appear in declaration order. Inputs and editor features reference
their IDs; shaders use the generated [property interface](rendering.md#property-access).

Scalar types are `f32`, `f64`, `i32`, `u32`, `bool`, `color`, `string`, `path`, `file`, and finite
`enum` choices. A scalar declares its type, plain default, and editing settings.
A property declares either a scalar with `type` and `default` or a `tuple` of
2–64 scalar declarations. Either form can have an `array` block. Tuple
components are always scalars.

Use `f64` for double-precision values such as the source duration. The
inspector, project files and scripts preserve this precision. Shader property
blocks omit `f64` components. An ordinary `f64` property supports animation.
A property referenced by `playback.source_duration` must be static.

```json
{
  "id": "position",
  "label": { "en-US": "Position" },
  "tuple": [
    { "type": "f32", "default": 0, "animatable": true, "ui": { "label": { "en-US": "X" }, "unit": "px" } },
    { "type": "f32", "default": 0, "animatable": true, "ui": { "label": { "en-US": "Y" }, "unit": "px" } }
  ]
}
```

Property values can be edited directly. Each scalar has its own settings,
including those inside tuples and arrays.

| Setting | Default | Purpose |
| --- | --- | --- |
| `animatable` | `false` | Available on `f32`, `f64`, `i32`, `u32`, colors and paths |
| `scene_bindable` | `true` | Allow connections to scene variables |
| `constraints` | Unrestricted | `min` and `max` for `f32`, `f64`, `i32`, and `u32` defaults, edits, loaded values, and animation keys |
| `ui` | Scalar defaults | Labels, units, steps, and editor hints |

Units are shared by projects, shaders, and controls. `ui.step` sets the button
increment; `ui.drag_step` sets the change per horizontal pixel. Missing tuple
scalar labels use one-based indices. Color is one scalar.

### Updating an earlier v1 manifest

Keep `api_version` at `1`. The loader accepts the current declaration format
only. Property IDs, component order, and shader field names can stay the same.

- Replace `"type": "tuple"` and `"elements": [...]` with `"tuple": [...]`.
- For `"type": "array"`, move `min_items`, `max_items`, and the list of
  initial values in `default` into an `array` object. Move the contents of
  `element` up to the property and remove the array type tag. Convert any
  tuple there using the same rule.
- Omit `animatable` on file, string, boolean, and enum scalars. Only
  `f32`, `f64`, `i32`, and `u32` accept `constraints`.

### Arrays

Add an `array` block to repeat a scalar or tuple. It requires `max_items` and
a `default` list of initial elements. `min_items` defaults to one. Set it to
zero to allow an empty array, including `"default": []`.

The scalar defaults outside the `array` block supply values for newly added
elements. Inside `array.default`, write each scalar as a plain value and each
tuple as a list of values in declaration order.

```json
{
  "id": "points",
  "label": { "en-US": "Points" },
  "tuple": [
    { "type": "f32", "default": 0 },
    { "type": "f32", "default": 0 }
  ],
  "array": {
    "min_items": 3,
    "max_items": 1024,
    "default": [[0, 0], [100, 0], [50, 100]]
  }
}
```

Defaults initialize each new item or effect. When a saved project lacks rows
for an entire property, the loader fills it from the default. An explicitly
saved empty array stays empty. Saved elements must contain all their components.
The loader can also repair gaps in older row-based project formats.
An array cannot shrink below `min_items`.

All defaults must satisfy their types and constraints. Scene connections target
individual scalars, not whole arrays. Shaders receive values in array order.
String scalars use a single-line input by default. Set `ui.editor` to
`"multi_line"` for multiline editing or `"font_family"` for a system-font picker.
This works for standalone properties, tuple components, and array elements.
A fallback-font list uses the font picker on each string.

```json
{
  "id": "font_family",
  "label": { "en-US": "Font" },
  "type": "string",
  "default": "",
  "ui": { "editor": "font_family" },
  "array": {
    "min_items": 0,
    "max_items": 1024,
    "default": []
  }
}
```

An array of tuples can mix normal text and font selection per component.

```json
{
  "id": "labels",
  "label": { "en-US": "Labels" },
  "tuple": [
    { "type": "string", "default": "Text" },
    { "type": "string", "default": "", "ui": { "editor": "font_family" } }
  ],
  "array": {
    "max_items": 1024,
    "default": [["Text", ""]]
  }
}
```

### Enums and animation

```json
{
  "id": "mode",
  "label": { "en-US": "Mode" },
  "type": "enum",
  "default": 0,
  "variants": [
    { "value": 0, "label": { "en-US": "Outside" } },
    { "value": 1, "label": { "en-US": "Inside" } }
  ]
}
```

Values and displayed choices must be unique. Unlabeled choices use the numeric
value. Shaders represent enums as `u32`.

Animation targets individual scalars. Numbers, colors, and paths interpolate.
Other types and array structure stay static. Integers round after interpolation.
Colors share one curve across RGBA.

### SVG paths

A `path` scalar stores SVG path data (the value of the `d` attribute) up to
65,536 bytes. An empty string draws nothing. Set `animatable` to `true` to
keyframe the entire shape. The [path input](inputs.md#svg-path) also supports
independent animation of stroke range and colors.

```json
{
  "id": "path",
  "label": { "en-US": "Path Data" },
  "type": "path",
  "animatable": true,
  "default": "M 10 70 C 25 10 75 10 90 70"
}
```

Each nonempty value defines one continuous path. Start with a single
`M` or `m` command. An optional `Z` or `z` must be the final command.

Morphing pairs vertices in drawing order, starting at the first vertex.
Both keys must have the same vertex count after SVG expansion and both
must be open or both closed. Straight and quadratic segments can morph into
cubic curves. All anchors and handles follow the same easing curve. For
closed shapes, keep the start vertex and winding direction consistent to
avoid twisting. Incompatible shapes hold the earlier value until the next
key. An intermediate value exceeding the byte limit also uses the earlier key.

At a key, the preview and inspector edit that shape. Between keys, both
neighboring shapes are editable. The closer key takes priority for coincident
handles and clicks on empty space. Adding or deleting a vertex edits the
targeted shape without automatically matching vertices across the track.

Click inside the box to start or extend an open path. Double-click the
first vertex to close the path with a straight line or reopen it. Click
on any segment, including the closing line, to split it. Drag a vertex to
move it or Alt-click to remove it.

Vertices and Bézier handles use the same controls as `points`. Drag the
center of the cross to move freely, the vertical bar to move left or right,
or the horizontal bar to move up or down. The cursor shows the allowed
direction until you release the mouse.

Shift-drag a vertex to pull out one Bézier handle per adjoining segment.
An isolated point has no handles. Open endpoints have one each. Interior
vertices and all vertices on a closed path can have two. Dragging one handle
keeps both in line and preserves the other handle's length. Alt-drag a
handle to move it independently and create a corner.

Visual edits write absolute commands and convert arcs to cubic Bézier curves.
Quadratic curves retain their original degree until an edit requires
independent controls at each end.
Text edits preserve the entered commands. Bindings disable direct editing.

### Files

```json
{
  "id": "source_file",
  "label": { "en-US": "Source" },
  "type": "file",
  "default": null,
  "ui": { "extensions": ["mp4", "mov"] }
}
```

Files are optional paths saved relative to the project when possible.
`ui.extensions` suggests selection/import extensions without restricting values.
`ui.directory: true` uses a folder picker instead; it cannot be combined with
`ui.extensions`. Directory properties retain the same optional path value,
project-relative persistence, scene bindings, and Undo behavior as files.
Unset or unavailable files are allowed. Files may occur in collections, but
media and audio inputs reference standalone file properties and declare their
own readers.

## Editor features

Items and effects declare features in `editor`. Each kind can occur once;
`label` is item-only.

| Type | References | Behavior |
| --- | --- | --- |
| `position` | `property` | Preview position handle |
| `size` | `property`, `position` | Preview size handles |
| `aspect_lock` | `property` | Ratio-lock toggle; optional `default` is false |
| `path` | `property`, `position`, `size` | SVG vertices and Bézier handles |
| `points` | `property`, `position`, `size` | Vertex handles |
| `label` | `property` | Item label from a standalone string or file property |

Declare the label source explicitly, for example
`{ "type": "label", "property": "source_file" }`. String values supply the label
text; file values supply the filename without its extension. Labels use the
first nonempty line, normalize whitespace, and truncate to 40 characters including
an ellipsis. A missing declaration or empty value falls back to the item type's
display name. Other file properties do not contribute to the label.

Position, size, and aspect-lock properties are two-`f32` tuples. Points are an
array of such tuples expressed as percentages: `[0, 0]` is top-left and
`[100, 100]` bottom-right. Ratio locking affects direct edits. Animation and
bindings remain independent.

The preview exposes the same keys as the inspector. At a keyframe it shows that
key, and between keys it shows the two endpoints of the current interval.
Dragging edits existing values, including linked equal neighbors, without adding
keys. The motion guide still spans the item.

Position and point handles pair keys at the same time. A constant axis can
accompany either endpoint. An unmatched key has a single-axis handle at the
other axis's current value. Bound axes are read-only. Drag the center of a
cross to move both axes, or one arm to move a single axis.

Size corners preserve the width/height ratio even when ratio locking is disabled.
They use the same pairing rule. Edge-center handles edit one dimension and
remain available for unmatched keys.

Each drag picks one handle. The closest handle wins, with vertices taking
precedence over transform handles on a tie. Coincident handles of the same
animated property favor the key nearest the playhead.

Size, points, path, and media placement accept an optional `origin`: two enums
containing exactly `0`, `1`, and `2` for start/center/end on each axis. Omission
means center. Position identifies that origin and stays fixed when origin or
size changes. Use `item::placement_center(position, size, origin)` in shaders and
the matching [bounds helper](rendering.md#placement-and-projection).

Playback uses ordinary item properties and a single item-level declaration;
see [Playback and audio](inputs.md#playback-and-audio).
