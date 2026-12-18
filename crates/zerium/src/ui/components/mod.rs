//! Reusable UI controls independent of Zerium models and application services.
pub(crate) mod animation;
pub(crate) mod form;
pub(crate) mod input;
pub(crate) mod operation_hints;
pub(crate) mod pane;
pub(crate) mod search_picker;
pub(crate) mod selection;

/// End a press even if the pointer has left the panel or a child handles mouse-up.
pub(crate) trait MouseReleaseExt: gpui::InteractiveElement {
    fn on_left_release<T: 'static>(
        self,
        cx: &gpui::Context<T>,
        finish: fn(&mut T, &mut gpui::Context<T>),
    ) -> Self {
        self.capture_any_mouse_up(cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
            if event.button == gpui::MouseButton::Left {
                finish(this, cx);
            }
        }))
        .on_mouse_up_out(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| finish(this, cx)),
        )
    }
}

impl<E: gpui::InteractiveElement> MouseReleaseExt for E {}
