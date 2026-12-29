//! Build deterministic host and property interfaces from validated core schemas.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use contract::{ShaderContract, image_module, property_module};
use wesl::syntax::ModulePath;

use crate::ShaderError;

pub(crate) mod contract;
mod image;
mod property;

pub use image::{
    IMAGE_SAMPLER_BINDING, ImageBinding, SEQUENCE_METADATA_BINDING, SEQUENCE_TEXTURE_BINDING,
};

pub(crate) const GENERATED_DIR: &str = "generated";
pub(crate) const MANIFEST_FINGERPRINT: &str = "manifest.fingerprint";
const UTIL_INTERFACE: &str = include_str!("wesl/util.wesl");

pub(crate) struct GeneratedModule {
    pub(crate) path: ModulePath,
    pub(crate) source: String,
}

struct StagingDirectory(PathBuf);

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn generated_modules(
    contracts: &BTreeMap<String, ShaderContract<'_>>,
) -> Vec<GeneratedModule> {
    let mut modules = [
        (vec!["support", "util"], UTIL_INTERFACE.to_owned()),
        (
            vec!["host", "item"],
            include_str!("wesl/item.wesl").to_owned(),
        ),
        (
            vec!["host", "effect"],
            include_str!("wesl/effect.wesl").to_owned(),
        ),
        (
            vec!["host", "render"],
            include_str!("wesl/render.wesl").to_owned(),
        ),
        (
            vec!["host", "compute"],
            include_str!("wesl/compute.wesl").to_owned(),
        ),
        (
            vec!["host", "temporal"],
            include_str!("wesl/temporal.wesl").to_owned(),
        ),
        (
            vec!["_internal", "context"],
            include_str!("wesl/internal/context.wesl").to_owned(),
        ),
        (
            vec!["_internal", "item"],
            include_str!("wesl/internal/item.wesl").to_owned(),
        ),
        (
            vec!["_internal", "effect_state"],
            include_str!("wesl/internal/effect_state.wesl").to_owned(),
        ),
        (
            vec!["_internal", "properties"],
            include_str!("wesl/internal/properties.wesl").to_owned(),
        ),
        (vec!["_internal", "image"], image::shared_interface()),
        (vec!["_internal", "sequence"], image::sequence_interface()),
        (
            vec!["_internal", "input"],
            image::interface(ImageBinding::INPUT),
        ),
        (
            vec!["_internal", "source"],
            image::interface(ImageBinding::SOURCE),
        ),
    ]
    .into_iter()
    .map(|(components, source)| {
        let mut path = ModulePath::new_root();
        path.push(GENERATED_DIR);
        for component in components {
            path.push(component);
        }
        GeneratedModule { path, source }
    })
    .collect::<Vec<_>>();

    for (entity, contract) in contracts {
        modules.push(GeneratedModule {
            path: property_module(entity),
            source: property::interface(contract.layout, contract.scope),
        });
        for (index, input) in contract.inputs.iter().enumerate() {
            let binding = ImageBinding::named(index);
            modules.push(GeneratedModule {
                path: image_module(entity, input.id()),
                source: if input.is_sequence() {
                    image::sequence(binding)
                } else {
                    image::interface(binding)
                },
            });
        }
    }

    for module in &mut modules {
        module.source = module.source.replace("\r\n", "\n");
    }

    modules.sort_by(|left, right| left.path.components.cmp(&right.path.components));
    modules
}

pub(crate) fn fingerprint(modules: &[GeneratedModule]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for module in modules {
        // Module boundaries are explicit; normalize source exactly as write() does.
        for byte in module
            .path
            .to_string()
            .bytes()
            .chain([0])
            .chain(module.source.trim_end().bytes())
            .chain([b'\n', 0])
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    format!("{hash:016x}")
}

pub(crate) fn install(root: &Path, modules: &[GeneratedModule]) -> Result<PathBuf, ShaderError> {
    let staging = root.join(format!(".{GENERATED_DIR}.tmp-{}", std::process::id()));
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|error| ShaderError::Io {
            action: "clear",
            path: staging.clone(),
            source: error,
        })?;
    }
    fs::create_dir(&staging).map_err(|error| ShaderError::Io {
        action: "create",
        path: staging.clone(),
        source: error,
    })?;
    let staging = StagingDirectory(staging);
    write_generated(&staging.0, modules)?;
    install_generated(root, &staging.0)?;
    Ok(root.join(GENERATED_DIR))
}

fn write_generated(generated: &Path, modules: &[GeneratedModule]) -> Result<(), ShaderError> {
    write(
        generated,
        Path::new(MANIFEST_FINGERPRINT),
        &fingerprint(modules),
    )?;

    for module in modules {
        // The staging directory is already the generated namespace root.
        let relative = module.path.components[1..]
            .iter()
            .collect::<PathBuf>()
            .with_extension("wesl");
        write(generated, &relative, &module.source)?;
    }

    Ok(())
}

fn install_generated(root: &Path, staging: &Path) -> Result<(), ShaderError> {
    let generated = root.join(GENERATED_DIR);
    let backup = root.join(format!(".{GENERATED_DIR}.old-{}", std::process::id()));
    if backup.exists() {
        fs::remove_dir_all(&backup).map_err(|error| ShaderError::Io {
            action: "clear",
            path: backup.clone(),
            source: error,
        })?;
    }
    if generated.exists() {
        fs::rename(&generated, &backup).map_err(|error| ShaderError::Io {
            action: "prepare generated directory",
            path: generated.clone(),
            source: error,
        })?;
    }
    if let Err(error) = fs::rename(staging, &generated) {
        if backup.exists() {
            let _ = fs::rename(&backup, &generated);
        }
        return Err(ShaderError::Io {
            action: "install generated directory",
            path: generated,
            source: error,
        });
    }
    if backup.exists() {
        fs::remove_dir_all(&backup).map_err(|error| ShaderError::Io {
            action: "remove",
            path: backup.clone(),
            source: error,
        })?;
    }
    Ok(())
}

fn write(generated: &Path, name: &Path, source: &str) -> Result<(), ShaderError> {
    let path = generated.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| ShaderError::Io {
            action: "create",
            path: parent.to_owned(),
            source: error,
        })?;
    }
    fs::write(&path, format!("{}\n", source.trim_end())).map_err(|error| ShaderError::Io {
        action: "write",
        path: path.clone(),
        source: error,
    })
}
