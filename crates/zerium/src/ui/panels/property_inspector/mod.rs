mod control;
mod copy;
mod defaults;
mod editing;
mod effects;
mod number;
mod render;
mod rows;
mod state;
mod target;

use std::collections::HashSet;

use ::ui::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    color_picker::ColorPickerEvent,
    input::{InputEvent, InputState},
    menu::context_menu::ContextMenuExt as _,
    popover::Popover,
};
use gpui::{
    App, Context, CursorStyle, DismissEvent, Div, DragMoveEvent, Entity, FocusHandle,
    Focusable as _, MouseButton, Render, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use zerium_core::{
    project::{
        AnimationValuePlan, ArrayEdit, EffectInstanceId, ItemId, PropertyAddress, ScalarAddress,
        TimelineEditError, TimelineEditor, TimelineItem, ValueEdit, ValueEditTarget,
    },
    property::{PropertySchema, ScalarPropertyType, ScalarSchema, ScalarValue},
    time::Time,
};

use self::{number::PropertyValueDrag, state::PropertySection};
use crate::{
    app::project::{
        ProjectSession, TimelineEditorEntityExt as _, file_selection::FileSelectionController,
    },
    ui::{
        components::{
            input::number::value::NumericInputSpec,
            search_picker::{SearchPicker, SearchPickerEntry},
        },
        panels::{
            SceneScope, scalar_labels,
            selection::{AnimationSelection, InspectorSelection},
        },
        workspace::notifications::UiNotifications,
    },
};

pub(crate) type EffectPickerTarget = (String, String);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ControlId {
    Property(ScalarAddress),
    AnimationStop {
        property: ScalarAddress,
        stop: usize,
    },
}

impl ControlId {
    fn address(&self) -> &ScalarAddress {
        match self {
            Self::Property(address)
            | Self::AnimationStop {
                property: address, ..
            } => address,
        }
    }

    fn animation_stop(plan: &AnimationValuePlan) -> Self {
        Self::AnimationStop {
            property: plan.address().clone(),
            stop: plan.index(),
        }
    }
}

pub(crate) struct PropertyInspector {
    editor: Entity<TimelineEditor>,
    inspector_selection: Entity<InspectorSelection>,
    animation_selection: Entity<AnimationSelection>,
    file_selection: Entity<FileSelectionController>,
    session: Entity<ProjectSession>,
    scope: SceneScope,
    notifications: Entity<UiNotifications>,
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    item_id: Option<ItemId>,
    input_generation: u64,
    source: Option<state::InspectorSource>,
    number_drag: Option<PropertyValueDrag>,
    collapsed_sections: HashSet<PropertySection>,
    effect_picker: Option<Entity<SearchPicker<EffectPickerTarget>>>,
    _subscriptions: Vec<Subscription>,
}

impl PropertyInspector {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        inspector_selection: Entity<InspectorSelection>,
        animation_selection: Entity<AnimationSelection>,
        file_selection: Entity<FileSelectionController>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let scope = SceneScope::read(&session, &editor, cx);
        let editor_subscription = cx.observe(&editor, |this, _, cx| {
            this.sync_from_editor(cx);
        });
        let inspector_selection_subscription =
            cx.observe(&inspector_selection, |_, _, cx| cx.notify());
        let animation_selection_subscription =
            cx.observe(&animation_selection, |_, _, cx| cx.notify());
        let session_subscription = cx.observe(&session, |this, session, cx| {
            if this.scope.session != session.read(cx).id() {
                this.sync_from_editor(cx);
            }
        });

        let mut inspector = Self {
            editor,
            inspector_selection,
            animation_selection,
            file_selection: file_selection.clone(),
            session,
            scope,
            notifications,
            focus_handle: cx.focus_handle(),
            scroll_handle: ScrollHandle::new(),
            item_id: None,
            input_generation: 0,
            source: None,
            number_drag: None,
            collapsed_sections: HashSet::new(),
            effect_picker: None,
            _subscriptions: vec![
                editor_subscription,
                inspector_selection_subscription,
                animation_selection_subscription,
                session_subscription,
                cx.observe(&file_selection, |_, _, cx| cx.notify()),
            ],
        };
        inspector.sync_from_editor(cx);
        inspector
    }
}
