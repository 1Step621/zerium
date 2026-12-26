//! Storage adapters for plugin-relative paths.
use std::{collections::BTreeSet, fs, io::ErrorKind, path::Path};

use wesl::{
    resolver::{FileResolver, Resolver, VirtualResolver},
    syntax::ModulePath,
};
use zerium_core::plugin::PluginError;

pub(super) type ShaderResolver = Box<dyn Resolver + Send + Sync>;

pub(super) trait PluginSource {
    fn read(&self, path: &str) -> Result<Option<String>, PluginError>;
    fn directories(&self, folder: &str) -> Result<BTreeSet<String>, PluginError>;
    fn resolver(&self) -> Result<ShaderResolver, PluginError>;

    fn require(&self, path: &str) -> Result<String, PluginError> {
        self.read(path)?
            .ok_or_else(|| PluginError::MissingAsset(format!("missing plugin asset '{path}'")))
    }
}

pub(super) struct Filesystem<'a>(pub(super) &'a Path);

impl PluginSource for Filesystem<'_> {
    fn read(&self, path: &str) -> Result<Option<String>, PluginError> {
        let path = self.0.join(path);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PluginError::MissingAsset(format!(
                "cannot read '{}': {error}",
                path.display()
            ))),
        }
    }

    fn directories(&self, folder: &str) -> Result<BTreeSet<String>, PluginError> {
        let path = self.0.join(folder);
        let scan_error =
            |error| PluginError::MissingAsset(format!("cannot scan '{}': {error}", path.display()));
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeSet::new()),
            Err(error) => return Err(scan_error(error)),
        };
        let mut names = BTreeSet::new();
        for entry in entries {
            let entry = entry.map_err(scan_error)?;
            if entry.file_type().map_err(scan_error)?.is_dir() {
                let name = entry.file_name().into_string().map_err(|_| {
                    PluginError::InvalidDefinition(format!(
                        "non-UTF-8 plugin path '{}'",
                        entry.path().display()
                    ))
                })?;
                names.insert(name);
            }
        }
        Ok(names)
    }

    fn resolver(&self) -> Result<ShaderResolver, PluginError> {
        Ok(Box::new(FileResolver::new(self.0)))
    }
}

pub(super) struct Embedded<'a> {
    pub(super) prefix: String,
    pub(super) paths: &'a BTreeSet<String>,
    pub(super) text: &'a dyn Fn(&str) -> Result<String, PluginError>,
}

impl Embedded<'_> {
    // Only visit the contiguous range of assets under this prefix.
    fn files(&self, prefix: String) -> impl Iterator<Item = &str> {
        self.paths
            .range(prefix.clone()..)
            .map_while(move |path| path.strip_prefix(&prefix))
    }
}

impl PluginSource for Embedded<'_> {
    fn read(&self, path: &str) -> Result<Option<String>, PluginError> {
        let key = format!("{}{path}", self.prefix);
        self.paths
            .contains(&key)
            .then(|| (self.text)(&key))
            .transpose()
    }

    fn directories(&self, folder: &str) -> Result<BTreeSet<String>, PluginError> {
        Ok(self
            .files(format!("{}{folder}/", self.prefix))
            .filter_map(|path| path.split_once('/').map(|(name, _)| name.to_owned()))
            .collect())
    }

    fn resolver(&self) -> Result<ShaderResolver, PluginError> {
        let mut resolver = VirtualResolver::new();
        for path in self.files(self.prefix.clone()) {
            if let Some(name) = path.strip_suffix(".wesl") {
                let mut module = ModulePath::new_root();
                module.components.extend(name.split('/').map(str::to_owned));
                resolver.add_module(module, self.require(path)?.into());
            }
        }
        Ok(Box::new(resolver))
    }
}
