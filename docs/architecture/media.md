# Media, preview, and export

[Architecture](README.md) · [Editing](editing.md) · [Rendering](rendering.md) · **Media and export** · [Runtime](runtime.md)

## Reader contracts

[`engine/input`](../../crates/zerium/src/engine/input/) owns source discovery and
audio and visual input contracts. Native-library adapters live with their readers.
The [visual input module](../../crates/zerium/src/engine/input/visual/) supplies
images, video, text, and paths through one `FrameProducer`. It returns a
[`DecodedFrame`](../../crates/zerium/src/engine/input/visual/frame.rs) with pixel
data and a presentation interval, or a `MediaError`. Generated images use the
same time-zero convention as still media.

`MediaReader` resolves plugin reader IDs and dispatches revision checks and
metadata probes. `AudioDecodeSession` owns an asset and a fixed output format.
Scene evaluation builds a typed signature for each visual input.
[`ImageProducer`](../../crates/zerium/src/engine/input/visual/image/mod.rs)
retains the original raster or parsed SVG for resizing and selects individual
files for image sequences.
[`VideoProducer`](../../crates/zerium/src/engine/input/visual/video/mod.rs)
reuses a decoder for the current asset. Each stream's playback cursor keeps
the current frame and lookahead to determine presentation intervals.

Source durations and presentation timestamps use `Time` throughout metadata,
playback mapping, decoder interfaces and preview/export caches. Readers convert
native timestamps on input and seek positions on output at their library calls.
Audio sample positions use signed `Frame` values at the stream sample rate.
Buffer lengths and indices are converted to integers only for buffer accesses;
source and playback clocks use `Time`.
Decoded frames retain the same `Arc<VisualFrame>` identity when reusing a
presentation interval. Each preview scheduler and each export owns a separate
[`FrameCache`](../../crates/zerium/src/engine/input/visual/cache.rs).
Workers share a 128 MiB retention budget for completed images, including
image sequences, text, and paths. On-demand producers for temporal samples
share a separate cache of the same size per render session. A cache key pairs the
source signature with the presentation start time. Stills use time zero.
Live consumers pin their versions. If a result cannot fit after evicting
unused entries, the caller still receives the result. Video surfaces stay
with the playback cursor and consumers.

Image sequences share raster decoding and caching with still images. Their source
FPS is authored independently of project cadence; frame selection uses rational
presentation intervals. Directory revisions track image names, sizes, and
modification times without changing authored intervals. See
[Image sequences](../plugin/inputs.md#image-sequences) for ordering and input rules.

[`StreamSelection`](../../crates/zerium/src/engine/input/stream_selection.rs)
ranks audio and video tracks using GStreamer stream flags. Discovery caches
the selected track ID for multi-track inputs and the video layout alongside
the metadata. The probe and decoder use the same selection.

[`VideoLayout`](../../crates/zerium/src/engine/input/visual/video/geometry.rs)
computes square-pixel dimensions and retains GStreamer's orientation method.
Interlaced or anamorphic inputs use GStreamer for deinterlacing and scaling.
For ordinary playback, other H.264 sources use `gpu-video` when available,
with a GStreamer software fallback. Video sampled through an upstream
sequence uses GStreamer software decoding in both preview and export.
The renderer uploads each requested sample directly from the decoder buffer
into a [reusable texture](rendering.md#gpu-resources). The playback cursor
keeps its current interval and lookahead. The scene retains the requests.

`VideoGeometry` uses the same axes to determine the display size and map
display pixels back to the visible rectangle in the decoded planes.
The GPU upload pipeline combines this transform with the independent color
conversion. RGBA, planar YUV and NV12 share the coordinate transform in
[`video_input.wgsl`](../../crates/zerium/src/engine/processing/visual/gpu/device/wgsl/video_input.wgsl).
Raster images and sequences apply EXIF orientation and convert embedded RGB
ICC profiles to sRGB before resizing.

`VideoDecodeSession` owns decoder lifetime and the fallback policy;
`PlaybackCursor` selects presentation intervals, while `DecodeBackend` supplies
frames and keyframe seeking. Adjacent pictures share one boundary at the next
presentation timestamp minus one nanosecond to account for timestamp rounding.
The boundary belongs to the next picture. The final picture extends through the
remaining media duration, including any audio tail.

Encoded GPU input preserves the keyframe headers and
reference-picture preroll needed to decode before selecting a visible frame.
GPU decoder teardown retains synchronization resources until outstanding consumer
queue dependencies have completed.

Metadata discovery resolves only file properties through nested scene arguments,
including inputs on scene-instance effects. Background discovery includes unused
scene definitions and defaults. Export discovers visual files throughout the
definitions reachable from root instances, including child sources beyond a
parent's output clip that a remapped capture can consume. Audio discovery follows
occupied, intersected clips because visual sampling does not retime audio.
Neither evaluates unrelated visual or gain calculations.
Each reader observes its source revision; metadata refreshes when that revision
changes. Revisions belong to each reader/target observation,
so one interpretation cannot invalidate another interpretation of the same path.
[`app/project/media.rs`](../../crates/zerium/src/app/project/media.rs) tracks the
project session and authored project revision to select the sources to observe.
Rapid edit notifications are coalesced before background dependency discovery.
Each changed project is resolved through its declared media inputs and scene
bindings; editing commands do not predict dependency changes by comparing raw
file properties. Unchanged reader observations reuse their cached metadata.
[`engine/input/metadata.rs`](../../crates/zerium/src/engine/input/metadata.rs)
keeps source observations and performs filesystem and reader operations.
An unreadable replacement invalidates only its failed interpretation; missing
sources retain their previous observation. A returning file clears the missing-file
warning even when its revision matches the cache. A new failure can then be
reported. Retry occurs on a revision change or explicit file selection. Background results are committed
only while their baseline observation is current, so they cannot overwrite a
newer import. Core stores observations without filesystem access.
Observations and revisions exist only in runtime snapshots and caches. Project
files and clipboard payloads carry file references and authored timing without
metadata; loading and pasting trigger discovery through the same dependency path.

File drops create items from prepared media, initializing size and temporal range
before ordinary document insertion. Changing a file property on an existing item
uses an ordinary property edit and preserves its authored placement and size.
Metadata discovery follows the changed file reference.

`MediaPlayback` uses `item_duration` to check whether a timeline item is active.
The reader supplies `source_duration` to `sample` so stop, loop, and hold use
the actual end of that stream. `AudioPlayback` combines this shared timing
with the source's pitch setting.

## Audio

[`engine/processing/audio`](../../crates/zerium/src/engine/processing/audio/) owns
the timeline mixer and metering; [`engine/output/audio`](../../crates/zerium/src/engine/output/audio/)
owns live device playback. Playback, meters, and export share
`AudioTimelineSnapshot` and one timeline mixer.
Preview captures the edited scene; video export captures Main. Both respect
the saved visibility of every scene, including nested items and layers. The
immutable plan expands placements and resolves static decoder inputs. Only
sources with loaded audio streams request gain evaluation.

Gain animations and calculations run at integer video frames. The mixer linearly
interpolates adjacent results between rational, floor-rounded sample boundaries,
including hold segments. Changes entirely between video frames are not
represented. The final occupied frame holds its gain until the clip ends.
Mixing is independent of block size. Preview retains authored gains on calculation
failure; export reports diagnostics from contributing frames.

Playback workers accept new snapshots at block boundaries. The mixer invalidates
gain caches and reconciles sources. A decoder is reused when both the clip ID
and its open asset match the new request, including file path and revision.
Replacements open before an update commits. Placement changes retain the
output stream and clock.

CPAL plays the mix; export passes it to the encoder. Device failure stops the
worker and invalidates the audio clock immediately, letting transport continue
on its wall clock. Every playback start uses `Time`, rounded down to a sample,
including starts from integer video frames. Floating-point rounding differences
from exact rational frame boundaries are accepted.
Device discovery, decoder opening and initial buffering run in a preparation
worker. If the timeline changes during preparation, the engine discards the
outdated buffer and prepares the latest snapshot at the requested position.
Transport holds that position until preparation finishes, then switches to the
audio clock or anchors the wall clock there. Cancellation removes
the preparation handle and signals its worker, so late results cannot start a
stream after stop or project replacement. An unchanged failed snapshot is not
retried on each UI tick. CPAL streams remain on their owning UI thread.
Output callbacks fill temporary buffer shortages with silence; only decoder,
device, and worker failures produce playback notifications.

The playback engine owns transitions between idle, preparation, and playback.
A session owns its device stream and mixer worker; device callbacks and the
worker share one output state for clock, levels, cancellation, and events.
Retired workers keep their completion state until they can be joined without
blocking the UI.

Holding L during playback temporarily doubles preview speed. Releasing it,
stopping, entering an input/modal, or deactivating the window restores normal
speed. Rate changes restart audio preparation at the current continuous position
and retain the original stop-return frame. The mixer scales its frame clock and
source decoding together; preview speed preserves the authored audio pitch,
including clips whose own speed changes pitch. Export uses the normal mixer rate.

## Preview

The [scene planner](rendering.md#scene-evaluation-and-render-planning) identifies
a consumer by its placed texture input and sampling branch (`FrameStreamKey`).
A [`FrameRequest`](../../crates/zerium/src/engine/input/visual/request.rs)
identifies the pixels. Video and image sequences use source time. Raster
images use the fitted pixel dimensions. The preview scheduler rounds SVG
sizes up in steps of 64 pixels per axis. On-demand samples and export use
the exact requested size.
Paths, text, and numbers use their raster signature at time zero.

[`PreviewFrameScheduler`](../../crates/zerium/src/app/preview/) uses one
`FrameDemand` for ordinary inputs. Each `FrameWorker` owns a `FrameProducer` and
processes one request at a time. Equal requests across consumers share
in-flight work. After each completion the scheduler picks missing frames from
the current scene. A generation check discards late replies after reset.

`WorkerAffinity` groups requests for scheduling and resource reuse. The scene
planner supplies the stream identity. Each media stream has its own worker
and processes samples in source-time order. When a stream leaves the scene, its worker stops without blocking the
UI. Generated images share a persistent worker that rotates through visible
inputs to keep animated items progressing. For ordinary video streams, workers
use a `VideoFrameUploader` with independent conversion scratch and submit
uploads before publication.

Scenes with deferred sequence inputs render in a background task. Only one
task runs per preview. Edits and playback ticks coalesce while it runs.
The renderer acquires the
back buffer at presentation time and skips a frame if its size has changed.

[Frame selection](../../crates/zerium/src/app/preview/selection.rs) keeps one
candidate per visible sample. A decoded interval can satisfy several source
times. Generated pixels match by signature. The source supplies a
`FallbackPolicy` for pending requests. A sample can show a nearby video
frame or another size of the same still image. Missing media pixels are
transparent. Text and path images require an exact signature match. While
those requests are pending the preview keeps its last presented frame.
The pending request keeps its timeline snapshot, playhead time and output
size until the images arrive. The next request reads the latest editor
state, skipping intermediate edits and playback ticks. Resizing the output
supersedes requests for the previous size. Failed requests leave the wait
set so other layers can still be displayed.
Only exact matches satisfy demand. Failures stay associated with visible
requests and clear when valid pixels arrive or the request leaves the scene.

## Export

The UI owns destination selection and overwrite confirmation.
[`ExportController`](../../crates/zerium/src/app/export/controller.rs) owns the
background job, progress, cancellation, and project-operation registration.
The worker sends at most 100 frame progress updates and a terminal result
through `ExportEvent`. The controller exposes a read-only `ExportProgress`
snapshot to the UI.
Dropping its job signals cancellation; the worker releases its resources.
[`app/export/mod.rs`](../../crates/zerium/src/app/export/mod.rs) orchestrates the
frozen timeline workflow through engine input, processing, and output stages.
Project replacement cancels active work. Destination, container, codecs, color,
bitrates, and audio format belong to the project and are saved with it.
Project settings apply these together with resolution and frame rate as one undoable
change. The export dialog links width and height using the composition aspect
ratio. It defaults to the project dimensions, rounding odd dimensions up for
video. GIF supports odd dimensions. The selected resolution applies to one
export. The destination is committed only after any overwrite confirmation.
The scene evaluator uses the selected size for rasterization and the original
canvas for composition coordinates. The encoder receives the same output size.

The normal export action always covers the entire Main timeline. Right-dragging
on the Main ruler selects a time interval. Its context menu opens the export
dialog with editable first and last frames, both inclusive. The dialog converts
them to a half-open range for the export job. The timeline selection stays
local to the panel. Video evaluation and audio mixing use the original timeline
positions. Encoded timestamps and progress start at zero for the chosen interval.

Export preserves media, audio timeline and visual calculation errors as distinct
typed causes. It freezes the timeline and processes output frames in order.
`ExportFrames` uses the same `FrameProducer` as preview. The scene prefetch
thread resolves ordinary inputs at the requested time and resolution.
Sequence inputs are decoded on demand during rendering. Identical requests
within a sequence share a native frame task.
Evaluation, decoding, rendering, and encoding overlap through bounded queues.
Export consumes RGBA16Float scene-linear output before the display transform.
The selected color standard, range, and precision determine conversion to NV12
(8-bit) or P010 (10-bit). BT.709 and BT.2020 SDR use their respective transfer
functions; BT.2100 PQ/HLG use BT.2020 primaries, a 203 cd/m² reference white, and
for HLG a 1000 cd/m² reference display with system gamma 1.2. Colorimetry is passed
to the encoder alongside the converted samples. HDR requires 10-bit output.
Preview, still images, GIFs and SDR video exports tone map HLG and PQ sources
before compositing. HDR video exports retain the source highlights. Each export
uses a separate render session even when it shares the preview GPU device.

Vulkan Video on Linux/Windows and VideoToolbox on macOS support H.264/H.265
with 8-bit BT.709 output and either range. Automatic selection falls back to
GStreamer software encoding for other color settings or unsupported devices.
VP9 and AV1 use software encoding. 10-bit AV1 uses SVT-AV1 (minimum 64 × 64);
8-bit AV1 uses libaom. Encoder selection is automatic and is not stored in the
project. Native encoder initialization failures fall back to software encoding;
failures after encoding starts are reported.

`VideoOutput` dispatches backend submission and completion; rendering and
color conversion are shared. Raw frames carry their NV12/P010 layout explicitly
into the encoder adapter. GStreamer encodes and muxes MP4, Matroska, or WebM.
GIF uses the same render and readback pipeline with straight sRGB RGBA frames,
then writes through the Rust `gif` encoder. It has no audio, video bitrate, or
selectable color settings; video settings remain available when changing formats.
Looping defaults to enabled. Frame boundaries are rounded to centiseconds without
accumulating timing drift; frames shorter than that precision may be skipped.
Transparency is reduced to GIF's binary alpha, clearing each frame before the next.
Consecutive identical images share one frame and its combined duration. Color
quantization and LZW compression run in bounded parallel batches; file writes
preserve frame order. The quantizer settings are unchanged by parallel execution.
Container compatibility is defined alongside the persisted settings; the settings
UI offers MP4 with AAC, Matroska with Opus or FLAC, and WebM with Opus. These
combinations preserve encoder delay and discard padding. Opus uses 48 kHz; FLAC
has no bitrate control. The MP4/AAC timing correction applies only to that combination.
The completed temporary file is published atomically. A typed input-closure
result preserves the upstream failure that caused it; cancellation and writer
failures take precedence over resulting channel errors.

The preview context menu saves or copies its current frame at project resolution.
It freezes the edited scene and visibility when opened, then decodes and
renders independently in the background. PNG output shares the RGBA conversion
and readback path, preserving transparency without editor overlays. File saves
use the same atomic transaction as video export; copying uses GPUI's image clipboard.

See [Rendering](rendering.md) for GPU ownership and
[Visual and audio inputs](../plugin/inputs.md) for plugin declarations.
