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

#[derive(Default)]
pub(crate) struct TextureResources {
    // Adjacent project ticks share uploaded views. Retained decoded frames own
    // each video's final texture.
    previous_scene: Vec<Arc<FrameTexture>>,
    // Upload planes are scratch resources; converted frames keep only their
    // final texture. Queue ordering lets consecutive frames reuse this slot.
    yuv_upload: Option<YuvUpload>,
}

impl TextureResources {
    /// The logical DAG has already interned frames by Arc identity.
    pub(crate) fn prepare(
        &mut self,
        device: &RenderDevice,
        frames: &[Arc<VisualFrame>],
    ) -> Result<Vec<Arc<FrameTexture>>, RenderError> {
        let mut images = Vec::with_capacity(frames.len());
        for frame in frames {
            let uploaded = self
                .previous_scene
                .iter()
                .find(|uploaded| Arc::ptr_eq(uploaded.frame(), frame))
                .cloned()
                .map(Ok)
                .unwrap_or_else(|| {
                    let reusable = self.previous_scene.iter().position(|uploaded| {
                        if let (FrameData::Rgba(_), FrameData::Rgba(_)) =
                            (&uploaded.frame().data, &frame.data)
                        {
                            uploaded.frame().width == frame.width
                                && uploaded.frame().height == frame.height
                                && Arc::strong_count(uploaded) == 1
                                && !frames
                                    .iter()
                                    .any(|desired| Arc::ptr_eq(uploaded.frame(), desired))
                        } else {
                            false
                        }
                    });
                    let Some(reusable) = reusable else {
                        return device.upload_frame(frame.clone(), &mut self.yuv_upload);
                    };
                    let mut uploaded = self.previous_scene.swap_remove(reusable);
                    let slot =
                        Arc::get_mut(&mut uploaded).expect("reusable texture has a single owner");
                    device.update_frame_texture(slot, frame.clone(), &mut self.yuv_upload)?;
                    Ok(uploaded)
                })?;
            images.push(uploaded);
        }
        self.previous_scene.clone_from(&images);
        Ok(images)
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
        self.shared.upload_texture(frame, &mut scratch)?;
        // Converted pixels are consumed on this same queue. Publication needs
        // submission ordering, not a wait for GPU completion.
        self.shared.gpu.queue.submit([]);
        Ok(())
    }
}
