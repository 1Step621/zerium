//! Editable endpoints of a numeric coordinate at a timeline frame.
use crate::{
    project::{PropertyAddress, Scalar, TimelineEditor, ValueEditTarget},
    property::PropertyCoord,
    time::Frame,
};

pub struct CoordinateValue {
    pub value: f64,
    pub target: ValueEditTarget,
    key: Option<Frame>,
    distance: Frame,
}

pub struct CoordinateEdits {
    axes: [Vec<CoordinateValue>; 2],
}

impl TimelineEditor {
    /// Resolve each component with the same linked-key plans as the inspector.
    pub fn coordinate_edits(
        &self,
        property: &PropertyAddress,
        element: usize,
        frame: Frame,
    ) -> CoordinateEdits {
        let item = self.item(property.item_id());
        let axes = [0, 1].map(|axis| {
            let Some(item) = item else { return Vec::new() };
            let address = property.at(PropertyCoord::new(element, axis));
            match item.scalar(&address) {
                Some(Scalar::Animated(track)) => {
                    let clock = item.animation_clock(track, self.frame_rate());
                    let now = clock.local_frame_at(frame);
                    let mut endpoints = self
                        .property_animation_stops(&address, frame)
                        .into_iter()
                        .flatten()
                        .filter_map(|plan| {
                            let key = track.stops().get(plan.index())?.frame();
                            Some(CoordinateValue {
                                value: plan.value().as_number().filter(|n| n.is_finite())?,
                                target: ValueEditTarget::Animation(plan),
                                key: Some(clock.key_frame_at(key)),
                                distance: (key - now).abs(),
                            })
                        })
                        .collect::<Vec<_>>();
                    endpoints.sort_by_key(|value| value.distance);
                    endpoints
                }
                Some(Scalar::Constant(value)) => value
                    .as_number()
                    .filter(|n| n.is_finite())
                    .map(|value| CoordinateValue {
                        value,
                        target: ValueEditTarget::Property(address),
                        key: None,
                        distance: Frame::ZERO,
                    })
                    .into_iter()
                    .collect(),
                Some(Scalar::Bound { .. }) | None => Vec::new(),
            }
        });
        CoordinateEdits { axes }
    }
}

impl CoordinateEdits {
    /// Each component once, nearest first, for independent one-axis edits.
    pub fn axes(&self) -> &[Vec<CoordinateValue>; 2] {
        &self.axes
    }

    /// Match only keys at the same time. A constant accompanies either endpoint.
    /// Unmatched keys remain independently editable. Ties favor the nearer key.
    pub fn pairs(&self) -> Vec<[Option<&CoordinateValue>; 2]> {
        let mut keys = self
            .axes
            .iter()
            .flatten()
            .filter_map(|v| v.key)
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys.dedup();
        let at = |key| {
            self.axes
                .each_ref()
                .map(|axis| axis.iter().find(|v| v.key.is_none() || v.key == key))
        };
        if keys.is_empty() {
            let pair = at(None);
            return if pair.iter().all(Option::is_none) {
                Vec::new()
            } else {
                vec![pair]
            };
        }
        let mut pairs = keys.into_iter().map(|k| at(Some(k))).collect::<Vec<_>>();
        pairs.sort_by_key(|pair| pair.iter().flatten().map(|v| v.distance).max());
        pairs
    }
}
