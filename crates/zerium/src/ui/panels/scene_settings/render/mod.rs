use zerium_core::{
    project::{SceneEvaluation, SceneVariable},
    property::ScalarPropertyType,
};

mod calculation;

use crate::ui::components::MouseReleaseExt as _;
use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::{
            input::file::FilePickerOptions,
            pane::{settings_section, settings_section_header},
        },
        panels::{
            property_input::{enum_input, file_picker, numeric_text, string_input},
            scene_settings::*,
        },
    },
};

fn scalar_type_label(value: &ScalarPropertyType) -> String {
    match value {
        ScalarPropertyType::F64 | ScalarPropertyType::F32 => t!("args.number"),
        ScalarPropertyType::I32 => t!("args.integer"),
        ScalarPropertyType::U32 => t!("args.unsigned_integer"),
        ScalarPropertyType::Bool => t!("args.boolean"),
        ScalarPropertyType::Color => t!("args.color"),
        ScalarPropertyType::Path => t!("args.path"),
        ScalarPropertyType::String => t!("args.string"),
        ScalarPropertyType::File => t!("args.file"),
        ScalarPropertyType::Enum(_) => t!("args.enum"),
    }
    .to_string()
}

struct SceneSettingsRenderCtx<'a> {
    colors: ThemeColor,
    is_main_scene: bool,
    scope: SceneScope,
    settings: Entity<SceneSettings>,
    variables: &'a [SceneVariable],
    binding_counts: HashMap<&'a str, usize>,
    evaluation: &'a SceneEvaluation,
    selecting_file: bool,
}

impl SceneSettingsRenderCtx<'_> {
    fn argument_value_label(&self) -> String {
        if self.is_main_scene {
            t!("args.value").to_string()
        } else {
            t!("args.default").to_string()
        }
    }
}

impl Render for SceneSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.numeric_inputs.clear();
        let editor = self.editor.read(cx);
        let scene = editor.active_scene();
        let evaluation = editor.evaluate_default_variables();
        let render = SceneSettingsRenderCtx {
            colors: cx.theme().colors,
            is_main_scene: scene.id() == editor.main_scene_id(),
            scope: self.scope,
            settings: cx.entity(),
            variables: scene.variables(),
            binding_counts: editor.binding_counts(),
            evaluation: &evaluation,
            selecting_file: self.file_selection.read(cx).is_selecting(),
        };
        div()
            .id("scene-settings")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(render.colors.background)
            .track_focus(&self.focus_handle)
            .on_drag_move(cx.listener(Self::handle_number_drag))
            .on_left_release(cx, Self::finish_number_drag)
            .child(
                div()
                    .id("scene-settings-scroll")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .gap_4()
                    .p_3()
                    .children(self.scene_settings_elements(&render)),
            )
    }
}

impl SceneSettings {
    fn scene_settings_elements(
        &self,
        render: &SceneSettingsRenderCtx<'_>,
    ) -> Vec<gpui::AnyElement> {
        let active_scene_name_input = self.text_view(ControlId::Name, &render.settings);
        let mut elements = vec![
            scene_value_row(t!("args.scene_name").to_string(), active_scene_name_input)
                .flex_none()
                .into_any_element(),
        ];
        elements.extend(
            render
                .variables
                .iter()
                .enumerate()
                .map(|(index, variable)| self.scene_variable_section(index, variable, render)),
        );
        elements.push(
            div()
                .w_full()
                .flex_none()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(scene_variable_add_button(render, false))
                .child(scene_variable_add_button(render, true))
                .into_any_element(),
        );
        elements
    }

    fn scene_variable_section(
        &self,
        index: usize,
        variable: &SceneVariable,
        render: &SceneSettingsRenderCtx<'_>,
    ) -> gpui::AnyElement {
        let name_input = self.text_view(
            ControlId::VariableName(variable.id().to_owned()),
            &render.settings,
        );

        settings_section(render.colors)
            .child(scene_variable_header(index, variable, name_input, render))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .child(self.scene_variable_details(variable, render)),
            )
            .into_any_element()
    }

    fn scene_variable_details(
        &self,
        variable: &SceneVariable,
        render: &SceneSettingsRenderCtx<'_>,
    ) -> gpui::AnyElement {
        if let Some(program) = variable.calculation() {
            return self
                .calculation_details(variable, program, render)
                .into_any_element();
        }
        let argument = variable.as_argument().expect("scene argument");
        let scalar = argument.scalar();
        let default = &scalar.default_value();
        let mut details = div().w_full().flex().flex_col().gap_2();
        let argument_id = variable.id();
        let scope = self.scope;
        let key = SharedString::from(format!("argument-{scope:?}-{argument_id}"));
        let settings = render.settings.clone();
        let selected_id = argument_id.to_owned();
        let select = move |value, cx: &mut App| {
            Self::update_in_scope(&settings, scope, cx, |this, cx| {
                this.editor.update_if_changed(cx, |editor| {
                    editor.update_scene_argument_default(&selected_id, value) == Ok(true)
                });
            });
        };
        let input = match default {
            ScalarValue::String(value) | ScalarValue::Path(value) => {
                let id = ControlId::ArgumentDefault(argument_id.to_owned());
                string_input(
                    key,
                    &render.settings,
                    value,
                    scalar.ui().editor(),
                    move |this, input, event, window, cx| {
                        if this.is_current(scope, cx) {
                            this.handle_text_event(&id, input, event, window, cx);
                        }
                    },
                    move |font, cx| select(ScalarValue::String(font), cx),
                )
            }
            ScalarValue::Enum(value) => {
                let ScalarPropertyType::Enum(variants) = scalar.ty() else {
                    unreachable!("enum default comes from an enum schema");
                };
                enum_input(key, *value, &variants, move |choice, cx| {
                    select(ScalarValue::Enum(choice), cx)
                })
            }
            ScalarValue::Color(value) => {
                self.color_view(argument_id.to_owned(), *value, &render.settings)
            }
            ScalarValue::Bool(checked) => Switch::new(key)
                .small()
                .checked(*checked)
                .on_click(move |checked, _, cx| select(ScalarValue::Bool(*checked), cx))
                .into_any_element(),
            ScalarValue::File(file) => file_picker(
                &self.file_selection,
                key,
                FileTarget::Argument {
                    scene_id: scope.scene,
                    argument_id: argument_id.to_owned(),
                },
                FilePickerOptions {
                    path: file.as_deref(),
                    directory: scalar.ui().selects_directory(),
                    disabled: render.selecting_file,
                },
            )
            .into_any_element(),
            ScalarValue::F64(_)
            | ScalarValue::F32(_)
            | ScalarValue::I32(_)
            | ScalarValue::U32(_) => {
                details = details.child(self.numeric_scene_argument_settings(argument_id, render));
                let applied_text = match (render.is_main_scene, render.evaluation.get(argument_id))
                {
                    (false, Some(Ok(applied))) if applied != default => numeric_text(applied),
                    _ => None,
                };
                if let Some(value) = applied_text {
                    details = details.child(
                        div()
                            .text_sm()
                            .text_color(render.colors.muted_foreground)
                            .child(t!("args.applied_value", value = value).to_string()),
                    );
                }
                return details.into_any_element();
            }
        };
        details
            .child(scene_value_row(render.argument_value_label(), input))
            .into_any_element()
    }

    fn numeric_scene_argument_settings(
        &self,
        argument_id: &str,
        render: &SceneSettingsRenderCtx<'_>,
    ) -> gpui::AnyElement {
        let rows = NumericSetting::visible(render.is_main_scene)
            .iter()
            .copied()
            .map(|setting| {
                let label = match setting {
                    NumericSetting::Default => render.argument_value_label(),
                    NumericSetting::Min => t!("args.minimum").to_string(),
                    NumericSetting::Max => t!("args.maximum").to_string(),
                };
                let owner = render.settings.clone();
                let scope = render.scope;
                let argument_id = argument_id.to_owned();
                self.text_input_view(
                    ControlId::ArgumentSetting {
                        argument_id: argument_id.clone(),
                        setting,
                    },
                    &render.settings,
                    move |input| {
                        scene_argument_setting_row(
                            label,
                            input,
                            scope,
                            &argument_id,
                            setting,
                            &owner,
                        )
                    },
                )
            })
            .collect::<Vec<_>>();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(rows)
            .into_any_element()
    }
}

fn property_label_column(label: impl Into<SharedString>) -> Div {
    div()
        .w(px(90.))
        .min_h(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .text_sm()
                .whitespace_normal()
                .child(label.into()),
        )
}

fn scene_variable_add_button(
    render: &SceneSettingsRenderCtx<'_>,
    calculation: bool,
) -> impl IntoElement {
    let owner = render.settings.clone();
    let scope = render.scope;
    Button::new(if calculation {
        "create-scene-calculation"
    } else {
        "create-scene-argument"
    })
    .small()
    .compact()
    .icon(IconName::Plus)
    .label(if calculation {
        t!("calc.create").to_string()
    } else {
        t!("args.create").to_string()
    })
    .dropdown_caret(true)
    .popup_menu(move |menu, _, _| {
        [
            SceneVariablePreset::Number,
            SceneVariablePreset::SignedInteger,
            SceneVariablePreset::UnsignedInteger,
            SceneVariablePreset::Boolean,
            SceneVariablePreset::Color,
            SceneVariablePreset::Text,
            SceneVariablePreset::File,
        ]
        .into_iter()
        .filter(|preset| !calculation || *preset != SceneVariablePreset::File)
        .fold(menu, |menu, ty| {
            let owner = owner.clone();
            menu.item(
                PopupMenuItem::new(scalar_type_label(&ty.ty())).on_click(move |_, _, cx| {
                    SceneSettings::update_in_scope(&owner, scope, cx, |settings, cx| {
                        settings.editor.update_if_changed(cx, |editor| {
                            let created = if calculation {
                                editor.create_scene_calculation(ty, |number| {
                                    t!("calc.new", number = number).to_string()
                                })
                            } else {
                                editor.create_scene_argument(ty, |number| {
                                    t!("args.new_argument", number = number).to_string()
                                })
                            };
                            created.is_some()
                        });
                    });
                }),
            )
        })
    })
}

fn scene_variable_header(
    index: usize,
    variable: &SceneVariable,
    name_input: gpui::AnyElement,
    render: &SceneSettingsRenderCtx<'_>,
) -> Div {
    let id = variable.id();
    let scope = render.scope;
    let binding_count = render.binding_counts.get(id).copied().unwrap_or_default();
    let move_button = |offset, direction, icon, tooltip: String, disabled| {
        let owner = render.settings.clone();
        let id = id.to_owned();
        Button::new(SharedString::from(format!(
            "move-scene-variable-{direction}-{id}"
        )))
        .small()
        .compact()
        .flex_none()
        .ghost()
        .icon(icon)
        .tooltip(tooltip)
        .disabled(disabled)
        .on_click(move |_, _, cx| {
            SceneSettings::update_in_scope(&owner, scope, cx, |settings, cx| {
                settings
                    .editor
                    .update_if_changed(cx, |editor| editor.move_scene_variable(&id, offset));
            });
        })
    };
    let remove_settings = render.settings.clone();
    let remove_id = id.to_owned();

    settings_section_header(render.colors)
        .flex()
        .items_center()
        .gap_2()
        .py_1()
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_xs()
                .text_color(render.colors.muted_foreground)
                .child(scalar_type_label(&variable.ty())),
        )
        .child(div().w_0().min_w_0().flex_1().child(name_input))
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_sm()
                .text_color(render.colors.muted_foreground)
                .child(t!("args.binding_count", count = binding_count).to_string()),
        )
        .child(move_button(
            -1,
            "up",
            IconName::ChevronUp,
            t!("common.move_up").to_string(),
            index == 0,
        ))
        .child(move_button(
            1,
            "down",
            IconName::ChevronDown,
            t!("common.move_down").to_string(),
            index + 1 == render.variables.len(),
        ))
        .child(
            Button::new(SharedString::from(format!(
                "remove-scene-variable-{}",
                variable.id()
            )))
            .small()
            .compact()
            .flex_none()
            .ghost()
            .icon(IconName::Delete)
            .tooltip(t!("args.remove").to_string())
            .on_click(move |_, _, cx| {
                SceneSettings::update_in_scope(&remove_settings, scope, cx, |settings, cx| {
                    let result = settings.editor.try_update_if_changed(cx, |editor| {
                        editor.remove_scene_variable(&remove_id).map(|()| true)
                    });
                    if let Err(error) = result {
                        settings.notifications.update(cx, |notifications, cx| {
                            notifications
                                .push(format!("{}: {error}", t!("args.remove_failed")), cx);
                        });
                    }
                });
            }),
        )
}

fn scene_argument_setting_row(
    label: String,
    input: &Entity<InputState>,
    scope: SceneScope,
    argument_id: &str,
    setting: NumericSetting,
    settings: &Entity<SceneSettings>,
) -> gpui::AnyElement {
    let argument_id = argument_id.to_owned();
    scene_value_row(
        label,
        crate::ui::components::input::number::number_input_drag(
            settings,
            input,
            NumberInput::new(input).small().w_full(),
            false,
            move |this, start_x, cx| {
                if this.is_current(scope, cx) {
                    this.prepare_scene_argument_value_drag(&argument_id, setting, start_x, cx);
                }
            },
            Some(crate::ui::components::input::number::number_drag_hint()),
        ),
    )
    .into_any_element()
}

fn scene_value_row(label: String, input: impl IntoElement) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .child(property_label_column(label))
        .child(div().w_0().min_w_0().flex_1().flex().child(input))
}
