use zerium_core::project::animation::StopValueSource;

use crate::app::project::TimelineEditorEntityExt as _;
pub(super) mod navigation;
use ::ui::menu::PopupMenu;
use rust_i18n::t;
use zerium_core::project::EditContext;

use crate::{
    app::copy_buffer,
    ui::panels::{animation, animation_curve::*},
};

/// Menu commands retain their original property and authored document state.
#[derive(Clone)]
pub(super) struct AnimationActionTarget {
    address: ScalarAddress,
    context: EditContext,
}

impl AnimationActionTarget {
    pub(super) fn new(address: ScalarAddress, editor: &TimelineEditor) -> Self {
        Self {
            address,
            context: editor.edit_context(),
        }
    }
}

impl AnimationCurveEditor {
    pub(super) fn discard_stale_edits(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        match &self.graph_interaction {
            GraphInteraction::HandleDrag { edit, .. } if !edit.is_current(editor) => {
                self.graph_interaction = GraphInteraction::Idle;
            }
            GraphInteraction::StopDrag { drag, .. } if !drag.is_current(editor) => {
                self.graph_interaction = GraphInteraction::Idle;
            }
            _ => {}
        }
        self.number_edit.take_if(|edit| !edit.is_current(editor));
    }

    fn can_add_stop(&self, target: &AnimationActionTarget, frame: Frame, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        target.context.is_current(editor)
            && editor.can_insert_animation_stop(&target.address, frame)
    }

    fn add_stop(
        &mut self,
        target: &AnimationActionTarget,
        frame: Frame,
        source: StopValueSource,
        cx: &mut Context<Self>,
    ) {
        let stop = self.editor.update(cx, |editor, cx| {
            if !target.context.is_current(editor) {
                return None;
            }
            let stop = editor.insert_animation_stop(&target.address, frame, source);
            if stop.is_some() {
                cx.notify();
            }
            stop
        });
        let Some(stop) = stop else {
            return;
        };
        let editor = self.editor.read(cx);
        let frame = editor
            .item(target.address.item_id())
            .zip(editor.animation_track(&target.address))
            .and_then(|(item, track)| {
                let pattern_frame = track.stops().get(stop)?.frame();
                item.animation_clock(track, editor.frame_rate())
                    .first_occurrence(
                        pattern_frame,
                        item.start(),
                        item.end_exclusive() - Frame::ONE,
                    )
            });
        if let Some(frame) = frame {
            self.transport
                .update(cx, |transport, cx| transport.set_playhead(frame, cx));
        }
        cx.notify();
    }

    pub(super) fn prepare_stop_drag(
        &mut self,
        stop: usize,
        selected: &SelectedCurve,
        geometry: GraphGeometry,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = StopDrag::begin(self.editor.read(cx), &[(selected.address.clone(), stop)])
        else {
            return;
        };
        self.end_pointer_drag(cx);
        self.editor
            .update(cx, |editor, _| editor.finish_history_group());
        self.graph_interaction = GraphInteraction::StopDrag {
            stop,
            geometry,
            drag: Box::new(drag),
        };
        cx.notify();
    }

    pub(super) fn move_stop_from_overview(
        &mut self,
        pointer_x: f32,
        snap_disabled: bool,
        cx: &mut Context<Self>,
    ) {
        let GraphInteraction::StopDrag { geometry, drag, .. } = &mut self.graph_interaction else {
            return;
        };
        let progress = geometry.progress_at_x(pointer_x);
        let frame = drag.clock.frame_at_progress(f64::from(progress));
        let snap = (!snap_disabled)
            .then(|| f64::from(f32::from(geometry.plot.size.width)) / drag.clock.span().get());
        self.editor
            .update_if_changed(cx, |editor| drag.move_to(editor, frame, snap));
    }

    pub(super) fn prepare_handle_drag(
        &mut self,
        handle: BezierHandle,
        selected: Rc<SelectedCurve>,
        geometry: GraphGeometry,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self
            .editor
            .read(cx)
            .begin_animation_track_edit(&selected.address)
        else {
            return;
        };
        self.end_pointer_drag(cx);
        self.graph_interaction = GraphInteraction::HandleDrag {
            handle,
            geometry,
            edit: Box::new(edit),
            view: selected,
        };
        self.finish_playhead_scrub(cx);
        self.editor
            .update(cx, |editor, _| editor.finish_history_group());
        cx.notify();
    }

    pub(super) fn end_pointer_drag(&mut self, cx: &mut Context<Self>) {
        if self
            .number_edit
            .take_if(|edit| edit.is_dragging())
            .is_some()
        {
            cx.notify();
        }
        if let GraphInteraction::HandleDrag { .. } | GraphInteraction::StopDrag { .. } =
            self.graph_interaction
        {
            self.graph_interaction = GraphInteraction::Idle;
            cx.notify();
        }
    }

    pub(super) fn graph_pixels_per_second(&self, duration: Time) -> f64 {
        let plot_width = self
            .graph_geometry()
            .map_or(220., |geometry| f32::from(geometry.plot.size.width).max(1.));
        f64::from(plot_width) / duration.get().max(f64::EPSILON)
    }

    pub(super) fn move_handle(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let GraphInteraction::HandleDrag {
            handle,
            geometry,
            edit,
            view,
        } = &mut self.graph_interaction
        else {
            return;
        };
        let position = view
            .curve
            .local_handle_position(geometry.normalized(position));
        self.editor.update_if_changed(cx, |editor| {
            let Some(SegmentInterpolation::Custom(mut curve)) = editor
                .animation_track(&view.address)
                .and_then(|track| track.segment_interpolation(view.source_segment))
            else {
                return false;
            };
            if !curve.set_handle(*handle, position) {
                return false;
            }
            editor.set_animation_interpolation(
                edit,
                view.source_segment,
                SegmentInterpolation::Custom(curve),
            )
        });
    }

    fn remove_source_stop(
        &mut self,
        target: &AnimationActionTarget,
        source_stop: usize,
        cx: &mut Context<Self>,
    ) {
        self.editor.update_if_changed(cx, |editor| {
            target.context.is_current(editor)
                && editor.remove_animation_stops(&[(target.address.clone(), source_stop)])
        });
    }

    pub(super) fn set_repeat_mode(
        &mut self,
        target: &AnimationActionTarget,
        mode: RepeatMode,
        cx: &mut Context<Self>,
    ) {
        if !target.context.is_current(self.editor.read(cx))
            || self.selection.read(cx).address() != Some(&target.address)
        {
            return;
        }
        self.end_pointer_drag(cx);
        self.number_edit = None;
        self.editor.update_if_changed(cx, |editor| {
            let Some(mut edit) = editor.begin_animation_track_edit(&target.address) else {
                return false;
            };
            let repeat = edit.initial_repeat().with_mode(mode);
            editor.set_animation_repeat(&mut edit, repeat)
        });
    }

    pub(super) fn set_interpolation(
        &mut self,
        target: &AnimationActionTarget,
        segment: usize,
        interpolation: SegmentInterpolation,
        cx: &mut Context<Self>,
    ) {
        self.editor.update_if_changed(cx, |editor| {
            if !target.context.is_current(editor) {
                return false;
            }
            let Some(mut edit) = editor.begin_animation_track_edit(&target.address) else {
                return false;
            };
            editor.set_animation_interpolation(&mut edit, segment, interpolation)
        });
    }

    pub(super) fn graph_menu(
        view: &Entity<Self>,
        menu: PopupMenu,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let selected = view.read(cx).selected_curve(cx);
        let menu = if let Some(selected) = &selected {
            let stop = view.read(cx).graph_stop_at_position(position, selected);
            let frame = view
                .read(cx)
                .pattern_frame_at_graph_position(position, selected);
            Self::stop_menu(menu, selected, stop, frame, view.clone(), window, cx)
        } else {
            menu
        };
        view.read(cx)
            .curve_menu(menu, selected.as_ref(), view.clone(), cx)
    }

    pub(super) fn overview_menu(
        view: &Entity<Self>,
        menu: PopupMenu,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let menu = menu.action_context(view.read(cx).focus_handle.clone());
        let menu = if let Some(selected) = view.read(cx).selected_curve(cx) {
            let stop = view.read(cx).overview_stop_at_position(position, &selected);
            let frame = view
                .read(cx)
                .pattern_frame_at_overview_position(position, &selected);
            Self::stop_menu(menu, &selected, stop, frame, view.clone(), window, cx)
        } else {
            menu
        };
        view.read(cx).animation_timing_menu(menu, view.clone(), cx)
    }

    /// Key editing is always the first group, followed by clipboard commands.
    fn stop_menu(
        menu: PopupMenu,
        selected: &SelectedCurve,
        stop: Option<usize>,
        frame: Option<Frame>,
        view: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let target =
            AnimationActionTarget::new(selected.address.clone(), view.read(cx).editor.read(cx));
        let menu = if let Some(stop) = stop {
            menu.menu_handler_with_icon_and_disabled(
                t!("curve.delete_stop").to_string(),
                IconName::Delete,
                stop == 0 || stop + 1 == selected.source_stop_frames.len(),
                move |_, cx| {
                    view.update(cx, |view, cx| view.remove_source_stop(&target, stop, cx));
                },
            )
        } else if let Some(frame) = frame {
            if view.read(cx).can_add_stop(&target, frame, cx) {
                animation::animation_stop_add_menu(menu, true, window, cx, move |source, cx| {
                    view.update(cx, |view, cx| view.add_stop(&target, frame, source, cx));
                })
            } else {
                menu.item(PopupMenuItem::Label(
                    t!("curve.stop_add_error").to_string().into(),
                ))
            }
        } else {
            return menu;
        };
        menu.separator()
    }

    fn curve_menu(
        &self,
        menu: PopupMenu,
        selected: Option<&SelectedCurve>,
        view: Entity<Self>,
        cx: &App,
    ) -> PopupMenu {
        let action_context = self.focus_handle.clone();
        let interpolation = selected.map(|selected| selected.curve.interpolation);
        let copied = copy_buffer::load::<SegmentInterpolation>(cx);
        let paste = copied.and_then(|interpolation| {
            let selected = selected?;
            let editor = self.editor.read(cx);
            editor.scalar_schema(&selected.address)?;
            Some((
                AnimationActionTarget::new(selected.address.clone(), editor),
                selected.source_segment,
                interpolation,
            ))
        });
        let paste_editor = view.clone();
        let menu = menu
            .action_context(action_context)
            .menu_handler_with_icon_and_disabled(
                t!("clipboard.copy_curve").to_string(),
                IconName::Copy,
                interpolation.is_none(),
                move |_, cx| {
                    if let Some(interpolation) = interpolation {
                        copy_buffer::store(cx, interpolation);
                    }
                },
            )
            .menu_handler_with_icon_and_disabled(
                t!("clipboard.paste_curve").to_string(),
                IconName::PasteClipboard,
                paste.is_none(),
                move |_, cx| {
                    if let Some((target, segment, interpolation)) = &paste {
                        paste_editor.update(cx, |view, cx| {
                            view.set_interpolation(target, *segment, *interpolation, cx);
                        });
                    }
                },
            );
        self.animation_timing_menu(menu.separator(), view, cx)
    }

    fn animation_timing_menu(&self, menu: PopupMenu, view: Entity<Self>, cx: &App) -> PopupMenu {
        let editor = self.editor.read(cx);
        let address = self.selection.read(cx).address();
        let target = address.map(|address| AnimationActionTarget::new(address.clone(), editor));
        animation::animation_timing_menu(
            menu,
            editor,
            address.cloned(),
            move |timing, cx| {
                if let Some(target) = &target {
                    view.update(cx, |view, cx| {
                        view.editor.update_if_changed(cx, |editor| {
                            target.context.is_current(editor)
                                && editor.set_property_animation_timing(
                                    &target.address,
                                    timing,
                                    editor.playhead(),
                                )
                        });
                    });
                }
            },
            cx,
        )
    }
}
