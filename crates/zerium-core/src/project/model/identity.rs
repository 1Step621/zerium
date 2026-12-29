//! Stable project, scene, item and effect identities, and numeric timeline rows.
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

// Keep the domains distinct while sharing UUID generation and the wire format.
macro_rules! project_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            pub const fn get(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

project_id! {
    /// Stable identity of a project.
    ProjectId
}
project_id! {
    /// Stable identity of a scene, independent of its owning project.
    SceneId
}
project_id! {
    /// Stable identity of an authored item or an evaluated scene occurrence.
    ItemId
}
project_id! {
    /// Stable identity of one effect instance in an item stack.
    EffectInstanceId
}

project_id! { PocketId }

impl ItemId {
    pub(crate) fn from_uuid(id: Uuid) -> Self {
        Self(id)
    }
}

impl EffectInstanceId {
    pub(crate) fn from_uuid(id: Uuid) -> Self {
        Self(id)
    }
}

/// Timeline row number. Layers are intentionally sparse and ordered numerically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LayerId(u64);

impl LayerId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}
