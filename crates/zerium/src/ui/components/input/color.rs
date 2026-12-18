//! Color picker state and RGBA conversion.
use ::ui::color_picker::{ColorPickerEvent, ColorPickerState};
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, Hsla, Subscription, Window,
};

use crate::ui::components::input::input_view;

/// One color picker and the subscription that connects it to its editor.
pub(crate) struct ColorInput {
    pub(crate) picker: Entity<ColorPickerState>,
    _subscription: Subscription,
}

impl ColorInput {
    pub(crate) fn view<T: 'static>(
        id: impl Into<ElementId>,
        owner: &Entity<T>,
        value: Hsla,
        edit: impl Fn(&mut T, &ColorPickerEvent, &mut Window, &mut Context<T>) + 'static,
        draw: impl FnOnce(&Entity<ColorPickerState>) -> AnyElement + 'static,
    ) -> AnyElement {
        let owner = owner.clone();
        input_view(
            id,
            move |window, cx| {
                owner.update(cx, |_, cx| {
                    Self::new(
                        value,
                        |picker, window, cx| {
                            cx.subscribe_in(picker, window, move |this, _, event, window, cx| {
                                edit(this, event, window, cx)
                            })
                        },
                        window,
                        cx,
                    )
                })
            },
            move |state, window, cx| {
                state.sync(value, window, cx);
                draw(&state.picker)
            },
        )
    }

    fn new<T: 'static>(
        value: Hsla,
        subscribe: impl FnOnce(&Entity<ColorPickerState>, &mut Window, &mut Context<T>) -> Subscription,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(value));
        let subscription = subscribe(&picker, window, cx);
        Self {
            picker,
            _subscription: subscription,
        }
    }

    fn sync(&self, value: Hsla, window: &mut Window, cx: &mut App) {
        if self.picker.read(cx).value() != Some(value) {
            self.picker
                .update(cx, |picker, cx| picker.set_value(value, window, cx));
        }
    }
}

pub(crate) fn color_to_hsla(color: [f32; 4]) -> Hsla {
    gpui::Rgba {
        r: color[0],
        g: color[1],
        b: color[2],
        a: color[3],
    }
    .into()
}

/// Extract an RGBA value from a color-picker change event.
pub(crate) fn color_input_value(event: &::ui::color_picker::ColorPickerEvent) -> Option<[f32; 4]> {
    let ::ui::color_picker::ColorPickerEvent::Change(Some(color)) = event else {
        return None;
    };
    let color = gpui::Rgba::from(*color);
    Some([color.r, color.g, color.b, color.a])
}
