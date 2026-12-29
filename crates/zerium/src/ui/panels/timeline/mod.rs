//! Timeline pane wiring; rendering and interactions live with their feature modules.
mod dope_sheet;
mod interaction;
pub(crate) mod item_label;
mod render;
pub(crate) use render::ItemFace;
mod rows;
pub(crate) mod time_grid;
mod viewport;

use std::{collections::HashSet, ops::Range, rc::Rc};

use dope_sheet::StopSelection;
use gpui::{
    Context, Entity, FocusHandle, SharedString, SmoothScrollMode, Subscription,
    UniformListScrollHandle,
};
use rows::{TimelineRow, TimelineRows};
use zerium_core::{
    project::{ItemId, LayerId, TimelineEditor},
    time::Frame,
};

use self::{
    interaction::{
        DragEdit,
        context_menu::{ContextTarget, TimelineContextMenu},
        drop::DropTarget,
        selection::SelectionDrag,
    },
    render::{
        ruler::{grid_canvas, timeline_grid},
        timeline_item,
    },
    viewport::TimelineViewport,
};
use crate::{
    app::{project::ProjectSession, transport::TransportController},
    ui::{
        panels::{SceneScope, selection::AnimationSelection},
        workspace::notifications::UiNotifications,
    },
};

const LAYER_HEADER_WIDTH: f32 = 200.;
const LAYER_HEIGHT: f32 = 30.;

fn layer_scroll_base(handle: &UniformListScrollHandle) -> gpui::ScrollHandle {
    handle.0.borrow().base_handle.clone()
}

/// A timeline whose layer rows are generated only while they are visible.
pub(crate) struct Timeline {
    editor: Entity<TimelineEditor>,
    transport: Entity<TransportController>,
    animation_selection: Entity<AnimationSelection>,
    session: Entity<ProjectSession>,
    scope: SceneScope,
    notifications: Entity<UiNotifications>,
    layer_scroll: UniformListScrollHandle,
    viewport: TimelineViewport,
    context_target: Option<ContextTarget>,
    cursor_layer: Option<LayerId>,
    drop_target: Option<DropTarget>,
    file_drop_error: Option<SharedString>,
    drag: Option<DragEdit>,
    selection_drag: Option<SelectionDrag>,
    time_selection: Option<Range<Frame>>,
    context_menu: Option<TimelineContextMenu>,
    expanded_layers: HashSet<LayerId>,
    last_item_selection: HashSet<(ItemId, LayerId)>,
    rows: Rc<TimelineRows>,
    // Some(empty) keeps key editing focused so Delete never falls through to clips.
    stop_selection: Option<StopSelection>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Timeline {
    pub(crate) fn new(
        editor: Entity<TimelineEditor>,
        transport: Entity<TransportController>,
        animation_selection: Entity<AnimationSelection>,
        session: Entity<ProjectSession>,
        notifications: Entity<UiNotifications>,
        cx: &mut Context<Self>,
    ) -> Self {
        let scope = SceneScope::read(&session, &editor, cx);
        let layer_scroll = UniformListScrollHandle::new();
        layer_scroll
            .0
            .borrow_mut()
            .smooth_scroll
            .set_mode(SmoothScrollMode::Disabled);
        let subscriptions = vec![
            cx.observe(&editor, |this, editor, cx| {
                this.sync_scope(cx);
                let editor = editor.read(cx);
                this.sync_time_selection(editor);
                this.drag.take_if(|drag| !drag.is_current(editor));
                cx.notify();
            }),
            cx.observe(&transport, |_, _, cx| cx.notify()),
            cx.observe(&animation_selection, |_, _, cx| cx.notify()),
            cx.observe(&session, |this, _, cx| this.sync_scope(cx)),
        ];
        Self {
            editor,
            transport,
            animation_selection,
            session,
            scope,
            notifications,
            layer_scroll,
            viewport: TimelineViewport::default(),
            context_target: None,
            cursor_layer: None,
            drop_target: None,
            file_drop_error: None,
            drag: None,
            selection_drag: None,
            time_selection: None,
            context_menu: None,
            expanded_layers: HashSet::new(),
            last_item_selection: HashSet::new(),
            rows: Rc::default(),
            stop_selection: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn sync_scope(&mut self, cx: &mut Context<Self>) {
        if !self.scope.sync(&self.session, &self.editor, cx) {
            return;
        }
        self.finish_pointer_drag(cx);
        self.reset_viewport();
        self.file_drop_error = None;
        self.context_target = None;
        self.cursor_layer = None;
        self.drop_target = None;
        self.selection_drag = None;
        self.time_selection = None;
        self.context_menu = None;
        self.expanded_layers.clear();
        self.last_item_selection.clear();
        self.rows = Rc::default();
        self.stop_selection = None;
        cx.notify();
    }
}
