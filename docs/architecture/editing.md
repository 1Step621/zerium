# Editing and project state

[Architecture](README.md) · **Editing** · [Rendering](rendering.md) · [Media and export](media.md) · [Runtime](runtime.md)

## Transactions and read models

Persistent changes go through `TimelineEditor`, which validates edits, records
Undo history, and advances the project revision. Every item change is one
request: an insertion, a replacement, or a removal. The document validates the
whole batch, including the property changes, and publishes it in one step.
Property, blend, animation, move, and resize commands prepare detached items.
Each item carries its values, so a batch publishes only those complete items
that changed. Splitting submits both halves together; exact-position batches
validate before inserting anything. Undo groups retain a project snapshot at
their first edit and share unmodified data. Commands that update several parts
of a project use a rollback boundary to restore project data, selection, and
media observations on failure or no change. At this boundary, `EditOutcome::Commit`
records the edit and `EditOutcome::Rollback` restores the previous state.
Both carry the command's return value, so an unchanged default can return
`Ok(false)` without creating an Undo entry.

### The three layers of state

The editor keeps three kinds of state apart, because they have different
lifetimes and different readers.

- **Authored state** includes scene variables, items, effects, and stretch points.
  The editor exposes borrowed views. Commands change detached items, and the
  document validates their placement before publishing the batch. The project
  owns the scene index and removes references when a scene is deleted.
- **Derived state** includes each variable collection's dependency plan and
  the evaluation results computed from its definitions.
- **Session state** includes the playhead, selection, history, and playback
  state. These stay out of the project file.

A scene shares its variables and their dependency plan through one
`Arc<SceneVariables>`. Editing a variable invalidates the plan and detaches
the collection from any snapshots. The evaluation cache compares the
`VariableRevision` of the current collection with the revision that produced
each result. The revision holds a weak reference to the collection.
Two edits made from the same Undo point
therefore cannot reuse each other's results. Editing an item leaves the
scene's variable collection intact.

The editor tracks four revisions.

| Revision | Meaning | Restored by Undo |
|---|---|---|
| `edit` | Session lifetime; an edit context can tell that it is stale | no |
| `project` | Identity of the authored project; used by dirty tracking and media discovery | yes |
| `render` | The rendered image may have changed | no |
| `property_layout` | Array positions used by existing edit targets | yes |

A rename advances the project revision but not the render revision: the image
did not change, so the preview keeps its frame.

Two things are deliberately not changed. Undo keeps whole-project snapshots,
because inverse commands would add more logic than they remove. The layer
index of a document stays eager, because it is the definition of the order and
sorting on demand would cost every query.

Model edits check rejectable property and source-mapping values before mutation;
failed edits leave their target unchanged. Property edits distinguish invalid
input from an accepted value that makes no change. Complete timing and placement
validation happens when the detached edit batch is prepared for publication.
The document stores each item's layer alongside the item and maintains one
ordered layer index through a shared insertion/replacement path.
Drag anchors and pointer-to-frame deltas belong to editing commands.

Startup and reset share the project's empty-project constructor. Frame-rate
parsing and shared frame units live in `zerium_core::time`; conversion of
authored placements lives with project settings. Timelines, media metadata, image
sequences, and encoders use one rational `FrameRate` type. File import constructs
a detached item with its source metadata before ordinary insertion chooses its
placement.

Media discovery follows the authored project revision. Rapid edit notifications
are coalesced before resolving the actual sources in a background snapshot.
Unchanged reader observations reuse their metadata; dependency discovery does
not clear media caches. Undo restores the project revision, while fresh edits
allocate new revisions across history branches. Metadata updates advance only
the render revision, so they do not trigger another dependency discovery pass.

Selection, playhead, and history are session state. Item and effect visibility
belongs to each authored item or effect; hidden layers belong to the scene's
document. Visibility is saved and undoable, and applies inside nested scenes to
both preview and export.
The playhead stores either a stopped `Frame` or a continuous `Time`;
its displayed frame is derived from that state. Document navigation resets all
scope-local preview state together. Selecting a scene with `switch_scene`
replaces the nesting path in one step. Entering a placed item with
`enter_scene` extends the current path. Project frame-rate changes are prepared by
the project and each scene, including the scene's expansion anchor.

Discrete positions, intervals and signed displacements use one `Frame` type.
Items validate nonnegative starts, positive lengths and representable ends; the
primitive itself permits negative relative positions and displacements. Integer
lengths no longer use a separate duration type.
All continuous positions and intervals use the shared `time::Time`, measured in
seconds. Animation evaluation, timeline geometry, media mapping, signed beat-guide
offsets and transport/audio clock handoffs pass the same type. Addition, subtraction,
scaling, interpolation and repeat wrapping preserve the time type; dividing two
times produces a dimensionless ratio. Frame conversion explicitly supplies the
cadence. Editing and key selection retain integer comparisons. Continuous evaluation
uses ordinary floating-point arithmetic for origin shifts and repeat wrapping,
including times converted from integer frames. It neither reconstructs their
original frame positions nor snaps values within a tolerance. Rounding error may
place a sample just before or after a key, loop or clip boundary; evaluation uses
that computed position, including for discontinuous values.
Key insertion and movement use `Frame` within the authored track. Multi-track
moves intersect integer frame offsets and apply them without converting to seconds;
the edit range is expressed in the anchor track's frames. Timeline snapping uses
physical distances internally and returns one rounded integer frame offset.
Repeat occurrence lookup and preview handle priority also use integer frames.
Motion paths convert their frame boundaries to `Time` when sampling the curve.
`Time::new` accepts finite numeric seconds, and `Time::from_frame` converts discrete
positions at their cadence. Audio samples use that same conversion; fractional
frame inputs scale the `Time` occupied by one frame. Native `Duration` values
convert through `From<Duration>` at the boundary.
Audio sample positions also use `Frame` at the stream sample rate. Buffer lengths
and array indices remain ordinary integers at buffer accesses.
The `time::clock` OS monotonic-clock adapter exposes `Time`; transport anchors and history
coalescing timestamps do not retain `Instant` values.

The viewport stores physical time and pixels per second; an FPS change only
changes conversion of integer frames and whole-frame guides. Playback anchors and
source mappings no longer cache cadence or retime their continuous positions.
Media metadata, decoded presentation intervals, decode requests and caches also
use `Time`. Native timestamps convert at the reader API boundary; `Duration` is
limited to OS and library calls rather than passed through media state.
Numeric values occur only at UI,
plugin-property, legacy-file, sample-clock and shader-parameter boundaries. Input
constructors reject nonfinite values. Render caches use typed times as keys.
Negative times are valid for offsets and animation origins; playback rejects them.

Preview and export render immutable `TimelineSnapshot`s. Preview takes the active
scene as its root. Saving and export use Main. Project roots, scene collections and individual scene
documents share storage until mutation. Editing a scene or its metadata does not
clone unrelated document indexes. Instance-wide argument updates locate matching
items before acquiring mutable access, preserving storage for unrelated items.

`TimelineItem` is authored data. Rendering and preview editing handles read
`SampledProperties` for a specific item or effect at the requested time.
Authored curves stay with the item and its effects. Disconnecting a property
or registering creation defaults materializes resolved values; copying items
or effects keeps their authored values. Property replacement follows the
scalar's schema. Resizing and retiming edit the tracks held by the item and
its effects.

`TimelineDocument` validates and publishes detached edits for placement, values,
and effects. It owns the item lookup and the placement index. Iterating the
index visits layers in numeric order and items in start-frame order. Intervals
on the same layer cannot overlap, so a lookup at one point in time needs only
one binary search per layer. Batch edits check their proposed intervals against
each other and against the remaining items before publication.

`TimelineEditor` coordinates bindings, IDs and Undo. Project, scene, item, and
effect identities are distinct newtypes around UUIDs. New and copied objects
receive UUID v4 identities. Visual and audio evaluation derive the same UUID v5
identities from parent instances and scene paths.

An item declares playback once, using ordinary property references. All its
visual, audio, and effect media inputs share the resolved clock. Sequence inputs
copy project FPS only when created, then preserve their authored source rate.
Every item exposes a start and positive duration in integer frames. Media
items keep the unrounded source span in an `f64` property. Import reads it once from
source metadata. Changing playback speed preserves this span and updates the
right edge and animation timing in one edit. Placement checks reject overlaps
before publication. Source FPS and source start edits preserve clip length.

## Property contracts

`PropertyAddress` identifies a whole property by item ID, optional effect
instance ID, and property ID. It also identifies an empty array. Calling
`PropertyAddress::at` with a `PropertyCoord` produces a `ScalarAddress`.
Coordinates contain zero-based element and component indices. A non-array
property uses element zero. Single-component elements use component zero.
`PropertyCoord::SINGLE` selects the component at `(0, 0)`.

Each `TimelineItem` and `EffectInstance` owns its own map of property IDs to
values. Each property is either one element or an ordered array of elements;
each element owns its scalar components. There is no project-wide value map
or flat scalar index. Undo shares unchanged items and property values.
The effect clipboard holds the effect's authored values, including its tracks,
binding targets, and stored fallback values.
Serialization groups values by owner and property. Element and component
indices are implicit in their positions, and an empty array is an empty list.

Each scalar contains a constant, an animation track, or a scene-variable
connection with a fallback. Array edits move or remove all components of an
element together, carrying their tracks and connections. Turning animation off samples the current playhead and stores
the result as a constant. Position-based editor focus is remapped on array
edits and cleared when history restores an earlier layout.

The property schema defines the components of one element. See
[Properties](../plugin/properties.md). Each component pairs its scalar contract
with its declared default. A non-array property creates one element from those
defaults. An array adds length bounds and its own list of initial elements.
An array can have zero elements only if its `min_items`
is zero. Creation initializes each owner's values from the schema and any
overrides. Loading uses initial values for properties
not present in the file. A present property must otherwise be complete.
Files through v10 can fill gaps through the last saved row using component
defaults. v11 already rejected partial properties.
Drawing receives `SampledProperties` with evaluated values only, using the
same element shape as authored properties. The inspector instead builds
controls for open sections, reading each scalar by schema and coordinate.
It creates scalar addresses for edit targets, not for display reads. Timeline
labels read the item's authored initial value directly, including the fallback
for a bound property. Address-based evaluation uses `property_value_at` to
sample animation and resolve scene bindings at an explicit scene time. The
shader packer reads evaluated values in element order without constructing
addresses.

`PropertySchema::components` returns scalar schemas in declaration
order. Each contract specifies the type, constraints, binding and animation
permissions, and UI metadata. Components of a tuple can use different
editors. `PropertyConstraints` checks numeric bounds using the representable
range of each scalar type. A newly pushed element uses its component defaults.

Creation overrides and stored properties share the same checks for element
count and tuple width. Each scalar must satisfy its contract, including every
key in an animation and the fallback of a binding. Loading also checks the
timing of each track against the item's duration. Obsolete saved creation
defaults can be skipped. Invalid explicit overrides fail.

`edit_property`, `edit_array`, and `update_value_edit` return `Ok(true)` for
a committed change and `Ok(false)` for a valid operation with no change.
An error rejects the entire edit. Multi-target edits stage changes on
detached items and publish them together. Only a committed change advances
the edit session or updates Undo.

`PropertyError` identifies the property and reports invalid values, coordinates,
array operations, and writes to a bound or animated component. Schema errors
carry a `SchemaError` cause. Persistence errors add the owner. Scene graph,
variable, and binding validation returns `SceneValidationError`. Calculation and
render failures preserve that cause. JSON conversion for property declarations
lives in `property/schema/persistence.rs`, using the same adapter structure
as plugin manifest, item, and effect schemas.
Each `PropertySchema` has a scalar or fixed-width tuple element and optional
array bounds and initial values. `ScalarSchema` stores the typed default,
animation permission where supported, numeric constraints where applicable,
and the shared UI and binding settings. Array defaults are decoded using
the declared element type. `PropertySchema::scalar(coord)` resolves one
component for editing, sampling, and binding.

The shader layout records the original index, byte offset, and GPU type of
each visible component. Packing and shader generation share these offsets and
the element stride. Skipping a file or string preserves tuple member names.

Changing a plugin or scene argument's default affects subsequent creation,
not existing instances. Adding a scene argument initializes its
value on all existing instances once. Loading fills newly declared properties
once and stores those values in the reconstructed document.
Default edits belong to scalar scene arguments. Persistence converts their file
defaults directly; it does not reconstruct runtime values to rewrite schema defaults.

A `SceneArgument` owns a scalar input schema and separate evaluation limits.
The input schema validates defaults, instance values, and animation keys.
`SceneArgumentNumericSettings` can set limits that exclude the authored default.
The evaluator applies those limits after sampling. Files retain the separate
`schema` and `limits` fields.

User creation defaults are app preferences keyed by plugin and item/effect type.
Inspector section menus capture evaluated properties at the playhead;
curves, connections, effect stacks, placement, and IDs are not preferences.
 Each property stores its values in element and component order. An empty list
 is an explicit empty array; an omitted property uses its schema default.
 File references in preferences use absolute paths, independent of project location.
New items and effects receive saved properties as concrete initial values before
initial placement length is initialized. Source FPS copies project FPS only when no
initial value was supplied. File imports also initialize source-specific values
from the selected asset before insertion. New plugin items, imported media, and
scene instances keep the requested start frame. If the interval is occupied,
the editor searches successive layers below the target for the first fit.
Paste and pocket placement use the same rule. A pasted selection moves down
as a unit, preserving relative layers and frame offsets. Grouping items into a
scene first removes the selection, then places the instance at the earliest
selected frame, starting the search on the bottommost selected layer.
Creation is one undoable operation, without an intermediate placeholder item.
Duplication, paste, scene import, and project loading preserve their authored data.
Registering defaults changes only preferences; item creation remains an ordinary
undoable project edit. Invalid or obsolete saved property values are ignored when
they no longer match a plugin schema.

The text placement panel opens from a layer header and directly projects that
layer's text-bearing items. The chosen plugin type or reusable scene and scalar
string property determine the displayed rows and import destination. Opening a
populated layer automatically finds a matching type. Row selection selects the
actual item and seeks to its start. Existing items are editable again after
loading a project; the panel stores no copy of their text or timing.
Text placement, audio placement, and curve editing use the auxiliary pane one at a
time, retaining separate widths. Opening a placement tool clears the curve selection;
selecting a curve closes the placement tool.
Selection stores source and property IDs. Menus and schemas come from the current
project; a removed target requires reselection rather than falling back to another
source. File import keeps the selected IDs across the asynchronous file read.
With no matching items, the panel shows only the centered TXT/SRT import button and
target selector. Once populated, it shows the editor and a Clear button instead.
Clear removes the listed timeline items as one undoable edit and returns to the
import controls; other items are preserved.
UTF-8 TXT import creates one ordinary item per nonempty line, initially three
seconds long, appended at or after the playhead. UTF-8 SRT import creates one
item per cue and preserves line breaks within the text. Times are relative to
the scene start. Each boundary rounds to the nearest project frame, with a
minimum duration of one frame. Invalid cues or overlaps on the destination
layer reject the entire import. Plugin values use user creation defaults and
scene arguments copy their definitions' initial values. Both formats use one
atomic Undo operation. Multiline input uses shared text-input synchronization
and ordinary property edit history, with changes applied as they are typed.
Start Here updates a caption's start, clamped to the preceding caption's end.
If necessary, following captions move forward to make room in the same transaction.
The next caption is selected without seeking, so playback can continue while
stamping starts; the final stamp sets the last end. A marker above the target row
or below the last row shows which boundary the timing shortcut will update.
The shortcut uses a dedicated action and key context, enabled only while a timing
target is available and no modal is open, including when a text input has focus.
Interval edits use a timing-only batch command; creation and property edits have
separate commands.
Unrelated items, properties and effects are preserved. Timeline edits and Undo/Redo
appear directly in the panel, without a separate Apply step or import metadata in
project files.

Audio placement opens from a layer header and projects the layer's audio-only
playback items. Folder import reads supported files directly inside the folder in
filename order and appends ordinary audio items using their native durations and
creation defaults. The import is one atomic Undo operation. Timing stamps move
the current start and push overlapping following audio items forward, preserving
source ranges, playback properties, and effects. Earlier or unrelated items are
not trimmed to make room. Selecting a row seeks to its start; the last start stamp
completes timing without an end stamp. Clear removes only the listed audio items.
No folder membership or separate import model is stored in the project.
Folder reading is a cancellable project import operation; changing scenes or the
target layer cancels it and releases its operation registration.

The property inspector folds item properties and each effect independently.
Fold state belongs to the view, survives selection changes within a scene, and
resets when changing scenes or projects. Folded effects retain their header
controls. Folding discards unfinished input text, cursor positions, and focus;
authored properties and Undo history are preserved. Switching inspector tabs has
the same input-state lifetime.

Connection commands and persisted-scene validation resolve the target
`ScalarSchema` from the item or effect contract. They share checks for
animation, bindability, and type compatibility. Bound scalars refer to a
scene-local variable ID. The scene settings count connections from the
destination rows.

### Scene variables and calculations

Main and reusable scenes share `SceneDefinition`, including their document and
variables. Main cannot be deleted or placed as an instance.

A scene owns arguments and calculations in one variable collection:

- Arguments define instance inputs, defaults, and optional evaluation limits.
  Initial defaults, stored instance values, and animation keys retain their raw values.
  Evaluation samples the curve, then applies the limits before consumers read it.
- Calculations declare an output type, a Rhai script, and named inputs connected
  to other variable IDs. They have no instance input or default value.

Scene settings show each variable in its own section, in the collection's stored
order. Reordering can cross source kinds. Display order is independent of the
dependency order used to evaluate calculations.

Main has no parent instance, so its arguments always use their authored defaults
and act as editable constants. Scene settings present them as values, without
argument-limit controls. Main supports property connections and calculations. Variables remain local to
their scene; values reach child scenes through explicit instance argument bindings.

References use stable IDs, independent of names and display order. Bindings can
consume either kind of variable. A connected property cannot also own an
animation track. Editing and loading reject missing inputs, invalid or duplicate
input names, and dependency cycles. Referenced variables must be disconnected
before deletion.

Evaluation requests only the outputs a consumer needs. Calculation results are
cached by their connected input values within an immutable scene revision;
script execution happens outside cache locks. The evaluation domain owns script
execution, diagnostics, snapshots, and result caches. `SceneDefinition` owns
an immutable shared variable collection and its dependency plan. Editors and snapshots share a `SceneEvaluationCache`; weak
references associate results with the exact variable definitions, including
definitions retained by Undo or background work. Each evaluation has a fresh
scope. Scene settings can
request all default outputs, cached once per immutable scene revision. Instance
evaluation shares the per-calculation cache without storing another full result
cache for every set of instance arguments.
The shared [script runtime](../../crates/zerium-core/src/plugin/script.rs) limits execution
and exposes no imports, dynamic evaluation, time, or randomness. Projects store
script source. Supported outputs are numbers, integers, booleans, text, and
colors; integer results require explicit conversion from floats, and colors use
four-component arrays or `rgba(r, g, b, a)`.

Invalid scripts remain editable and saveable. Property resolution returns both
values and typed diagnostics, preserving authored values for failed connections and
applying successful connections independently. Failures propagate through
calculation dependencies and nested scene arguments. Preview uses the fallback;
export stops only when a consumed output depends on a failure. Unused outputs do
not fail export. Diagnostics retain scene and variable IDs, the exact property
address, and dependency/instance-argument causes. Audio adds the contributing
frame; visual export adds sample time and instance path. Formatting happens at
the UI boundary. Visual and audio consumers choose their own properties and sample
times; see [Rendering](rendering.md#scene-evaluation-and-render-planning) and
[Audio](media.md#audio).

Grouping copies the variables and calculation dependencies required by the selected
items, retaining the original definitions in the parent scene. Only arguments
become public inputs of the new scene.
Item and effect copies retain authored values and connection targets. Paste
keeps each connection when the destination scene has a variable with the same ID
and a compatible binding contract. Missing or incompatible variables leave that
property disconnected, using its stored value. Connections
are handled independently, including across scenes; clipboard data does not
capture resolved connection values. Unconnected instance arguments retain their
stored values. Paste validates remapped connections before committing.

### Inspector controls

Open sections build controls from the current schema and their scalar values,
including aspect-ratio controls for tuples. Inspector and scene-setting fields use GPUI's keyed element state
through [`input_view`](../../crates/zerium/src/ui/components/input/view.rs).
Each visible input owns its entities and subscriptions for consecutive rendered
frames. Hiding a field discards its unfinished state; showing it again initializes
it from the model. Model synchronization preserves unfinished text while the
field stays visible, and replaces it after an actual model change, including Undo.
The inspector and scene settings use the same string and enum controls.
String arguments honor `ui.editor` for multiline input and font selection.
Enum menus display localized labels or the numeric value when a label is absent.
Each field keeps its own commit timing. Numeric input updates immediately.
Scene numeric settings keep weak references to the visible fields so default,
minimum, and maximum edits can read their related drafts without retaining them.
Numeric controls display authored values and show the applied value when
argument limits change the result.

Color inputs can sample the composited preview image, including alpha, through
the eyedropper button. Sampling pauses playback and excludes editor overlays and
UI backgrounds. The GPU pixel is converted from premultiplied scene-linear color
to straight sRGB and applied through the input's existing edit and Undo path.
Escape, right-click, clicking outside the preview, or changing the target or
editor state cancels sampling.

## Selection and editor targets

Selection stores explicit item IDs. Seeking and playback do not change it.
Clipboard, deletion, grouping, movement, and visibility use this
selection. Preview and the inspector derive its active subset at the current
frame. Inspector target and animation focus are separate from timeline selection
and survive seeking outside the item's interval.

## Pockets

Dragging timeline items onto another pane creates a floating pocket. Dropping
onto an existing pocket adds the selected items as separate rows. Drag a row
to another pocket or back to a timeline track. Dragging a row from a pocket
with multiple items onto another pane creates a new pocket. Ctrl-drag duplicates
the item. Drag the left grip to move the pocket. Moving out the last item
closes the pocket. Right-click the pocket to delete it after confirmation.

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

Authored key times, repeat periods, and phase offsets use integer frames.
`AnimationClock` maps these into timeline time and continuous sample positions.
Ping-pong periods are even. Normalized positions are derived for display.
The period and phase fields read whole frames directly. A period change preserves
the original phase in frames, wrapping it into the new period when necessary.
The increment and decrement buttons change a ping-pong period by two frames.
Other curve controls step by one.

An exact-key edit changes that key only. Between keys, editing an interval
endpoint also changes equal neighboring values outward from it. The opposite
endpoint stays independent. `AnimationValuePlan` fixes those targets when an
operation begins, so crossing another value does not recruit more keys.
Coincident preview handles choose the key nearest the playhead for each axis.
A variable binding excludes that axis from direct manipulation. The other
axis can still be dragged independently.

At the start of a preview move or resize, the overlay collects the canvas edges and
center lines and the corresponding guides from other active items with a
size tool. Moving aligns the item's edges and center independently on each
editable axis. Standalone position handles align the point itself. Resizing
aligns the dragged handle along its path from the fixed origin. The closest match within six window
pixels wins. Holding Alt disables snapping for the duration of the key press.

`ValueEdit` fixes its editable targets when the gesture starts. Its
`EditSession` tracks the current edit revision and uses the starting revision
to identify the Undo group. Each successful update advances the session.
An unrelated edit, Undo, or scene change invalidates it. A pause during a drag
keeps the same Undo entry. Inspector text and step edits use a 750 ms timeout
per property or authored key. Paste creates a single Undo entry.

The timeline retains one active edit for a move, resize, keyframe drag, or
stretch-point drag. The GPUI drag payload identifies the source pane. Releasing
the pointer outside the pane also ends the edit. `ItemResizeEdit` captures the
original intervals, anchor, edge, and resize mode. For snapping, the UI reads
the IDs to exclude and, during a move, the candidate edge frames.

`ItemMoveEdit` captures items and their bounds once per drag. It constrains
frame and layer deltas for both snapping and commits.
The UI supplies pointer movement and axis choice. Ctrl at the initial pointer
press fixes whether the drag moves originals or copies, including their scene
bindings and effects. Changing Ctrl during the drag does not change that choice.
Ctrl-drag reserves fresh item and effect IDs at the start of the gesture.
The original IDs remain available for snapping until the first valid destination.
Inserting the copies and moving them share one Undo entry.
While Shift is held, movement follows the dominant axis
of displacement from the drag origin. Layer-only moves preserve the original
frame exactly, including when snapping is enabled.

The editor's edit revision advances on mutations, Undo/Redo, and document
navigation. Edit contexts use it so returning to an earlier project state cannot
revive an old operation. The project revision separately identifies saved
content and is restored by Undo, preserving dirty-state comparisons.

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

### Dope sheet

Selection changes automatically expand the selected items' layers. The arrow
in the layer header can collapse them until the selection changes again. An expanded layer
shows animated scalar rows for selected items directly beneath the layer, ordered
by item start time, including effect and array-element labels. These rows share
the timeline's virtualized row list, time axis, zoom,
scrolling, and playhead. Opening a project or switching scenes initially fits the
active scene's full duration with a small trailing margin; an empty scene shows
about ten seconds. Subsequent edits preserve manual zoom. Layer and animation
rows have a fixed height, and Ctrl+wheel zooms only the time axis. Pointer scrubbing keeps the horizontal viewport fixed,
including on release, so edge seeks cannot feed scrolling back into pointer time.
Pointer time and zoom anchors use the actual timeline pane bounds. Layer hit testing
and clip movement use this same row layout. Clip movement and resizing temporarily hide animation rows until release,
without changing expansion state. Item box selection freezes the row layout until release.
Expansion is view state and resets on document navigation.
Changes to expanded rows preserve the visible row's viewport position. Hidden
property rows fall back to their layer header; collapsing for an item drag anchors
the dragged item's layer. `TimelineRows` stores only inserted animation rows;
layer rows are implicit. Rendering, hit testing, capture ranges, and scroll
anchoring all use this layout. The virtual list's row count covers both occupied
layers and the viewport after anchoring, so closing animation rows cannot shorten
the list below the visible area and clamp its scroll position.
Selected render-result inputs show their capture ranges as continuous rectangles
across the timeline's displayed rows, including expanded animation rows. The
range overlay clips to the track viewport and does not intercept pointer input.
Identical ranges share one outline and tint.
The scene stretch point also draws continuously across clip and animation rows,
using the theme's background as an opaque fill and the accent color for the same
double line as its draggable ruler marker. The playhead line and ruler cap draw
once above these overlays, without intercepting pointer input.

Key selection is independent of item selection, so selecting keys does not hide
other selected items' rows. Clicks and Shift-clicks select interior keys;
key markers handle direct selection and movement. Row backgrounds
share the clip rows' input handlers, including immediate seeking, continuous
scrubbing, box selection with Right-drag or Ctrl+left-drag, double-click to
clear selection, scrolling, and file drops. Right-clicking a key opens its deletion
menu; right-clicking an animation row offers insertion at the pointer time using
the property's evaluated value. Both menus open on release. Starting a box in an
animation row selects interior keys across the displayed property rows; starting
in a clip row selects items. Box selection keeps tracking outside the timeline
until the initiating button is released; its overlay clips to the track viewport.
Shift adds to the existing selection. Key box
selection preserves item selection and excludes fixed endpoints and repeat ghosts.
With key editing focused, Delete acts only on keys, including when the key
selection is empty. An optional key-selection state owns both its keys and edit
context; an empty state retains key focus, and unrelated edits invalidate its keys.
Dragging keys preserves their timeline-time offsets,
prevents collisions with unselected keys, and keeps a single Undo entry.
The timeline and curve editor share marker rendering: diamonds for interior keys,
small muted squares for fixed endpoints, and the theme accent for selected keys.
Diamond interiors use an opaque theme background so curves and grid lines do not show through.
Delete removes the selection in one operation. Fixed endpoints remain visible;
repeat occurrences are display-only. Clicking a property label focuses its animation;
the key context menu also opens the curve editor. Focusing an animation uses the
clip selection's seek behavior: move to the item's start only when the playhead
is outside that item.
Clips no longer overlay animation markers. No animation edit automatically
recruits properties with matching key times or curves.

Steps interpolation divides a segment into a positive number of equal intervals,
holding `floor(t * count) / count` of the value transition within each interval.
The endpoint retains its authored value; a count of one matches Hold. Step counts
are segment settings and use the same explicit editing and Undo as curves.

### Resizing and scene expansion

Splitting selected items at the playhead duplicates each interval crossing that
frame and trims the two halves using the ordinary trim rules below, including
scene instances. It does not preserve the original curves or scene timing beyond
those rules. Left halves retain their IDs; right halves receive new item/effect
IDs and inherit scene bindings and visibility. Right halves replace the
split items in the selection. Other selected items stay selected. The batch is
one atomic, undoable edit; interval boundaries are not split.

All items store their start and duration in integer frames. Playback declarations
reference source start, source duration, speed and EOF properties. `TimeMapping` resolves
the source start and speed; occupied timeline intervals are read directly from
the item, without FPS or source-span reconstruction.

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

Project files store complete property values, frame placement, authored animation
data, and scene variable definitions. Metadata observations and their revisions
are runtime data and are excluded from project files, scene files, and clipboard data.
Core validates project and clipboard data; pasted items receive fresh IDs.
Project, scene, item, and effect IDs serialize as UUID strings.
Scene references store the scene's UUID directly. Project files retain a separate
project identity. Loading checks item and effect IDs across all scenes and
rejects nil and duplicate identities.
Layer IDs remain numeric row positions. Scene lists place the main scene first,
then sort by name; selections enumerate items by layer and start frame.
Clipboard data uses the `zerium/timeline-items` marker and the current project
`format_version`. Paste accepts only that format and version. It uses the source
FPS to retime placement and animation keys while retaining the source start,
source duration and playback speed.

Saving writes format version 16. Legacy project versions 1–15 and scene
versions 10–15 remain readable. The [source duration migration](../../crates/zerium-core/src/project/persistence/migration/v15_to_v16.rs)
keeps a saved source span in the property named by `playback.source_duration`.
When a legacy `f32` value matches a whole-frame boundary at its original
precision, the migration restores that boundary. Fractional final frames keep
their original span. Items with only a timeline interval derive their source
span from the frame count, source FPS and playback speed.

Since v12, an item's `properties` is saved as an
object with `item` and `effects` groups, with each property holding elements
in order. Each element holds its scalar states in component order.
 Projects through v9 migrate directly to grouped properties. Migration sets
 missing visibility fields to visible, preserves explicit or source-derived
 durations, and derives UUIDs from old IDs. It maps old array element IDs to
 positions and combines values, tracks, and scene connections. Explicit empty
 arrays remain empty if the schema permits them; required arrays use
 schema defaults. Dangling element references are rejected.
 The row migration fills gaps in v10 projects and scenes and rejects gaps in
 v11. Completely omitted properties use schema defaults.
Version 13 keeps the grouped layout and replaces animated render-result start
and end offsets with their first key's value. Track length is derived from the
final key, and each key owns its outgoing interpolation.
Migration checks the old lengths and joins separate interpolation arrays with
their keys.

Version 14 uses `ui.editor` for scene arguments and omits it for single-line
input. Migration converts `ui.multiline` to `"multi_line"` when enabled and
preserves existing font pickers. This runs before earlier migrations decode
argument schemas.

[Version 15](../../crates/zerium-core/src/project/persistence/migration/v14_to_v15/)
converts the built-in `spline_path` item to `path` and the `follow_spline`
effect to `follow_path`. Both use cubic SVG commands derived from the old
points and tension. Instance IDs, placement, and progress tracks stay intact.
The migration retains common easing and repeat settings where possible.
Independent timing and simultaneous point and tension animation are sampled
at frame boundaries. For long tracks the sample interval grows to limit added
vertices to about 500,000 per shape track. Individual point, tension, and
closure bindings use their saved fallback values because a path is one scalar.
Converted items follow the path renderer's clipping and stroke rules.

 Configuration migration converts legacy creation defaults to lists of elements
 on load. Malformed entries are ignored on load; applying a well-formed default
 that no longer matches the current schema uses the schema default instead.
Version-specific transformations live in
[`project/persistence/migration`](../../crates/zerium-core/src/project/persistence/migration/).
Each migration owns its conversion helpers, defaults, and rounding rules.
 The migration entry point reads the format marker and hands current-format
 JSON to the loader. Project and scene reconstruction validate the same data
 regardless of the source version.
Timing migrations read historical scalar tags and adjust keys and their separate
interpolation arrays directly. They preserve property paths and element IDs;
later versions convert those representations. Validation against the current
property and animation contracts runs after the complete migration pipeline.
Unsupported versions are rejected. The current project representation identifies
`main_scene` within one `scenes` collection; main and reusable scenes store items
and variables in the same form. Media observations are rediscovered after loading.
Scene files (`.scene.zero`) use the current project format version. They store
a root scene, its reachable child scenes, and source FPS.
Scene files carry a `type: "scene"` marker. Normal Open, scene import, and system file opening
use the file contents to distinguish scene imports from project replacement;
existing project formats without a marker remain supported. When opening a file,
only project replacement asks to discard unsaved changes. The compound suffix is a naming
convention, so renaming a scene file to `.zero` does not change its behavior.
They share scene/item serialization and validation with project files, while
excluding resolution, guides, and playhead state.
Media paths remain references,
using the same relative-path rules as project files; assets and plugins are not
embedded.
Import adds independent scene definitions in one undoable edit without replacing
the current project or placing an instance. Imported scenes, items, and effects
receive fresh IDs, and their property addresses are remapped. Conflicting scene
names receive numeric suffixes. Frame placement, animation, and stretch points
retime to the destination FPS, preserving seconds to the nearest available
frame. Imported definitions can then be placed with the existing scene item
picker.

The scene library stores absolute file references in `config.json`, independently
of projects. The Scene menu opens a dedicated library dialog for registration and
removal, saved independently of preferences to the same configuration file.
Registration validates scene contents and deduplicates normalized paths. The Scene
menu and the timeline scene switcher import registered scenes through the ordinary
scene import flow, reading the current file. The switcher also offers file import.
Removing an entry changes only the library; scene files and their media are not
copied or deleted.

Project and scene file loading and saving belong to
[`app::project::file`](../../crates/zerium/src/app/project/file.rs), using atomic
transactions from [`app::storage`](../../crates/zerium/src/app/storage/mod.rs).

Asynchronous file operations reject results from replaced projects or obsolete
edit contexts; see [Project and UI lifetimes](runtime.md#project-and-ui-lifetimes).

Application preferences are separate from project files; see
[Runtime services](runtime.md#application-state-and-configuration).
