//! Workspace panels, grouped by the feature they display.
pub(crate) mod animation;
pub(crate) mod animation_curve;
pub(crate) mod explorer;
pub(crate) mod placement;
pub(crate) mod preview;
mod property_input;
pub(crate) mod property_inspector;
pub(crate) mod scene_settings;
pub(crate) mod selection;
pub(crate) mod timeline;

use gpui::{App, Entity};
use zerium_core::{
    project::{SceneId, TimelineEditor},
    property::{PropertyCoord, PropertySchema, ScalarSchema},
};

use crate::app::project::{ProjectSession, ProjectSessionId};

/// The same scene ID can recur when a project is reopened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct SceneScope {
    session: ProjectSessionId,
    scene: SceneId,
}

impl SceneScope {
    fn read(session: &Entity<ProjectSession>, editor: &Entity<TimelineEditor>, cx: &App) -> Self {
        Self {
            session: session.read(cx).id(),
            scene: editor.read(cx).active_scene_id(),
        }
    }

    fn sync(
        &mut self,
        session: &Entity<ProjectSession>,
        editor: &Entity<TimelineEditor>,
        cx: &App,
    ) -> bool {
        let next = Self::read(session, editor, cx);
        std::mem::replace(self, next) != next
    }
}

/// Full label and optional tuple component label shared by inspector and animation views.
fn scalar_labels(
    property: &PropertySchema,
    coord: PropertyCoord,
    scalar: &ScalarSchema,
) -> (String, Option<String>) {
    let mut label = property.label().to_owned();
    if property.array_bounds().is_some() {
        label.push_str(&format!(" {}", coord.element_index + 1));
    }
    let component = (property.is_tuple()).then(|| {
        scalar
            .ui()
            .label()
            .map(str::to_owned)
            .unwrap_or_else(|| (coord.component_index + 1).to_string())
    });
    if let Some(component) = &component {
        label.push(' ');
        label.push_str(component);
    }
    (label, component)
}
