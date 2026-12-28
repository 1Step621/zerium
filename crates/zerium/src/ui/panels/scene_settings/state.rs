use crate::{
    app::project::TimelineEditorEntityExt as _,
    ui::{
        components::input::{
            TextInput, TextOptions,
            color::{ColorInput, color_input_value, color_to_hsla},
            input_view, set_input_text,
        },
        panels::scene_settings::*,
    },
};

impl SceneSettings {
    fn text_value(&self, key: &ControlId, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        let scene = editor.active_scene();
        Some(match key {
            ControlId::Name => scene.name().to_owned(),
            ControlId::VariableName(variable_id) => scene.variable(variable_id)?.label().to_owned(),
            ControlId::ArgumentDefault(argument_id) => {
                let default = scene.argument(argument_id)?.scalar().default_value();
                let (ScalarValue::String(value) | ScalarValue::Path(value)) = default else {
                    return None;
                };
                value
            }
            ControlId::ArgumentSetting {
                argument_id,
                setting,
            } => {
                let argument = scene.argument(argument_id)?;
                let number = NumericInput::try_from(&argument.scalar().ty()).ok()?;
                NumericSettingDraft::for_argument(argument)?.formatted(&number, *setting)
            }
            ControlId::CalculationScript(variable_id) => scene
                .variable(variable_id)?
                .calculation()?
                .script
                .source()
                .to_owned(),
            ControlId::CalculationInputName {
                variable_id,
                input_name,
            } => scene
                .variable(variable_id)?
                .calculation()?
                .inputs
                .iter()
                .find(|input| input.name == *input_name)?
                .name
                .clone(),
        })
    }

    pub(super) fn text_view(&self, key: ControlId, owner: &Entity<Self>) -> gpui::AnyElement {
        self.text_input_view(key, owner, |input| {
            Input::new(input).small().w_full().into_any_element()
        })
    }

    pub(super) fn text_input_view(
        &self,
        key: ControlId,
        owner: &Entity<Self>,
        draw: impl FnOnce(&Entity<InputState>) -> gpui::AnyElement + 'static,
    ) -> gpui::AnyElement {
        // Values are supplied when rendering, after the parent entity's update has ended.
        let owner = owner.clone();
        let create_owner = owner.clone();
        let create_key = key.clone();
        let scope = self.scope;
        let id = SharedString::from(format!("scene-input-{scope:?}-{key:?}"));
        input_view(
            id,
            move |window, cx| {
                create_owner.update(cx, |this, cx| {
                    let value = this.text_value(&create_key, cx).unwrap_or_default();
                    Self::create_text_input(scope, create_key, value, window, cx)
                })
            },
            move |state, window, cx| {
                Self::update_in_scope(&owner, scope, cx, |this, cx| {
                    if let Some(value) = this.text_value(&key, cx) {
                        state.sync(value, window, cx);
                    }
                    if let ControlId::ArgumentSetting { .. } = &key {
                        this.numeric_inputs.insert(key, state.input.downgrade());
                    }
                });
                draw(&state.input)
            },
        )
    }

    pub(super) fn color_view(
        &self,
        argument_id: String,
        value: [f32; 4],
        owner: &Entity<Self>,
    ) -> gpui::AnyElement {
        let scope = self.scope;
        let key = SharedString::from(format!("scene-color-{scope:?}-{argument_id}"));
        ColorInput::view(
            key,
            owner,
            color_to_hsla(value),
            move |this, event, _, cx| {
                if !this.is_current(scope, cx) {
                    return;
                }
                let Some(value) = color_input_value(event).map(ScalarValue::Color) else {
                    return;
                };
                this.editor.update_if_changed(cx, |editor| {
                    editor.update_scene_argument_default(&argument_id, value) == Ok(true)
                });
            },
            |picker| crate::ui::panels::preview::color_input(picker).into_any_element(),
        )
    }

    pub(super) fn handle_text_event(
        &mut self,
        key: &ControlId,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let commit = matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. });
        let apply = if matches!(key, ControlId::CalculationInputName { .. }) {
            commit
        } else {
            matches!(event, InputEvent::Change)
        };
        if apply {
            self.apply_text_input(key, input, window, cx);
        }
        if commit {
            if let Some(value) = self.text_value(key, cx) {
                set_input_text(input, value, window, cx);
            }
            if self.number_drag.is_none() {
                self.editor
                    .update(cx, |editor, _| editor.finish_history_group());
            }
        }
    }

    fn create_text_input(
        scope: SceneScope,
        key: ControlId,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TextInput {
        let placeholder = match &key {
            ControlId::ArgumentSetting { setting, .. } => setting.placeholder(),
            _ => String::new(),
        };
        let options = TextOptions {
            multiline: if matches!(key, ControlId::CalculationScript(_)) {
                Some((3, 12))
            } else {
                None
            },
            placeholder,
        };
        TextInput::new(
            value,
            options,
            |input, window, cx| {
                let edited_key = key.clone();
                let mut subscriptions =
                    vec![
                        cx.subscribe_in(input, window, move |this, input, event, window, cx| {
                            if this.is_current(scope, cx) {
                                this.handle_text_event(&edited_key, input, event, window, cx);
                            }
                        }),
                    ];
                if let ControlId::ArgumentSetting {
                    argument_id,
                    setting,
                } = &key
                {
                    let (argument_id, setting) = (argument_id.clone(), *setting);
                    subscriptions.push(cx.subscribe_in(
                        input,
                        window,
                        move |this, _, event: &NumberInputEvent, window, cx| {
                            if this.is_current(scope, cx) {
                                this.step_scene_argument_setting(
                                    &argument_id,
                                    setting,
                                    event,
                                    window,
                                    cx,
                                );
                            }
                        },
                    ));
                }
                subscriptions
            },
            window,
            cx,
        )
    }
}
