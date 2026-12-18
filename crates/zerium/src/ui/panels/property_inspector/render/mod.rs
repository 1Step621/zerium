use gpui::ElementId;

use crate::ui::components::MouseReleaseExt as _;
use crate::ui::{
    components::input::choice::choice_menu,
    panels::property_inspector::effects::effect_search_picker,
};
pub(crate) mod animation;
pub(crate) mod binding;
use rust_i18n::t;
use zerium_core::project::BlendMode;

use crate::ui::{
    components::pane::{settings_section, settings_section_header},
    panels::property_inspector::{
        control::{ControlResolution, PropertyControl},
        rows::{RenderCtx, property_rows},
        *,
    },
};

impl Render for PropertyInspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let item = self
            .inspector_item_id(cx)
            .and_then(|id| self.editor.read(cx).item(id));

        div()
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_drag_move(cx.listener(Self::move_number_drag))
            .on_left_release(cx, Self::finish_number_drag)
            .bg(colors.background)
            .text_color(colors.foreground)
            .when_some(item, |this, item| this.child(self.item_element(item, cx)))
            .when_some(self.effect_picker.clone(), |this, picker| {
                this.child(
                    div()
                        .absolute()
                        .top(px(32.))
                        .right(px(8.))
                        .bg(colors.popover)
                        .border_1()
                        .border_color(colors.border)
                        .rounded_md()
                        .shadow_md()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.effect_picker = None;
                            cx.notify();
                        }))
                        .child(picker),
                )
            })
    }
}

impl PropertyInspector {
    fn render_context<'a>(&'a self, item: &TimelineItem, cx: &Context<Self>) -> RenderCtx<'a> {
        RenderCtx {
            colors: cx.theme().colors,
            editor: &self.editor,
            inspector_selection: &self.inspector_selection,
            animation_address: self
                .animation_selection
                .read(cx)
                .address()
                .filter(|address| address.item_id() == item.id())
                .cloned(),
            inspector: cx.entity(),
            edit_context: self.editor.read(cx).edit_context(),
            input_generation: self.input_generation,
            property_layout_revision: self.editor.read(cx).property_layout_revision(),
            selecting_file: self.file_selection.read(cx).is_selecting(),
            file_selection: self.file_selection.clone(),
            item_id: item.id(),
        }
    }

    fn item_element(&self, item: &TimelineItem, cx: &Context<Self>) -> gpui::AnyElement {
        let selector = self.target_selector(cx);
        let render = self.render_context(item, cx);
        let collapsed = self
            .collapsed_sections
            .contains(&PropertySection::Item(item.id()));
        let defaults_inspector = render.inspector.clone();
        let header = item_header(item, collapsed, &render, selector)
            .id("item-properties-header")
            .when(item.schema().is_some(), |header| {
                header.context_menu(move |menu, _, cx| {
                    defaults_inspector.update(cx, |this, cx| this.defaults_menu(menu, None, cx))
                })
            });
        let has_visual = self.can_add_effect(cx);
        let controls = ControlResolution::new(self.editor.read(cx), item);
        let effect_controls: Vec<_> = item
            .effects()
            .iter()
            .map(|effect| {
                let collapsed = self
                    .collapsed_sections
                    .contains(&PropertySection::Effect(item.id(), effect.id()));
                let controls = if collapsed {
                    Vec::new()
                } else {
                    controls.property_controls(Some(effect.id()))
                };
                effect_element(effect, &controls, collapsed, &render, cx)
            })
            .collect();
        let effects = (!effect_controls.is_empty() || has_visual).then(|| {
            div()
                .id("effect-stack")
                .relative()
                .w_full()
                .min_w_0()
                .flex_none()
                .flex()
                .flex_col()
                .gap_4()
                .when(effect_controls.is_empty(), |this| {
                    let inspector = render.inspector.clone();
                    this.context_menu(move |menu, _, cx| {
                        inspector.update(cx, |this, cx| this.effect_menu(menu, None, cx))
                    })
                })
                .children(effect_controls)
                .when(has_visual, |this| {
                    this.child(add_effect_picker(
                        self.editor.clone(),
                        render.inspector.clone(),
                    ))
                })
        });
        let item_selection = render.inspector_selection.clone();
        let item_editor = render.editor.clone();
        let item_section = settings_section(render.colors)
            .capture_any_mouse_down(move |event, _, cx| {
                if event.button == MouseButton::Left {
                    item_selection.update(cx, |selection, cx| {
                        selection.set_effect(&item_editor, None, cx)
                    });
                }
            })
            .child(header)
            .when(!collapsed, |this| {
                let controls = controls.property_controls(None);
                this.child(property_rows(&controls, &render).p_3().gap_y_3())
            });
        div()
            .id("property-inspector-scroll")
            .track_scroll(&self.scroll_handle)
            .size_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .gap_4()
            .p_3()
            .child(item_section)
            .when_some(effects, |this, effects| this.child(effects))
            .into_any_element()
    }
}

fn item_header(
    item: &TimelineItem,
    collapsed: bool,
    render: &RenderCtx<'_>,
    selector: gpui::AnyElement,
) -> Div {
    let editor = render.editor.clone();
    let blend_editor = render.editor.clone();
    let item_id = item.id();
    let blend_mode = item.blend_mode();
    let item_hidden = item.is_hidden();
    settings_section_header(render.colors)
        .flex()
        .items_center()
        .gap_1()
        .py_1()
        .when(collapsed, |this| this.rounded_b_md().border_b_0())
        .child(section_toggle(
            PropertySection::Item(item_id),
            collapsed,
            &render.inspector,
        ))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .overflow_hidden()
                .child(selector),
        )
        .child(choice_menu(
            Button::new("selected-item-blend-mode")
                .ghost()
                .label(t!(format!("blend_mode.{}", blend_mode.id())).to_string())
                .tooltip(t!("inspector.blend_mode").to_string()),
            Some(blend_mode),
            BlendMode::ALL
                .into_iter()
                .map(|mode| (mode, t!(format!("blend_mode.{}", mode.id())).to_string())),
            move |mode, _, cx| {
                blend_editor
                    .update_if_changed(cx, |editor| editor.set_item_blend_mode(item_id, *mode));
            },
        ))
        .child(
            Button::new("toggle-selected-item-visibility")
                .small()
                .compact()
                .ghost()
                .icon(if item_hidden {
                    IconName::EyeOff
                } else {
                    IconName::Eye
                })
                .tooltip(if item_hidden {
                    t!("inspector.show_item").to_string()
                } else {
                    t!("inspector.hide_item").to_string()
                })
                .on_click(move |_, _, cx| {
                    editor.update_if_changed(cx, |editor| editor.toggle_item_visibility(item_id));
                }),
        )
}

fn effect_header(
    effect: &zerium_core::project::EffectInstance,
    collapsed: bool,
    can_move_up: bool,
    can_move_down: bool,
    focused: bool,
    render: &RenderCtx<'_>,
) -> Div {
    let effect_id = effect.id();
    let item_id = render.item_id;
    let hidden = effect.is_hidden();
    let label = effect.schema().label().to_owned();
    let title_selection = render.inspector_selection.clone();
    let title_editor = render.editor.clone();
    let visibility_editor = render.editor.clone();
    let move_up_editor = render.editor.clone();
    let move_down_editor = render.editor.clone();
    let remove_editor = render.editor.clone();

    settings_section_header(render.colors)
        .flex()
        .items_center()
        .justify_between()
        .py_1()
        .when(collapsed, |this| this.rounded_b_md().border_b_0())
        .child(
            div()
                .id(SharedString::from(format!(
                    "effect-editor-title-{}",
                    effect_id.get()
                )))
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap_1()
                .text_sm()
                .text_color(if focused {
                    render.colors.accent_foreground
                } else if hidden {
                    render.colors.muted_foreground
                } else {
                    render.colors.foreground
                })
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    title_selection.update(cx, |selection, cx| {
                        selection.set_effect(&title_editor, Some((item_id, effect_id)), cx)
                    });
                })
                .child(section_toggle(
                    PropertySection::Effect(item_id, effect_id),
                    collapsed,
                    &render.inspector,
                ))
                .child(div().min_w_0().truncate().child(label)),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    Button::new(SharedString::from(format!(
                        "toggle-effect-visibility-{}",
                        effect_id.get()
                    )))
                    .small()
                    .compact()
                    .ghost()
                    .icon(if hidden {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    })
                    .tooltip(if hidden {
                        t!("inspector.enable_effect")
                    } else {
                        t!("inspector.disable_effect")
                    })
                    .on_click(move |_, _, cx| {
                        visibility_editor.update_if_changed(cx, |editor| {
                            editor.toggle_effect_visibility(item_id, effect_id)
                        });
                    }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "move-effect-up-{}",
                        effect_id.get()
                    )))
                    .small()
                    .compact()
                    .ghost()
                    .icon(IconName::ChevronUp)
                    .tooltip(t!("common.move_up").to_string())
                    .disabled(!can_move_up)
                    .on_click(move |_, _, cx| {
                        move_up_editor.update_if_changed(cx, |editor| {
                            editor.move_effect(item_id, effect_id, -1)
                        });
                    }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "move-effect-down-{}",
                        effect_id.get()
                    )))
                    .small()
                    .compact()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .tooltip(t!("common.move_down").to_string())
                    .disabled(!can_move_down)
                    .on_click(move |_, _, cx| {
                        move_down_editor.update_if_changed(cx, |editor| {
                            editor.move_effect(item_id, effect_id, 1)
                        });
                    }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "remove-effect-{}",
                        effect_id.get()
                    )))
                    .small()
                    .compact()
                    .ghost()
                    .icon(IconName::Delete)
                    .tooltip(t!("common.delete").to_string())
                    .on_click(move |_, _, cx| {
                        remove_editor.update_if_changed(cx, |editor| {
                            editor.remove_item_effect(item_id, effect_id)
                        });
                    }),
                ),
        )
}

fn add_effect_picker(
    editor: Entity<TimelineEditor>,
    inspector: Entity<PropertyInspector>,
) -> gpui::AnyElement {
    Popover::new("add-effect-picker")
        .trigger(
            Button::new("add-effect")
                .small()
                .label(t!("inspector.add_effect").to_string())
                .dropdown_caret(true),
        )
        .content(move |window, cx| effect_search_picker(&editor, inspector.clone(), window, cx))
        .into_any_element()
}

fn effect_element(
    effect: &zerium_core::project::EffectInstance,
    controls: &[PropertyControl],
    collapsed: bool,
    render: &RenderCtx<'_>,
    cx: &Context<PropertyInspector>,
) -> gpui::AnyElement {
    let effect_id = effect.id();
    let item_id = render.item_id;
    let focused = render
        .inspector_selection
        .read(cx)
        .effect(render.editor.read(cx))
        == Some((item_id, effect_id));
    let effect_selection = render.inspector_selection.clone();
    let effect_editor = render.editor.clone();
    let (can_move_up, can_move_down) = {
        let editor = render.editor.read(cx);
        (
            editor.can_move_effect(render.item_id, effect_id, -1),
            editor.can_move_effect(render.item_id, effect_id, 1),
        )
    };
    let inspector = render.inspector.clone();
    let header = effect_header(
        effect,
        collapsed,
        can_move_up,
        can_move_down,
        focused,
        render,
    )
    .id(SharedString::from(format!(
        "effect-header-{}",
        effect_id.get()
    )))
    .context_menu(move |menu, _, cx| {
        inspector.update(cx, |this, cx| this.effect_menu(menu, Some(effect_id), cx))
    });

    settings_section(render.colors)
        .id(SharedString::from(format!(
            "effect-card-{}",
            effect_id.get()
        )))
        .relative()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            effect_selection.update(cx, |selection, cx| {
                selection.set_effect(&effect_editor, Some((item_id, effect_id)), cx)
            });
        })
        .child(header)
        .when(!collapsed, |this| {
            this.child(property_rows(controls, render).p_3().gap_y_2())
        })
        .into_any_element()
}

fn section_toggle(
    section: PropertySection,
    collapsed: bool,
    inspector: &Entity<PropertyInspector>,
) -> Button {
    let id = match section {
        PropertySection::Item(item_id) => {
            (ElementId::from(item_id.get()), "toggle-item-properties")
        }
        PropertySection::Effect(_, effect_id) => {
            (ElementId::from(effect_id.get()), "toggle-effect-properties")
        }
    };
    let inspector = inspector.clone();
    Button::new(id)
        .small()
        .compact()
        .ghost()
        .flex_none()
        .icon(if collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        })
        .tooltip(if collapsed {
            t!("inspector.expand_properties").to_string()
        } else {
            t!("inspector.collapse_properties").to_string()
        })
        .on_click(move |_, window, cx| {
            inspector.update(cx, |this, cx| this.toggle_section(section, window, cx));
            cx.stop_propagation();
        })
}
