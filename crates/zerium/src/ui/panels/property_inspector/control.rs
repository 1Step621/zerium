use std::{ops::RangeInclusive, path::PathBuf};

use zerium_core::{
    project::PropertyReader,
    property::{EnumPropertyType, PropertyCoord, TextEditor},
};

use crate::ui::panels::{
    property_input::{numeric_input_spec, numeric_text},
    property_inspector::*,
};

pub(super) enum PropertyControl {
    Scalar(ScalarControl),
    Tuple {
        label_id: String,
        label: String,
        children: Vec<ScalarControl>,
    },
    Array(ArrayControl),
}

pub(super) struct ArrayControl {
    pub(super) target: PropertyAddress,
    pub(super) label: String,
    pub(super) length: RangeInclusive<usize>,
    pub(super) tuple_elements: bool,
    pub(super) rows: Vec<Vec<ScalarControl>>,
}

pub(super) struct ScalarControl {
    pub(super) meta: ControlMeta,
    pub(super) input: ScalarInput,
}

pub(super) enum ScalarInput {
    Bool(bool),
    Color([f32; 4]),
    Text {
        value: String,
        editor: TextEditor,
    },
    Choice {
        value: u32,
        variants: EnumPropertyType,
    },
    File {
        path: Option<PathBuf>,
        directory: bool,
        description: Option<String>,
    },
    Number {
        value: f64,
        spec: NumericInputSpec,
        applied_value: Option<String>,
    },
}

pub(super) struct ControlMeta {
    pub(super) target: ScalarAddress,
    pub(super) label: String,
    pub(super) scalar_label: Option<String>,
    pub(super) animation: AnimationState,
    pub(super) binding: Option<BindingState>,
}

impl ControlMeta {
    pub(super) fn is_bound(&self) -> bool {
        matches!(self.binding, Some(BindingState::Connected { .. }))
    }

    pub(super) fn id(&self) -> ControlId {
        ControlId::Property(self.target.clone())
    }
}

pub(super) enum BindingState {
    Connected { variable_id: String, label: String },
    Available(Vec<(String, String)>),
}

pub(super) enum AnimationState {
    Unsupported,
    Disabled,
    // The track exists but the current segment has no editable targets.
    ReadOnly,
    Enabled(Vec<AnimationValuePlan>),
}

impl AnimationState {
    pub(super) fn is_supported(&self) -> bool {
        !matches!(self, Self::Unsupported)
    }

    pub(super) fn is_enabled(&self) -> bool {
        matches!(self, Self::ReadOnly | Self::Enabled(_))
    }

    pub(super) fn is_read_only(&self) -> bool {
        matches!(self, Self::ReadOnly)
    }

    pub(super) fn stops(&self) -> &[AnimationValuePlan] {
        match self {
            Self::Enabled(stops) => stops,
            _ => &[],
        }
    }
}

pub(super) struct ControlResolution<'a> {
    editor: &'a TimelineEditor,
    item: &'a TimelineItem,
    values: PropertyReader<'a>,
}

impl<'a> ControlResolution<'a> {
    pub(super) fn new(editor: &'a TimelineEditor, item: &'a TimelineItem) -> Self {
        Self {
            editor,
            item,
            values: editor.property_reader(
                item,
                Time::from_frame(editor.playhead(), editor.frame_rate()),
            ),
        }
    }
}

impl ControlResolution<'_> {
    fn animation_state(&self, scalar: &ScalarSchema, address: &ScalarAddress) -> AnimationState {
        if !scalar.animatable() {
            return AnimationState::Unsupported;
        }
        if self.editor.animation_track(address).is_none() {
            return AnimationState::Disabled;
        }
        match self
            .editor
            .property_animation_stops(address, self.editor.playhead())
        {
            Some(stops) => AnimationState::Enabled(stops),
            None => AnimationState::ReadOnly,
        }
    }

    fn scalar_control(
        &self,
        property: &PropertySchema,
        address: ScalarAddress,
        value: ScalarValue,
    ) -> Option<ScalarControl> {
        let coord = address.coord();
        let scalar = property.scalar(coord)?;
        let ui = scalar.ui();
        let input = match (scalar.ty(), value) {
            (
                ScalarPropertyType::F64
                | ScalarPropertyType::F32
                | ScalarPropertyType::I32
                | ScalarPropertyType::U32,
                value,
            ) => ScalarInput::Number {
                applied_value: self.applied_argument_value_text(&address, &value),
                value: value.as_number()?,
                spec: numeric_input_spec(scalar)?,
            },
            (ScalarPropertyType::File, ScalarValue::File(path)) => ScalarInput::File {
                description: path.as_deref().and_then(|path| self.file_description(path)),
                path,
                directory: ui.selects_directory(),
            },
            (ScalarPropertyType::Color, ScalarValue::Color(value)) => ScalarInput::Color(value),
            (ScalarPropertyType::Bool, ScalarValue::Bool(value)) => ScalarInput::Bool(value),
            (ScalarPropertyType::Path, ScalarValue::Path(value)) => ScalarInput::Text {
                value,
                editor: TextEditor::MultiLine,
            },
            (ScalarPropertyType::String, ScalarValue::String(value)) => ScalarInput::Text {
                value,
                editor: ui.editor(),
            },
            (ScalarPropertyType::Enum(variants), ScalarValue::Enum(value)) => {
                ScalarInput::Choice { value, variants }
            }
            _ => return None,
        };
        let (label, scalar_label) = scalar_labels(property, coord, scalar);
        let animation = self.animation_state(scalar, &address);
        let binding = if scalar.scene_bindable() && !animation.is_enabled() {
            self.binding_state(&address, &scalar.ty())
        } else {
            None
        };
        let meta = ControlMeta {
            target: address,
            label,
            scalar_label,
            animation,
            binding,
        };
        Some(ScalarControl { meta, input })
    }

    fn applied_argument_value_text(
        &self,
        target: &ScalarAddress,
        authored: &ScalarValue,
    ) -> Option<String> {
        if target.effect_id().is_some() {
            return None;
        }
        let scene = self.editor.scene(self.item.scene_id()?)?;
        let argument = scene.argument(target.property().property_id())?;
        let applied = argument.apply_limits(authored)?;
        (&applied != authored)
            .then(|| numeric_text(&applied))
            .flatten()
    }

    fn file_description(&self, path: &std::path::Path) -> Option<String> {
        let file = self.editor.media_cache().file(path)?;
        file.media.iter().find_map(|reading| {
            if let zerium_core::media::MediaKind::ImageSequence {
                width,
                height,
                frames,
                ..
            } = &reading.metadata.as_ref()?.kind
            {
                Some(
                    rust_i18n::t!(
                        "inspector.sequence_info",
                        count = frames.len(),
                        width = width,
                        height = height
                    )
                    .to_string(),
                )
            } else {
                None
            }
        })
    }

    fn property_control(
        &self,
        effect_id: Option<EffectInstanceId>,
        property: &PropertySchema,
    ) -> Option<PropertyControl> {
        let target = PropertyAddress::new(self.item.id(), effect_id, property.id());
        let scalar = |element, component| {
            let coord = PropertyCoord::new(element, component);
            let value = self.values.value(effect_id, property, coord)?;
            self.scalar_control(property, target.at(coord), value)
        };
        if property.single_scalar().is_some() {
            return scalar(0, 0).map(PropertyControl::Scalar);
        }
        let element_controls = |element| {
            (0..property.components().len())
                .filter_map(|component| scalar(element, component))
                .collect::<Vec<_>>()
        };
        if let Some(bounds) = property.array_bounds() {
            let len = self.values.array_len(effect_id, property.id())?;
            let rows = (0..len).map(element_controls).collect();
            return Some(PropertyControl::Array(ArrayControl {
                target,
                label: property.label().to_owned(),
                length: bounds.clone(),
                tuple_elements: property.is_tuple(),
                rows,
            }));
        }
        let children = element_controls(0);
        if children.is_empty() {
            return None;
        }
        Some(PropertyControl::Tuple {
            label_id: format!(
                "tuple-label-{:?}-{effect_id:?}-{}",
                self.item.id(),
                property.id()
            ),
            label: property.label().to_owned(),
            children,
        })
    }

    pub(super) fn property_controls(
        &self,
        effect_id: Option<EffectInstanceId>,
    ) -> Vec<PropertyControl> {
        self.editor
            .property_schemas(self.item, effect_id)
            .into_iter()
            .filter_map(|property| self.property_control(effect_id, property))
            .collect()
    }

    fn binding_state(
        &self,
        target: &ScalarAddress,
        ty: &ScalarPropertyType,
    ) -> Option<BindingState> {
        if let Some(variable) = self.editor.binding_for(target) {
            return Some(BindingState::Connected {
                variable_id: variable.id().to_owned(),
                label: variable.label().to_owned(),
            });
        }
        let variables = self
            .editor
            .active_scene()
            .variables()
            .iter()
            .filter(|variable| &variable.ty() == ty)
            .map(|variable| (variable.id().to_owned(), variable.label().to_owned()))
            .collect::<Vec<_>>();
        (!variables.is_empty()).then_some(BindingState::Available(variables))
    }
}
