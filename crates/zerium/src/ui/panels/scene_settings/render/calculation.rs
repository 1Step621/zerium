use zerium_core::project::{SceneCalculation, SceneVariable};

use crate::ui::{
    components::input::choice::choice_menu,
    panels::{
        property_input::numeric_text,
        scene_settings::{render::SceneSettingsRenderCtx, *},
    },
};

impl SceneSettings {
    pub(super) fn calculation_details(
        &self,
        variable: &SceneVariable,
        calculation: &SceneCalculation,
        render: &SceneSettingsRenderCtx<'_>,
    ) -> Div {
        let scope = render.scope;
        let sources = render
            .variables
            .iter()
            .filter(|source| source.id() != variable.id())
            .map(|source| (source.id().to_owned(), source.label().to_owned()))
            .collect::<Vec<_>>();
        let mut details = div().w_full().min_w_0().flex().flex_col().gap_2();
        for input in &calculation.inputs {
            let input_name = input.name.clone();
            let remove_name = input.name.clone();
            let name_input = self.text_view(
                ControlId::CalculationInputName {
                    variable_id: variable.id().to_owned(),
                    input_name: input.name.clone(),
                },
                &render.settings,
            );
            let settings = render.settings.clone();
            let id = variable.id().to_owned();
            let label = sources
                .iter()
                .find(|(id, _)| id == &input.variable_id)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| t!("calc.missing_input").to_string());
            let remove_settings = render.settings.clone();
            let remove_id = variable.id().to_owned();
            details = details.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w_0().flex_1().min_w_0().child(name_input))
                    .child(choice_menu(
                        Button::new(SharedString::from(format!(
                            "calculation-source-{}-{input_name}",
                            variable.id()
                        )))
                        .label(label),
                        Some(input.variable_id.clone()),
                        sources.iter().cloned(),
                        move |source_id, _, cx| {
                            Self::update_in_scope(&settings, scope, cx, |settings, cx| {
                                settings.edit_calculation_inputs(
                                    &id,
                                    |inputs| {
                                        if let Some(input) =
                                            inputs.iter_mut().find(|input| input.name == input_name)
                                        {
                                            input.variable_id = source_id.clone();
                                        }
                                    },
                                    cx,
                                );
                            });
                        },
                    ))
                    .child(
                        Button::new(SharedString::from(format!(
                            "calculation-remove-input-{}-{remove_name}",
                            variable.id()
                        )))
                        .small()
                        .compact()
                        .ghost()
                        .icon(IconName::Delete)
                        .tooltip(t!("calc.remove_input").to_string())
                        .on_click(move |_, _, cx| {
                            Self::update_in_scope(&remove_settings, scope, cx, |settings, cx| {
                                settings.edit_calculation_inputs(
                                    &remove_id,
                                    |inputs| inputs.retain(|input| input.name != remove_name),
                                    cx,
                                );
                            });
                        }),
                    ),
            );
        }
        let settings = render.settings.clone();
        let id = variable.id().to_owned();
        details = details.child(
            Button::new(SharedString::from(format!(
                "calculation-add-input-{}",
                variable.id()
            )))
            .small()
            .compact()
            .label(t!("calc.add_input").to_string())
            .dropdown_caret(true)
            .disabled(sources.is_empty())
            .popup_menu(move |menu, _, _| {
                sources.iter().fold(menu, |menu, (source_id, label)| {
                    let settings = settings.clone();
                    let id = id.clone();
                    let source_id = source_id.clone();
                    menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, _, cx| {
                        Self::update_in_scope(&settings, scope, cx, |settings, cx| {
                            settings.add_calculation_input(&id, &source_id, cx);
                        });
                    }))
                })
            }),
        );
        let code = self.text_input_view(
            ControlId::CalculationScript(variable.id().to_owned()),
            &render.settings,
            |input| {
                Input::new(input)
                    .small()
                    .w_full()
                    .min_h(px(96.))
                    .into_any_element()
            },
        );
        details = details.child(code);
        if let Some(result) = render.evaluation.get(variable.id()) {
            let (text, color) = match result {
                Ok(value) => {
                    let text = match value {
                        ScalarValue::String(text) => text.clone(),
                        ScalarValue::Bool(value) => value.to_string(),
                        ScalarValue::Color(value) => format!(
                            "rgba({}, {}, {}, {})",
                            value[0], value[1], value[2], value[3]
                        ),
                        value => numeric_text(value).unwrap_or_default(),
                    };
                    (
                        t!("calc.result", value = text).to_string(),
                        render.colors.muted_foreground,
                    )
                }
                Err(error) => (error.to_string(), render.colors.danger),
            };
            details = details.child(
                div()
                    .text_sm()
                    .whitespace_normal()
                    .text_color(color)
                    .child(text),
            );
        }
        details
    }
}
