use zerium_core::{
    plugin::EditorCapability,
    project::{RenderPropertyTarget, SampledProperties},
    property::PropertyCoord,
    time::Time,
};

use crate::{app::transport::TransportMode, ui::panels::preview::overlays::editor::*};

impl Preview {
    pub(super) fn selected_editor_overlay(
        &self,
        cx: &Context<Self>,
    ) -> Option<PreviewEditorOverlay> {
        if self.editor_overlay_hidden
            || self.color_pick.is_some()
            || matches!(self.transport.read(cx).mode(), TransportMode::Playing(_))
        {
            return None;
        }
        let editor = self.editor.read(cx);
        let frame = editor.playhead();
        let focused_effect = self.inspector_selection.read(cx).effect(editor);
        let (selected, effect_id) = match focused_effect {
            Some((item_id, effect_id)) => (editor.item(item_id)?, Some(effect_id)),
            None => {
                let mut selected = editor
                    .selected_item_ids()
                    .into_iter()
                    .filter_map(|id| editor.item(id))
                    .filter(|item| item.contains(frame));
                let item = selected.next()?;
                if selected.next().is_some() {
                    return None;
                }
                (item, None)
            }
        };
        if selected.scene_id().is_some() || !selected.contains(frame) {
            return None;
        }
        let time = Time::from_frame(frame, editor.frame_rate());
        let target = effect_id.map_or(RenderPropertyTarget::Item, RenderPropertyTarget::Effect);
        let current = editor.preview_snapshot().render_evaluation().properties(
            &[selected.id()],
            time,
            target,
        )?;
        OverlaySource {
            editor,
            item: selected,
            current: current.values(),
            effect_id,
            frame,
        }
        .build()
    }
}

/// Authored values and the displayed frame used to construct overlay tools.
struct OverlaySource<'a> {
    editor: &'a TimelineEditor,
    item: &'a TimelineItem,
    current: &'a SampledProperties,
    effect_id: Option<EffectInstanceId>,
    frame: Frame,
}

impl OverlaySource<'_> {
    fn build(&self) -> Option<PreviewEditorOverlay> {
        let (editors, properties) = match self.effect_id {
            Some(effect_id) => {
                let effect = self.item.effect(effect_id)?;
                (effect.schema().editor(), effect.schema().properties())
            }
            None => {
                let schema = self.item.schema()?;
                (schema.editor(), schema.properties())
            }
        };
        let property = |id: &str| properties.iter().find(|property| property.id() == id);
        let mut overlay = PreviewEditorOverlay::default();
        let mut position_controls = Vec::new();
        let mut size_controls = Vec::new();
        let mut point_controls = Vec::new();
        for tool in editors {
            match tool {
                EditorCapability::Position { property: id } => {
                    if let Some(property) = property(id) {
                        (position_controls, overlay.motion_paths) = self.position(property);
                    }
                }
                EditorCapability::Size {
                    property: id,
                    position,
                    origin,
                } => {
                    if let Some((bounds, controls)) = property(id)
                        .and_then(|property| self.size(property, position, origin.as_deref()))
                    {
                        overlay.bounds = Some(bounds);
                        size_controls = controls;
                    }
                }
                EditorCapability::Points {
                    property: id,
                    position,
                    size,
                    origin,
                } => {
                    if let Some((points, controls)) = property(id).and_then(|property| {
                        self.points(property, position, size, origin.as_deref())
                    }) {
                        overlay.points = points;
                        point_controls = controls;
                    }
                }
                EditorCapability::Spline {
                    points,
                    position,
                    size,
                    origin,
                    tension,
                    closed,
                } => {
                    overlay.spline_path = self
                        .spline_path(points, position, size, origin.as_deref(), tension, closed)
                        .unwrap_or_default();
                }
                EditorCapability::Label { .. } => {}
            }
        }
        // Keep hit-test tie breaking independent of the declaration order.
        overlay.controls = position_controls
            .into_iter()
            .chain(size_controls)
            .chain(point_controls)
            .collect();
        (!overlay.controls.is_empty()
            || overlay.bounds.is_some()
            || !overlay.points.is_empty()
            || !overlay.spline_path.is_empty())
        .then_some(overlay)
    }

    fn position(&self, property: &PropertySchema) -> (Vec<PreviewControl>, Vec<Vec<[f32; 2]>>) {
        let position = item_position(self.current, property.id());
        let controls = self
            .scalars(property, 0)
            .into_iter()
            .flatten()
            .map(|scalar| {
                let mut anchor = position;
                anchor[scalar.axis()] = scalar.value;
                PreviewControl {
                    position: anchor,
                    kind: PreviewControlKind::Scalar {
                        scalar,
                        units_per_value: 1.,
                    },
                }
            })
            .collect();
        (controls, self.motion_paths(property))
    }

    fn size(
        &self,
        property: &PropertySchema,
        position: &str,
        origin: Option<&str>,
    ) -> Option<(PreviewBounds, Vec<PreviewControl>)> {
        let size = item_size(self.current, property.id())?;
        let position = item_position(self.current, position);
        let origin = item_origin(self.current, origin);
        let center = [0, 1].map(|axis| position[axis] + (0.5 - origin[axis]) * size[axis]);
        let scalars = self.scalars(property, 0);
        let mut controls = Vec::new();
        for scalar in scalars.iter().flatten() {
            for side in [0., 1.] {
                if let Some(control) = size_control(scalar.clone(), position, center, origin, side)
                {
                    controls.push(control);
                }
            }
        }
        controls.extend(self.size_corner_controls(&scalars, position, origin, property));
        Some((PreviewBounds { center, size }, controls))
    }

    fn points(
        &self,
        property: &PropertySchema,
        position: &str,
        size: &str,
        origin: Option<&str>,
    ) -> Option<(Vec<[f32; 2]>, Vec<PreviewControl>)> {
        let size = item_size(self.current, size)?;
        let center = item_center(self.current, position, size, origin);
        let values = self.current;
        let len = values.array_len(property.id())?;
        let mut points = Vec::new();
        let mut controls = Vec::new();
        for index in 0..len {
            let Some(point) = f32_pair(values, property.id(), index) else {
                continue;
            };
            let anchor = point_position(point, center, size);
            points.push(anchor);
            controls.extend(
                self.scalars(property, index)
                    .into_iter()
                    .flatten()
                    .map(|scalar| point_control(scalar, anchor, center, size)),
            );
        }
        Some((points, controls))
    }

    fn spline_path(
        &self,
        points: &str,
        position: &str,
        size: &str,
        origin: Option<&str>,
        tension: &str,
        closed: &str,
    ) -> Option<Vec<[f32; 2]>> {
        let size = item_size(self.current, size)?;
        let center = item_center(self.current, position, size, origin);
        let properties = self.current;
        let len = properties.array_len(points)?;
        let points = (0..len)
            .map(|index| {
                Some(point_position(
                    f32_pair(properties, points, index)?,
                    center,
                    size,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let tension = properties.get(tension)?.as_f32()?;
        let closed = properties.get(closed)?.as_bool()?;
        tension
            .is_finite()
            .then(|| sample(&points, tension, closed))
    }

    /// Keep the axes separate so corners can pair the keys of the same frame.
    fn scalars(&self, property: &PropertySchema, element: usize) -> [Vec<PreviewScalarValue>; 2] {
        [0, 1].map(|axis| {
            let coord = PropertyCoord::new(element, axis);
            let address = ScalarAddress::new(self.item.id(), self.effect_id, property.id(), coord);
            let mut values = Vec::new();
            if let Some(track) = self.editor.animation_track(&address) {
                let frame = self
                    .item
                    .animation_clock(track, self.editor.frame_rate())
                    .local_frame_at(self.frame);
                for (index, stop) in track.stops().iter().enumerate() {
                    if let Some(value) = finite_number(stop.value()) {
                        values.push(PreviewScalarValue {
                            address: address.clone(),
                            value,
                            stop: Some(index),
                            frame_distance: (stop.frame() - frame).abs(),
                        });
                    }
                }
            } else if self.editor.binding_for(&address).is_none()
                && let Some(value) = self
                    .current
                    .get_at(property.id(), coord)
                    .and_then(finite_number)
            {
                values.push(PreviewScalarValue {
                    address,
                    value,
                    stop: None,
                    frame_distance: Frame::ZERO,
                });
            }
            values
        })
    }
}

fn finite_number(value: &ScalarValue) -> Option<f32> {
    let value = value.as_number()? as f32;
    value.is_finite().then_some(value)
}

fn point_position(point: [f32; 2], center: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    [0, 1].map(|axis| center[axis] + (point[axis] / 100. - 0.5) * size[axis])
}

fn size_control(
    scalar: PreviewScalarValue,
    position: [f32; 2],
    center: [f32; 2],
    origin: [f32; 2],
    side: f32,
) -> Option<PreviewControl> {
    let axis = scalar.axis();
    let units_per_value = side - origin[axis];
    if units_per_value == 0. {
        return None;
    }
    let mut anchor = center;
    anchor[axis] = position[axis] + units_per_value * scalar.value;
    Some(PreviewControl {
        position: anchor,
        kind: PreviewControlKind::Scalar {
            scalar,
            units_per_value,
        },
    })
}

impl OverlaySource<'_> {
    fn size_corner_controls(
        &self,
        scalars: &[Vec<PreviewScalarValue>; 2],
        position: [f32; 2],
        origin: [f32; 2],
        property: &PropertySchema,
    ) -> Vec<PreviewControl> {
        let [Some(width_bounds), Some(height_bounds)] = [0, 1].map(|axis| {
            let scalar = property.scalar(PropertyCoord::new(0, axis))?;
            scalar.constraints().bounds(&scalar.ty())
        }) else {
            return Vec::new();
        };
        let key_frame = |scalar: &PreviewScalarValue| {
            let index = scalar.stop?;
            let track = self.editor.animation_track(&scalar.address)?;
            let clock = self.item.animation_clock(track, self.editor.frame_rate());
            Some(clock.key_frame_at(track.stops()[index].frame()))
        };
        let [mut widths, mut heights] = scalars.each_ref().map(Vec::as_slice);
        let mut controls = Vec::new();
        while let (Some(width), Some(height)) = (widths.first(), heights.first()) {
            if let (Some(x), Some(y)) = (key_frame(width), key_frame(height)) {
                match x.cmp(&y) {
                    std::cmp::Ordering::Less => {
                        widths = &widths[1..];
                        continue;
                    }
                    std::cmp::Ordering::Greater => {
                        heights = &heights[1..];
                        continue;
                    }
                    std::cmp::Ordering::Equal => {}
                }
            }
            for corner in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                let Some(scale) = PreviewSizeScale::new(
                    [width.value, height.value],
                    corner,
                    origin,
                    [width_bounds, height_bounds],
                ) else {
                    continue;
                };
                controls.push(PreviewControl {
                    position: [0, 1].map(|axis| position[axis] + scale.direction[axis] as f32),
                    kind: PreviewControlKind::SizeCorner {
                        scalars: [width.clone(), height.clone()],
                        corner,
                        scale,
                    },
                });
            }
            // Fixed axes are reused for every key on the animated axis.
            if width.stop.is_some() {
                widths = &widths[1..];
            }
            if height.stop.is_some() {
                heights = &heights[1..];
            }
            if width.stop.is_none() && height.stop.is_none() {
                break;
            }
        }
        controls
    }
}

fn point_control(
    scalar: PreviewScalarValue,
    anchor: [f32; 2],
    center: [f32; 2],
    size: [f32; 2],
) -> PreviewControl {
    let axis = scalar.axis();
    let mut position = anchor;
    position[axis] = center[axis] + (scalar.value / 100. - 0.5) * size[axis];
    PreviewControl {
        position,
        kind: PreviewControlKind::Scalar {
            scalar,
            units_per_value: size[axis] / 100.,
        },
    }
}

const MAX_PATH_WINDOWS: usize = 64;
const SAMPLES_PER_SEGMENT: usize = 32;

impl OverlaySource<'_> {
    fn motion_paths(&self, property: &PropertySchema) -> Vec<Vec<[f32; 2]>> {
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
            let mut path = Vec::new();
            let mut sample_at = |time| {
                let reader = editor.property_reader(item, time);
                let component = |axis| {
                    let value = reader.value(effect_id, property, PropertyCoord::new(0, axis))?;
                    finite_number(&value)
                };
                if let (Some(x), Some(y)) = (component(0), component(1)) {
                    path.push([x, y]);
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

// Match the spline segment and chord sampling used by the built-in shaders.
fn sample(points: &[[f32; 2]], tension: f32, closed: bool) -> Vec<[f32; 2]> {
    if points.len() < 2 {
        return Vec::new();
    }
    let closed = closed && points.len() >= 3;
    let segment_count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    let handle_scale = (1. - (tension / 100.).clamp(-1., 1.)) / 6.;
    let mut sampled = Vec::new();
    for segment in 0..segment_count {
        let count = points.len();
        let (p0, p1, p2, p3) = if closed {
            (
                points[(segment + count - 1) % count],
                points[segment],
                points[(segment + 1) % count],
                points[(segment + 2) % count],
            )
        } else {
            (
                points[segment.saturating_sub(1)],
                points[segment],
                points[segment + 1],
                points[(segment + 2).min(count - 1)],
            )
        };
        let b0 = p1;
        let b1 = add(p1, scale(sub(p2, p0), handle_scale));
        let b2 = sub(p2, scale(sub(p3, p1), handle_scale));
        let b3 = p2;
        let second_at_start = scale(add(sub(b2, scale(b1, 2.)), b0), 6.);
        let second_at_end = scale(add(sub(b3, scale(b2, 2.)), b1), 6.);
        let bend = length(second_at_start).max(length(second_at_end));
        let steps = bend.sqrt().ceil().clamp(8., 256.) as usize;
        if segment == 0 {
            sampled.push(b0);
        }
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            let u = 1. - t;
            sampled.push(add(
                add(scale(b0, u * u * u), scale(b1, 3. * u * u * t)),
                add(scale(b2, 3. * u * t * t), scale(b3, t * t * t)),
            ));
        }
    }
    sampled
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: [f32; 2], amount: f32) -> [f32; 2] {
    [a[0] * amount, a[1] * amount]
}

fn length(a: [f32; 2]) -> f32 {
    a[0].hypot(a[1])
}

fn f32_pair(values: &SampledProperties, id: &str, element_index: usize) -> Option<[f32; 2]> {
    let component = |index| {
        let coord = PropertyCoord::new(element_index, index);
        finite_number(values.get_at(id, coord)?)
    };
    Some([component(0)?, component(1)?])
}

fn item_position(properties: &SampledProperties, property_id: &str) -> [f32; 2] {
    f32_pair(properties, property_id, 0).unwrap_or([0., 0.])
}

fn item_origin(properties: &SampledProperties, property_id: Option<&str>) -> [f32; 2] {
    let component = |index| {
        let coord = PropertyCoord::new(0, index);
        let value = properties.get_at(property_id?, coord)?.as_enum()?;
        Some(value as f32 * 0.5)
    };
    match (component(0), component(1)) {
        (Some(x), Some(y)) => [x, y],
        _ => [0.5, 0.5],
    }
}

fn item_center(
    properties: &SampledProperties,
    position: &str,
    size: [f32; 2],
    origin: Option<&str>,
) -> [f32; 2] {
    let position = item_position(properties, position);
    let origin = item_origin(properties, origin);
    [0, 1].map(|axis| position[axis] + (0.5 - origin[axis]) * size[axis])
}

fn item_size(properties: &SampledProperties, property_id: &str) -> Option<[f32; 2]> {
    f32_pair(properties, property_id, 0).filter(|value| value.iter().all(|value| *value > 0.))
}
