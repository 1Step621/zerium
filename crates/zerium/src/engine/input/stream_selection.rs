//! Choose the same track during discovery and decoding.
use gstreamer::{self as gst, prelude::*};
use gstreamer_pbutils::prelude::DiscovererStreamInfoExt;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(super) struct Selected<T> {
    pub info: T,
    pub id: StreamId,
}

#[derive(Clone)]
pub(super) struct StreamId(Option<String>);

impl StreamId {
    pub(super) fn matches(&self, pad: &gst::Pad) -> bool {
        self.0
            .as_deref()
            .is_none_or(|id| pad.stream_id().as_deref() == Some(id))
    }
}

// DiscovererStreamInfo retains IDs but not STREAM_START selection flags.
// Capture those on the same uridecodebin that performs discovery.
#[derive(Clone, Default)]
pub(super) struct StreamSelection {
    flags: Arc<Mutex<HashMap<String, gst::StreamFlags>>>,
}

impl StreamSelection {
    pub(super) fn observe(&self, bin: &gst::Bin) {
        let flags = self.flags.clone();
        bin.connect_pad_added(move |_, pad| {
            if let Some(event) = pad.sticky_event::<gst::event::StreamStart>(0) {
                flags
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(event.stream_id().to_owned(), event.stream_flags());
            }
        });
    }

    pub(super) fn preferred<T: DiscovererStreamInfoExt>(
        &self,
        streams: Vec<T>,
        eligible: impl Fn(&T) -> bool,
    ) -> Option<Selected<T>> {
        // Some demuxers generate fresh IDs on each open. Only require an ID
        // when the decoder could link more than one track of this type.
        let multiple = streams.len() > 1;
        let flags = self.flags.lock().unwrap_or_else(|e| e.into_inner());
        let info = streams.into_iter().filter(eligible).min_by_key(|stream| {
            let preference = stream
                .stream_id()
                .and_then(|id| flags.get(id.as_str()).copied())
                .unwrap_or_else(gst::StreamFlags::empty);
            if preference.contains(gst::StreamFlags::SELECT) {
                0
            } else if preference.intersects(gst::StreamFlags::UNSELECT | gst::StreamFlags::SPARSE) {
                2
            } else {
                1
            }
        })?;
        let id = if multiple {
            info.stream_id().map(Into::into)
        } else {
            None
        };
        Some(Selected {
            info,
            id: StreamId(id),
        })
    }
}
