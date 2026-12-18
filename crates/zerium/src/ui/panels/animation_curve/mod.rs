use std::rc::Rc;

use ::ui::{
    ActiveTheme as _, Colorize as _, Icon, IconName, Sizable as _,
    button::Button,
    menu::{PopupMenuItem, context_menu::ContextMenuExt as _},
};
use gpui::{
    App, Bounds, Context, Corner, Empty, Entity, FocusHandle, MouseButton, PathBuilder, Pixels,
    Render, Subscription, Window, canvas, div, point, prelude::*, px, relative,
};
use zerium_core::{
    project::{
        AnimationTrackEdit, BeatGuide, ScalarAddress, TimelineEditor,
        animation::{
            AnimationClock, AnimationRepeat, BezierHandle, EasingDirection, EasingFamily,
            RepeatMode, SegmentInterpolation,
        },
    },
    time::{Frame, FrameRate, Time},
};

use self::{
    controls::CurveNumberEdit,
    geometry::GraphGeometry,
    interaction::navigation::{point_layout, screen_position_is_visible},
};
use crate::{
    app::transport::{ScrubSource, TransportController},
    ui::{
        components::pane::pane_header,
        panels::{
            animation::{StopDrag, animation_property_label},
            property_input::numeric_input_spec,
            selection::AnimationSelection,
            timeline::time_grid,
        },
    },
};

mod controls;
mod geometry;
mod interaction;
mod render;

enum GraphInteraction {
    Idle,
    Background {
        origin: gpui::Point<Pixels>,
        dragged: bool,
    },
    HandleDrag {
        handle: BezierHandle,
        geometry: GraphGeometry,
        edit: Box<AnimationTrackEdit>,
        // Freeze the interval and value range throughout this drag.
        view: Rc<SelectedCurve>,
    },
    StopDrag {
        stop: usize,
        geometry: GraphGeometry,
        drag: Box<StopDrag>,
    },
}

#[derive(Clone)]
struct CurveDrag;

impl Render for CurveDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Clone)]
struct SelectedCurve {
    address: ScalarAddress,
    label: String,
    value_min: f64,
    value_max: f64,
    curve: GraphSegment,
    axis_suffix: String,
    source_segment: usize,
    source_stop_frames: Vec<Frame>,
    source_playhead_progress: f32,
    playhead_progress: f32,
    clip_start: Frame,
    clip_duration: Frame,
    clock: AnimationClock,
    repeat: AnimationRepeat,
    axis_start: Time,
    segment_duration: Frame,
    frame_rate: FrameRate,
}

#[derive(Clone, Copy)]
struct GraphSegment {
    endpoints: [[f32; 2]; 2],
    interpolation: SegmentInterpolation,
}

impl SelectedCurve {
    fn segment_identity(&self) -> SegmentIdentity {
        SegmentIdentity {
            address: self.address.clone(),
            source_segment: self.source_segment,
            source_frames: [
                self.source_stop_frames[self.source_segment],
                self.source_stop_frames[self.source_segment + 1],
            ],
        }
    }
}

/// Identity of an authored interval, independent of its interpolation settings.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SegmentIdentity {
    address: ScalarAddress,
    source_segment: usize,
    source_frames: [Frame; 2],
}

impl SegmentIdentity {
    fn matches(&self, selected: &SelectedCurve) -> bool {
        self.address == selected.address
            && self.source_segment == selected.source_segment
            && selected
                .source_stop_frames
                .get(selected.source_segment..=selected.source_segment + 1)
                == Some(self.source_frames.as_slice())
    }
}

pub(in crate::ui) struct AnimationCurveEditor {
    editor: Entity<TimelineEditor>,
    transport: Entity<TransportController>,
    selection: Entity<AnimationSelection>,
    focus_handle: FocusHandle,
    graph_bounds: Option<Bounds<Pixels>>,
    graph_interaction: GraphInteraction,
    handle_fit_target: Option<SegmentIdentity>,
    number_edit: Option<CurveNumberEdit>,
    _subscriptions: Vec<Subscription>,
}

impl AnimationCurveEditor {
    const GRAPH_INSET_LEFT: f32 = 64.;
    const GRAPH_INSET_RIGHT: f32 = 24.;
    const GRAPH_INSET_TOP: f32 = 24.;
    const GRAPH_INSET_BOTTOM: f32 = 28.;
    const SCREEN_EDGE_EPSILON: f32 = 0.001;
    const OVERVIEW_STOP_HANDLE_WIDTH: f32 = 16.;
    /// Pointer travel that promotes a graph press from "possible click" to a
    /// playhead scrub.
    const PRESS_DRAG_THRESHOLD_PX: f32 = 4.;

    pub(in crate::ui) fn new(
        editor: Entity<TimelineEditor>,
        transport: Entity<TransportController>,
        selection: Entity<AnimationSelection>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&editor, |this, _, cx| {
                this.discard_stale_edits(cx);
                cx.notify();
            }),
            cx.observe(&selection, |this, _, cx| {
                this.end_pointer_drag(cx);
                this.end_graph_press(cx);
                this.handle_fit_target = None;
                this.number_edit = None;
                cx.notify();
            }),
            cx.observe(&transport, |_, _, cx| cx.notify()),
        ];
        Self {
            editor,
            transport,
            selection,
            focus_handle: cx.focus_handle(),
            graph_bounds: None,
            graph_interaction: GraphInteraction::Idle,
            handle_fit_target: None,
            number_edit: None,
            _subscriptions: subscriptions,
        }
    }
}
