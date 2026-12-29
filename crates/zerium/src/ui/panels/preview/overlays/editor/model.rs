use zerium_core::{
    plugin::EditorCapability,
    project::{CoordinateEdits, PropertyAddress, RenderPropertyTarget, SampledProperties},
    property::PropertyCoord,
    time::Time,
};

use super::*;
use crate::app::transport::TransportMode;
use zerium_core::property::path::PATH_EXTENT;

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
pub(super) struct OverlaySource<'a> {
    pub(super) editor: &'a TimelineEditor,
    pub(super) item: &'a TimelineItem,
    current: &'a SampledProperties,
    pub(super) effect_id: Option<EffectInstanceId>,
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
        for tool in editors {
            match tool {
                EditorCapability::Position { property: id } => {
                    let property = property(id)?;
                    self.add_point(
                        &mut overlay,
                        property,
                        0,
                        Affine::IDENTITY,
                        ValueKind::Position {
                            offsets: self.position_offsets(editors, id),
                        },
                    );
                    overlay.guides.extend(self.motion_paths(property));
                }
                EditorCapability::Size {
                    property: id,
                    position,
                    origin,
                } => {
                    if let Some(rect) = self.placement(position, id, origin.as_deref()) {
                        self.add_size(&mut overlay, property(id)?, rect);
                    }
                }
                EditorCapability::Path {
                    property,
                    position,
                    size,
                    origin,
                } => {
                    let address =
                        ScalarAddress::single(self.item.id(), self.effect_id, property.as_str());
                    if self.editor.binding_for(&address).is_none()
                        && let Some(rect) = self.placement(position, size, origin.as_deref())
                    {
                        self.add_paths(&mut overlay, address, rect.transform());
                    }
                }
                EditorCapability::Points {
                    property: id,
                    position,
                    size,
                    origin,
                } => {
                    if let Some(rect) = self.placement(position, size, origin.as_deref()) {
                        let transform = rect.transform();
                        let property = property(id)?;
                        for index in 0..self.current.array_len(id).unwrap_or_default() {
                            self.add_point(
                                &mut overlay,
                                property,
                                index,
                                transform,
                                ValueKind::Point,
                            );
                        }
                    }
                }
                EditorCapability::Label { .. } => {}
            }
        }
        (!overlay.paths.is_empty()
            || !overlay.handles.is_empty()
            || overlay.bounds.is_some()
            || !overlay.points.is_empty()
            || !overlay.guides.is_empty())
        .then_some(overlay)
    }

    fn add_paths(
        &self,
        overlay: &mut PreviewEditorOverlay,
        address: ScalarAddress,
        placement: Affine,
    ) {
        let mut add = |target, value: &ScalarValue| {
            if let Some(data) = value.as_path_data()
                && let Some(path) = path::PathEditor::new(target, data, placement)
            {
                let path = Rc::new(path);
                path.add_to(overlay);
                overlay.paths.push(path);
            }
        };
        if let Some(track) = self.editor.animation_track(&address) {
            let Some(mut plans) = self.editor.property_animation_stops(&address, self.frame) else {
                return;
            };
            // Coincident handles and empty canvas presses prefer the nearer key.
            let clock = self.item.animation_clock(track, self.editor.frame_rate());
            let now = clock.local_frame_at(self.frame);
            plans.sort_by_key(|plan| (track.stops()[plan.index()].frame() - now).abs());
            for plan in plans {
                let value = track.stops()[plan.index()].value();
                add(ValueEditTarget::Animation(plan), value);
            }
        } else if let Some(value) = self.current.get(address.property().property_id()) {
            add(ValueEditTarget::Property(address), value);
        }
    }

    fn pair(&self, id: &str, index: usize) -> Option<Vertex> {
        let component =
            |axis| finite_number(self.current.get_at(id, PropertyCoord::new(index, axis))?);
        Some(Vertex::new(component(0)?, component(1)?))
    }

    fn placement(&self, position: &str, size: &str, origin: Option<&str>) -> Option<Placement> {
        let size = self.pair(size, 0)?;
        if size.x <= 0. || size.y <= 0. {
            return None;
        }
        let component = |axis| {
            let value = self
                .current
                .get_at(origin?, PropertyCoord::new(0, axis))?
                .as_enum()?;
            Some(value as f64 * 0.5)
        };
        Some(Placement {
            position: self.pair(position, 0).unwrap_or_default(),
            origin: Vec2::new(component(0).unwrap_or(0.5), component(1).unwrap_or(0.5)),
            size: size.to_vec2(),
        })
    }

    // Use offsets from the authored origin so each key can move independently.
    // A standalone position handle has no extent.
    fn position_offsets(&self, editors: &[EditorCapability], id: &str) -> kurbo::Rect {
        for tool in editors {
            if let EditorCapability::Size {
                property,
                position,
                origin,
            } = tool
                && position == id
                && let Some(rect) = self.placement(position, property, origin.as_deref())
            {
                return rect.bounds() - rect.position.to_vec2();
            }
        }
        kurbo::Rect::ZERO
    }

    fn coordinate_edits(&self, property: &PropertySchema, element: usize) -> CoordinateEdits {
        let address = PropertyAddress::new(self.item.id(), self.effect_id, property.id());
        self.editor.coordinate_edits(&address, element, self.frame)
    }

    fn add_point(
        &self,
        overlay: &mut PreviewEditorOverlay,
        property: &PropertySchema,
        index: usize,
        placement: Affine,
        kind: ValueKind,
    ) {
        let Some(current) = self.pair(property.id(), index) else {
            return;
        };
        if matches!(kind, ValueKind::Point) {
            overlay.points.push(placement * current);
        }
        for pair in self.coordinate_edits(property, index).pairs() {
            let initial = Vertex::new(
                pair[0].map_or(current.x, |v| v.value),
                pair[1].map_or(current.y, |v| v.value),
            );
            overlay.add_value(
                placement * initial,
                ValueBinding {
                    kind,
                    placement,
                    initial,
                    targets: pair.map(|v| v.map(|v| v.target.clone())),
                },
            );
        }
    }

    fn add_size(
        &self,
        overlay: &mut PreviewEditorOverlay,
        property: &PropertySchema,
        rect: Placement,
    ) {
        let bounds = rect.bounds();
        let center = bounds.center();
        overlay.bounds = Some(bounds);
        let edits = self.coordinate_edits(property, 0);
        for (axis, values) in edits.axes().iter().enumerate() {
            for value in values {
                for side in [0., 1.] {
                    let (initial, placement) = if axis == 0 {
                        (
                            Vertex::new(value.value, 0.),
                            Affine::translate((rect.position.x, center.y))
                                * Affine::scale_non_uniform(side - rect.origin.x, 1.),
                        )
                    } else {
                        (
                            Vertex::new(0., value.value),
                            Affine::translate((center.x, rect.position.y))
                                * Affine::scale_non_uniform(1., side - rect.origin.y),
                        )
                    };
                    if placement.determinant() == 0. {
                        continue;
                    }
                    overlay.add_value(
                        placement * initial,
                        ValueBinding {
                            kind: ValueKind::Edge { end: side == 1. },
                            placement,
                            initial,
                            targets: [0, 1].map(|i| (i == axis).then(|| value.target.clone())),
                        },
                    );
                }
            }
        }
        let [Some(x), Some(y)] = [0, 1].map(|i| {
            let scalar = property.scalar(PropertyCoord::new(0, i))?;
            scalar.constraints().bounds(&scalar.ty())
        }) else {
            return;
        };
        for pair in edits.pairs() {
            let [Some(w), Some(h)] = pair else {
                continue;
            };
            let initial = Vertex::new(w.value, h.value);
            for (u, v) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
                let direction =
                    Vec2::new((u - rect.origin.x) * w.value, (v - rect.origin.y) * h.value);
                if let Some(kind) =
                    ValueKind::corner(initial, direction, [u == 1., v == 1.], [x, y])
                {
                    overlay.add_value(
                        rect.position + direction,
                        ValueBinding {
                            kind,
                            initial,
                            placement: Affine::translate(rect.position.to_vec2()),
                            targets: [Some(w.target.clone()), Some(h.target.clone())],
                        },
                    );
                }
            }
        }
    }
}

struct Placement {
    position: Vertex,
    origin: Vec2,
    size: Vec2,
}

impl Placement {
    fn bounds(&self) -> kurbo::Rect {
        kurbo::Rect::from_origin_size(self.transform() * Vertex::ORIGIN, self.size.to_size())
    }

    fn transform(&self) -> Affine {
        Affine::translate(self.position.to_vec2())
            * Affine::scale_non_uniform(self.size.x, self.size.y)
            * Affine::translate(-self.origin)
            * Affine::scale(1. / PATH_EXTENT)
    }
}

pub(super) fn finite_number(value: &ScalarValue) -> Option<f64> {
    let value = value.as_number()?;
    value.is_finite().then_some(value)
}

pub(super) fn snap_bounds(
    editor: &TimelineEditor,
    excluded: zerium_core::project::ItemId,
) -> Vec<kurbo::Rect> {
    let resolution = editor.resolution();
    let mut bounds = vec![kurbo::Rect::from_center_size(
        Vertex::ORIGIN,
        (resolution.width() as f64, resolution.height() as f64),
    )];
    let frame = editor.playhead();
    let time = Time::from_frame(frame, editor.frame_rate());
    let snapshot = editor.preview_snapshot();
    let evaluation = snapshot.render_evaluation();
    for placement in evaluation.composition(&[], time).unwrap_or_default() {
        let item = placement.source();
        if item.id() == excluded {
            continue;
        }
        let Some(schema) = item.schema() else {
            continue;
        };
        for tool in schema.editor() {
            let EditorCapability::Size {
                property,
                position,
                origin,
            } = tool
            else {
                continue;
            };
            let Some(current) =
                evaluation.properties(placement.path(), time, RenderPropertyTarget::Item)
            else {
                continue;
            };
            let source = OverlaySource {
                editor,
                item,
                current: current.values(),
                effect_id: None,
                frame,
            };
            if let Some(rect) = source.placement(position, property, origin.as_deref()) {
                bounds.push(rect.bounds());
            }
        }
    }
    bounds
}
