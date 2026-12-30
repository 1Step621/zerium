# Editing and project state

[Architecture](README.md) · **Editing** · [Rendering](rendering.md) · [Media and export](media.md) · [Runtime](runtime.md)

## Transactions and read models

[TimelineEditor](../../crates/zerium-core/src/project/editing/) stages changes
on detached items. The document validates placement and properties for the
whole batch before publishing it. This keeps splits, multi-item moves and
imports atomic. A committed change advances the edit session and records Undo.
A valid no-op returns `Ok(false)`. Rollback restores project data, selection
and media observations.

| State | Owner and lifetime |
| --- | --- |
| Authored | The project stores scenes, variables, items, effects and pockets. Undo groups share unchanged data with their initial snapshot. |
| Derived | Variable definitions own their dependency plan. Evaluation caches results for those definitions and inputs. |
| Session | The editor keeps the playhead, selection and history outside the project file. |

Preview snapshots use the active scene. Save and export use Main. A
`TimelineSnapshot` shares immutable project data with the editor so a worker
can finish a frame while editing continues.

### Revisions

| Revision | Meaning | Restored by Undo |
|---|---|---|
| `edit` | Monotonic counter for detecting stale edit contexts | no |
| `project` | Identity of the authored project; used by dirty tracking and media discovery | yes |
| `render` | The rendered image may have changed | no |
| `property_layout` | Array positions used by existing edit targets | yes |

Renaming a scene can change the saved project without invalidating the
rendered image. [Media discovery](media.md#discovery-and-import) follows the
authored project revision. A metadata refresh can invalidate the preview
without changing the saved project.

### Time and placement

Use `Frame` for discrete positions, counts and signed deltas. Items occupy
half-open intervals with a nonnegative start and a positive length. Use
`Time` for continuous seconds, including sampling, playback and viewport
coordinates. Convert at an explicit frame or sample rate. Continuous
evaluation uses the computed time even next to a discontinuity.

The [document index](../../crates/zerium-core/src/project/model/document/store.rs)
keeps non-overlapping items in order per layer. Placement starts at the
requested frame and searches successive layers for space. Paste moves a
selection as a unit. Exact-position batches reject overlaps.

## Property contracts

`PropertyAddress` identifies a whole property by item ID, optional effect
instance ID, and property ID. It also identifies an empty array. Calling
`PropertyAddress::at` with a `PropertyCoord` produces a `ScalarAddress`.
Coordinates contain zero-based element and component indices. A non-array
property uses element zero. Single-component elements use component zero.
`PropertyCoord::SINGLE` selects the component at `(0, 0)`.

Items and effects own their values. Each scalar stores a constant, an
animation track or a variable connection with a fallback. Array operations
move all components, tracks and bindings of an element together. Remap
position-based editor targets after array edits and clear them when Undo
restores an earlier layout.

[Property schemas](../plugin/properties.md) define defaults and constraints.
Missing properties load from defaults. Present properties must be complete,
including all components of each array element. An empty array is explicit.

`SampledProperties` contains resolved values at one time. Disabling animation
stores the value at the playhead. Creation defaults capture evaluated values
in application preferences. Copying items or effects preserves their authored
tracks and binding targets.

### Scene variables and calculations

Main and reusable scenes share `SceneDefinition`, including their document and
variables. Main cannot be deleted or placed as an instance.

A scene stores arguments and calculations in one variable collection.

- Arguments define instance inputs, defaults, and optional evaluation limits.
  Initial defaults, stored instance values, and animation keys retain their raw values.
  Evaluation samples the curve, then applies the limits before consumers read it.
- Calculations declare an output type, a Rhai script, and named inputs connected
  to other variable IDs. They have no instance input or default value.

Main uses argument defaults. A scene instance can supply its own values.
References use stable IDs. Display order is independent of dependency order.

Evaluation requests only the outputs a consumer uses and caches calculations
by definition and connected input values. The [script runtime](../../crates/zerium-core/src/plugin/script.rs)
limits execution and excludes imports, dynamic evaluation, time and randomness.
Scripts remain editable and saveable after a failure. Preview uses the stored
fallback for failed connections. Export fails only when a consumed value
depends on an error. Diagnostics preserve the failing address and dependency
chain across nested scenes.

Grouping copies required variables and their dependencies into the new
scene. Only arguments become public inputs. Paste reconnects each binding
whose ID and contract match the destination. Other properties retain their
stored fallback values.

## Selection and editor targets

Selection stores explicit item IDs. Seeking and playback do not change it.
Clipboard, deletion, grouping, movement, and visibility use this
selection. Preview and the inspector derive its active subset at the current
frame. Inspector target and animation focus are separate from timeline selection
and survive seeking outside the item's interval.

### Timeline and dope sheet

[TimelineRows](../../crates/zerium/src/ui/panels/timeline/rows.rs) stores
animation rows between implicit layer rows. Rendering, hit testing, capture
overlays and scroll anchoring share that layout. Selection expands the
affected layers. Scrolling reuses the layout. The virtual list requests
visible rows and `items_in_time_range` searches each layer for the first
intersecting item, including partially visible frames.

Clip and key hit areas span the row height. Clip edges resize and the
center moves. Key selection is independent of clip selection. An empty
key selection retains keyboard focus so Delete cannot remove clips.
Fixed endpoints and repeat markers are excluded from key box selection.

### Text and audio placement

The placement panels edit ordinary timeline items. Each import commits
as one Undo operation. Clear removes only the listed items.

| Import | Placement |
| --- | --- |
| [TXT](../../crates/zerium/src/app/project/import/text.rs) | One three-second item per nonempty UTF-8 line, appended at or after the playhead. |
| [SRT](../../crates/zerium/src/app/project/import/text.rs) | Preserve multiline cues. Round scene-relative boundaries to frames, with at least one frame per cue. Invalid cues or overlaps reject the batch. |
| [Audio folder](../../crates/zerium/src/app/project/import/audio.rs) | Append supported files in filename order using their native durations. |

Timing stamps push overlapping later items forward. The final caption stamp
sets the last end. Audio timing changes starts and preserves source ranges.

## Pockets

The [workspace](../../crates/zerium/src/ui/workspace/pockets/mod.rs) owns window
positions and stacking order. [Item drags](../../crates/zerium/src/ui/workspace/pockets/drag.rs)
share one preview and use the editor's transfer rules for hover feedback.
The [project](../../crates/zerium-core/src/project/model/pocket.rs)
owns pocket contents across scenes. Items in pockets are outside scene
evaluation, playback and export. The optional `pockets` array in a project
file stores a flat list of items per pocket. Items have no layer until placed
on a track. ID validation is shared with scenes.

[Transfers](../../crates/zerium-core/src/project/editing/commands/pocket.rs)
participate in project history. Moving into a pocket completes the existing
timeline gesture, so one Undo restores the layout at mouse-down. Returning
to a scene uses the same placement and binding checks as paste. A rejected
placement leaves the item in its pocket. Moves preserve item and effect IDs,
and copies receive fresh IDs.

## Animation and Undo

`AnimationClock` maps integer key times, repeat periods and phase offsets to
continuous timeline time. Ping-pong periods are even. Changing a period
wraps the original phase into the new period.

An exact-key edit changes that key only. Between keys, editing an interval
endpoint also changes equal neighboring values outward from it. The opposite
endpoint stays independent. `AnimationValuePlan` fixes those targets when an
operation begins, so crossing another value does not recruit more keys.
Coincident preview handles choose the key nearest the playhead for each axis.
A variable binding excludes that axis from direct manipulation. The other
axis can still be dragged independently.

`ValueEdit` fixes its editable targets when the gesture starts. Its
`EditSession` tracks the current edit revision and uses the starting revision
to identify the Undo group. Each successful update advances the session.
An unrelated edit, Undo, or scene change invalidates it. A pause during a drag
keeps the same Undo entry. Inspector text and step edits use a 750 ms timeout
per property or authored key. Paste creates a single Undo entry.

`ItemMoveEdit` fixes the starting bounds and copy mode at mouse-down.
Duplicates get fresh item and effect IDs. Moving the copies and inserting
them share one Undo entry. Layer-only moves preserve the original frame.

### Curve interactions

The curve pane displays one segment while retaining the full track for navigation.
`AnimationTrackEdit` holds the original scalar track for the active control.
Interpolation edits affect the selected interval. Each period or phase update
rescales the original track, so keys that collide at an intermediate period
can reappear when the period grows again. Text input keeps the same edit until
Enter or blur, a drag until release, and a step button for one click.

`AnimationStopEdit` groups selected keys by track and intersects their movement
limits. Only the unselected neighbors of each run constrain its offset, so
consecutive keys move together. The dope sheet and curve overview snap using
the animation clock and playhead from the start of the drag.

Steps interpolation divides a segment into a positive number of equal intervals,
holding `floor(t * count) / count` of the value transition within each interval.
The endpoint retains its authored value; a count of one matches Hold. Step counts
are segment settings and use the same explicit editing and Undo as curves.

### Resizing and scene expansion

Splitting applies the trim rules to both halves in one transaction. The left
half retains its IDs. The right half receives new IDs and inherits bindings
and visibility. A split at an interval boundary has no effect.

Trimming retains speed and adjusts source start when the left edge moves.
The available left extension is always rounded down to whole frames, without
correcting for an authored `f32` source start. Rounding can leave one fewer frame
available near the source origin. Applying a trim clamps a negative source start
to zero without an `f32` equality exception.
Stretching divides the source span by the requested timeline duration to
obtain the speed. Speed edits and project FPS changes divide the source span
by the speed and round up to at least one frame. A whole-frame stretch survives
rounding when the inverse calculation gives the same `f32` speed. Audio stops
at the exact source span even when the last frame is only partially used.
Zero speed freezes the source start and keeps the current frame duration.
Resizing a frozen item preserves the source span for resumed playback.
Frozen items and items without playback retime both endpoints on FPS changes.
Scene expansion increases the stored frame duration while preserving speed.
Imports initialize duration once from the named primary source; later metadata
refreshes leave authored timing unchanged.

- Trimming keeps interior keys. A shrinking boundary adopts keys it crosses
  without interpolation. Extending moves the endpoint when it equals its
  neighbor; otherwise it adds a new endpoint with the same value.
- Stretching uses integer rational arithmetic. Interior keys win collisions with
  endpoints; the later interior key and its outgoing interpolation win other
  collisions.

Scene expansion inserts time at the definition's stretch point by shifting keys.
Expansion preserves media speed and repeat behavior. `RenderEvaluation` resolves
visual placements on demand using the same scene expansion and binding rules as
`walk_scene`, which traverses scenes for audio and media discovery.
See [Rendering](rendering.md#scene-evaluation-and-render-planning) for visual
source intervals and [Media and export](media.md) for audio and discovery scopes.

## Project files and asynchronous operations

Project files store authored values, scene references, timing and animation.
Media metadata is rediscovered after load. Project, scene, item and effect
IDs serialize as UUIDs. Validation rejects nil and duplicate identities.
Layer IDs are numeric positions.

| Document | Compatibility and behavior |
| --- | --- |
| Project | Writes version 16. [Migrations](../../crates/zerium-core/src/project/persistence/migration/) read versions 1–15 before validation. |
| Scene | Reads versions 10–16. The `type: "scene"` marker selects import regardless of filename. Files include the root, reachable child scenes and source FPS. |
| Clipboard | Requires `zerium/timeline-items` and the current format version. Paste assigns fresh IDs and retimes placement and keys at the destination FPS. |

The [v16 migration](../../crates/zerium-core/src/project/persistence/migration/v15_to_v16.rs)
preserves the source span in `playback.source_duration`, including fractional
final frames. Scene imports remap IDs and property addresses and retime
stretch points. Import creates independent definitions in one Undo step.
The scene library stores file references in [application configuration](runtime.md#application-state-and-configuration).
Removing a library entry leaves its file intact.

Project and scene file loading and saving belong to
[`app::project::file`](../../crates/zerium/src/app/project/file.rs), using atomic
transactions from [`app::storage`](../../crates/zerium/src/app/storage/mod.rs).

Asynchronous file operations reject results from replaced projects or obsolete
edit contexts; see [Project and UI lifetimes](runtime.md#project-and-ui-lifetimes).
