# Visual and audio inputs

[Plugin API v1](README.md) · [Properties](properties.md) · [Rendering](rendering.md) · **Inputs**

Items and effects declare up to eight visual inputs in `render.inputs`. Order
fixes GPU binding order; IDs are unique WGSL identifiers. Inputs use scene-linear,
premultiplied color through generated [sampling functions](rendering.md#image-sampling).

## Upstream images

Effects can request the image immediately before their own stage with
`{"type":"upstream","id":"current"}`. By default this reads the current frame.
The optional `sampling` field selects another time using one `f32` property.

| Declaration | Selected local frame |
| --- | --- |
| `{"type":"progress","progress":"progress"}` | Progress clamped to 0–1 times `duration - 1` |
| `{"type":"offset","offset":"delay"}` | Current frame plus the signed offset |

Both modes preserve fractional frames. Earlier effects, media, scene children
and instance bindings use the selected time. The sampling controls and later
effects use the consuming time. Audio keeps its own clock. Samples outside the
owner's duration are transparent. A child can be sampled outside an ancestor's
visible interval. This also applies to nested sampling and render-result captures.

### Image sequences in effects

Use `samples` instead of `sampling` to request an ordered sequence. A Rhai script
returns a nonempty array of finite frame offsets. The order and repeated entries
are preserved. Negative offsets look back and positive offsets look ahead.

```json
{
  "id": "history",
  "type": "upstream",
  "samples": { "script": "[-3, -0.5, 0, 2, 0]" }
}
```

Scripts have access to `p` (sampled properties), `frame` (current local frame),
`duration` (owner duration in frames), and `fps`. For example, the following
script uses an integer count property and samples one frame at equal intervals.

```rhai
let n = p.get("samples");
let offsets = [];
for i in 0..n {
    offsets.push((i + 0.5) / n - 0.5);
}
offsets
```

`images.history` in a geometry script is the union of available sample bounds.
A sequence can feed a [reduction](rendering.md#reducing-a-sequence) or be
[indexed from a shader](rendering.md#indexed-access). The graph allows up to
4096 sampled requests across four nested sampling levels. Normal Rhai execution
limits also apply.

## Media

```json
{
  "type": "media",
  "id": "source",
  "file": "source_file",
  "reader": "zerium.video",
  "placement": { "position": "position", "size": "size", "origin": "origin" }
}
```

`file` references a standalone file property. Built-in readers are `zerium.video`,
`zerium.image` (raster images), `zerium.image_sequence` (a folder of still images),
`zerium.svg`, and `zerium.audio` (including audio in video files).
Multiple inputs can share a file with different readers. All media inputs use
the owning item's playback settings. Missing visual frames produce transparency.

Optional `placement` uses position and size pairs plus the
[origin contract](properties.md#editor-features). It guides source resolution;
without it, the host requests the render target size. The reader determines the
returned resolution. Inputs do not declare their own playback clocks. Without
item playback, temporal sources start at zero at 1× and stop at EOF. Images stay static.

The SVG reader rasterizes at the displayed size in output pixels. The preview
rounds each dimension up to a multiple of 64 to reuse images during resizing.
Export uses the requested dimensions without this rounding.

### Image sequences

An image sequence references a file property with `ui.directory: true` and uses
`reader: "zerium.image_sequence"`. Its optional `frame_rate` references an `f32`
property constrained to `0.001..=1000`, with animation and scene bindings disabled.
The bundled Image Sequence item initializes this property from the project FPS
when created, then keeps its source cadence independent of project settings.
Changing the source FPS leaves the authored source start and duration in seconds
unchanged; the images included in that time range can change.

The reader includes PNG, JPEG, WebP, BMP, and TIFF files directly inside the
folder. Hidden names and subdirectories are excluded. Names use ASCII
case-insensitive natural ordering (`1.png`, `2.png`, `10.png`), with deterministic
ties for padding and case. Every image must have the same oriented dimensions;
empty folders, unreadable images, and dimension mismatches report errors.
Alpha is retained. Each image occupies one source frame, with no frame blending.

The reader uses the folder's current contents. Background refreshes detect added,
removed, and edited images and update the naturally sorted file list. Metadata is
discovered again after loading a project. These updates keep the
item's authored interval and trim unchanged. Images decode on demand.

## Playback and audio

Items declare audio separately in their top-level `audio` array:

```json
{
  "audio": [{
    "id": "sound",
    "file": "source_file",
    "reader": "zerium.audio",
    "volume": "volume",
    "preserve_pitch": "preserve_pitch"
  }]
}
```

Audio IDs are unique within the item. `volume` references an `f32` linear gain;
a missing stream contributes silence. `preserve_pitch` references a bool that
keeps pitch while playback speed changes. It must disable animation and set
`scene_bindable: false`. Gain sampling is described under
[Audio](../architecture/media.md#audio).

Items optionally declare one top-level `playback` block:

```json
{
  "playback": {
    "source": { "type": "media", "id": "source" },
    "source_start": "source_start",
    "source_duration": "span",
    "playback_speed": "rate",
    "end_behavior": "end_behavior"
  }
}
```

`source` identifies the primary input for initial duration and size discovery.
Use `type: "media"` for a named visual media input or `type: "audio"` for a named
audio input. Creating an item from an imported file initializes its source start
and clip duration;
editing file references and later metadata changes preserve it. Visual media, audio,
and media inputs inside effects all use this one resolved playback setting.
The remaining fields reference ordinary properties defined by the item:

| Reference | Property type | Meaning |
| --- | --- | --- |
| `source_start` | `f32` | Nonnegative source start, seconds |
| `source_duration` | `f64` | Positive number of source seconds before applying speed |
| `playback_speed` | `f32` | Multiplier, 0–1000 (item schemas may narrow this range) |
| `end_behavior` | Enum `[0, 1, 2]` | Stop, loop, hold |

Use distinct properties for each reference. Disable animation and set
`scene_bindable` to `false` on all of them. For example, the `span` property above
can be declared as follows.

```json
{
  "id": "span",
  "label": { "en-US": "Source duration", "ja-JP": "使用時間" },
  "type": "f64",
  "default": 5,
  "scene_bindable": false,
  "constraints": { "min": 0 },
  "ui": { "unit": "s", "step": 0.01 }
}
```

Every item stores its start and positive duration in integer timeline frames.
Playback maps the local clip time to `source_start + local_seconds * playback_speed`.
At zero speed, video stays at the source start and audio is silent.
The built-in video, audio and image sequence items support speeds from 0× to 1000×.
Audio processing
chains SoundTouch stages when the rate or tempo exceeds a single stage's
0.1–10 range. Extreme speeds can reduce audio quality and preview performance.
The mapped interval may exceed the stream. At EOF, stop produces transparent
video/silent audio; loop wraps; hold retains the last video frame and produces
silent audio. EOF behavior does not change clip length.

Import initializes the referenced duration property from the primary source.
At positive speed, editing either duration or speed sets clip length to
`source_duration / playback_speed`, rounded up to whole frames. The left edge
stays fixed and animations resize with the clip. At zero speed the clip keeps its current length. Restoring a positive
speed uses the saved span. A change that would overlap a neighbor is rejected.

Trimming a playing clip changes the span. Moving the left edge also adjusts
the source start. Stretching preserves the span and updates the speed.
Changing source start, source FPS or a file reference preserves clip length.

Time controls are ordinary declared properties, using the same Inspector and
Undo paths as other properties.

## Generated textures

The preview generates path, text, and number textures in the background. While
a new texture is pending, the preview shows the most recent image for that
input, or transparency on first use. Export waits for the requested pixels.

## SVG path

```json
{
  "type": "path",
  "id": "source",
  "path": "path",
  "style": {
    "size": "size",
    "fill_enabled": "fill_enabled",
    "fill_color": "fill_color",
    "width": "width",
    "color": "color",
    "stroke_start": "stroke_start",
    "stroke_end": "stroke_end"
  }
}
```

The `path` field references a standalone [path property](properties.md#svg-paths).
Coordinates run from `(0, 0)` at the top left to `(100, 100)` at the bottom right.
The texture clips to this box and scales to the two-`f32` size. Stroke width
is measured in composition pixels and stays fixed when the item is resized.
Caps and joins are round. A width of zero hides the stroke. The two `f32`
stroke limits are percentages of the path length in the original coordinate
space. They leave the fill intact.

`fill_enabled` references a boolean. `color` and `fill_color` reference stroke
and fill colors. See the [built-in path](../../plugins/zerium.builtin/items/path/item.json)
for a complete example.

## Text

```json
{
  "type": "text",
  "id": "title",
  "text": "text",
  "style": {
    "size": "size",
    "font_family": "font_family",
    "font_size": "font_size",
    "letter_spacing": "letter_spacing",
    "line_spacing": "line_spacing",
    "color": "color",
    "outline_width": "outline_width",
    "outline_color": "outline_color",
    "bold": "bold",
    "italic": "italic",
    "horizontal_alignment": "horizontal_alignment",
    "vertical_alignment": "vertical_alignment"
  }
}
```

`text` is a string. Style references use:

| References | Type |
| --- | --- |
| `size` | Two-`f32` tuple |
| `font_family` | String array |
| `font_size`, `outline_width`, `letter_spacing`, `line_spacing` | `f32`, composition pixels |
| `color`, `outline_color` | `color` |
| `bold`, `italic` | `bool` |
| `horizontal_alignment`, `vertical_alignment` | Enum exactly `[0, 1, 2]` |

Alignment means left/center/right or top/center/bottom; vertical alignment uses
line boxes. Letter spacing adjusts glyph advances. Line spacing adds to the
default line height of 1.2 times font size, with a minimum of one render pixel.
Negative spacing tightens layout; zero preserves defaults.

## Number

A `number` input shares text's `style`, replacing `text` with `value` (`f32`,
`i32`, or `u32`) and `decimal_places` (`u32` constrained to `0..=10`). Formatting
follows evaluation: `12.3` at two places displays `12.30`. See the bundled
[Number shader](../../plugins/zerium.builtin/items/number/render.wesl).

## Render result

```json
{
  "type": "render_result",
  "id": "behind",
  "start_offset": "start_offset",
  "end_offset": "end_offset",
  "hide_original": "hide_original"
}
```

Offsets are `u32` properties constrained to `1..=30`, relative to the owning layer
within its scene. The offset properties cannot be animated; scene bindings are
allowed. `1` is immediately behind it. The inclusive range accepts
either order; out-of-range layers are transparent. The `hide_original` bool
removes captured layers from normal output, without removing other captures'
dependencies.

Without `view`, the input keeps complete composition bounds. An optional camera
clips to the scene viewport:

```json
{ "view": { "position": "position", "zoom": "zoom", "angle": "angle" } }
```

`position` is an `f32` pair in scene pixels, `zoom` an `f32` percentage with a
positive minimum, and `angle` an `f32` clockwise angle in degrees. All support
animation. Views can capture offscreen content in nested scenes and effects;
nested cameras retain their own clips. See [Bounds](rendering.md#render-surfaces-and-bounds)
and the bundled [Camera shader](../../plugins/zerium.builtin/items/camera/render.wesl).
