//! Scene schema authoring lives outside the plugin property inspector.

mod editing;
mod number;
mod render;
mod state;

use std::collections::HashMap;

use ::ui::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, ThemeColor,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, NumberInput, NumberInputEvent},
    menu::{PopupMenuItem, popup_menu::PopupMenuExt as _},
    switch::Switch,
};
use gpui::{
    App, Context, CursorStyle, Div, DragMoveEvent, Entity, FocusHandle, MouseButton, Render,
    ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};
use rust_i18n::t;
use zerium_core::{
    project::{SceneCalculationInput, SceneVariablePreset, TimelineEditor},
    property::ScalarValue,
};

use self::number::{NumberDragOrigin, NumericSetting, NumericSettingDraft};
use crate::{
    app::project::{
        ProjectSession,
        file_selection::{FileSelectionController, FileTarget},
    },
    ui::{
        components::input::number::{
            NumberValueDrag,
            value::{NumericDrag, NumericInput},
        },
        panels::SceneScope,
        workspace::notifications::UiNotifications,
    },
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ControlId {
    Name,
    VariableName(String),
    ArgumentDefault(String),
    ArgumentSetting {
        argument_id: String,
        setting: NumericSetting,
    },
    CalculationScript(String),
    CalculationInputName {
        variable_id: String,
        input_name: String,
    },
}

pub(crate) struct SceneSettings {
    editor: Entity<TimelineEditor>,
    notifications: Entity<UiNotifications>,
    file_selection: Entity<FileSelectionController>,
    session: Entity<ProjectSession>,
    scope: SceneScope,
    numeric_inputs: HashMap<ControlId, gpui::WeakEntity<InputState>>,
    number_drag: Option<NumberDragOrigin>,
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SceneSettings {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        file_selection: Entity<FileSelectionController>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&editor, |this, _, cx| {
            this.sync(cx);
        });
        let session_subscription = cx.observe(&session, |this, session, cx| {
            if this.scope.session != session.read(cx).id() {
                this.sync(cx);
            }
        });
        let mut this = Self {
            scope: SceneScope::read(&session, &editor, cx),
            session,
            editor,
            notifications,
            _subscriptions: vec![
                subscription,
                session_subscription,
                cx.observe(&file_selection, |_, _, cx| cx.notify()),
            ],
            file_selection,
            numeric_inputs: HashMap::new(),
            number_drag: None,
            focus_handle: cx.focus_handle(),
            scroll_handle: ScrollHandle::new(),
        };
        this.sync(cx);
        this
    }

    fn is_current(&self, scope: SceneScope, cx: &App) -> bool {
        self.scope == scope && SceneScope::read(&self.session, &self.editor, cx) == scope
    }

    // A popup or a deferred input event can outlive the scene that displayed it.
    fn update_in_scope(
        owner: &Entity<Self>,
        scope: SceneScope,
        cx: &mut App,
        action: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        owner.update(cx, |this, cx| {
            if this.is_current(scope, cx) {
                action(this, cx);
            }
        });
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        if self.scope.sync(&self.session, &self.editor, cx) {
            self.finish_number_drag(cx);
            self.numeric_inputs.clear();
            self.scroll_handle = ScrollHandle::new();
        }
        if self
            .number_drag
            .as_ref()
            .is_some_and(|origin| !origin.session.is_current(self.editor.read(cx)))
        {
            self.number_drag = None;
        }
        cx.notify();
    }
}
