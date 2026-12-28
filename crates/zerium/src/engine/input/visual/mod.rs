//! Visual inputs for preview and export. Each source supplies a frame of pixels.
mod cache;
mod frame;
pub(super) mod image;
mod path;
mod producer;
mod request;
mod text;
mod video;

use self::producer::FrameContext;
pub(super) use self::video::VideoLayout;
pub(crate) use self::{
    cache::FrameCache,
    frame::{DecodedFrame, FrameData, RasterSize, VisualFrame},
    producer::FrameProducer,
    request::{FallbackPolicy, FrameRequest, FrameSource, WorkerAffinity},
    video::{
        PixelPlane, VideoColor, VideoColorConversion, VideoFrame, VideoGeometry, VideoPixels,
        YuvConversion, YuvFormat, yuv_format,
    },
};
