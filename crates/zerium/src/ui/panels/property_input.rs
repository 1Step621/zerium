//! Shared property inputs for scene settings, the inspector and animation curves.
use ::ui::{
    Sizable as _,
    button::Button,
    input::{Input, InputEvent, InputState},
};
use gpui::{AnyElement, App, Context, Div, Entity, SharedString, Window, prelude::*, px};
use zerium_core::property::{
    EnumPropertyType, ScalarPropertyType, ScalarSchema, ScalarValue, TextEditor,
};

use crate::{
    app::project::file_selection::{FileSelectionController, FileTarget},
    ui::components::input::{
        TextInput, TextOptions,
        choice::choice_menu,
        file::{self, FilePickerOptions},
        font::font_picker,
        number::value::{NumericInput, NumericInputSpec},
    },
};

pub(super) fn string_input<T: 'static>(
    key: SharedString,
    owner: &Entity<T>,
    value: &str,
    editor: TextEditor,
    edit: impl Fn(&mut T, &Entity<InputState>, &InputEvent, &mut Window, &mut Context<T>) + 'static,
    select_font: impl Fn(String, &mut App) + 'static,
) -> AnyElement {
    match editor {
        TextEditor::FontFamily => font_picker(key, value, move |font, _, cx| select_font(font, cx)),
        TextEditor::SingleLine | TextEditor::MultiLine => {
            let multiline = editor == TextEditor::MultiLine;
            TextInput::view(
                key,
                owner,
                value.to_owned(),
                TextOptions {
                    multiline: multiline.then_some((2, 6)),
                    ..Default::default()
                },
                edit,
                move |input| {
                    Input::new(input)
                        .small()
                        .w_full()
                        .when(multiline, |input| input.h(px(72.)))
                        .into_any_element()
                },
            )
        }
    }
}

pub(super) fn enum_input(
    key: SharedString,
    current: u32,
    variants: &EnumPropertyType,
    select: impl Fn(u32, &mut App) + 'static,
) -> AnyElement {
    let options = variants
        .variants()
        .iter()
        .map(|(&value, label)| {
            let label = label
                .as_ref()
                .map_or_else(|| value.to_string(), |label| label.resolve().to_owned());
            (value, label)
        })
        .collect::<Vec<_>>();
    let selected_label = options
        .iter()
        .find(|(value, _)| *value == current)
        .map(|(_, label)| label.clone())
        .unwrap_or_default();
    choice_menu(
        Button::new(key).outline().w_full().label(selected_label),
        Some(current),
        options,
        move |value, _, cx| select(*value, cx),
    )
    .into_any_element()
}

pub(super) fn file_picker(
    selection: &Entity<FileSelectionController>,
    key: SharedString,
    target: FileTarget,
    options: FilePickerOptions<'_>,
) -> Div {
    let choosing = selection.clone();
    let choose_target = target.clone();
    let clearing = selection.clone();
    file::file_picker(
        key,
        options,
        move |window, cx| {
            choosing.update(cx, |selection, cx| {
                selection.choose(choose_target.clone(), window, cx)
            });
        },
        move |_, cx| {
            clearing.update(cx, |selection, cx| {
                selection.set_file(target.clone(), None, cx)
            });
        },
    )
}

pub(super) fn numeric_text(value: &ScalarValue) -> Option<String> {
    match value {
        ScalarValue::F64(value) => Some(value.to_string()),
        ScalarValue::F32(value) => Some(value.to_string()),
        ScalarValue::I32(value) => Some(value.to_string()),
        ScalarValue::U32(value) => Some(value.to_string()),
        _ => None,
    }
}

impl TryFrom<&ScalarPropertyType> for NumericInput {
    type Error = ();

    fn try_from(scalar: &ScalarPropertyType) -> Result<Self, Self::Error> {
        match scalar {
            ScalarPropertyType::F64 => Ok(Self::F64),
            ScalarPropertyType::F32 => Ok(Self::F32),
            ScalarPropertyType::I32 => Ok(Self::I32),
            ScalarPropertyType::U32 => Ok(Self::U32),
            _ => Err(()),
        }
    }
}

impl From<NumericInput> for ScalarPropertyType {
    fn from(number: NumericInput) -> Self {
        match number {
            NumericInput::F64 => Self::F64,
            NumericInput::F32 => Self::F32,
            NumericInput::I32 => Self::I32,
            NumericInput::U32 => Self::U32,
        }
    }
}

pub(super) fn numeric_input_spec(scalar: &ScalarSchema) -> Option<NumericInputSpec> {
    let scalar_type = &scalar.ty();
    let ui = scalar.ui();
    let number = NumericInput::try_from(scalar_type).ok()?;
    let (min, max) = scalar.constraints().bounds(scalar_type)?;
    let step = match number {
        NumericInput::I32 | NumericInput::U32 => ui.step().max(1.),
        NumericInput::F64 | NumericInput::F32 => ui.step(),
    };
    Some(NumericInputSpec {
        suffix: ui.unit().to_owned(),
        min,
        max,
        step,
        drag_step: ui.drag_step(),
        number,
    })
}
