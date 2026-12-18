//! Animation controls and editing gestures shared by Zerium panels.
use std::rc::Rc;

use ::ui::{Icon, IconName, menu::PopupMenu};
use gpui::{App, Context, Window};
use rust_i18n::t;
use zerium_core::project::{
    AnimationStopEdit, ScalarAddress, TimelineEditor,
    animation::{AnimationClock, AnimationTiming, StopValueSource},
};

use zerium_core::time::Frame;

use crate::{
    app::copy_buffer,
    ui::panels::{scalar_labels, timeline::time_grid},
};

/// Both key editors use the clock and playhead from the start of the drag.
pub(super) struct StopDrag {
    edit: AnimationStopEdit,
    pub(super) clock: AnimationClock,
    snap_playhead: Frame,
}

impl StopDrag {
    pub(super) fn begin(
        editor: &TimelineEditor,
        selected: &[(ScalarAddress, usize)],
    ) -> Option<Self> {
        let (address, _) = selected.first()?;
        let clock = editor
            .item(address.item_id())?
            .animation_clock(editor.animation_track(address)?, editor.frame_rate());
        Some(Self {
            edit: editor.begin_animation_stop_edit(selected)?,
            clock,
            snap_playhead: editor.playhead(),
        })
    }

    pub(super) fn is_current(&self, editor: &TimelineEditor) -> bool {
        self.edit.is_current(editor)
    }

    pub(super) fn move_to(
        &mut self,
        editor: &mut TimelineEditor,
        requested: Frame,
        snap_pixels_per_second: Option<f64>,
    ) -> bool {
        let range = self.edit.frame_range();
        let mut frame = requested.clamp(*range.start(), *range.end());
        if let Some(scale) = snap_pixels_per_second {
            let offset = time_grid::snap_frame_offset(
                &[self.clock.key_frame_at(frame)],
                editor,
                self.snap_playhead,
                &[],
                scale,
            );
            frame = frame.saturating_add(offset);
        }
        editor.move_animation_stop(&mut self.edit, frame)
    }
}

pub(crate) fn animation_timing_menu(
    menu: PopupMenu,
    editor: &TimelineEditor,
    address: Option<ScalarAddress>,
    on_paste: impl Fn(&AnimationTiming, &mut App) + 'static,
    cx: &App,
) -> PopupMenu {
    let copy = address
        .as_ref()
        .and_then(|address| editor.animation_track(address))
        .map(|track| Rc::new(track.timing()));
    let paste = copy_buffer::load::<Rc<AnimationTiming>>(cx);
    let paste_disabled = paste.is_none()
        || address
            .as_ref()
            .is_none_or(|address| !editor.can_animate_property(address));
    menu.menu_handler_with_icon_and_disabled(
        t!("clipboard.copy_animation_timing").to_string(),
        IconName::Copy,
        copy.is_none(),
        move |_, cx| {
            if let Some(copy) = &copy {
                copy_buffer::store(cx, copy.clone());
            }
        },
    )
    .menu_handler_with_icon_and_disabled(
        t!("clipboard.paste_animation_timing").to_string(),
        IconName::PasteClipboard,
        paste_disabled,
        move |_, cx| {
            if let Some(paste) = &paste {
                on_paste(paste, cx);
            }
        },
    )
}

pub(crate) fn animation_property_label(
    editor: &TimelineEditor,
    address: &ScalarAddress,
) -> Option<String> {
    let property = editor.property_schema(address.property())?;
    let coord = address.coord();
    let scalar = property.scalar(coord)?;
    Some(scalar_labels(property, coord, scalar).0)
}

/// Shared insertion choices for the timeline and both curve-editor menus.
pub(crate) fn animation_stop_add_menu(
    menu: PopupMenu,
    enabled: bool,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
    on_add: impl Fn(StopValueSource, &mut App) + 'static,
) -> PopupMenu {
    let on_add = Rc::new(on_add);
    menu.submenu_with_icon_with_disabled(
        Some(Icon::new(IconName::Plus)),
        t!("curve.add_stop").to_string(),
        !enabled,
        window,
        cx,
        move |menu, _, _| {
            [
                (StopValueSource::Previous, t!("curve.stop_from_previous")),
                (StopValueSource::Next, t!("curve.stop_from_next")),
            ]
            .into_iter()
            .fold(menu, |menu, (source, label)| {
                let on_add = on_add.clone();
                menu.menu_handler(label.to_string(), move |_, cx| on_add(source, cx))
            })
        },
    )
}
