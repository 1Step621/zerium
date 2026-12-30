# Rendering

[Architecture](README.md) · [Editing](editing.md) · **Rendering** · [Media and export](media.md) · [Runtime](runtime.md)

Preview and export use [visual inputs](../../crates/zerium/src/engine/input/visual/)
to supply frames and [visual processing](../../crates/zerium/src/engine/processing/visual/)
to plan and render scenes.

```mermaid
flowchart LR
    Timeline[TimelineSnapshot] --> Evaluate[RenderScene::evaluate]
    Evaluate --> Images[Image dependencies]
    Evaluate --> Demand[Frame demand]
    Images --> Bind[Bind source frames]
    Demand --> Request[FrameRequest]
    Request --> Producer[FrameProducer]
    Producer --> Image[ImageProducer]
    Producer --> Video[VideoProducer]
    Producer --> Text[TextProducer]
    Producer --> Path[PathProducer]
    Image --> Frames[VisualFrame]
    Video --> Frames
    Text --> Frames
    Path --> Frames
    Frames --> Bind
    Bind --> Graph[RenderScene / logical DAG]
    Graph --> Plan[ExecutionPlan]
    Plan --> Session[RenderSession]
    Session --> Preview[Preview surface]
    Session --> Export[VideoOutput]
```

## Scene evaluation and render planning

`RenderScene::evaluate` builds image dependencies from the requested output backward.
An image request names a stable scene-instance path, an output or a boundary
before an `EffectInstanceId`, an absolute item-local time, and a raster scale.
Ordinary effects request their upstream image at the same time. Sampling effects
evaluate their controls at the consuming time and request the upstream stage at
the selected source times. Unused current-time upstream images and their
properties never enter the graph.

Core `RenderEvaluation` resolves placements by scene-instance path and evaluates
item and effect properties independently. A lookup returns a shared
`Arc<RenderPlacement>` with its parent, source item, and scene clock.
Composition and property evaluation use that same placement. Visual items evaluate only
`render.properties`. Capture ranges and hide-original flags determine composition
topology; camera transforms are evaluated at the time of the consumed image.
Placements and property evaluations are shared within an evaluation.

Image requests use the target item's full duration after scene expansion.
Requests outside that interval return no image. Ancestor output intervals limit
normal composition, but do not restrict sampled child sources. This also applies
to render-result captures: a capture can reach a child outside its parent's
output interval. Sampling the parent scene's image still respects that scene's
own interval. Instance bindings resolve at the requested source time.

### Sampling and frame demand

Named `upstream` inputs sample the image before their owning effect. When the
first pass omits its input, the effect requests the current upstream image
separately from its named inputs. Later omissions use the previous pass.
Each named input keeps its image and bounds together in declaration order.
Single images can be forwarded directly. Ordered sequences retain the time
offset of each occurrence, even when multiple entries reference the same image.
Nested sampling preserves ancestor effect-stage boundaries. Shader-visible
offsets and image placement participate in cache identity.
Texture inputs and captured children inherit the consumer's requested raster scale.
Each scene node stores the resolved scale once, including its input requirements;
item, effect, and composition contents do not retain separate copies.
See [Upstream images](../plugin/inputs.md#upstream-images) for time mapping.

Image planning builds a separate demand DAG for frame scheduling. Demand edges
retain each consumer's sampling branch even when consumers share an image.
Planning validates temporal depth and sample limits before requesting pixels.
Traversing demand produces deduplicated `FrameRequest` values for media decoding
or CPU rasterization. Preview or export supplies ready pixels for ordinary
inputs. Inside a sampled sequence, `FrameInput` carries the request and its
stream identity. The signature supplies the pixel dimensions for layout.
The render graph keys these frames by request so a cached result can bypass
decoding. [SampleFrames](../../crates/zerium/src/engine/processing/visual/scene/samples.rs)
resolves remaining requests in execution order.
See [Media and export](media.md#preview) for stream identity and scheduling.

Plugin validation provides WGSL, its entry points, and pipeline constants.
Items and raster effects use the same raster shader description. Item draws
also need the declared vertex count; raster effects always draw a full-screen
triangle and do not store a vertex count.

Placed items and scene instances receive placement-specific runtime IDs, keeping
media inputs independent across repeated scene placements. Composition planning
resolves layer-relative captures in each scene scope. Normal output and captures
have separate node lists, so hiding an original does not remove it from other
capture dependencies. Export checks failures only on consumed stages and topology.

### Graph scheduling

`RenderGraph` interns equivalent nodes using child identities. Composition order
and blend modes belong to occurrences, independently of shared image nodes.
`ExecutionPlan` assigns a surface ID to each distinct raster request using
coverage and sampling density. A queue expands each request once, stopping at
retained cache hits. Only visible, uncached work prepares properties and input
images. The ID identifies the work needed to produce the image. Its GPU
allocation can be released and the same work executed again later.

[`Schedule`](../../crates/zerium/src/engine/processing/visual/gpu/plan/schedule.rs)
streams commands to the encoder in depth-first order. Each operation holds its
inputs until it has been encoded, including while sibling inputs are being
evaluated. Repeated bindings of the same image share one live input. Array
layers and composition occurrences keep their declared order and multiplicity.
When a reduction revisits a sample after its release, the encoder may need to
decode and render it again. This lets long reductions reuse GPU allocations
without storing an expanded command list.

## Images and bounds

Effects and blending use scene-linear, premultiplied color. Intermediate surfaces
are RGBA16Float; presentation uses RGBA8 sRGB. Export requests the scene-linear
format directly, preserving precision and highlight values for its output transform.
Video inputs decode their transfer function and transform their primaries into
linear BT.709 in RGBA16Float. CPU and GPU decoding use the same color transform;
PQ and HLG use the output transform's reference luminance. Each render session
has a fixed output dynamic range. For SDR, the native frame pass maps HDR video
luminance with the Reinhard curve and reduces out-of-gamut chroma toward gray
before premultiplication and compositing. SDR layers and HDR exports bypass
this step. The shared upload retains the original linear highlights.
Images and generated textures enter as straight sRGB. Raster downscaling filters linear, premultiplied color a row at
a time, without retaining a float copy of the source image.
Item effects run before blending into the parent; scene-instance effects run
after their children are composited.

### Logical bounds and translation

Each shader pass has logical output bounds. Scene bounds are their children's
union. Shader nodes render complete images; composition and camera nodes choose
the region needed by the destination. Camera zoom changes sampling density, not
logical bounds. Scene boundaries do not clip content; final output and camera
views do. Every intermediate surface must fit the GPU texture limit, including
effects on groups with widely separated children.

A translation lives on the reference to an image. Planning maps the requested
area back into the producer's coordinates. The consumer adds the offset to
both the logical bounds and the raster rectangle. This keeps the producer's
texture reusable across placements. The consumer's cache key includes the
offset of each input. Translation creates no raster task.

Images pair textures with logical bounds, raster coverage, and density. Media,
paths, text, and numbers all use renderer-owned image nodes. Plugin shaders
sample them through [generated interfaces](../plugin/rendering.md).

### Source frames

[`FrameSource`](../../crates/zerium/src/engine/input/visual/request.rs)
holds an image, video, text, or path signature. Numbers use the text
signature after formatting.
[`FrameProducer`](../../crates/zerium/src/engine/input/visual/producer.rs)
dispatches each signature to its producer with a `FrameContext` providing
source time, GPU access, cancellation and the session's completed image cache.
Worker affinity determines which producer state survives between requests.

Image, text and path producers share a [frame cache](media.md#reader-contracts)
across placements. Media signatures include the asset revision. Generated
signatures include sampled content, style, and resolution.
[`PathProducer`](../../crates/zerium/src/engine/input/visual/path/mod.rs)
retains normalized geometry keyed by SVG path data. Partial strokes compute
segment lengths on first use.
[`TextProducer`](../../crates/zerium/src/engine/input/visual/text/mod.rs)
initializes the font system on demand and keeps a separate glyph cache.

## GPU resources

[`RenderRuntime`](../../crates/zerium/src/app/rendering.rs) selects GPU devices and
creates preview and export sessions. `RenderDevice` owns pipeline lookup, pass
encoding, and texture uploads. A shader pass ID selects one raster or compute
pipeline. Each uploaded frame texture keeps its bind group for reuse. Each
`RenderSession` owns its mutable resources in one `RenderState`. Planning, input
preparation, submission, and recycling use the same session lock. Preview and
export use separate sessions.

### Pipeline validation

During validation, Naga identifies the textures and image metadata read by
each item or effect shader's selected entry points. Bounds expressions can
use all declared inputs. Only shader reads create image dependencies in the
GPU graph and its cache keys. A reduction lowers to a chain of raster passes
with the previous result available as `source` and the current sample as
`input`. Sequence counts need only a uniform. Metadata reads use the planned
geometry and time offsets. Pixel reads allocate layers in a shared 2D texture
array. Those entries come first in the metadata buffer so their indices
match the array layers. Only pixel reads count toward the device layer limit.

Each native frame pass prepares its texture in execution order. Uploads keep
weak references to their pixel sources. The session splits command buffers
after 64 uploads or an estimated 64 MiB of uploads and evicted scratch
allocations. An individual image can exceed this threshold. Queue ordering
allows reuse after submission. When submitting another intermediate batch,
the session waits for the preceding one, letting decoding overlap GPU work.
Export appends color conversion and readback copies to the final batch.
The session publishes retained surfaces only after submitting that batch.

### Resource reuse

Output or composition-size changes invalidate rendered images. A 256 MiB
budget covers cached results, images held for reuse within the frame and idle
scratch targets. Cache hits reserve space first because their inputs were
skipped during planning. The schedule then prioritizes roots, unchanged inputs
to changed operations and images with multiple consumers. Selected raster
results can survive into the next frame. Selected native frames are released
at frame end. The scratch pool evicts the least recently returned targets
until it fits the remaining budget. Inputs required simultaneously by a pass,
shader-visible arrays, uploads and in-flight work can exceed this budget.

Uniform writes follow command order. Non-normal blending acquires its backdrop
when encoded, allowing queue-ordered compositions to share a bounded scratch
pool. Media scheduling and encoding are described in [Media and export](media.md).
