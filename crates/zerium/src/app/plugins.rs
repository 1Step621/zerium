//! The application's embedded plugin provider.

use std::sync::{Arc, LazyLock};

use rust_embed::RustEmbed;
use zerium_core::plugin::{PluginError, PluginRegistry};
use zerium_shader::PluginLibrary;

#[derive(RustEmbed)]
#[folder = "../../plugins/"]
struct BundledPluginAssets;

static BUNDLED_PLUGINS: LazyLock<PluginLibrary> = LazyLock::new(|| {
    load_bundled_plugins()
        .expect("bundled plugin manifests and referenced assets must be resolvable")
});

/// Returns the immutable plugin catalog shipped with this application.
pub(crate) fn plugins() -> Arc<PluginRegistry> {
    BUNDLED_PLUGINS.registry()
}

pub(crate) fn library() -> &'static PluginLibrary {
    &BUNDLED_PLUGINS
}

pub(crate) fn validate_icons(plugins: &PluginRegistry) -> Result<(), PluginError> {
    let entries = plugins
        .items()
        .map(|(plugin, item)| (plugin, "item", item.id(), item.icon()))
        .chain(
            plugins
                .effects()
                .map(|(plugin, effect)| (plugin, "effect", effect.id(), effect.icon())),
        );
    for (plugin, kind, id, icon) in entries {
        if !crate::ui::icon_exists(icon) {
            return Err(PluginError::InvalidDefinition(format!(
                "plugin '{plugin}' {kind} '{id}' references unknown icon '{icon}'"
            )));
        }
    }
    Ok(())
}

fn load_bundled_plugins() -> Result<PluginLibrary, PluginError> {
    let library = PluginLibrary::from_embedded(BundledPluginAssets::iter(), bundled_text)?;
    validate_icons(&library.registry())?;
    Ok(library)
}

fn bundled_text(path: &str) -> Result<String, PluginError> {
    let file = BundledPluginAssets::get(path).ok_or_else(|| {
        PluginError::MissingAsset(format!("bundled plugin asset '{path}' was not found"))
    })?;
    String::from_utf8(file.data.into_owned()).map_err(|error| {
        PluginError::MissingAsset(format!(
            "bundled plugin asset '{path}' is not UTF-8: {error}"
        ))
    })
}
