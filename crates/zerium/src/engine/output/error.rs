//! Encoding input, pipeline, and backend failures.
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum EncodingError {
    #[error("Encoding cancelled")]
    Cancelled,
    #[error("GPU device was lost")]
    DeviceLost,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[error("Invalid video {axis}")]
    InvalidDimension { axis: &'static str },
    #[error("{stream} presentation time is too large")]
    TimestampOverflow { stream: &'static str },
    #[error("GIF {axis} exceeds 65535 pixels")]
    GifDimensionLimit { axis: &'static str },
    #[error("Video dimensions must be positive")]
    EmptyDimensions,
    #[error("Video dimensions are too large")]
    DimensionsOverflow,
    #[error("Invalid image buffer dimensions")]
    InvalidImageBuffer,
    #[error("Export dimensions exceed the renderer's GPU limits")]
    GpuDimensionLimit,
    #[error("YUV420 output requires even dimensions")]
    UnevenDimensions,
    #[error("Export frame pipeline is full")]
    PipelineFull,
    #[error("Export dimensions changed")]
    DimensionsChanged,
    #[error("Video encoder terminated before export finished")]
    EncoderStopped,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[error("Invalid frame rate")]
    InvalidFrameRate,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[error("GPU encoder returned an unexpected frame timestamp")]
    UnexpectedTimestamp,
    #[cfg(target_os = "macos")]
    #[error("Metal device is unavailable")]
    MetalUnavailable,
    #[cfg(target_os = "macos")]
    #[error("CoreVideo frame has no IOSurface")]
    MissingIoSurface,
    #[cfg(target_os = "macos")]
    #[error("Could not create the Metal export plane")]
    MetalPlaneUnavailable,
    #[cfg(target_os = "macos")]
    #[error("No free export surface")]
    NoFreeSurface,
    #[cfg(target_os = "macos")]
    #[error("VideoToolbox dropped an export frame")]
    DroppedFrame,
    #[cfg(target_os = "macos")]
    #[error("Encoded frame has no format description")]
    MissingFormatDescription,
    #[cfg(target_os = "macos")]
    #[error("Invalid encoded NAL length")]
    InvalidNalLength,
    #[cfg(target_os = "macos")]
    #[error("Truncated encoded NAL length")]
    TruncatedNalLength,
    #[cfg(target_os = "macos")]
    #[error("Truncated encoded NAL unit")]
    TruncatedNalUnit,
    #[error("GIF output requires RGBA frames")]
    GifRequiresRgba,
    #[error("Export readback exceeds the GPU buffer size limit")]
    GpuReadbackLimit,
    #[error("Invalid audio format")]
    InvalidAudioFormat,
    #[error("Unsupported video container")]
    UnsupportedContainer,
    #[error("Invalid output path")]
    InvalidPath,
    #[error("New video buffer is not writable")]
    BufferNotWritable,
    #[error("Output has no audio stream")]
    NoAudioStream,
    #[error("Audio samples must contain complete sample frames")]
    IncompleteAudioFrame,
    #[error("Unsupported native video codec")]
    UnsupportedCodec,
    #[error("Unsupported video pixel format")]
    UnsupportedPixelFormat,
    #[error("Frame rate is too large")]
    FrameRateOverflow,
    #[error("10-bit AV1 requires dimensions of at least 64 × 64")]
    Av1DimensionLimit,
    #[error("Invalid GIF frame dimensions")]
    InvalidGifFrame,
    #[error("Encoding failed: {0}")]
    Backend(String),
    #[error("Timed out waiting for the encoder")]
    Timeout,
    #[error("MP4 audio timing could not be finalized: {0}")]
    Finalize(#[from] mp4::Error),
}
