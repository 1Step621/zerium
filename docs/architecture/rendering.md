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

A shaderless `sample` pass selects one upstream image; a `temporal` pass combines
several images with a shader. Both retain ancestor effect-stage boundaries during
nested sampling. An effect containing only a `sample` pass aliases its upstream
node. Temporal reductions include their sample metadata in image identity because
shaders can read it.
Texture inputs and captured children inherit the consumer's requested raster scale.
Each scene node stores the resolved scale once, including its input requirements;
item, effect, and composition contents do not retain separate copies.
See [Sampling one image](../plugin/rendering.md#sampling-one-image) for time mapping.

Image planning builds a separate demand DAG for frame scheduling. Demand edges
retain each consumer's sampling branch even when consumers share an image.
Planning validates temporal depth and sample limits before requesting pixels.
Traversing demand produces deduplicated `FrameRequest` values for media decoding
or CPU rasterization. Preview or export supplies frames to bind the image graph.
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

`RenderGraph` interns equivalent nodes using child identities. Composition order
and blend modes belong to occurrences, independently of shared image nodes.
`ExecutionPlan` resolves node requests into physical surfaces using raster
coverage and sampling density. Equal requests share work; retained cache hits
stop traversal. Only visible, uncached work prepares properties and input images.
GPU encoding follows the plan's dependency and composition order.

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
`RenderSession` owns its mutable resources in one `RenderState`; planning, input
preparation, submission, and recycling use the same session lock. Preview and export use separate sessions.
Export appends color conversion and any readback copies to the scene's command
encoder, then submits them together before releasing session resources.
Device creation consumes read-only shader descriptions produced by validation.
Temporal sampling is lowered into ordinary render passes with sample metadata;
it shares raster pipeline creation and storage with other effects.
Background video preparation uses a `VideoFrameUploader` with independent
conversion scratch. It shares pipelines and upload code with rendering, and
submits converted frames before workers publish them.

Output or composition-size changes invalidate rendered images. The execution
plan controls uploads, surface lifetimes, and cache retention within a byte
budget. Fully cached frames need no property uploads or input preparation.
Retained results own their targets until eviction; other targets return to the
pool after their final consumer. Native-frame conversion resources stay with the
input texture pool.

Uniform writes follow command order. Non-normal blending acquires its backdrop
when encoded, allowing queue-ordered compositions to share a bounded scratch
pool. Media scheduling and encoding are described in [Media and export](media.md).
