//! Text input ownership, configuration, and model synchronization.
use ::ui::input::{InputEvent, InputState};
use gpui::{AnyElement, App, AppContext as _, Context, ElementId, Entity, Subscription, Window};

use crate::ui::components::input::input_view;

pub(crate) fn set_input_text(
    input: &Entity<InputState>,
    text: String,
    window: &mut Window,
    cx: &mut App,
) {
    input.update(cx, |input, cx| input.set_value_silent(text, window, cx));
}

#[derive(Default)]
pub(crate) struct TextOptions {
    pub(crate) multiline: Option<(usize, usize)>,
    pub(crate) placeholder: String,
}

/// One text field, its subscriptions, and its last synchronized model value.
pub(crate) struct TextInput {
    pub(crate) input: Entity<InputState>,
    model: String,
    _subscriptions: Vec<Subscription>,
}

impl TextInput {
    pub(crate) fn view<T: 'static>(
        id: impl Into<ElementId>,
        owner: &Entity<T>,
        value: String,
        options: TextOptions,
        edit: impl Fn(&mut T, &Entity<InputState>, &InputEvent, &mut Window, &mut Context<T>) + 'static,
        draw: impl FnOnce(&Entity<InputState>) -> AnyElement + 'static,
    ) -> AnyElement {
        Self::view_with_subscriptions(
            id,
            owner,
            value,
            options,
            |input, window, cx| vec![cx.subscribe_in(input, window, edit)],
            draw,
        )
    }

    pub(crate) fn view_with_subscriptions<T: 'static>(
        id: impl Into<ElementId>,
        owner: &Entity<T>,
        value: String,
        options: TextOptions,
        subscribe: impl FnOnce(&Entity<InputState>, &mut Window, &mut Context<T>) -> Vec<Subscription>
        + 'static,
        draw: impl FnOnce(&Entity<InputState>) -> AnyElement + 'static,
    ) -> AnyElement {
        let owner = owner.clone();
        let initial = value.clone();
        input_view(
            id,
            move |window, cx| {
                owner.update(cx, |_, cx| {
                    Self::new(initial, options, subscribe, window, cx)
                })
            },
            move |state, window, cx| {
                state.sync(value, window, cx);
                draw(&state.input)
            },
        )
    }

    pub(crate) fn new<T: 'static>(
        value: String,
        options: TextOptions,
        subscribe: impl FnOnce(&Entity<InputState>, &mut Window, &mut Context<T>) -> Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let input = cx.new(|cx| {
            let input = InputState::new(window, cx);
            let input = if let Some((min, max)) = options.multiline {
                input.auto_grow(min, max)
            } else {
                input
            };
            input
                .placeholder(options.placeholder.clone())
                .default_value(value.clone())
        });
        let subscriptions = subscribe(&input, window, cx);
        Self {
            input,
            model: value,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn sync(&mut self, value: String, window: &mut Window, cx: &mut App) {
        // Unrelated updates preserve unfinished text. Model changes, including
        // Undo, replace it with the actual value.
        if self.model != value {
            // Replacing an echoed keystroke would move the caret.
            if self.input.read(cx).value().as_ref() != value {
                set_input_text(&self.input, value.clone(), window, cx);
            }
            self.model = value;
        }
    }
}
