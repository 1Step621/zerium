//! Discover plugin declarations and link each plugin to its WESL resolver.
mod source;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

use serde::de::DeserializeOwned;
use wesl::{resolver::Resolver, syntax::ModulePath};
use zerium_core::plugin::{PluginEntries, PluginError, PluginManifest, PluginRegistry};

use self::source::{Embedded, Filesystem, PluginSource, ShaderResolver};
use crate::{
    compile::module_path,
    generate::{
        self, GENERATED_DIR, GeneratedModule, MANIFEST_FINGERPRINT, contract::shader_contracts,
    },
};

const MANIFEST: &str = "plugin.json";

/// Shader sources and the corresponding core editing catalog.
pub struct PluginLibrary {
    registry: Arc<PluginRegistry>,
    resolvers: BTreeMap<String, ShaderResolver>,
}

impl PluginLibrary {
    /// Index the application's bundled assets once, including all plugin roots.
    pub fn from_embedded(
        assets: impl IntoIterator<Item = impl AsRef<str>>,
        text: impl Fn(&str) -> Result<String, PluginError>,
    ) -> Result<Self, PluginError> {
        let mut paths = BTreeSet::new();
        let mut roots = BTreeSet::new();
        for asset in assets {
            let path = asset.as_ref();
            if let Some(prefix) = path.strip_suffix(MANIFEST).filter(|p| p.ends_with('/')) {
                roots.insert(prefix.to_owned());
            }
            paths.insert(path.to_owned());
        }
        if roots.is_empty() {
            return Err(PluginError::InvalidDefinition(
                "no bundled plugins were found".into(),
            ));
        }
        Self::load(roots.into_iter().map(|prefix| Embedded {
            prefix,
            paths: &paths,
            text: &text,
        }))
    }

    pub(crate) fn from_directory(root: &Path) -> Result<Self, PluginError> {
        Self::load([Filesystem(root)])
    }

    fn load(sources: impl IntoIterator<Item = impl PluginSource>) -> Result<Self, PluginError> {
        let mut registry = PluginRegistry::default();
        let mut resolvers = BTreeMap::new();
        for source in sources {
            let (manifest, entries) = declarations(&source)?;
            let resolver = source.resolver()?;
            let modules = interfaces(&entries, resolver.as_ref())?;
            let fingerprint = source.require(&format!("{GENERATED_DIR}/{MANIFEST_FINGERPRINT}"))?;
            if fingerprint.trim() != generate::fingerprint(&modules) {
                return Err(PluginError::InvalidDefinition(format!(
                    "plugin '{}' has stale generated WESL; run `zerium plugin generate`",
                    manifest.id()
                )));
            }
            for module in modules {
                require_module(resolver.as_ref(), &module.path)?;
            }
            let id = manifest.id().to_owned();
            registry.register(manifest, entries)?;
            resolvers.insert(id, resolver);
        }
        Ok(Self {
            registry: Arc::new(registry),
            resolvers,
        })
    }

    pub fn registry(&self) -> Arc<PluginRegistry> {
        Arc::clone(&self.registry)
    }

    pub(crate) fn resolver(&self, plugin_id: &str) -> &(dyn Resolver + Send + Sync) {
        self.resolvers[plugin_id].as_ref()
    }
}

pub(crate) fn generate_interfaces(root: &Path) -> Result<Vec<GeneratedModule>, PluginError> {
    let source = Filesystem(root);
    let (_, entries) = declarations(&source)?;
    interfaces(&entries, source.resolver()?.as_ref())
}

fn declarations(
    source: &impl PluginSource,
) -> Result<(PluginManifest, PluginEntries), PluginError> {
    let manifest = decode(MANIFEST, &source.require(MANIFEST)?)?;
    let items = load_entries(source, "items", "item.json")?;
    let effects = load_entries(source, "effects", "effect.json")?;
    Ok((manifest, PluginEntries::new(items, effects)?))
}

fn load_entries<T: DeserializeOwned>(
    source: &impl PluginSource,
    folder: &str,
    filename: &str,
) -> Result<Vec<T>, PluginError> {
    let mut entries = Vec::new();
    for directory in source.directories(folder)? {
        let path = format!("{folder}/{directory}/{filename}");
        if let Some(text) = source.read(&path)? {
            entries.push(decode(&path, &text)?);
        }
    }
    Ok(entries)
}

fn decode<T: DeserializeOwned>(path: &str, text: &str) -> Result<T, PluginError> {
    serde_json::from_str(text).map_err(|source| PluginError::InvalidDeclaration {
        path: path.to_owned(),
        source,
    })
}

fn interfaces(
    entries: &PluginEntries,
    resolver: &dyn Resolver,
) -> Result<Vec<GeneratedModule>, PluginError> {
    for module in shader_modules(entries) {
        require_module(resolver, &module_path(module)?)?;
    }
    Ok(generate::generated_modules(&shader_contracts(entries)?))
}

pub(crate) fn shader_modules(entries: &PluginEntries) -> BTreeSet<&str> {
    let items = entries
        .items()
        .filter_map(|item| Some(item.render()?.shader().module()));
    let effects = entries
        .effects()
        .flat_map(|effect| effect.render().passes())
        .filter_map(|pass| pass.shader_module());
    items.chain(effects).collect()
}

fn require_module(resolver: &dyn Resolver, path: &ModulePath) -> Result<(), PluginError> {
    resolver.resolve_source(path).map(|_| ()).map_err(|error| {
        PluginError::MissingAsset(format!("shader module '{path}' was not found: {error}"))
    })
}
