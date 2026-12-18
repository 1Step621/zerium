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

## Data passed between stages

| Operation | Data the next stage needs |
| --- | --- |
| Edit | A value and scalar address, or an operation on a property branch. A successful edit publishes the authored state and records Undo. |
| Open or save | A path and a document. Format adapters handle legacy records without exposing them to editing. |
| Import media | A path and the destination property. Probing returns an imported file with metadata, or a per-file error. |
| Preview or export | A timeline view or snapshot and a time. Scene planning requests source frames; the decoder receives asset, size, and time, not the scene graph. |
| Build GPU pipelines | Validated shader source, entry points, and constants. Drawing consumes an execution plan, not plugin declarations. |
| Mix audio | Decoder sources plus gain for the audible clips. There is no render-item intermediate. |

Keep a separate representation when its contents or lifetime serve a distinct
consumer. Avoid copying an object into a new state record merely to pass it
between functions. Compute labels and other presentation-only data where they
are displayed.

## Source layout

Core is grouped by the objects it owns:

- [`project`](../../crates/zerium-core/src/project/) owns project state, scenes,
  timeline items, animation, editing, evaluation, and saved project/scene files.
- [`plugin`](../../crates/zerium-core/src/plugin/) owns plugin catalogs and
  declarations, script programs, and shader ABI definitions.
- [`property`](../../crates/zerium-core/src/property/) owns shared property
  schemas, scalar values, coordinates, constraints, and editor metadata.
  Plugins, projects, media consumers, and shader generation use this contract
  directly.
- [`localized_text`](../../crates/zerium-core/src/localized_text.rs) owns localized
  labels and locale fallback, shared by property schemas and plugin declarations.
- [`media`](../../crates/zerium-core/src/media/) owns source assets, metadata,
  source playback mapping, and playback validation errors.
- [`time`](../../crates/zerium-core/src/time/) owns continuous `Time`, integer
  `Frame`, rational `FrameRate`, and the OS monotonic-clock adapter in `time::clock`.

Within `project`, [`model`](../../crates/zerium-core/src/project/model/) holds
state and its invariants, [`editing`](../../crates/zerium-core/src/project/editing/)
holds commands and history, [`evaluation`](../../crates/zerium-core/src/project/evaluation/)
provides consumer read models, and [`persistence`](../../crates/zerium-core/src/project/persistence/)
reads and writes documents. Model code does not depend on editing or evaluation.
Project-wide state lives in the model parent; settings, identities, and scene
reference validation stay with their respective models.
The model caches the validation plan for scene variables. Scene connections are
stored in the shared property map. Evaluation owns script execution, result
caches, and immutable timeline snapshots. Editing commands own drag gestures
and the procedure that groups items and reconnects their variables.

Time representations are shared by project, plugin, and media consumers; import
them directly from `time` rather than re-exporting them through those domains.
Project settings own exact conversion of authored frames when cadence changes.
Source offset, speed mapping, and playback validation errors belong to media,
independently of project editing errors. Item trim/stretch procedures belong to
the project item, so shared media timing does not depend on project
resize modes. Storage and editing modules belong under the domain they serve;
do not add storage or editing modules at the core root.

Property schemas and values are shared domain contracts, independent of plugin
catalogs and project objects. Import them directly from `property`; plugins do
not re-export them. Shared localized labels live in `localized_text`, so the
property domain does not depend on plugins. Shader layouts and plugin-specific
validation live in `plugin`. Scalar and array addresses and the values owned by
items and effects are defined in `project/model/properties`.

The engine is grouped by processing stage:
[`input`](../../crates/zerium/src/engine/input/) discovers and decodes sources,
[`processing`](../../crates/zerium/src/engine/processing/) mixes audio and renders
images, and [`output`](../../crates/zerium/src/engine/output/) plays audio and
encodes files. Preview and export workflows live in `app`; native integrations
stay with the engine stages that use them. Shared GPU resources and native
runtime initialization belong to the engine parent.

UI code is grouped into workspace composition, generic components, dialogs, and
panels. The inspector, scene settings and animation curves share
[`property inputs`](../../crates/zerium/src/ui/panels/property_input.rs)
for numeric conversion, file selection, text and font editing, and enum choices. Shared animation menus
and selection state live alongside the individual panels in `ui/panels/`.
Generic input components remain independent of project models and application
controllers. Panels get project editor updates and file-selection services from
`app/project`.

Modules with children use `mod.rs`. Sibling modules describe concepts at the same
layer; shared contracts and small helpers stay with their owning parent.

Combine `use` declarations with the same crate root and scope. Group standard
library imports, external crates, and internal modules in that order. Keep
declarations with different visibility or conditional attributes separate.
Use `crate::` paths for imports and references to parent modules; do not use
`super::`, including direct-parent imports. Import types and functions used in
method bodies so the procedure does not repeat long module paths.

## Representation boundaries

Place domain types, their invariants, and semantic validation in the module that
owns them. Keep dedicated declaration/stored representations and their conversion
in a private `persistence` child of that owner:

| Owner | Representation adapter |
| --- | --- |
| Property schemas | `property/schema/persistence.rs` |
| Plugin manifests | `plugin/schema/persistence.rs` |
| Plugin item schemas | `plugin/schema/item/persistence.rs` |
| Plugin effect schemas | `plugin/schema/effect/persistence.rs` |

These adapters own format-only records, field defaults, version checks, and
reconstruction of derived state. They invoke the owner's validation before
returning a usable model. Declaration records use the `Declaration` suffix;
persisted document records use `Stored` when their contents represent saved state.
The placement follows type ownership rather than a fixed directory depth, so
moving an adapter does not require exposing private state or adding pass-through
constructors. Public types and operations remain exported through the owner.

Direct Serde derives, scalar representations such as `Script`'s source string,
and small hooks that enforce a type's intrinsic invariant stay beside the type.
`BeatGuide` and `AnimationRepeat`, for example, deserialize their ordinary fields
through their existing constructors; they do not introduce a separate declaration
protocol. Avoid mirrored format types for such cases.

Project/scene/clipboard documents combine many owners, so their file structures,
migrations, reference resolution, and checked reconstruction belong together in
`project/persistence/`. Project and scene files share `scene_definitions.rs` and
the format loader in `migration/`. Filesystem operations and application
workflows live in `app/project/file` and `app/storage`. Property and plugin
schema adapters depend on their domain contracts.

## Visibility

Choose visibility by the intended contract, not by the number or location of
current callers. A useful API can have no callers yet; an implementation detail
does not become an API just because several source files use it.

| Visibility | Use |
| --- | --- |
| No `pub` | Owned state, bookkeeping, and details used only by the module and its children |
| `pub(super)` | Implementation shared within the immediate parent, including sibling modules |
| `pub(in crate::…)` | Implementation shared within a specific enclosing domain |
| `pub(crate)` | Internal APIs and data contracts offered across the crate |
| `pub` | Domain or shader APIs offered to other crates, directly or through a public re-export |

Use the narrowest scope that covers the intended consumers. Prefer private
items for local details, including fields used from child modules. For example,
audio mixing can share clip data with its parent while keeping the decoder
private to the clip. The `zerium` binary has no external Rust API, so its
visibility stops at `pub(crate)`.

Construct enum variants directly. Keep constructors that validate inputs,
compute defaults or derived values, or expose a creation API for types with
private fields. Trait conversions such as `From` and `Default` also express
useful contracts.

Keep controller state, caches, revision counters, and mutation machinery private.
Expose operations that preserve the owner's invariants. Split implementation
files can access private state declared in their owning parent module; splitting
a file does not justify exposing that state. Internal records intended to carry
data between modules can have `pub(crate)` fields without trivial getters.

Implementation modules stay private. A module that provides an intentional API
namespace can use `pub(crate)` or `pub`. Re-exports follow the contract they
provide, and public library APIs remain public even when only one caller uses
them. Publishing a type does not publish its state: choose field and method
visibility as part of that type's contract.

All crate roots deny `unreachable_pub` to catch library items marked `pub` that
cannot be reached by another crate. They also deny `private_interfaces` and
`private_bounds` so an API cannot expose types or bounds narrower than its scope.

## Collection return types

Choose the operation that matches what the caller needs. Use a borrowed slice
for an existing sequence and a concrete list for a query assembled from
multiple sources. A `Vec<&T>` owns the list and borrows its contents.

| Return type | Use | Example |
| --- | --- | --- |
| `&[T]` | Existing contiguous sequence | `SceneDefinition::variables()` |
| `Vec<T>` | Computed list | `TimelineItem::animated_properties()` |
| `Vec<&T>` | Filtered references in declaration order | `SceneDefinition::argument_schemas()` |
| `Option<&T>` | Look up one entry | `TimelineEditor::property_schema()` |
| `bool` | Check for a match | `TimelineItem::has_animation()` |
| `&BTreeMap<K, V>`, `&HashSet<T>` | Keyed access or membership | `EnumPropertyType::variants()` |

Prefer `&[T]` for input that an operation only reads. Keep iterator chains
local when they make a traversal easy to follow. Lazy iteration remains useful
for potentially long sequences such as repeated animation occurrences.
When a query needs a list, collecting references in the owner can keep
filtering, ordering, and access to private storage in one place.

## Errors

Error types belong to the domain whose operation failed. Define intentional
error contracts in that domain's private `error.rs`, keep related types together,
and re-export them from the domain parent. Split types when they describe distinct
failure semantics, such as invalid declarations and rejected edits; source-file
boundaries alone do not require separate error types. Local control-flow enums
can remain beside the algorithm that owns them.

Represent known failures with enum variants and relevant fields. Keep lower-level
errors as typed causes with `#[source]` or transparent variants, and add owner IDs,
paths, or operation context at the boundary that knows them. Validation helpers
return a shared definition-error type; the owner attaches its identity once.
Preserve those types in caches and across engine/application layers.

Convert errors to display text at UI, logging, serialization, or foreign-runtime
boundaries. Opaque compiler/backend diagnostics can remain text inside a variant
that identifies their operation. Existing dependency error types can be returned
directly when they already describe the complete failure; a new wrapper is not
required for each function.
