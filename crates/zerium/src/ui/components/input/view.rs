//! Input state lives only while its element is rendered in consecutive frames.
use gpui::{AnyElement, App, ElementId, IntoElement, RenderOnce, Window};

pub(crate) fn input_view<S: 'static>(
    id: impl Into<ElementId>,
    create: impl FnOnce(&mut Window, &mut App) -> S + 'static,
    render: impl FnOnce(&mut S, &mut Window, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    InputView {
        id: id.into(),
        create: Box::new(create),
        render: Box::new(render),
    }
    .into_any_element()
}

type Create<S> = Box<dyn FnOnce(&mut Window, &mut App) -> S>;
type Draw<S> = Box<dyn FnOnce(&mut S, &mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
struct InputView<S: 'static> {
    id: ElementId,
    create: Create<S>,
    render: Draw<S>,
}

impl<S: 'static> RenderOnce for InputView<S> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |window, cx| (self.create)(window, cx));
        state.update(cx, |state, cx| (self.render)(state, window, cx))
    }
}
