//! Device ownership and render sessions for preview and export.
use std::sync::Arc;

use zerium_core::project::{ExportColorSpace, ExportContainer, ExportSettings};
use zerium_shader::ValidatedPluginShaders;

use crate::engine::{
    GpuContext,
    processing::visual::{OutputRange, RenderDevice, RenderError, RenderSession},
};

/// Shared rendering resources used by preview and export.
pub(crate) struct RenderRuntime {
    preview: Option<Result<Arc<RenderSession>, RenderError>>,
    export_device: Option<Arc<RenderDevice>>,
    plugin_shaders: ValidatedPluginShaders,
}

impl RenderRuntime {
    pub(crate) fn new(plugin_shaders: ValidatedPluginShaders) -> Self {
        Self {
            preview: None,
            export_device: None,
            plugin_shaders,
        }
    }

    pub(crate) fn set_preview_session(
        &mut self,
        renderer: Result<Arc<RenderSession>, RenderError>,
    ) {
        self.preview = Some(renderer);
    }

    pub(crate) fn clear_preview_session(&mut self) {
        self.preview = None;
    }

    pub(crate) fn preview_session(&self) -> Option<Arc<RenderSession>> {
        self.preview
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .cloned()
    }

    pub(crate) fn error(&self) -> Option<&RenderError> {
        self.preview
            .as_ref()
            .and_then(|result| result.as_ref().err())
    }

    /// Creates the dedicated export device lazily, then gives each export an
    /// independent mutable rendering session.
    pub(crate) fn export_session(
        &mut self,
        settings: &ExportSettings,
    ) -> Result<RenderSession, RenderError> {
        let range = match (settings.container, settings.color.space) {
            (ExportContainer::Gif, _) => OutputRange::Sdr,
            (_, ExportColorSpace::Bt2100Pq | ExportColorSpace::Bt2100Hlg) => OutputRange::Hdr,
            _ => OutputRange::Sdr,
        };
        match self.dedicated_export_session(range) {
            Ok(renderer) => Ok(renderer),
            Err(error) => {
                log::warn!("dedicated export device unavailable, sharing preview device: {error}");
                self.preview_session()
                    .map(|renderer| renderer.fork_for_output(range))
                    .ok_or(error)
            }
        }
    }

    fn dedicated_export_session(
        &mut self,
        range: OutputRange,
    ) -> Result<RenderSession, RenderError> {
        let device = match self
            .export_device
            .as_ref()
            .filter(|device| !device.is_lost())
        {
            Some(device) => device.clone(),
            None => {
                let device = RenderDevice::create_headless(&self.plugin_shaders)?;
                self.export_device = Some(device.clone());
                device
            }
        };
        Ok(device.create_session(range))
    }

    pub(crate) fn create_preview_session(
        &self,
        surface: &gpui::WgpuSurfaceHandle,
    ) -> Result<Arc<RenderSession>, RenderError> {
        let device = RenderDevice::create(GpuContext::from_surface(surface), &self.plugin_shaders)?;
        Ok(Arc::new(device.create_session(OutputRange::Sdr)))
    }
}
