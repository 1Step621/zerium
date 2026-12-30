# Architecture

[Documentation](../README.md) · **Architecture** · [Plugin authoring](../plugin/README.md)

## Workspace boundaries

| Crate | Responsibility | Workspace dependencies |
| --- | --- | --- |
| [`zerium`](../../crates/zerium/src/) | Application workflows, UI, and the media engine | Core and shader |
| [`zerium-core`](../../crates/zerium-core/src/) | Project models, editing, evaluation, persistence, and plugin contracts | None |
| [`zerium-shader`](../../crates/zerium-shader/src/) | Plugin loading, interface generation, WESL translation, and shader validation | Core |

Core and shader have no GPUI, wgpu, or GStreamer dependency. In the application,
`app` owns project lifecycle and consumer workflows, `ui` translates input into
application and core operations, and `engine` owns media processing and native
backends. Engine code does not depend on application controllers or UI entities.

```mermaid
flowchart LR
    UI[UI input] --> Editor[TimelineEditor]
    Editor --> View[TimelineSnapshot]
    View --> Engine[Media and rendering]
    Shader[Validated plugin shaders] --> Engine
```

## Implementation guides

| Guide | Contents |
| --- | --- |
| [Editing and project state](editing.md) | Transactions, scene variables, animation, Undo, and persistence |
| [Rendering](rendering.md) | Evaluation, render planning, bounds, and GPU ownership |
| [Media, preview, and export](media.md) | Readers, decode scheduling, audio, and export |
| [Runtime services](runtime.md) | Startup, configuration, plugin validation, and updates |

## Source layout

| Change | Start here |
| --- | --- |
| Item placement, time intervals and scene invariants | [Project model](../../crates/zerium-core/src/project/model/) |
| Commands, gestures and Undo | [Editing](../../crates/zerium-core/src/project/editing/) |
| Resolve a snapshot for a consumer | [Evaluation](../../crates/zerium-core/src/project/evaluation/) |
| Project, scene and clipboard formats | [Persistence](../../crates/zerium-core/src/project/persistence/) |
| Scalar types, arrays, coordinates and constraints | [Property](../../crates/zerium-core/src/property/) |
| Plugin declarations, scripts and shader layouts | [Plugin](../../crates/zerium-core/src/plugin/) |
| Source timing and metadata | [Media](../../crates/zerium-core/src/media/) and [time](../../crates/zerium-core/src/time/) |
| Decode, mix, render or encode | [Input](../../crates/zerium/src/engine/input/), [processing](../../crates/zerium/src/engine/processing/) and [output](../../crates/zerium/src/engine/output/) |
| Preview, export and project lifecycle | [Application](../../crates/zerium/src/app/) |
| Workspace, panels and shared controls | [UI](../../crates/zerium/src/ui/) |

## Domain boundaries

The project model owns invariants. Editing and evaluation both depend on it.
Keep shared property contracts independent of plugins and projects. Import
`Frame`, `Time` and `FrameRate` from `time` across all domains.

Schema owners validate their declarations in private `persistence` modules.
Project persistence handles cross-object references and migrations.
[Project file operations](../../crates/zerium/src/app/project/file.rs) use
[application storage](../../crates/zerium/src/app/storage/) for atomic writes.

## Rust API conventions

- Keep implementation modules private and expose operations through their
  owner. Use the narrowest visibility that covers the callers.
- Return borrowed views for stored data, iterators for traversal, and owned
  collections when callers need a snapshot or a particular ordering.
- Derive presentation data in the UI. Keep separate representations when a
  consumer needs different data or a different lifetime.
- Preserve typed errors through the engine and application. Attach paths,
  owner IDs and other context where they become known. Format messages at
  the UI, logging or external API boundary.
