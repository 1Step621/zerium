# Runtime services

[Architecture](README.md) · [Editing](editing.md) · [Rendering](rendering.md) · [Media and export](media.md) · **Runtime**

## Startup and composition

[`app/mod.rs`](../../crates/zerium/src/app/mod.rs) loads configuration and state,
selects the locale, and starts GPUI.
[`app/window.rs`](../../crates/zerium/src/app/window.rs) validates bundled plugin
shaders and creates the editor, project session, transport, rendering runtime,
and application controllers for each window. It passes those dependencies to
[`Workspace::new`](../../crates/zerium/src/ui/workspace/initialization.rs), which
creates the panels and connects their UI state and subscriptions.

## Project and UI lifetimes

[`ProjectSession`](../../crates/zerium/src/app/project/session.rs) owns the current
file path and saved revision. A completed save records the revision captured
when writing began, so edits made during the save still appear as unsaved.
The session tracks pending imports, file selections, saves, loads, and exports.
Replacing the project clears the registry and advances the session ID. Operation
IDs remain unique across replacements. `ProjectSessionEntityExt` registers
operations and notifies observers when an operation starts or finishes.
Completions from an earlier session are ignored. The controller consults the
registry before closing the window.

[`app/transport.rs`](../../crates/zerium/src/app/transport.rs) owns playback and
scrubbing state, including which pane started a scrub. Timeline and curve views
query it instead of maintaining parallel scrub flags. Panels use [`SceneScope`](../../crates/zerium/src/ui/panels/mod.rs) to
track the project session and active scene together. The workspace owns
animation and inspector focus. Both observe the editor and project session. Reloading
the same project also clears input drafts, focus targets, and transient gestures.

[`FileSelectionController`](../../crates/zerium/src/app/project/file_selection.rs)
owns the file dialog task, project operation, property target, and editor edit
context. Editing, undo, scene navigation, or deselecting that target cancels the
selection, so a delayed result cannot overwrite a newer edit. Panels display its
state and invoke its operations through the shared
[`file picker presentation`](../../crates/zerium/src/ui/panels/property_input.rs).
[`app/project/import/mod.rs`](../../crates/zerium/src/app/project/import/mod.rs) owns file
preparation, insertion, and operation completion for drops. Panels choose the
destination and present the result. An import checks its project session and
destination scene before applying prepared files; the panel also checks its scope
before displaying delayed errors. Audio folder scanning uses the same app module.
Text and audio placement panels also register their pending imports with the
session and discard them when the target, layer, scene, or project changes.

[`TimelineEditorEntityExt`](../../crates/zerium/src/app/project/editor.rs) updates
the editor Entity and notifies its observers when the domain reports a change.
Update callbacks use the supplied editor directly.

## Application state and configuration

The user config directory contains two files:

| File | Contents | Owner |
| --- | --- | --- |
| `config.json` | User preferences, including language | [`app::storage::config`](../../crates/zerium/src/app/storage/config/mod.rs) |
| `state.json` | Automatically recorded application state | [`app::storage::state`](../../crates/zerium/src/app/storage/state.rs) |

Missing files are created with defaults. The shared
[`JsonStore`](../../crates/zerium/src/app/storage/mod.rs) saves updates atomically
before replacing the in-memory value. Invalid files remain intact; load errors
are logged and leave the affected store unavailable.

`config.json` saves `format_version: 3`. The configuration loader migrates
unversioned files and version 1 by converting saved creation defaults to lists
of elements and components. Versions through 2 also convert built-in spline
defaults to path defaults. Existing path defaults take precedence. The next
settings save writes the current format.
Unsupported versions leave the store unavailable. The saved creation defaults
and their migration live alongside the configuration store.

The settings dialog edits a draft and saves through the configuration store.
Locale selection uses the configured override, system locale, then `en-US`, before
UI initialization. Language changes take effect on the next launch.

## Plugin loading and validation

The [plugin loader](../../crates/zerium-shader/src/loader/) reads metadata from
`plugin.json` and discovers item and effect declarations. The application and
CLI share this code. Each `PluginSource` supplies directory names, file contents,
and a WESL resolver for embedded assets or a filesystem directory.

Core validates each declaration. `PluginManifest` holds plugin metadata.
`PluginRegistry` owns one set of entries per plugin ID and exposes ordered
iteration and lookup by ID. `PluginLibrary` pairs this registry with the WESL
resolvers. Loading rejects stale generated interfaces.

Application startup and CLI validation both call `validate_plugins` to translate
WESL to WGSL and check modules, entry points, and pipeline constants. Pipelines
within a plugin share parsed modules.

See [Plugin API v1](../plugin/README.md) for the generate/validate workflow and
[Rendering and shaders](../plugin/rendering.md) for the shader interface.

## Localization, logging, and updates

- [Localization](../../crates/zerium/src/i18n.rs) provides translated labels in the
  app and UI. Core values and their `Display` implementations are independent of
  the language setting. User-authored names remain plain text.
- [Logging](../../crates/zerium/src/logging.rs) writes to the state directory and
  stderr. `RUST_LOG` controls verbosity; the Help menu reveals the log.
- The [update service](../../crates/zerium/src/app/update/) checks GitHub Releases
  and uses Velopack to apply updates on relaunch. Nix builds disable `self-update`.
