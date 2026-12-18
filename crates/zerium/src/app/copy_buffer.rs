use gpui::{App, Global};

/// Each copied type has its own application-wide slot. Copying a curve leaves
/// the timing and effect selections available for their respective menus.
struct CopyBuffer<T>(T);

impl<T: 'static> Global for CopyBuffer<T> {}

pub(crate) fn store<T: 'static>(cx: &mut App, value: T) {
    cx.set_global(CopyBuffer(value));
}

pub(crate) fn load<T: Clone + 'static>(cx: &App) -> Option<T> {
    cx.try_global::<CopyBuffer<T>>()
        .map(|buffer| buffer.0.clone())
}
