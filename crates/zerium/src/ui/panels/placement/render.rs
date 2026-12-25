//! Shared presentation for the audio and text placement panels.
use ::ui::{
    ActiveTheme as _, Disableable as _, IconName, Kbd, Sizable as _, ThemeColor,
    button::{Button, ButtonVariants as _},
};
use gpui::{Div, ElementId, Render, SharedString, div, px};
use rust_i18n::t;

use super::*;
use crate::{app::actions::StampPlacement, ui::components::input::choice::choice_menu};

fn placement_row(selected: bool, active: bool, colors: ThemeColor) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .p_1()
        .border_l_2()
        .border_color(gpui::transparent_black())
        .when(selected, |view| view.bg(colors.primary.opacity(0.04)))
        .when(active, |view| {
            view.border_color(colors.primary)
                .bg(colors.primary.opacity(0.08))
        })
}

fn row_selector(id: impl Into<ElementId>, index: usize, selected: bool) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .w(px(24.))
        .label((index + 1).to_string())
        .when(selected, |button| button.primary())
        .tooltip(t!("placement.select_row").to_string())
}

fn timing_done(colors: ThemeColor) -> Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(colors.muted_foreground)
        .child(t!("placement.timing_done").to_string())
}

fn stamp_marker(label: SharedString, window: &Window, cx: &App) -> Div {
    let color = cx.theme().colors.primary;
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(div().w(px(32.)).h(px(1.)).bg(color))
        .child(
            Button::new("placement-stamp")
                .small()
                .compact()
                .ghost()
                .child(div().text_color(color).child(label))
                .when_some(
                    Kbd::binding_for_action(
                        &StampPlacement,
                        Some("ZeriumWorkspace PlacementTiming"),
                        window,
                    ),
                    |button, shortcut| button.child(shortcut.appearance(false)),
                )
                .on_click(|_, window, cx| window.dispatch_action(Box::new(StampPlacement), cx)),
        )
        .child(div().flex_1().h(px(1.)).bg(color))
}

impl Render for PlacementPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows(cx);
        let stamp = self.current_stamp(&rows);
        let colors = cx.theme().colors;
        div()
            .id("placement")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .text_sm()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .when(rows.is_empty(), |view| view.child(self.import_controls(cx)))
            .when(!rows.is_empty(), |view| {
                view.child(
                    div()
                        .id("placement-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(rows.iter().enumerate().map(|(index, row)| {
                            let id = row.address.item_id();
                            let starting = stamp == Some((index, Stamp::Start));
                            let ending = stamp == Some((index, Stamp::End));
                            div()
                                .id((ElementId::from(id.get()), "placement-row"))
                                .flex()
                                .flex_col()
                                .when(starting, |view| {
                                    let label = match row.value {
                                        RowValue::Audio(_) => t!("audio_placement.stamp_start"),
                                        RowValue::Text { .. } => t!("text_placement.stamp_start"),
                                    };
                                    view.child(stamp_marker(label.to_string().into(), window, cx))
                                })
                                .child(
                                    placement_row(row.selected, starting || ending, colors)
                                        .child(
                                            row_selector(
                                                (ElementId::from(id.get()), "placement-select"),
                                                index,
                                                row.selected,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.select_row(id, cx)
                                                }),
                                            ),
                                        )
                                        .child(self.row_content(row, cx)),
                                )
                                .when(ending, |view| {
                                    view.child(stamp_marker(
                                        t!("text_placement.stamp_end").to_string().into(),
                                        window,
                                        cx,
                                    ))
                                })
                        }))
                        .when(matches!(stamp, Some((_, Stamp::Done))), |view| {
                            view.child(timing_done(colors))
                        }),
                )
                .child(
                    div().flex_none().flex().justify_end().child(
                        Button::new("placement-clear")
                            .small()
                            .ghost()
                            .label(t!("placement.clear").to_string())
                            .tooltip(t!("placement.clear_hint").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                    ),
                )
            })
            .when_some(self.error.clone(), |view, error| {
                view.child(div().text_color(colors.danger).child(error))
            })
    }
}

impl PlacementPanel {
    fn row_content(&self, row: &Row, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = row.address.item_id();
        let cell = div().flex_1().min_w_0();
        match &row.value {
            RowValue::Audio(path) => {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let path = path.display().to_string();
                cell.id((ElementId::from(id.get()), "audio-placement-name"))
                    .truncate()
                    .cursor_pointer()
                    .child(name)
                    .tooltip(move |window, cx| {
                        ::ui::tooltip::Tooltip::new(path.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select_row(id, cx)))
                    .into_any_element()
            }
            RowValue::Text { text, bound } => cell
                .child(self.text_input(row.address.clone(), text.clone(), *bound, cx))
                .into_any_element(),
        }
    }

    fn import_controls(&self, cx: &mut Context<Self>) -> Div {
        let loading = self.import_task.is_some();
        let disabled = loading || self.layer.is_none();
        let controls = div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center();
        match &self.source {
            Source::Audio => controls.child(
                Button::new("load-audio-folder")
                    .icon(IconName::Folder)
                    .label(
                        if loading {
                            t!("audio_placement.loading")
                        } else {
                            t!("audio_placement.load")
                        }
                        .to_string(),
                    )
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, window, cx| this.prompt(window, cx))),
            ),
            Source::Text { target, .. } => controls
                .flex_col()
                .gap_2()
                .child(
                    Button::new("load-text")
                        .icon(IconName::Plus)
                        .label(t!("text_placement.load").to_string())
                        .tooltip(t!("text_placement.load_hint").to_string())
                        .disabled(
                            disabled
                                || target
                                    .as_ref()
                                    .and_then(|target| target.property_id(self.editor.read(cx)))
                                    .is_none(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.prompt(window, cx))),
                )
                .child(self.target_selector(target.clone(), cx)),
        }
    }

    fn target_selector(
        &self,
        selected: Option<TextTarget>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let options = TextTarget::available(self.editor.read(cx));
        let label = options
            .iter()
            .find(|(target, _)| Some(target) == selected.as_ref())
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| t!("text_placement.choose_target").to_string());
        let disabled = options.is_empty();
        choice_menu(
            Button::new("text-placement-target")
                .ghost()
                .max_w_full()
                .min_w_0()
                .overflow_hidden()
                .child(div().min_w_0().truncate().child(label.clone()))
                .tooltip(label)
                .disabled(disabled),
            selected,
            options,
            cx.listener(|this, target: &TextTarget, _, cx| this.set_target(target.clone(), cx)),
        )
        .into_any_element()
    }
}
