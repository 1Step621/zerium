# Developer documentation

For build instructions, see [Contributing](../README.md#contributing).

## Working on Zerium

| Task | Guide |
| --- | --- |
| Find the crate or module that owns a feature | [Architecture](architecture/README.md) |
| Change editing, Undo or project files | [Editing and project state](architecture/editing.md) |
| Work on timeline rows or key selection | [Timeline and dope sheet](architecture/editing.md#timeline-and-dope-sheet) |
| Trace a frame through scene evaluation and GPU rendering | [Rendering](architecture/rendering.md) |
| Investigate decoding, [audio](architecture/media.md#audio), [preview](architecture/media.md#preview) or [export](architecture/media.md#export) | [Media pipeline](architecture/media.md) |
| Change startup, configuration or plugin loading | [Runtime services](architecture/runtime.md) |

## Writing plugins

Start with the [minimal plugin](plugin/README.md#minimal-plugin) or
[update an existing v1 plugin](plugin/README.md#breaking-changes).
The [bundled plugin](../plugins/zerium.builtin/) contains working examples.

- [Properties and editor features](plugin/properties.md)
- [Visual and audio inputs](plugin/inputs.md)
- [Rendering and shaders](plugin/rendering.md)

Validate declarations against the [manifest](../plugins/plugin.schema.json),
[item](../plugins/item.schema.json) and [effect](../plugins/effect.schema.json) schemas.
