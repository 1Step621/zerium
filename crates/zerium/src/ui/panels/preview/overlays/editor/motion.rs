//! The motion guide covers the whole item, independently of the editable interval.
use super::{
    model::{OverlaySource, finite_number},
    *,
};
use zerium_core::{property::PropertyCoord, time::Time};

const MAX_PATH_WINDOWS: usize = 64;
const SAMPLES_PER_SEGMENT: usize = 32;

impl OverlaySource<'_> {
    pub(super) fn motion_paths(&self, property: &PropertySchema) -> Vec<BezPath> {
        let Self {
            editor,
            item,
            effect_id,
            ..
        } = *self;
        let tracks = (0..2)
            .filter_map(|axis| {
                editor.animation_track(&ScalarAddress::new(
                    item.id(),
                    effect_id,
                    property.id(),
                    PropertyCoord::new(0, axis),
                ))
            })
            .map(|track| (item.animation_clock(track, editor.frame_rate()), track))
            .collect::<Vec<_>>();
        if tracks.is_empty() {
            return Vec::new();
        }
        let span = (item.duration() - Frame::ONE).max(Frame::ZERO);
        let window_span = tracks
            .iter()
            .map(|(_, track)| track.span())
            .fold(span.max(Frame::ONE), Frame::min);
        let windows = ((span.get() + window_span.get() - 1) / window_span.get()) as usize;
        let stride = windows.div_ceil(MAX_PATH_WINDOWS).max(1);
        let mut indices = (0..windows).step_by(stride).collect::<Vec<_>>();
        if let (previous, Some(last)) = (indices.last().copied(), windows.checked_sub(1))
            && previous != Some(last)
        {
            indices.push(last);
        }
        let mut paths = Vec::new();
        for index in indices {
            let start = item.start() + window_span * index as i128;
            let end = item.start() + (window_span * (index + 1) as i128).min(span);
            let mut boundaries = vec![start, end];
            for (clock, track) in &tracks {
                for stop in track.stops() {
                    boundaries.extend(clock.occurrences(stop.frame(), start, end));
                }
            }
            boundaries.sort();
            boundaries.dedup();
            // Sample each interval without its right endpoint, then append the
            // final endpoint once. Shared boundaries never need deduplication.
            let mut path = BezPath::new();
            let mut sample_at = |time| {
                let reader = editor.property_reader(item, time);
                let component = |axis| {
                    let value = reader.value(effect_id, property, PropertyCoord::new(0, axis))?;
                    finite_number(&value)
                };
                if let (Some(x), Some(y)) = (component(0), component(1)) {
                    let p = Vertex::new(x, y);
                    if path.elements().is_empty() {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
            };
            let rate = editor.frame_rate();
            for interval in boundaries.windows(2) {
                let start = Time::from_frame(interval[0], rate);
                let end = Time::from_frame(interval[1], rate);
                for sample in 0..SAMPLES_PER_SEGMENT {
                    sample_at(start.interpolate(end, sample as f64 / SAMPLES_PER_SEGMENT as f64));
                }
            }
            sample_at(Time::from_frame(end, rate));
            if !path.is_empty() {
                paths.push(path);
            }
        }
        paths
    }
}
