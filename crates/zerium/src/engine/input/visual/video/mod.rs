//! Persistent video decoding shared by preview and export.
mod color;
mod decoder;
mod frame;
mod geometry;

use zerium_core::media::MediaAsset;

use self::decoder::VideoDecodeSession;
use super::{DecodedFrame, FrameContext, RasterSize};
use crate::engine::input::{MediaError, MediaReader};

pub(crate) use color::{ColorConversion as VideoColorConversion, VideoColor};
pub(crate) use frame::{PixelPlane, VideoFrame, VideoPixels, YuvConversion, YuvFormat, yuv_format};
pub(crate) use geometry::VideoGeometry;
pub(in crate::engine::input) use geometry::VideoLayout;

/// Video always uses the native dimensions of the selected stream.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct VideoSignature {
    asset: MediaAsset,
}

impl VideoSignature {
    pub(super) fn size(&self) -> RasterSize {
        let [width, height] = self
            .asset
            .kind
            .dimensions()
            .expect("validated video source");
        RasterSize { width, height }
    }

    pub(super) fn new(asset: MediaAsset) -> Result<Self, MediaError> {
        if MediaReader::resolve(&asset.reader_id)? != MediaReader::Video {
            return Err(MediaError::Unsupported(
                "This media reader does not support video decoding".into(),
            ));
        }
        Ok(Self { asset })
    }
}

/// The playback cursor retains the current interval and lookahead locally.
/// Keeping decoder surfaces in the raster cache would block decoder reuse.
#[derive(Default)]
pub(super) struct VideoProducer {
    session: Option<Box<VideoDecodeSession>>,
}

impl VideoProducer {
    pub(super) fn produce(
        &mut self,
        signature: &VideoSignature,
        context: &FrameContext<'_>,
    ) -> Result<DecodedFrame, MediaError> {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.asset != signature.asset)
        {
            self.session = None;
        }
        self.session
            .get_or_insert_with(|| {
                Box::new(VideoDecodeSession::new(
                    signature.asset.clone(),
                    context.gpu,
                ))
            })
            .decode_at(context.time(), context.cancelled)
    }
}
