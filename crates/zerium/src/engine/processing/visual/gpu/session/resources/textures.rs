//! Consumer-local input texture preparation and scratch resource reuse.
use std::sync::{Arc, Mutex};

use crate::engine::{
    input::{FrameData, VisualFrame},
    processing::visual::{
        RenderError,
        gpu::{
            device::{FrameTexture, RenderDevice, video::YuvUpload},
            session::RenderSession,
        },
    },
};

// Bound both large inputs and the command overhead of many tiny samples.
// An individual frame may exceed the byte budget and gets its own batch.
const UPLOAD_BYTES: usize = 64 * 1024 * 1024;
const UPLOAD_SLOTS: usize = 64;

#[derive(Default)]
pub(crate) struct TextureResources {
    available: Vec<FrameTexture>,
    yuv_upload: Option<YuvUpload>,
}

impl TextureResources {
    pub(crate) fn begin(&mut self) -> UploadBatch<'_> {
        UploadBatch {
            resources: self,
            active: Vec::new(),
            bytes: 0,
            previous: None,
        }
    }
}

/// The native frame pass copies each upload into a planned surface. Later
/// consumers read that surface, so uploads can be reused after submission.
pub(crate) struct UploadBatch<'a> {
    resources: &'a mut TextureResources,
    active: Vec<FrameTexture>,
    bytes: usize,
    previous: Option<wgpu::SubmissionIndex>,
}

impl UploadBatch<'_> {
    /// Queue ordering makes a submitted texture safe to write again. Wait only
    /// for the preceding submission, so CPU work overlaps the current GPU batch.
    pub(crate) fn flush(
        &mut self,
        device: &RenderDevice,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), RenderError> {
        let gpu = &device.gpu;
        let next = gpu.device.create_command_encoder(&Default::default());
        let batch = std::mem::replace(encoder, next);
        let submission = gpu.queue.submit([batch.finish()]);
        if let Some(previous) = self.previous.replace(submission) {
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(previous),
                    timeout: None,
                })
                .map_err(|error| RenderError::Backend(format!("render batch failed: {error}")))?;
        }
        self.recycle();
        Ok(())
    }

    pub(crate) fn account_evictions(&mut self, bytes: usize) -> bool {
        self.bytes = self.bytes.saturating_add(bytes);
        bytes != 0 && self.bytes >= UPLOAD_BYTES
    }

    pub(crate) fn prepare(
        &mut self,
        device: &RenderDevice,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Arc<VisualFrame>,
        sampled: bool,
    ) -> Result<&FrameTexture, RenderError> {
        // Several sub-frame requests can fall within one video interval.
        if let Some(index) = self.active.iter().position(|image| image.matches(frame)) {
            return Ok(&self.active[index]);
        }
        let bytes = frame.byte_len();
        if self.active.len() >= UPLOAD_SLOTS
            || (self.bytes > 0 && self.bytes.saturating_add(bytes) > UPLOAD_BYTES)
        {
            self.flush(device, encoder)?;
        }

        let TextureResources {
            available,
            yuv_upload,
        } = &mut self.resources;
        let uploaded = device.upload_frame(frame, sampled, available, yuv_upload)?;
        self.bytes = self.bytes.saturating_add(bytes);
        self.active.push(uploaded);
        Ok(self.active.last().unwrap())
    }

    fn recycle(&mut self) {
        self.resources.available.clear();
        std::mem::swap(&mut self.active, &mut self.resources.available);
        self.bytes = 0;
    }

    pub(crate) fn finish(mut self) {
        self.recycle();
    }
}

impl RenderSession {
    pub(crate) fn video_uploader(&self) -> VideoFrameUploader {
        VideoFrameUploader {
            shared: self.shared.clone(),
            scratch: Mutex::new(None),
        }
    }
}

/// Worker-owned conversion scratch, independent of scene planning and targets.
/// Preparing a frame includes queue submission so consumers can publish it safely.
pub(crate) struct VideoFrameUploader {
    shared: Arc<RenderDevice>,
    scratch: Mutex<Option<YuvUpload>>,
}

impl VideoFrameUploader {
    pub(crate) fn gpu(&self) -> &crate::engine::GpuContext {
        &self.shared.gpu
    }

    pub(crate) fn prepare(&self, frame: &VisualFrame) -> Result<(), RenderError> {
        let FrameData::Video(_) = frame.data else {
            return Ok(());
        };
        let gpu = self.gpu();
        let _submission_guard = gpu.surface.as_ref().map(|surface| surface.submit_guard());
        if gpu.is_lost() {
            return Err(RenderError::Backend("GPU device was lost".into()));
        }
        let mut scratch = self
            .scratch
            .lock()
            .map_err(|_| RenderError::Backend("video upload scratch lock poisoned".into()))?;
        self.shared.upload_video(frame, &mut scratch)?;
        // Converted pixels are consumed on this same queue. Publication needs
        // submission ordering, not a wait for GPU completion.
        self.shared.gpu.queue.submit([]);
        Ok(())
    }
}
