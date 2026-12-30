use ::ui::input::{NumberInputEvent, StepAction};

pub(crate) fn snap_to_step(value: f64, step: f64) -> f64 {
    if !step.is_finite() || step <= 0. {
        value
    } else {
        let scaled = value / step;
        let snapped = scaled.round() * step;
        if snapped.is_finite() { snapped } else { value }
    }
}

/// An adjustment relative to the value at mouse-down, preserving off-grid values.
pub(crate) struct NumericDrag {
    start_x: f32,
    start_value: f64,
    step: f64,
    sensitivity: f64,
}

impl NumericDrag {
    pub(crate) fn new(start_x: f32, start_value: f64, step: f64, sensitivity: f64) -> Self {
        Self {
            start_x,
            start_value,
            step,
            sensitivity,
        }
    }

    pub(crate) fn value_at(&self, event: &gpui::MouseMoveEvent) -> f64 {
        let pointer_x = f32::from(event.position.x);
        let fine = event.modifiers.shift;
        let scale = if fine { 0.1 } else { 1. };
        let delta = f64::from(pointer_x - self.start_x) * self.sensitivity * scale;
        self.start_value + snap_to_step(delta, self.sensitivity.min(self.step) * scale)
    }
}

/// Display bounds, units, and gesture steps for one numeric input.
#[derive(Clone)]
pub(crate) struct NumericInputSpec {
    pub(crate) suffix: String,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) step: f64,
    pub(crate) drag_step: Option<f64>,
    pub(crate) number: NumericInput,
}

impl NumericInputSpec {
    pub(crate) fn drag_sensitivity(&self) -> f64 {
        if let Some(step) = self.drag_step {
            return step;
        }
        range_drag_sensitivity(self.min, self.max, self.step)
    }

    pub(crate) fn stepped_value(&self, value: f64, event: &NumberInputEvent) -> f64 {
        (value + self.number.step_delta(self.step, event)).clamp(self.min, self.max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NumericInput {
    F64,
    F32,
    I32,
    U32,
}

impl NumericInput {
    pub(crate) fn step_delta(&self, step: f64, event: &NumberInputEvent) -> f64 {
        let NumberInputEvent::Step { action, fine } = event;
        let step = step * if *fine { 0.1 } else { 1. };
        let step = match self {
            Self::F32 | Self::F64 => step,
            Self::I32 | Self::U32 => step.max(1.),
        };
        match action {
            StepAction::Increment => step,
            StepAction::Decrement => -step,
        }
    }

    pub(crate) fn step(&self, float_step: f64) -> f64 {
        if let Self::F32 | Self::F64 = self {
            float_step
        } else {
            1.
        }
    }

    pub(crate) fn format(&self, value: f64) -> String {
        if *self == Self::F32 && (value as f32).is_finite() {
            (value as f32).to_string()
        } else {
            value.to_string()
        }
    }

    pub(crate) fn normalize(&self, value: f64) -> Option<f64> {
        let (min, max) = self.bounds();
        if !value.is_finite() || !(min..=max).contains(&value) {
            return None;
        }
        Some(match self {
            Self::F64 => value,
            Self::F32 => f64::from(value as f32),
            Self::I32 => f64::from(value.round() as i32),
            Self::U32 => f64::from(value.round() as u32),
        })
    }

    pub(crate) fn parse(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        match self {
            Self::F64 => self.normalize(text.parse().ok()?),
            Self::F32 => {
                let value = text.parse::<f32>().ok()?;
                value.is_finite().then_some(f64::from(value))
            }
            Self::I32 | Self::U32 => {
                let value = text.parse::<f64>().ok()?;
                (value.fract() == 0.)
                    .then(|| self.normalize(value))
                    .flatten()
            }
        }
    }

    pub(crate) fn bounds(&self) -> (f64, f64) {
        match self {
            Self::F64 => (f64::MIN, f64::MAX),
            Self::F32 => (f64::from(f32::MIN), f64::from(f32::MAX)),
            Self::I32 => (f64::from(i32::MIN), f64::from(i32::MAX)),
            Self::U32 => (0., f64::from(u32::MAX)),
        }
    }
}

/// Keep range-based drags responsive without making large ranges jump too far.
pub(crate) fn range_drag_sensitivity(min: f64, max: f64, step: f64) -> f64 {
    let range = max - min;
    if range == 0. {
        0.
    } else if !range.is_finite() || range < 0. {
        step
    } else {
        (range / 200.).clamp(step * 0.1, step * 2.)
    }
}
