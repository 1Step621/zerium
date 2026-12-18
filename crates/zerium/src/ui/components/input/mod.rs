pub(crate) mod choice;
pub(crate) mod color;
pub(crate) mod file;
pub(crate) mod font;
pub(crate) mod number;
mod text;
mod view;

pub(crate) use text::{TextInput, TextOptions, set_input_text};
pub(crate) use view::input_view;
