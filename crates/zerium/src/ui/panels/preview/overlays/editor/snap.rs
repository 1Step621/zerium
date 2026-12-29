use super::*;

const SNAP_DISTANCE: f64 = 6.;

pub(super) enum Snap {
    Position([Targets; 2]),
    Resize(Targets),
}

/// Candidate property values and the equivalent of six window pixels in those units.
#[derive(Default)]
pub(super) struct Targets {
    values: Vec<f64>,
    tolerance: f64,
}

impl Targets {
    pub(super) fn nearest(&self, value: f64) -> f64 {
        self.values
            .iter()
            .copied()
            .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
            .filter(|target| (target - value).abs() <= self.tolerance)
            .unwrap_or(value)
    }
}

fn guides(rect: kurbo::Rect) -> [[f64; 3]; 2] {
    [
        [rect.x0, rect.center().x, rect.x1],
        [rect.y0, rect.center().y, rect.y1],
    ]
}

impl Snap {
    pub(super) fn new(
        editor: &TimelineEditor,
        screen: Affine,
        value: &ValueBinding,
        axes: DragAxes,
    ) -> Option<Self> {
        let address = value.edit_targets(axes).next()?.address();
        let bounds = || model::snap_bounds(editor, address.item_id());
        let (direction, (min, max)) = match value.kind {
            ValueKind::Point => return None,
            ValueKind::Position { offsets } => {
                return Some(Self::position(screen, axes, offsets, &bounds()));
            }
            ValueKind::Edge { .. } => {
                let scalar = editor.scalar_schema(address)?;
                (
                    axes.constrain(Vec2::new(1., 1.)),
                    scalar.constraints().bounds(&scalar.ty())?,
                )
            }
            ValueKind::Corner {
                direction,
                min,
                max,
                ..
            } => (direction, (min, max)),
        };

        // A resize follows a single ray, including proportional corner drags.
        let origin = value.placement * Vertex::ORIGIN;
        let step = value.placement * direction.to_point() - origin;
        let pixels = (screen * (origin + step) - screen * origin).hypot();
        let mut values = Vec::new();
        for rect in bounds() {
            let [x, y] = guides(rect);
            for (start, delta, lines) in [(origin.x, step.x, x), (origin.y, step.y, y)] {
                if delta == 0. {
                    continue;
                }
                for guide in lines {
                    let target = (guide - start) / delta;
                    if target > 0. && (min..=max).contains(&target) {
                        values.push(target);
                    }
                }
            }
        }
        Some(Self::Resize(Targets {
            values,
            tolerance: SNAP_DISTANCE / pixels,
        }))
    }

    fn position(
        screen: Affine,
        axes: DragAxes,
        offsets: kurbo::Rect,
        bounds: &[kurbo::Rect],
    ) -> Self {
        let scale = screen * Vertex::new(1., 1.) - screen * Vertex::ORIGIN;
        let offsets = guides(offsets);
        Self::Position([0, 1].map(|axis| {
            if !axes.includes(axis) {
                return Targets::default();
            }
            let mut values = Vec::new();
            for rect in bounds {
                for guide in guides(*rect)[axis] {
                    values.extend(offsets[axis].map(|offset| guide - offset));
                }
            }
            Targets {
                values,
                tolerance: SNAP_DISTANCE / [scale.x, scale.y][axis],
            }
        }))
    }
}
