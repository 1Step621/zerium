use ::ui::{Icon, assets::Assets};

pub(crate) mod components;
pub(crate) mod dialogs;
pub(crate) mod panels;
pub(crate) mod theme;
pub(crate) mod workspace;

pub(crate) fn icon(id: &str) -> Icon {
    Icon::default().path(icon_path(id))
}

pub(crate) fn icon_exists(id: &str) -> bool {
    Assets::get(&icon_path(id)).is_some()
}

fn icon_path(id: &str) -> String {
    format!("icons/{id}.svg")
}
